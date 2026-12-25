//! Calls a tool makes to other tools while it runs, such as those of a `codemode` script. Each
//! one goes through the same checks as a call the model made, is reported with the id of the call
//! that made it, and is recorded on that call's result.

use crate::events::Fan;
use crate::tools::run_tool_with_progress;
use crate::tools::EvaluatedDecision;
use crate::Agent;
use async_trait::async_trait;
use micro_tools::CallableTool;
use micro_tools::NestedOutcome;
use micro_tools::Tool;
use micro_tools::ToolCaller;
use micro_tools::ToolOutput;
use micro_types::AgentEvent;
use micro_types::NestedCallStatus;
use micro_types::NestedToolCall;
use micro_types::NestedToolCalls;
use micro_types::ToolExecutionMode;
use micro_types::Usage;
use serde_json::Value;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

/// How many nested calls one model-issued call records; later ones run but are not recorded.
const MAX_CALLS: usize = 256;
/// The largest arguments recorded for one nested call, in bytes of JSON.
const MAX_ARGUMENT_BYTES_PER_CALL: usize = 8 * 1024;
/// The most argument bytes recorded across every nested call of one model-issued call.
const MAX_ARGUMENT_BYTES_TOTAL: usize = 32 * 1024;
/// Characters of a failed call's error kept in the record.
const MAX_ERROR_CHARS: usize = 500;
/// How long a call waits for tools still arriving before it settles for what is there.
const ARRIVAL_WAIT: Duration = Duration::from_secs(30);

/// The nested calls of one model-issued call, kept within bounds.
#[derive(Default)]
pub(crate) struct Recorder {
    calls: Vec<NestedToolCall>,
    started: Vec<Instant>,
    complete: bool,
    argument_bytes: usize,
    usage: Option<Usage>,
    /// What the nested calls said they spent, in US dollars.
    cost: Option<f64>,
}

impl Recorder {
    pub(crate) fn new() -> Self {
        Recorder {
            complete: true,
            ..Recorder::default()
        }
    }

    /// Record a call as it starts. Says where it was recorded, unless it was left out.
    fn start(&mut self, id: &str, name: &str, arguments: &Value) -> Option<usize> {
        if self.calls.len() >= MAX_CALLS {
            self.complete = false;
            return None;
        }
        self.calls.push(NestedToolCall {
            id: id.to_string(),
            name: name.to_string(),
            status: NestedCallStatus::Unfinished,
            arguments: None,
            arguments_bytes: None,
            duration_ms: None,
            error: None,
        });
        self.started.push(Instant::now());
        let index = Some(self.calls.len() - 1);
        self.set_arguments(index, arguments);
        index
    }

    fn set_arguments(&mut self, index: Option<usize>, arguments: &Value) {
        let Some(index) = index else {
            return;
        };
        let call = &mut self.calls[index];
        if let Some(previous) = &call.arguments {
            self.argument_bytes -= previous.to_string().len();
        }
        let bytes = arguments.to_string().len();
        let keep = bytes <= MAX_ARGUMENT_BYTES_PER_CALL
            && self.argument_bytes + bytes <= MAX_ARGUMENT_BYTES_TOTAL;
        if keep {
            self.argument_bytes += bytes;
        }
        call.arguments = keep.then(|| arguments.clone());
        call.arguments_bytes = (!keep).then_some(bytes);
    }

    fn finish(&mut self, index: Option<usize>, output: &ToolOutput) {
        if let Some(usage) = output.usage {
            self.usage = Some(self.usage.map_or(usage, |sum| sum.plus(usage)));
        }
        if let Some(cost) = output.cost {
            self.cost = Some(self.cost.unwrap_or_default() + cost);
        }
        let Some(index) = index else {
            return;
        };
        let started = self.started[index];
        let call = &mut self.calls[index];
        call.duration_ms = Some(started.elapsed().as_millis() as u64);
        call.status = match output.is_error {
            true => NestedCallStatus::Error,
            false => NestedCallStatus::Ok,
        };
        if output.is_error {
            let text = output.text_content();
            if !text.is_empty() {
                call.error = Some(text.chars().take(MAX_ERROR_CHARS).collect());
            }
        }
    }

