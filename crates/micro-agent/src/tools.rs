//! Unified tool loadout, decision, progress-forwarding, and post-processing pipeline
//! shared by top-level [`Agent`] calls and [`crate::nested::NestedScope`] calls.

use crate::events::Fan;
use crate::events::Updates;
use crate::nested;
use crate::Agent;
use crate::ToolDecision;
use micro_tools::CallableTool;
use micro_tools::Loadout;
use micro_tools::Tool;
use micro_tools::ToolContext;
use micro_tools::ToolOutput;
use micro_types::now_ms;
use micro_types::AgentEvent;
use micro_types::ContentBlock;
use micro_types::EventSource;
use micro_types::LedgerEvent;
use micro_types::Message;
use micro_types::ToolDecline;
use micro_types::ToolDefinition;
use micro_types::ToolExposure;
use micro_types::Usage;
use serde_json::Value;
use std::sync::Arc;

/// Outcome of evaluating `before_tool` hooks for a single tool invocation.
pub(crate) enum EvaluatedDecision {
    Allowed { rewritten: Option<Value> },
    Denied { reason: String, terminate: bool },
}

/// Run one tool, forwarding progress strings through `make_event` into `events`,
/// and passing `nested` as the tool's [`micro_tools::ToolCaller`].
pub(crate) async fn run_tool_with_progress<F>(
    tool: Arc<dyn Tool>,
    id: &str,
    arguments: &Value,
    events: &Fan<'_>,
    nested: &nested::NestedScope<'_>,
    make_event: F,
) -> ToolOutput
where
    F: Fn(String) -> AgentEvent + Send + 'static,
{
    let (reporting, mut reported) = tokio::sync::mpsc::unbounded_channel::<String>();
    let forwarding = {
        let updates: Updates = events.clone_for_updates();
        tokio::spawn(async move {
            while let Some(output) = reported.recv().await {
                updates.send(make_event(output));
            }
        })
    };

    let context = ToolContext::new(id, micro_tools::Progress::new(reporting)).with_tools(nested);
    let output = tool.call(arguments, &context).await;
    drop(context);
    let _ = forwarding.await;
    output
}

impl Agent {
    /// What anything watching the run has decided about this call.
    pub(crate) async fn decide(&self, id: &str, name: &str, arguments: &Value) -> ToolDecision {
        match &self.hooks {
            Some(hooks) => hooks.before_tool(id, name, arguments).await,
            None => ToolDecision::Proceed,
        }
    }

    /// Evaluate `before_tool` hooks uniformly for both top-level and nested tool calls.
    ///
    /// Records `LedgerEvent::ToolDenied` for both `Refuse` and `Terminate`. The caller emits
    /// `decline_tool` once the corresponding start event has been published.
    pub(crate) async fn evaluate_tool_decision(
        &self,
        id: &str,
        name: &str,
        arguments: &Value,
    ) -> EvaluatedDecision {
        match self.decide(id, name, arguments).await {
            ToolDecision::Refuse(reason) => {
                self.record_event(LedgerEvent::ToolDenied {
                    tool: name.to_string(),
                    reason: reason.clone(),
                    source: EventSource::Extension(String::new()),
                });
                EvaluatedDecision::Denied {
                    reason,
                    terminate: false,
                }
            }
            ToolDecision::Terminate(reason) => {
                self.record_event(LedgerEvent::ToolDenied {
                    tool: name.to_string(),
                    reason: reason.clone(),
                    source: EventSource::Extension(String::new()),
                });
                EvaluatedDecision::Denied {
                    reason,
                    terminate: true,
                }
            }
            ToolDecision::Rewrite(replacement) => EvaluatedDecision::Allowed {
                rewritten: Some(replacement),
            },
            ToolDecision::Proceed => EvaluatedDecision::Allowed { rewritten: None },
        }
    }

    /// The result as it should reach the model, after anything watching has had it.
    pub(crate) async fn rewritten(
        &self,
        id: &str,
        name: &str,
        output: String,
        is_error: bool,
    ) -> (String, bool) {
        match &self.hooks {
            Some(hooks) => hooks.after_tool(id, name, output, is_error).await,
            None => (output, is_error),
        }
    }

