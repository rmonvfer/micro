//! The run as a paired phone hears it: every agent event and message, as the JSON the phone reads.

use micro_types::AgentEvent;
use micro_types::ContentBlock;
use micro_types::Message;
use micro_types::StopReason;
use micro_types::StreamEvent;
use micro_types::Usage;
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::HashMap;

/// The name an event goes by, or nothing when it is not one that is passed on.
pub fn name_of(event: &AgentEvent) -> Option<&'static str> {
    match event {
        AgentEvent::AgentStart => Some("agent_start"),
        AgentEvent::ChildAgent { .. }
        | AgentEvent::Compaction { .. }
        | AgentEvent::ToolDeclined { .. } => None,
        AgentEvent::AgentEnd { .. } => Some("agent_end"),
        AgentEvent::TurnStart => Some("turn_start"),
        AgentEvent::TurnEnd { .. } => Some("turn_end"),
        AgentEvent::AgentSettled => Some("agent_settled"),
        AgentEvent::MessageStart { .. } => Some("message_start"),
        AgentEvent::MessageDelta { .. } => Some("message_update"),
        AgentEvent::MessageEnd { .. } => Some("message_end"),
        AgentEvent::ToolStart { .. } => Some("tool_execution_start"),
        AgentEvent::ToolUpdate { .. } => Some("tool_execution_update"),
        AgentEvent::ToolEnd { .. } => Some("tool_execution_end"),
        AgentEvent::NestedToolStart { .. } => Some("tool_execution_start"),
        AgentEvent::NestedToolUpdate { .. } => Some("tool_execution_update"),
        AgentEvent::NestedToolEnd { .. } => Some("tool_execution_end"),

        AgentEvent::Retry { .. } | AgentEvent::ProviderRetry { .. } => None,
    }
}

/// Turns the flat stream of `AgentEvent`s micro's agent loop reports into the payloads its
/// listeners read.
#[derive(Debug, Default)]
pub struct Translator {
    turn_index: u32,
    /// How many of `AgentEvent::TurnEnd`'s cumulative messages had already been reported as of the
    /// last turn.
    reported: usize,
    /// The arguments a tool call was started with, kept by call id until the call ends.
    tool_arguments: HashMap<String, Value>,
    /// The assistant message being assembled from stream deltas.
    partial: Option<PartialAssistant>,
}

impl Translator {
    pub fn new() -> Self {
        Self::default()
    }

    /// What the event carries, in the shape its listeners read.
    pub fn payload_of(&mut self, event: &AgentEvent) -> Value {
        match event {
            AgentEvent::AgentStart => {
                self.turn_index = 0;
                self.reported = 0;
                self.tool_arguments.clear();
                self.partial = None;
                json!({})
            }
            AgentEvent::AgentSettled => json!({}),
            AgentEvent::AgentEnd { messages } => json!({
                "messages": messages.iter().map(message_json).collect::<Vec<_>>(),
            }),
            AgentEvent::TurnStart => json!({
                "turnIndex": self.turn_index,
                "timestamp": micro_types::now_ms(),
            }),
            AgentEvent::TurnEnd { messages } => self.turn_end(messages),
            AgentEvent::MessageStart { message } => json!({ "message": message_json(message) }),
            AgentEvent::MessageDelta { event } => self.message_update(event),
            AgentEvent::MessageEnd { message } => json!({ "message": message_json(message) }),
            AgentEvent::ToolStart {
                id,
                name,
                arguments,
            } => {
                self.tool_arguments.insert(id.clone(), arguments.clone());
                json!({ "toolCallId": id, "toolName": name, "args": arguments })
            }
            AgentEvent::ToolUpdate { id, name, output } => json!({
                "toolCallId": id,
                "toolName": name,
                "args": self.tool_arguments.get(id).cloned().unwrap_or_else(|| json!({})),
                "partialResult": tool_result_json(output),
            }),
            AgentEvent::ToolEnd {
                id,
                name,
                output,
                is_error,
            } => {
                self.tool_arguments.remove(id);
                json!({
                    "toolCallId": id,
                    "toolName": name,
                    "result": tool_result_json(output),
                    "isError": is_error,
                })
            }
            AgentEvent::NestedToolStart {
                parent_id,
                id,
                name,
                arguments,
            } => {
                self.tool_arguments.insert(id.clone(), arguments.clone());
                json!({
                    "toolCallId": id,
                    "toolName": name,
                    "args": arguments,
                    "parentToolCallId": parent_id,
                })
            }
            AgentEvent::NestedToolUpdate {
                parent_id,
                id,
                name,
                output,
            } => json!({
                "toolCallId": id,
                "toolName": name,
                "args": self.tool_arguments.get(id).cloned().unwrap_or_else(|| json!({})),
                "partialResult": tool_result_json(output),
                "parentToolCallId": parent_id,
            }),
            AgentEvent::NestedToolEnd {
                parent_id,
                id,
                name,
                output,
                is_error,
            } => {
                self.tool_arguments.remove(id);
                json!({
                    "toolCallId": id,
                    "toolName": name,
                    "result": tool_result_json(output),
                    "isError": is_error,
                    "parentToolCallId": parent_id,
                })
            }
            AgentEvent::Retry { .. } | AgentEvent::ProviderRetry { .. } => json!({}),
            AgentEvent::ChildAgent { activity } => json!(activity),
            AgentEvent::Compaction { activity } => json!(activity),
            AgentEvent::ToolDeclined { decline } => json!(decline),
        }
    }