    /// What the nested calls spent in US dollars, taken once.
    pub(crate) fn take_cost(&mut self) -> Option<f64> {
        self.cost.take()
    }

    /// The record for the calling tool's result, and what the nested calls spent. The record is
    /// absent when no nested call was made.
    pub(crate) fn take(&mut self) -> (Option<NestedToolCalls>, Option<Usage>) {
        let usage = self.usage.take();
        if self.calls.is_empty() && self.complete {
            return (None, usage);
        }
        let calls = std::mem::take(&mut self.calls);
        let complete = self.complete
            && calls.iter().all(|call| {
                call.status != NestedCallStatus::Unfinished && call.arguments.is_some()
            });
        (Some(NestedToolCalls { calls, complete }), usage)
    }
}

/// What a running tool is handed to call other tools, scoped to the call that is running.
pub(crate) struct NestedScope<'a> {
    agent: &'a Agent,
    events: &'a Fan<'a>,
    /// The call the nested calls are made on behalf of.
    parent_id: String,
    recorder: Arc<Mutex<Recorder>>,
    next_id: AtomicUsize,
    /// Whether this call already holds the queue sequential calls wait in, so its own nested
    /// calls do not wait behind it.
    holds_queue: bool,
}

impl<'a> NestedScope<'a> {
    pub(crate) fn new(
        agent: &'a Agent,
        events: &'a Fan<'a>,
        parent_id: &str,
        recorder: Arc<Mutex<Recorder>>,
    ) -> Self {
        NestedScope {
            agent,
            events,
            parent_id: parent_id.to_string(),
            recorder,
            next_id: AtomicUsize::new(1),
            holds_queue: false,
        }
    }

    fn recorder(&self) -> std::sync::MutexGuard<'_, Recorder> {
        self.recorder
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Run the call once the hooks have let it through.
    async fn run(
        &self,
        tool: Arc<dyn Tool>,
        id: &str,
        name: &str,
        arguments: &Value,
    ) -> ToolOutput {
        let exclusive =
            !self.holds_queue && tool.execution_mode() == Some(ToolExecutionMode::Sequential);
        let _queue = match exclusive {
            true => Some(self.agent.nested_queue.lock().await),
            false => None,
        };

        let below = NestedScope {
            agent: self.agent,
            events: self.events,
            parent_id: id.to_string(),
            recorder: Arc::clone(&self.recorder),
            next_id: AtomicUsize::new(1),
            holds_queue: self.holds_queue || exclusive,
        };
        let parent_id = self.parent_id.clone();
        let event_id = id.to_string();
        let event_name = name.to_string();
        run_tool_with_progress(tool, id, arguments, self.events, &below, move |output| {
            AgentEvent::NestedToolUpdate {
                parent_id: parent_id.clone(),
                id: event_id.clone(),
                name: event_name.clone(),
                output,
            }
        })
        .await
    }
}