    /// Apply `after_tool` hooks uniformly to a [`ToolOutput`], returning the updated output and
    /// its final text representation.
    pub(crate) async fn apply_after_tool(
        &self,
        id: &str,
        name: &str,
        output: ToolOutput,
    ) -> (ToolOutput, String) {
        let said = output.text_content();
        let (rewritten, is_error) = self
            .rewritten(id, name, said.clone(), output.is_error)
            .await;
        let updated = match rewritten == said {
            true => ToolOutput { is_error, ..output },
            false => ToolOutput {
                content: vec![ContentBlock::text(rewritten.clone())],
                structured: None,
                is_error,
                usage: output.usage,
                cost: output.cost,
            },
        };
        (updated, rewritten)
    }

    pub(crate) fn decline_tool(&self, decline: ToolDecline, events: &Fan<'_>) {
        if let Ok(data) = serde_json::to_value(&decline) {
            self.record_custom(ToolDecline::RECORD, data);
        }
        events.send(AgentEvent::ToolDeclined { decline });
    }

    pub(crate) async fn finish_call(
        &self,
        id: String,
        name: String,
        arguments: Value,
        settled: Option<(String, bool)>,
        runnable: Option<Arc<dyn Tool>>,
        events: &Fan<'_>,
    ) -> Message {
        let mut nested_calls = None;
        let mut raw_output = match (settled, runnable) {
            (Some((text, is_error)), _) => ToolOutput {
                is_error,
                ..ToolOutput::text(text)
            },
            (None, Some(tool)) => {
                let recorder = Arc::new(std::sync::Mutex::new(nested::Recorder::new()));
                let scope = nested::NestedScope::new(self, events, &id, Arc::clone(&recorder));
                let event_id = id.clone();
                let event_name = name.clone();
                let output =
                    run_tool_with_progress(tool, &id, &arguments, events, &scope, move |output| {
                        AgentEvent::ToolUpdate {
                            id: event_id.clone(),
                            name: event_name.clone(),
                            output,
                        }
                    })
                    .await;
                let (recorded, spent, spent_cost) = {
                    let mut held = recorder
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    let (recorded, spent) = held.take();
                    (recorded, spent, held.take_cost())
                };
                nested_calls = recorded;
                ToolOutput {
                    usage: match (output.usage, spent) {
                        (Some(own), Some(spent)) => Some(own.plus(spent)),
                        (own, spent) => own.or(spent),
                    },
                    cost: match (output.cost, spent_cost) {
                        (Some(own), Some(spent)) => Some(own + spent),
                        (own, spent) => own.or(spent),
                    },
                    ..output
                }
            }
            (None, None) => ToolOutput::error(format!("tool not found: {name}")),
        };
        if raw_output
            .usage
            .is_some_and(|usage| usage == Usage::default())
        {
            raw_output.usage = None;
        }

        let (final_output, output_text) = self.apply_after_tool(&id, &name, raw_output).await;
        let ToolOutput {
            content,
            is_error,
            usage,
            cost,
            ..
        } = final_output;

        events.send(AgentEvent::ToolEnd {
            id: id.clone(),
            name: name.clone(),
            output: output_text,
            is_error,
        });

        // What a tool spent on models is part of what the session cost.
        if let Some(cost) = cost.filter(|cost| cost.is_finite() && *cost > 0.0) {
            self.record_event(LedgerEvent::ToolCost {
                tool_call_id: id.clone(),
                tool: name.clone(),
                usage: usage.unwrap_or_default(),
                cost,
            });
            // Delegated subagents share the parent's Budget directly and already charged each
            // child turn; non-delegation tools (e.g. codemode model globals) must be charged here.
            if name != "subagent" {
                self.charge_dollars(cost);
            }
        }

        self.fitted(Message::ToolResult {
            tool_call_id: id,
            tool_name: name,
            content,
            is_error,
            timestamp: now_ms(),
            nested_calls,
            usage,
        })
        .await
    }

    /// The names of the tools something has narrowed the run to, if anything has.
    fn offered_names(&self) -> Option<Vec<String>> {
        self.offered.as_ref().and_then(|offered| {
            offered
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        })
    }