    /// `turn_end`'s messages are only the ones this turn added: the assistant's reply, and whatever
    /// tool results followed it.
    fn turn_end(&mut self, messages: &[Message]) -> Value {
        let this_turn = messages.get(self.reported..).unwrap_or(&[]);

        let message = this_turn
            .iter()
            .find(|message| matches!(message, Message::Assistant(_)))
            .map(message_json)
            .unwrap_or_else(|| json!({ "role": "assistant", "content": [] }));
        let tool_results: Vec<Value> = this_turn
            .iter()
            .filter(|message| matches!(message, Message::ToolResult { .. }))
            .map(message_json)
            .collect();

        let payload = json!({
            "turnIndex": self.turn_index,
            "message": message,
            "toolResults": tool_results,
        });
        self.reported = messages.len();
        self.turn_index += 1;
        payload
    }

    /// `message_update` carries both the raw stream event, translated to the wire shape, and the
    /// message being assembled so far.
    fn message_update(&mut self, event: &StreamEvent) -> Value {
        let assistant_message_event = self.stream_event_json(event);
        let message = assistant_message_event
            .get("partial")
            .or_else(|| assistant_message_event.get("message"))
            .or_else(|| assistant_message_event.get("error"))
            .cloned()
            .unwrap_or_else(|| json!({ "role": "assistant", "content": [] }));
        json!({ "message": message, "assistantMessageEvent": assistant_message_event })
    }

