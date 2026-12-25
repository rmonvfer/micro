use crate::events::Fan;
use crate::events::SettleGuard;
use crate::events::Updates;
use crate::Agent;
use crate::Record;
use async_trait::async_trait;
use micro_tools::{Tool, ToolContext, ToolOutput};
use micro_types::{
    AgentEvent, ChildAgentActivity, ChildAgentStatus, Message, Model, StopReason, ToolDefinition,
    ToolExecutionMode, Usage,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

/// The durable destination a host allocates for one delegated task.
pub struct ChildSession {
    pub activity: ChildAgentActivity,
    pub recorder: mpsc::UnboundedSender<Record>,
    pub events: mpsc::UnboundedSender<AgentEvent>,
    pub stop: oneshot::Receiver<()>,
    pub input: mpsc::UnboundedReceiver<Message>,
    pub persisted: oneshot::Receiver<Result<ChildReceipt, String>>,
}

pub struct ChildReceipt {
    pub usage: Usage,
    pub cost: Option<f64>,
}

#[async_trait]
pub trait ChildSessionHost: Send + Sync {
    async fn open(&self, call_id: &str, task: &str, model: &Model) -> Result<ChildSession, String>;
}

pub struct SubagentTool;

#[async_trait]
impl Tool for SubagentTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "subagent".into(),
            description: "Delegate a self-contained task to an agent in a separate session. \
                It shares the workspace and available tools. Supply all context needed for the task. \
                Issue calls for independent tasks in the same response."
                .into(),
            parameters: json!({"type":"object","properties":{"task":{"type":"string","minLength":1}},"required":["task"],"additionalProperties":false}),
            constrained_sampling: None,
        }
    }

    fn execution_mode(&self) -> Option<ToolExecutionMode> {
        Some(ToolExecutionMode::Parallel)
    }

    async fn execute(&self, _: &Value) -> Result<String, String> {
        Err("Delegation requires an active parent session.".into())
    }

    async fn call(&self, arguments: &Value, context: &ToolContext<'_>) -> ToolOutput {
        let Some(task) = arguments
            .get("task")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::error("A delegated task requires a nonempty task description.");
        };
        match context.tools() {
            Some(caller) => caller.delegate(context.call_id, task).await,
            None => ToolOutput::error("Delegation requires an active parent session."),
        }
    }
}

/// A dropped tool future interrupts its child and records the outcome on
/// both sides of the link before the recorders close.
struct Lifecycle {
    activity: ChildAgentActivity,
    parent: Option<mpsc::UnboundedSender<Record>>,
    child: mpsc::UnboundedSender<Record>,
    events: Updates,
}

impl Lifecycle {
    fn publish(&self) {
        let Ok(data) = serde_json::to_value(&self.activity) else {
            return;
        };
        if let Some(parent) = &self.parent {
            let _ = parent.send(Record::Custom {
                kind: ChildAgentActivity::PARENT_RECORD.into(),
                data: data.clone(),
            });
        }
        if self.activity.status != ChildAgentStatus::Running {
            let _ = self.child.send(Record::Custom {
                kind: ChildAgentActivity::CHILD_RECORD.into(),
                data,
            });
        }
        self.events.send(AgentEvent::ChildAgent {
            activity: self.activity.clone(),
        });
    }

    fn finish(&mut self, status: ChildAgentStatus, error: Option<String>) {
        self.activity.status = status;
        self.activity.error = error;
        self.activity.finished_at = Some(micro_types::now_ms());
        self.publish();
    }
}

impl Drop for Lifecycle {
    fn drop(&mut self) {
        if self.activity.status == ChildAgentStatus::Running {
            self.finish(ChildAgentStatus::Interrupted, None);
        }
    }
}

impl Agent {
    pub fn with_child_sessions(mut self, host: Arc<dyn ChildSessionHost>) -> Self {
        self.child_sessions = Some(host);
        self
    }

