use std::borrow::Cow;

use micro_runtime::tasks::{self, TaskList};
use serde_json::Value;

use super::transcript::{Entry, ToolCall, ToolStatus};

/// An attempted checklist replacement as shown in the transcript.
pub(super) struct TaskUpdate<'a> {
    call: &'a ToolCall,
    input: Cow<'a, Value>,
}

impl<'a> TaskUpdate<'a> {
    pub(super) fn from_call(call: &'a ToolCall) -> Option<Self> {
        if !tasks::is_task_tool(&call.name) {
            return None;
        }
        let accepted = (call.name == "update_plan" && call.status == ToolStatus::Done)
            .then(|| tasks::accepted_input(&call.output))
            .flatten();
        let input = match accepted {
            Some(input) => Cow::Owned(input),
            None => Cow::Borrowed(&call.arguments),
        };
        Some(Self { call, input })
    }

    pub(super) fn list(&self) -> Option<TaskList<'_>> {
        tasks::parse(&self.call.name, &self.input)
    }

    pub(super) fn summary(&self, list: Option<&TaskList<'_>>) -> String {
        match self.call.status {
            ToolStatus::Failed => return "Task update failed".into(),
            ToolStatus::Stopped => return "Task update stopped".into(),
            ToolStatus::Declined => return "Task update declined".into(),
            ToolStatus::Running | ToolStatus::Done => {}
        }
        let prefix = match self.call.status {
            ToolStatus::Running => "Updating tasks",
            _ => "Tasks",
        };
        let Some(list) = list else {
            return prefix.to_owned();
        };
        if list.steps.is_empty() {
            return match self.call.status {
                ToolStatus::Running => "Clearing tasks".into(),
                _ => "Tasks cleared".into(),
            };
        }
        let mut label = format!("{prefix} {}/{}", list.completed(), list.steps.len());
        if let Some(index) = list.current_index() {
            label.push_str(" · ");
            label.push_str(list.steps[index].0);
        }
        label
    }
}

/// The newest successful replacement is the current checklist. An empty
/// replacement clears it, while interrupted updates leave it in place.
pub(super) fn latest(entries: &[Entry]) -> Option<TaskUpdate<'_>> {
    entries.iter().rev().find_map(|entry| match entry {
        Entry::Tool(call) => latest_in_call(call),
        _ => None,
    })
}

fn latest_in_call(call: &ToolCall) -> Option<TaskUpdate<'_>> {
    if call.status == ToolStatus::Done
        && let Some(update) = TaskUpdate::from_call(call)
        && update.list().is_some()
    {
        return Some(update);
    }
    call.nested.iter().rev().find_map(latest_in_call)
}

#[cfg(test)]
mod tests {
    use micro_types::{AgentEvent, AssistantMessage, ContentBlock, Message, StopReason};
    use serde_json::json;

    use super::*;
    use crate::transcript::Transcript;

    #[test]
    fn updates_stream_in_order_and_reopen_from_messages() {
        let start = json!({"plan":[
            {"step":"Read", "status":"in_progress"},
            {"step":"Verify", "status":"pending"}
        ]});
        let original = json!({"plan":[{"step":"Read", "status":"completed"}]});
        let accepted = json!({"plan":[{"step":"Verify", "status":"completed"}]});
        let clear = json!({"plan":[]});
        let output = json!({"updated_plan":accepted}).to_string();
        let mut live = Transcript::default();
        for (id, args) in [("start", &start), ("finish", &accepted), ("stop", &clear)] {
            live.apply(AgentEvent::ToolStart {
                id: id.into(),
                name: "update_plan".into(),
                arguments: args.clone(),
            });
            if id == "stop" {
                assert_eq!(
                    latest(&live.entries).unwrap().list().unwrap().steps[0].0,
                    "Verify"
                );
                break;
            }
            live.apply(AgentEvent::ToolEnd {
                id: id.into(),
                name: "update_plan".into(),
                output: if id == "finish" {
                    output.clone()
                } else {
                    String::new()
                },
                is_error: false,
            });
        }
        assert_eq!(
            latest(&live.entries).unwrap().list().unwrap().completed(),
            1
        );
        let assistant = |id: &str, arguments: Value| {
            Message::Assistant(AssistantMessage {
                stop_reason: StopReason::ToolUse,
                content: vec![ContentBlock::ToolCall {
                    id: id.into(),
                    name: "update_plan".into(),
                    arguments,
                    signature: None,
                }],
                provider: "test".into(),
                model: "test".into(),
                usage: Default::default(),
                charged: None,
                error: None,
                timestamp: 0,
            })
        };
        let mut messages = vec![
            assistant("start", start),
            Message::tool_result("start", "update_plan", "", false),
            assistant("finish", original),
            Message::tool_result("finish", "update_plan", output, false),
            assistant("stop", clear),
        ];
        let reopened = Transcript::from_history(&messages);
        let current = latest(&reopened.entries).unwrap();
        assert_eq!(current.list().unwrap().steps[0].0, "Verify");
        let labels = reopened
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Tool(call) => {
                    let update = TaskUpdate::from_call(call)?;
                    Some(update.summary(update.list().as_ref()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            ["Tasks 0/2 · Read", "Tasks 1/1", "Task update stopped"]
        );

        messages.push(Message::tool_result("stop", "update_plan", "Denied", true));
        let failed = Transcript::from_history(&messages);
        assert_eq!(
            latest(&failed.entries).unwrap().list().unwrap().steps[0].0,
            "Verify"
        );

        messages.pop();
        messages.push(Message::tool_result("stop", "update_plan", "", false));
        let cleared = Transcript::from_history(&messages);
        assert!(latest(&cleared.entries)
            .unwrap()
            .list()
            .unwrap()
            .steps
            .is_empty());
    }
}