    fn stream_event_json(&mut self, event: &StreamEvent) -> Value {
        match event {
            StreamEvent::Start => {
                self.partial = Some(PartialAssistant::default());
                json!({ "type": "start", "partial": self.partial_message() })
            }
            StreamEvent::TextStart { index } => {
                self.block(*index, || json!({ "type": "text", "text": "" }));
                json!({ "type": "text_start", "contentIndex": index, "partial": self.partial_message() })
            }
            StreamEvent::TextDelta { index, delta } => {
                let block = self.block(*index, || json!({ "type": "text", "text": "" }));
                let joined = format!("{}{delta}", block["text"].as_str().unwrap_or_default());
                block["text"] = json!(joined);
                json!({
                    "type": "text_delta",
                    "contentIndex": index,
                    "delta": delta,
                    "partial": self.partial_message(),
                })
            }
            StreamEvent::TextEnd { index, text } => {
                *self.block(*index, || Value::Null) = json!({ "type": "text", "text": text });
                json!({
                    "type": "text_end",
                    "contentIndex": index,
                    "content": text,
                    "partial": self.partial_message(),
                })
            }
            StreamEvent::ThinkingStart { index } => {
                self.block(*index, || json!({ "type": "thinking", "thinking": "" }));
                json!({ "type": "thinking_start", "contentIndex": index, "partial": self.partial_message() })
            }
            StreamEvent::ThinkingDelta { index, delta } => {
                let block = self.block(*index, || json!({ "type": "thinking", "thinking": "" }));
                let joined = format!("{}{delta}", block["thinking"].as_str().unwrap_or_default());
                block["thinking"] = json!(joined);
                json!({
                    "type": "thinking_delta",
                    "contentIndex": index,
                    "delta": delta,
                    "partial": self.partial_message(),
                })
            }
            StreamEvent::ThinkingEnd { index, thinking } => {
                *self.block(*index, || Value::Null) =
                    json!({ "type": "thinking", "thinking": thinking });
                json!({
                    "type": "thinking_end",
                    "contentIndex": index,
                    "content": thinking,
                    "partial": self.partial_message(),
                })
            }
            StreamEvent::ToolCallStart { index, id, name } => {
                let block = self.block(
                    *index,
                    || json!({ "type": "toolCall", "id": "", "name": "", "arguments": {} }),
                );
                block["id"] = json!(id);
                block["name"] = json!(name);
                json!({ "type": "toolcall_start", "contentIndex": index, "partial": self.partial_message() })
            }
            StreamEvent::ToolCallDelta { index, delta } => {
                self.block(
                    *index,
                    || json!({ "type": "toolCall", "id": "", "name": "", "arguments": {} }),
                );
                json!({
                    "type": "toolcall_delta",
                    "contentIndex": index,
                    "delta": delta,
                    "partial": self.partial_message(),
                })
            }
            StreamEvent::ToolCallEnd {
                index,
                id,
                name,
                arguments,
            } => {
                let tool_call =
                    json!({ "type": "toolCall", "id": id, "name": name, "arguments": arguments });
                *self.block(*index, || Value::Null) = tool_call.clone();
                json!({
                    "type": "toolcall_end",
                    "contentIndex": index,
                    "toolCall": tool_call,
                    "partial": self.partial_message(),
                })
            }
            StreamEvent::Done { message } => {
                self.partial = None;
                json!({
                    "type": "done",
                    "reason": stop_reason_json(message.stop_reason),
                    "message": message_json(&Message::Assistant(message.clone())),
                })
            }
            StreamEvent::Error { message } => {
                let content = self
                    .partial
                    .take()
                    .map(|partial| partial.content())
                    .unwrap_or_default();
                json!({
                    "type": "error",
                    "reason": "error",
                    "error": {
                        "role": "assistant",
                        "content": content,
                        "provider": "",
                        "model": "",
                        "usage": usage_json(&Usage::default()),
                        "stopReason": "error",
                        "errorMessage": message,
                        "timestamp": micro_types::now_ms(),
                    },
                })
            }
        }
    }

    fn block(&mut self, index: usize, default: impl FnOnce() -> Value) -> &mut Value {
        self.partial
            .get_or_insert_with(PartialAssistant::default)
            .blocks
            .entry(index)
            .or_insert_with(default)
    }

    /// The assistant message assembled from the stream so far, in the wire shape.
    fn partial_message(&self) -> Value {
        match &self.partial {
            Some(partial) => json!({ "role": "assistant", "content": partial.content() }),
            None => json!({ "role": "assistant", "content": [] }),
        }
    }
}

/// The content blocks of an assistant message being streamed in, keyed by the index the provider
/// assigned them.
#[derive(Debug, Default)]
struct PartialAssistant {
    blocks: BTreeMap<usize, Value>,
}

impl PartialAssistant {
    fn content(&self) -> Vec<Value> {
        self.blocks.values().cloned().collect()
    }
}

/// What a tool produced, in the shape the tool-execution events carry it.
fn tool_result_json(output: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": output }],
        "details": Value::Null,
    })
}

pub fn message_json(message: &Message) -> Value {
    match message {
        Message::User { content, timestamp } => json!({
            "role": "user",
            "content": content.iter().map(content_json).collect::<Vec<_>>(),
            "timestamp": timestamp,
        }),
        Message::Assistant(assistant) => json!({
            "role": "assistant",
            "content": assistant.content.iter().map(content_json).collect::<Vec<_>>(),
            "provider": assistant.provider,
            "model": assistant.model,
            "usage": usage_json(&assistant.usage),
            "stopReason": stop_reason_json(assistant.stop_reason),
            "errorMessage": assistant.error,
            "timestamp": assistant.timestamp,
        }),
        Message::ToolResult {
            tool_call_id,
            tool_name,
            content,
            is_error,
            timestamp,
            nested_calls,
            usage,
        } => {
            let mut value = json!({
                "role": "toolResult",
                "toolCallId": tool_call_id,
                "toolName": tool_name,
                "content": content.iter().map(content_json).collect::<Vec<_>>(),
                "isError": is_error,
                "timestamp": timestamp,
            });
            if let Some(nested) = nested_calls {
                value["nestedCalls"] = nested_calls_json(nested);
            }
            if let Some(usage) = usage {
                value["usage"] = usage_json(usage);
            }
            value
        }
    }
}