    pub(crate) fn installed_tools(&self) -> Vec<Arc<dyn Tool>> {
        match &self.arrivals {
            Some(arrivals) => arrivals.overlay(&self.tools),
            None => self.tools.clone(),
        }
    }

    /// The tools declared to the model, before any of them reshapes the loadout.
    fn declared_tools(&self) -> Vec<Arc<dyn Tool>> {
        let offered = self.offered_names();
        self.installed_tools()
            .into_iter()
            .filter(|tool| tool.exposure().is_declared())
            .filter(|tool| match &offered {
                Some(names) => names.contains(&tool.definition().name),
                None => true,
            })
            .collect()
    }

    /// The tools another tool may call: those declared to the model that allow it, and every tool
    /// reached by searching, including those that arrived while the session ran.
    pub(crate) fn callable_tools(&self) -> Vec<Arc<dyn Tool>> {
        let offered = self.offered_names();
        let mut callable: Vec<Arc<dyn Tool>> = self
            .installed_tools()
            .into_iter()
            .filter(|tool| match tool.exposure() {
                ToolExposure::Direct => match &offered {
                    Some(names) => names.contains(&tool.definition().name),
                    None => true,
                },
                exposure => exposure.is_searchable(),
            })
            .collect();
        if let Some(arrivals) = &self.arrivals {
            for tool in arrivals.unmanaged_tools() {
                if tool.exposure().is_callable_from_tools()
                    && !callable
                        .iter()
                        .any(|each| each.definition().name == tool.definition().name)
                {
                    callable.push(tool);
                }
            }
        }
        callable
    }

    /// A tool another tool may call, by name.
    pub(crate) fn find_callable(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.callable_tools()
            .into_iter()
            .find(|tool| tool.definition().name == name)
    }

    /// The tools the model is told about, as the tools among them that orchestrate the others ask
    /// for them to be presented.
    pub(crate) fn tool_definitions(&self) -> Vec<ToolDefinition> {
        let declared = self.declared_tools();
        let loadout = Loadout {
            declared: declared
                .iter()
                .map(|tool| CallableTool::of(tool.as_ref()))
                .collect(),
            callable: self
                .callable_tools()
                .iter()
                .map(|tool| CallableTool::of(tool.as_ref()))
                .collect(),
        };
        let mut descriptions = std::collections::BTreeMap::new();
        let mut hidden = Vec::new();
        for tool in &declared {
            let changes = tool.prepare_loadout(&loadout);
            descriptions.extend(changes.descriptions);
            hidden.extend(changes.hidden);
        }
        loadout
            .declared
            .into_iter()
            .map(|tool| tool.definition)
            .filter(|definition| !hidden.contains(&definition.name))
            .map(|mut definition| {
                if let Some(description) = descriptions.remove(&definition.name) {
                    definition.description = description;
                }
                definition
            })
            .collect()
    }

    /// A tool the model may call by name: one of the agent's own, unless something narrowed the
    /// run to others, or one that arrived while the session ran and is found by searching.
    pub(crate) fn find_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        let offered = self.offered_names();
        let installed = self.installed_tools();
        let own = installed.iter().find(|tool| tool.definition().name == name);
        match own {
            Some(_)
                if offered.is_some_and(|names| !names.iter().any(|offered| offered == name)) =>
            {
                None
            }
            Some(tool) => Some(Arc::clone(tool)),
            None => self.arrivals.as_ref()?.find(name),
        }
        .filter(|tool| tool.exposure() != ToolExposure::Hidden)
    }

    /// [`Self::find_tool`], waiting for a tool whose source is still on its way: a deferred
    /// tool the conversation found before it was resumed is callable once its server
    /// reconnects.
    pub(crate) async fn resolve_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        if let Some(tool) = self.find_tool(name) {
            return Some(tool);
        }
        if self
            .installed_tools()
            .iter()
            .any(|tool| tool.definition().name == name)
        {
            return None;
        }
        self.arrivals.as_ref()?.arriving(name).await?;
        self.find_tool(name)
    }
}