#[async_trait]
impl ToolCaller for NestedScope<'_> {
    async fn delegate(&self, call_id: &str, task: &str) -> ToolOutput {
        self.agent.delegate(call_id, task, self.events).await
    }

    fn callable(&self) -> Vec<CallableTool> {
        self.agent
            .callable_tools()
            .iter()
            .map(|tool| CallableTool::of(tool.as_ref()))
            .collect()
    }

    async fn arrived(&self) {
        if let Some(arrivals) = &self.agent.arrivals {
            arrivals.settled(ARRIVAL_WAIT).await;
        }
    }

    async fn call(&self, name: &str, arguments: Value) -> NestedOutcome {
        let id = format!(
            "{}/{}",
            self.parent_id,
            self.next_id.fetch_add(1, Ordering::Relaxed)
        );
        let recorded = self.recorder().start(&id, name, &arguments);
        self.events.send(AgentEvent::NestedToolStart {
            parent_id: self.parent_id.clone(),
            id: id.clone(),
            name: name.to_string(),
            arguments: arguments.clone(),
        });

        let raw_output = match self
            .agent
            .evaluate_tool_decision(&id, name, &arguments)
            .await
        {
            EvaluatedDecision::Denied { reason, .. } => {
                self.agent.decline_tool(
                    micro_types::ToolDecline {
                        id: id.clone(),
                        parent_id: Some(self.parent_id.clone()),
                        reason: reason.clone(),
                    },
                    self.events,
                );
                ToolOutput::error(reason)
            }
            EvaluatedDecision::Allowed { rewritten } => {
                let arguments = match rewritten {
                    Some(replacement) => {
                        self.recorder().set_arguments(recorded, &replacement);
                        replacement
                    }
                    None => arguments,
                };
                match self.agent.find_callable(name) {
                    Some(tool) => self.run(tool, &id, name, &arguments).await,
                    None => ToolOutput::error(format!(
                        "tool not found: {name}. Only tools listed as callable can be called \
                         from another tool."
                    )),
                }
            }
        };

        let (output, rewritten) = self.agent.apply_after_tool(&id, name, raw_output).await;
        let is_error = output.is_error;

        self.recorder().finish(recorded, &output);
        self.events.send(AgentEvent::NestedToolEnd {
            parent_id: self.parent_id.clone(),
            id: id.clone(),
            name: name.to_string(),
            output: rewritten,
            is_error,
        });
        NestedOutcome { id, output }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_recorder_with_nothing_in_it_records_nothing() {
        assert_eq!(Recorder::new().take(), (None, None));
    }

    #[test]
    fn calls_are_recorded_with_how_they_ended() {
        let mut recorder = Recorder::new();
        let first = recorder.start("a/1", "read", &json!({ "path": "x" }));
        let second = recorder.start("a/2", "bash", &json!({ "command": "false" }));
        recorder.finish(first, &ToolOutput::text("contents"));
        recorder.finish(
            second,
            &ToolOutput {
                usage: Some(Usage {
                    input: 3,
                    ..Usage::default()
                }),
                ..ToolOutput::error("exit code 1")
            },
        );

        let (record, usage) = recorder.take();
        let record = record.unwrap();
        assert!(record.complete);
        assert_eq!(record.calls[0].status, NestedCallStatus::Ok);
        assert_eq!(record.calls[0].arguments, Some(json!({ "path": "x" })));
        assert_eq!(record.calls[1].status, NestedCallStatus::Error);
        assert_eq!(record.calls[1].error.as_deref(), Some("exit code 1"));
        assert_eq!(usage.unwrap().input, 3);
    }

    #[test]
    fn a_call_still_running_leaves_the_record_incomplete() {
        let mut recorder = Recorder::new();
        recorder.start("a/1", "read", &json!({}));
        let (record, _) = recorder.take();
        let record = record.unwrap();
        assert!(!record.complete);
        assert_eq!(record.calls[0].status, NestedCallStatus::Unfinished);
    }

    #[test]
    fn rewritten_arguments_replace_the_original_record() {
        let mut recorder = Recorder::new();
        let original = json!({"path": "x".repeat(MAX_ARGUMENT_BYTES_PER_CALL)});
        let index = recorder.start("a/1", "read", &original);
        let replacement = json!({"path": "README.md"});
        recorder.set_arguments(index, &replacement);
        recorder.finish(index, &ToolOutput::text("ok"));

        let record = recorder.take().0.unwrap();
        assert!(record.complete);
        assert_eq!(record.calls[0].arguments, Some(replacement));
        assert_eq!(record.calls[0].arguments_bytes, None);
    }

    #[test]
    fn large_arguments_are_counted_instead_of_kept() {
        let mut recorder = Recorder::new();
        let big = json!({ "text": "x".repeat(MAX_ARGUMENT_BYTES_PER_CALL) });
        let index = recorder.start("a/1", "write", &big);
        recorder.finish(index, &ToolOutput::text("ok"));
        let record = recorder.take().0.unwrap();
        assert!(!record.complete);
        assert_eq!(record.calls[0].arguments, None);
        assert_eq!(record.calls[0].arguments_bytes, Some(big.to_string().len()));
    }

    #[test]
    fn calls_past_the_limit_are_left_out() {
        let mut recorder = Recorder::new();
        for n in 0..=MAX_CALLS {
            let index = recorder.start(&format!("a/{n}"), "ls", &json!({}));
            recorder.finish(index, &ToolOutput::text("ok"));
        }
        let record = recorder.take().0.unwrap();
        assert_eq!(record.calls.len(), MAX_CALLS);
        assert!(!record.complete);
    }
}