/// A tool result's nested calls in the wire shape.
fn nested_calls_json(nested: &micro_types::NestedToolCalls) -> Value {
    let calls: Vec<Value> = nested
        .calls
        .iter()
        .map(|call| {
            let mut value = json!({
                "id": call.id,
                "name": call.name,
                "status": match call.status {
                    micro_types::NestedCallStatus::Ok => "ok",
                    micro_types::NestedCallStatus::Error => "error",
                    micro_types::NestedCallStatus::Unfinished => "unfinished",
                },
            });
            if let Some(arguments) = &call.arguments {
                value["arguments"] = arguments.clone();
            }
            if let Some(bytes) = call.arguments_bytes {
                value["argumentsBytes"] = json!(bytes);
            }
            if let Some(duration) = call.duration_ms {
                value["durationMs"] = json!(duration);
            }
            if let Some(error) = &call.error {
                value["error"] = json!(error);
            }
            value
        })
        .collect();
    json!({ "calls": calls, "complete": nested.complete })
}

/// A content block in the wire shape.
pub fn content_json(block: &ContentBlock) -> Value {
    match block {
        ContentBlock::Text { text } => json!({ "type": "text", "text": text }),
        ContentBlock::File { attachment } => json!({
            "type": "file",
            "attachment": attachment,
        }),
        ContentBlock::Thinking {
            thinking,
            signature,
        } => {
            let mut value = json!({ "type": "thinking", "thinking": thinking });
            if let Some(signature) = signature {
                value["thinkingSignature"] = json!(signature);
            }
            value
        }
        ContentBlock::RedactedThinking { data } => json!({
            "type": "thinking",
            "thinking": "",
            "thinkingSignature": data,
            "redacted": true,
        }),
        ContentBlock::Image { data, mime_type } => json!({
            "type": "image",
            "data": data,
            "mimeType": mime_type,
        }),
        ContentBlock::ToolCall {
            id,
            name,
            arguments,
            ..
        } => json!({
            "type": "toolCall",
            "id": id,
            "name": name,
            "arguments": arguments,
        }),
    }
}

/// Usage in the wire shape.
fn usage_json(usage: &Usage) -> Value {
    json!({
        "input": usage.input,
        "output": usage.output,
        "cacheRead": usage.cache_read,
        "cacheWrite": usage.cache_write,
        "totalTokens": usage.total_tokens(),
    })
}