    fn child_agent(&self, session: &ChildSession) -> Agent {
        let tools = self
            .tools
            .iter()
            .filter(|tool| tool.definition().name != "subagent")
            .cloned()
            .collect();
        let mut child = Agent::new(
            self.provider.clone(),
            tools,
            self.model.clone(),
            self.api_key.clone(),
        )
        .with_recorder(session.recorder.clone())
        .with_cache_key(session.activity.session_id.clone())
        .with_prefix_spans(self.prefix.spans().to_vec())
        .with_system_prompt(self.prefix.system_prompt().unwrap_or_default())
        .with_context_window(self.context_window)
        .with_image_limits(self.image_limits.clone())
        .with_compaction_budgets(self.compaction_budgets.clone())
        .with_summarizer(self.summarizer.clone());
        child.custom_summarizer = self.custom_summarizer;
        child.offered = self.offered.clone();
        child.arrivals = self.arrivals.clone();
        child.hooks = self.hooks.clone();
        child.compaction = self.compaction;
        child.live_sections = self.live_sections.clone();
        child.model_cost = self.model_cost.clone();
        child.budget = self.budget.clone();
        child
    }

    pub(crate) async fn delegate(&self, call_id: &str, task: &str, events: &Fan<'_>) -> ToolOutput {
        let Some(host) = &self.child_sessions else {
            return ToolOutput::error("This session cannot delegate another agent.");
        };
        if self.active_budget().is_some_and(|budget| budget.reached()) {
            return ToolOutput::error("The session spending limit has been reached.");
        }
        let session = match host.open(call_id, task, &self.model).await {
            Ok(session) => session,
            Err(error) => return ToolOutput::error(error),
        };
        let mut child = self.child_agent(&session);
        let mut lifecycle = Lifecycle {
            activity: session.activity,
            child: session.recorder,
            parent: self.recorder.clone(),
            events: events.clone_for_updates(),
        };
        lifecycle.publish();
        let steering = child.steering();
        let mut input = session.input;
        let mut stop = session.stop;
        let mut stop_open = true;
        let child_events = child.fan(&session.events);
        let mut settle = SettleGuard::armed(child_events.clone_for_updates());
        let mut all = Vec::new();
        let mut prompt = Message::user(task);
        let mut started = false;
        let produced = loop {
            let result = {
                let run = child.run_turns(prompt, &child_events, &mut all, !started);
                started = true;
                tokio::pin!(run);
                loop {
                    tokio::select! {
                        () = &mut run => break true,
                        message = input.recv(), if !input.is_closed() => {
                            if let Some(message) = message { steering.steer(message); }
                        }
                        res = &mut stop, if stop_open => match res {
                            Ok(()) => break false,
                            Err(_) => stop_open = false,
                        }
                    }
                }
            };
            if !result {
                break None;
            }
            // Stop accepting new input before draining messages accepted at the turn boundary.
            input.close();
            let mut pending = steering.take_all();
            while let Ok(message) = input.try_recv() {
                pending.push(message);
            }
            if pending.is_empty() {
                break Some(all);
            }
            prompt = pending.remove(0);
            for message in pending {
                steering.follow_up(message);
            }
        };
        if let Some(messages) = &produced {
            child_events.send(AgentEvent::AgentEnd {
                messages: messages.clone(),
            });
            child_events.send(AgentEvent::AgentSettled);
            settle.disarm();
        }
        drop(settle);
        let last = produced
            .as_deref()
            .unwrap_or_default()
            .iter()
            .rev()
            .find_map(|message| match message {
                Message::Assistant(assistant) => Some(assistant),
                _ => None,
            });
        let (status, mut answer) = match last {
            Some(message) if message.stop_reason == StopReason::Aborted => (
                ChildAgentStatus::Interrupted,
                ToolOutput::error("The delegated session was interrupted."),
            ),
            Some(message) if message.stop_reason == StopReason::Error => (
                ChildAgentStatus::Failed,
                ToolOutput::error(
                    message
                        .error
                        .as_deref()
                        .unwrap_or("The delegated model request failed."),
                ),
            ),
            Some(message) => (
                ChildAgentStatus::Completed,
                ToolOutput::text(message.text()),
            ),
            None if produced.is_none() => (
                ChildAgentStatus::Interrupted,
                ToolOutput::error("The delegated session was interrupted."),
            ),
            None => (
                ChildAgentStatus::Failed,
                ToolOutput::error("The delegated session ended without a model response."),
            ),
        };
        lifecycle.finish(
            status,
            (status == ChildAgentStatus::Failed).then(|| answer.text_content()),
        );
        drop(child);
        drop(lifecycle);
        drop(session.events);
        match session.persisted.await {
            Ok(Ok(receipt)) => {
                answer.usage = Some(receipt.usage);
                answer.cost = receipt.cost;
                answer
            }
            Ok(Err(error)) => ToolOutput::error(error),
            Err(_) => ToolOutput::error("The delegated session writer stopped."),
        }
    }
}