fn stop_reason_json(reason: StopReason) -> &'static str {
    match reason {
        StopReason::Stop => "stop",
        StopReason::Length => "length",
        StopReason::ToolUse => "toolUse",
        StopReason::Error => "error",
        StopReason::Aborted => "aborted",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_moment_of_a_run_has_its_wire_name() {
        assert_eq!(name_of(&AgentEvent::AgentStart), Some("agent_start"));
        assert_eq!(name_of(&AgentEvent::TurnStart), Some("turn_start"));
        assert_eq!(
            name_of(&AgentEvent::TurnEnd {
                messages: Vec::new()
            }),
            Some("turn_end")
        );
        assert_eq!(name_of(&AgentEvent::AgentSettled), Some("agent_settled"));
        assert_eq!(
            name_of(&AgentEvent::ToolStart {
                id: "call_1".into(),
                name: "read".into(),
                arguments: json!({}),
            }),
            Some("tool_execution_start")
        );
        assert_eq!(
            name_of(&AgentEvent::AgentEnd {
                messages: Vec::new()
            }),
            Some("agent_end")
        );
    }

    /// A retry is not a moment in the conversation, so nothing is told about it.
    #[test]
    fn a_retry_has_no_wire_name() {
        assert_eq!(
            name_of(&AgentEvent::Retry {
                attempt: 1,
                max_attempts: 3,
                delay_ms: 100,
                adjustment: None,
            }),
            None
        );
    }

    #[test]
    fn a_tool_carries_what_it_was_called_with_and_what_it_returned() {
        let mut translator = Translator::new();
        let started = translator.payload_of(&AgentEvent::ToolStart {
            id: "call_1".into(),
            name: "read".into(),
            arguments: json!({ "path": "src/main.rs" }),
        });
        assert_eq!(started["toolCallId"], "call_1");
        assert_eq!(started["toolName"], "read");
        assert_eq!(started["args"]["path"], "src/main.rs");

        let ended = translator.payload_of(&AgentEvent::ToolEnd {
            id: "call_1".into(),
            name: "read".into(),
            output: "fn main() {}".into(),
            is_error: false,
        });
        assert_eq!(ended["result"]["content"][0]["type"], "text");
        assert_eq!(ended["result"]["content"][0]["text"], "fn main() {}");
        assert_eq!(ended["isError"], false);
    }

    /// A listener reads a tool's output off the result object.
    #[test]
    fn a_tool_result_is_an_object_with_content_and_details() {
        let mut translator = Translator::new();
        let ended = translator.payload_of(&AgentEvent::ToolEnd {
            id: "call_1".into(),
            name: "read".into(),
            output: "fn main() {}".into(),
            is_error: false,
        });
        assert!(ended["result"]["content"].is_array());
        assert!(ended["result"].get("details").is_some());
        assert!(!ended["result"].is_string());
    }

    /// `tool_execution_update` cannot see the call's own arguments.
    #[test]
    fn a_tool_update_carries_the_arguments_it_was_started_with() {
        let mut translator = Translator::new();
        translator.payload_of(&AgentEvent::ToolStart {
            id: "call_1".into(),
            name: "bash".into(),
            arguments: json!({ "command": "ls" }),
        });
        let update = translator.payload_of(&AgentEvent::ToolUpdate {
            id: "call_1".into(),
            name: "bash".into(),
            output: "src\n".into(),
        });
        assert_eq!(update["args"]["command"], "ls");
        assert_eq!(update["partialResult"]["content"][0]["text"], "src\n");
    }

    #[test]
    fn a_message_carries_the_message() {
        let mut translator = Translator::new();
        let payload = translator.payload_of(&AgentEvent::MessageStart {
            message: micro_types::Message::user("hello"),
        });
        assert_eq!(payload["message"]["role"], "user");
    }

    /// The phone reads a tool result's role as `toolResult`; the session log's serialization would
    /// write it `tool_result`.
    #[test]
    fn a_tool_results_role_is_camel_cased() {
        let message = Message::ToolResult {
            tool_call_id: "call_1".into(),
            tool_name: "read".into(),
            content: vec![ContentBlock::text("contents")],
            is_error: false,
            timestamp: 0,
            nested_calls: None,
            usage: None,
        };
        let json = message_json(&message);
        assert_eq!(json["role"], "toolResult");
        assert_eq!(json["toolCallId"], "call_1");
        assert_eq!(json["toolName"], "read");
    }

    #[test]
    fn an_assistant_messages_fields_are_camel_cased() {
        let assistant = micro_types::AssistantMessage {
            charged: None,
            content: vec![ContentBlock::text("hi")],
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
            usage: Usage {
                input: 10,
                output: 5,
                cache_read: 2,
                cache_write: 1,
            },
            stop_reason: StopReason::ToolUse,
            error: None,
            timestamp: 123,
        };
        let json = message_json(&Message::Assistant(assistant));
        assert_eq!(json["stopReason"], "toolUse");
        assert_eq!(json["usage"]["cacheRead"], 2);
        assert_eq!(json["usage"]["cacheWrite"], 1);
        assert_eq!(json["usage"]["totalTokens"], 18);
    }

    /// `turn_end` reports only the messages this turn added, split into the assistant's reply and
    /// the tool results that followed it.
    #[test]
    fn turn_end_reports_only_this_turns_messages_split_by_kind() {
        let mut translator = Translator::new();
        translator.payload_of(&AgentEvent::AgentStart);
        translator.payload_of(&AgentEvent::TurnStart);

        let first_reply = Message::Assistant(micro_types::AssistantMessage {
            charged: None,
            content: vec![ContentBlock::text("running a tool")],
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
            usage: Usage::default(),
            stop_reason: StopReason::ToolUse,
            error: None,
            timestamp: 1,
        });
        let tool_result = Message::ToolResult {
            tool_call_id: "call_1".into(),
            tool_name: "read".into(),
            content: vec![ContentBlock::text("file contents")],
            is_error: false,
            timestamp: 2,
            nested_calls: None,
            usage: None,
        };
        let first_turn = translator.payload_of(&AgentEvent::TurnEnd {
            messages: vec![first_reply.clone(), tool_result.clone()],
        });
        assert_eq!(first_turn["turnIndex"], 0);
        assert_eq!(
            first_turn["message"]["content"][0]["text"],
            "running a tool"
        );
        assert_eq!(first_turn["toolResults"].as_array().unwrap().len(), 1);
        assert_eq!(first_turn["toolResults"][0]["toolCallId"], "call_1");

        translator.payload_of(&AgentEvent::TurnStart);
        let second_reply = Message::Assistant(micro_types::AssistantMessage {
            charged: None,
            content: vec![ContentBlock::text("done")],
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            error: None,
            timestamp: 3,
        });
        let second_turn = translator.payload_of(&AgentEvent::TurnEnd {
            messages: vec![first_reply, tool_result, second_reply],
        });
        assert_eq!(second_turn["turnIndex"], 1);
        assert_eq!(second_turn["message"]["content"][0]["text"], "done");
        assert_eq!(
            second_turn["toolResults"].as_array().unwrap().len(),
            0,
            "the first turn's tool result was already reported and is not repeated"
        );
    }

    /// A streamed message is assembled from its deltas.
    #[test]
    fn a_streamed_message_is_assembled_from_its_deltas() {
        let mut translator = Translator::new();
        translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::Start,
        });
        translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::TextStart { index: 0 },
        });
        translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::TextDelta {
                index: 0,
                delta: "Hel".into(),
            },
        });
        let after_second_delta = translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::TextDelta {
                index: 0,
                delta: "lo".into(),
            },
        });
        assert_eq!(after_second_delta["message"]["content"][0]["text"], "Hello");
        assert_eq!(
            after_second_delta["assistantMessageEvent"]["type"],
            "text_delta"
        );
        assert_eq!(
            after_second_delta["assistantMessageEvent"]["contentIndex"],
            0
        );
        assert_eq!(after_second_delta["assistantMessageEvent"]["delta"], "lo");

        let ended = translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::TextEnd {
                index: 0,
                text: "Hello".into(),
            },
        });
        assert_eq!(ended["message"]["content"][0]["text"], "Hello");

        let done = translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::Done {
                message: micro_types::AssistantMessage {
                    charged: None,
                    content: vec![ContentBlock::text("Hello")],
                    provider: "anthropic".into(),
                    model: "claude-opus-5".into(),
                    usage: Usage::default(),
                    stop_reason: StopReason::Stop,
                    error: None,
                    timestamp: 4,
                },
            },
        });
        assert_eq!(done["assistantMessageEvent"]["type"], "done");
        assert_eq!(done["assistantMessageEvent"]["reason"], "stop");
        assert_eq!(done["message"]["stopReason"], "stop");
    }

    #[test]
    fn a_failed_stream_keeps_what_it_had_produced() {
        let mut translator = Translator::new();
        translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::Start,
        });
        translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::TextStart { index: 0 },
        });
        translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::TextDelta {
                index: 0,
                delta: "partial".into(),
            },
        });
        let failed = translator.payload_of(&AgentEvent::MessageDelta {
            event: StreamEvent::Error {
                message: "connection reset".into(),
            },
        });
        assert_eq!(failed["assistantMessageEvent"]["type"], "error");
        assert_eq!(
            failed["assistantMessageEvent"]["error"]["errorMessage"],
            "connection reset"
        );
        assert_eq!(
            failed["assistantMessageEvent"]["error"]["content"][0]["text"],
            "partial"
        );
    }

    /// The JSON text of `value` with every object's keys sorted, so it reads the same whichever map
    /// `serde_json` was built with.
    fn sorted_text(value: &Value) -> String {
        fn sorted(value: &Value) -> Value {
            match value {
                Value::Object(fields) => {
                    let fields: BTreeMap<_, _> = fields.iter().collect();
                    Value::Object(
                        fields
                            .into_iter()
                            .map(|(key, value)| (key.clone(), sorted(value)))
                            .collect(),
                    )
                }
                Value::Array(items) => items.iter().map(sorted).collect(),
                other => other.clone(),
            }
        }
        sorted(value).to_string()
    }

    /// The paired phone reads this JSON as it stands, so every key and value is spelled out.
    #[test]
    fn the_phone_event_json_is_exactly_this() {
        let reply = |stop_reason| {
            Message::Assistant(micro_types::AssistantMessage {
                charged: None,
                content: vec![
                    ContentBlock::text("Reading it."),
                    ContentBlock::Thinking {
                        thinking: "Which file?".into(),
                        signature: Some("sig".into()),
                    },
                    ContentBlock::ToolCall {
                        id: "call_1".into(),
                        name: "read".into(),
                        arguments: json!({ "path": "a.txt" }),
                        signature: None,
                    },
                ],
                provider: "anthropic".into(),
                model: "claude-opus-5".into(),
                usage: Usage {
                    input: 10,
                    output: 5,
                    cache_read: 2,
                    cache_write: 1,
                },
                stop_reason,
                error: None,
                timestamp: 1,
            })
        };
        assert_eq!(
            sorted_text(&message_json(&reply(StopReason::ToolUse))),
            r#"{"content":[{"text":"Reading it.","type":"text"},{"thinking":"Which file?","thinkingSignature":"sig","type":"thinking"},{"arguments":{"path":"a.txt"},"id":"call_1","name":"read","type":"toolCall"}],"errorMessage":null,"model":"claude-opus-5","provider":"anthropic","role":"assistant","stopReason":"toolUse","timestamp":1,"usage":{"cacheRead":2,"cacheWrite":1,"input":10,"output":5,"totalTokens":18}}"#
        );

        let call = |id: &str, status| micro_types::NestedToolCall {
            id: id.into(),
            name: "read".into(),
            status,
            arguments: Some(json!({ "path": "a.txt" })),
            arguments_bytes: None,
            duration_ms: Some(12),
            error: None,
        };
        let result = Message::ToolResult {
            tool_call_id: "call_1".into(),
            tool_name: "codemode".into(),
            content: vec![ContentBlock::text("contents")],
            is_error: false,
            timestamp: 2,
            nested_calls: Some(micro_types::NestedToolCalls {
                calls: vec![
                    call("call_1/1", micro_types::NestedCallStatus::Ok),
                    micro_types::NestedToolCall {
                        arguments: None,
                        arguments_bytes: Some(9000),
                        error: Some("no such file".into()),
                        ..call("call_1/2", micro_types::NestedCallStatus::Error)
                    },
                    micro_types::NestedToolCall {
                        duration_ms: None,
                        ..call("call_1/3", micro_types::NestedCallStatus::Unfinished)
                    },
                ],
                complete: false,
            }),
            usage: Some(Usage {
                input: 3,
                output: 4,
                cache_read: 0,
                cache_write: 0,
            }),
        };
        assert_eq!(
            sorted_text(&message_json(&result)),
            r#"{"content":[{"text":"contents","type":"text"}],"isError":false,"nestedCalls":{"calls":[{"arguments":{"path":"a.txt"},"durationMs":12,"id":"call_1/1","name":"read","status":"ok"},{"argumentsBytes":9000,"durationMs":12,"error":"no such file","id":"call_1/2","name":"read","status":"error"},{"arguments":{"path":"a.txt"},"id":"call_1/3","name":"read","status":"unfinished"}],"complete":false},"role":"toolResult","timestamp":2,"toolCallId":"call_1","toolName":"codemode","usage":{"cacheRead":0,"cacheWrite":0,"input":3,"output":4,"totalTokens":7}}"#
        );

        let usage = Usage {
            input: 100,
            output: 20,
            cache_read: 30,
            cache_write: 40,
        };
        assert_eq!(
            sorted_text(&usage_json(&usage)),
            r#"{"cacheRead":30,"cacheWrite":40,"input":100,"output":20,"totalTokens":190}"#
        );

        let reasons = [
            StopReason::Stop,
            StopReason::Length,
            StopReason::ToolUse,
            StopReason::Error,
            StopReason::Aborted,
        ];
        assert_eq!(
            sorted_text(&json!(reasons.map(stop_reason_json))),
            r#"["stop","length","toolUse","error","aborted"]"#
        );
    }

    #[test]
    fn redacted_thinking_carries_its_data_as_the_signature() {
        let block = ContentBlock::RedactedThinking {
            data: "opaque-token".into(),
        };
        assert_eq!(
            content_json(&block),
            json!({
                "type": "thinking",
                "thinking": "",
                "thinkingSignature": "opaque-token",
                "redacted": true,
            })
        );
    }
}
