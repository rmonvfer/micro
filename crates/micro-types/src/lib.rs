mod compaction;
mod compat;
mod events;
pub mod frontmatter;
mod ledger;
mod model;
mod prefix;
mod sections;
mod tool;

pub use compaction::CompactionBudget;
pub use compaction::CompactionBudgets;
pub use compat::CacheControlFormat;
pub use compat::Compat;
pub use compat::MaxTokensField;
pub use compat::OffLevel;
pub use compat::SessionAffinity;
pub use compat::ThinkingFormat;
pub use events::AgentEvent;
pub use events::StreamEvent;
pub use events::{ChildAgentActivity, ChildAgentStatus};
pub use events::{CompactionActivity, CompactionReason, CompactionStatus, ToolDecline};
pub use events::{
    ProviderRetryActivity, ProviderRetryAttempt, ProviderRetryReason, ProviderRetryStatus,
};
pub use frontmatter::parse_frontmatter;
pub use frontmatter::Frontmatter;
pub use ledger::content_hash;
pub use ledger::CompactionCost;
pub use ledger::EventSource;
pub use ledger::LedgerEvent;
pub use ledger::ModelPricing;
pub use ledger::ModelPricingTier;
pub use ledger::PrefixSpan;
pub use ledger::SCHEMA_VERSION;
pub use model::clamp_thinking_level;
pub use model::next_thinking_level;
pub use model::supported_thinking_levels;
pub use model::Model;
pub use model::ThinkingLevel;
pub use prefix::Prefix;
pub use sections::read_section_update;
pub use sections::section_update;
pub use sections::SectionUpdate;
pub use tool::ConstrainedSampling;
pub use tool::GrammarVariants;
pub use tool::JsonSchemaStrictness;
pub use tool::NestedCallStatus;
pub use tool::NestedToolCall;
pub use tool::NestedToolCalls;
pub use tool::ToolAnnotations;
pub use tool::ToolExecutionMode;
pub use tool::ToolExposure;
pub use tool::ToolNamespace;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

/// Milliseconds since the Unix epoch, used to stamp every message.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// A private snapshot of a file the user included in a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAttachment {
    pub name: String,
    pub path: std::path::PathBuf,
    pub size_bytes: u64,
    #[serde(default)]
    pub published: bool,
}

impl FileAttachment {
    /// Providers receive a local path for the agent to read with its existing tools.
    pub fn reference(&self) -> String {
        format!(
            "[Attached file {:?} is saved at {:?}. Use read_attachment to inspect it if needed.]",
            self.name, self.path,
        )
    }
}

/// A piece of content within a [`Message`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    /// Extended thinking from a reasoning model.
    Thinking {
        thinking: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    /// Thinking the provider redacted for safety.
    RedactedThinking {
        data: String,
    },
    Image {
        data: String,
        mime_type: String,
    },
    File {
        attachment: FileAttachment,
    },
    /// A tool invocation requested by the model.
    ToolCall {
        id: String,
        name: String,
        #[serde(default)]
        arguments: Value,
        /// Provider-issued proof of the reasoning that produced this call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        ContentBlock::Text { text: text.into() }
    }

    /// The text representation used on provider wires and in context summaries.
    pub fn provider_text(&self) -> Option<std::borrow::Cow<'_, str>> {
        match self {
            Self::Text { text } => Some(std::borrow::Cow::Borrowed(text)),
            Self::File { attachment } => Some(std::borrow::Cow::Owned(attachment.reference())),
            _ => None,
        }
    }

    /// The block's text, or an empty string for blocks that carry none.
    pub fn as_text(&self) -> &str {
        match self {
            ContentBlock::Text { text } => text,
            _ => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Stop,
    Length,
    ToolUse,
    Error,
    Aborted,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Usage {
    /// Total tokens across all buckets, saturating on overflow.
    pub fn total(&self) -> u64 {
        self.input
            .saturating_add(self.output)
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
    }

    pub fn total_tokens(&self) -> u64 {
        self.total()
    }

    /// Both counts together.
    pub fn plus(self, other: Usage) -> Usage {
        Usage {
            input: self.input.saturating_add(other.input),
            output: self.output.saturating_add(other.output),
            cache_read: self.cache_read.saturating_add(other.cache_read),
            cache_write: self.cache_write.saturating_add(other.cache_write),
        }
    }
}

impl std::ops::Add for Usage {
    type Output = Usage;

    fn add(self, rhs: Usage) -> Usage {
        self.plus(rhs)
    }
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, rhs: Usage) {
        *self = self.plus(rhs);
    }
}

/// A response from the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub content: Vec<ContentBlock>,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    /// What the provider said it charged for this response, in US dollars, when it says. It is
    /// the price the service actually applied, which a router choosing between services can set
    /// apart from any listed rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charged: Option<f64>,
    pub stop_reason: StopReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub timestamp: i64,
}

impl AssistantMessage {
    /// Every tool call the model requested, in the order it emitted them.
    pub fn tool_calls(&self) -> Vec<(&str, &str, &Value)> {
        self.content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::ToolCall {
                    id,
                    name,
                    arguments,
                    ..
                } => Some((id.as_str(), name.as_str(), arguments)),
                _ => None,
            })
            .collect()
    }

    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }
}

/// A single entry in a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    User {
        content: Vec<ContentBlock>,
        timestamp: i64,
    },
    Assistant(AssistantMessage),
    ToolResult {
        tool_call_id: String,
        tool_name: String,
        content: Vec<ContentBlock>,
        is_error: bool,
        timestamp: i64,
        /// The calls the tool made to other tools while it ran.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nested_calls: Option<NestedToolCalls>,
        /// Tokens the tool spent itself, such as on a model it ran, including what its nested
        /// calls spent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
    },
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Message::User {
            content: vec![ContentBlock::text(text)],
            timestamp: now_ms(),
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        text: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Message::tool_result_content(
            tool_call_id,
            tool_name,
            vec![ContentBlock::text(text)],
            is_error,
        )
    }

    pub fn tool_result_content(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        content: Vec<ContentBlock>,
        is_error: bool,
    ) -> Self {
        Message::ToolResult {
            tool_call_id: tool_call_id.into(),
            tool_name: tool_name.into(),
            content,
            is_error,
            timestamp: now_ms(),
            nested_calls: None,
            usage: None,
        }
    }

    pub fn content(&self) -> &[ContentBlock] {
        match self {
            Message::User { content, .. } => content,
            Message::Assistant(message) => &message.content,
            Message::ToolResult { content, .. } => content,
        }
    }
}

/// A tool as the model sees it: a name, a description, and a JSON Schema for its input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    /// A provider-side sampling directive for this tool's arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constrained_sampling: Option<ConstrainedSampling>,
}

/// Everything a provider needs to issue one request.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub system_prompt: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
    /// Headers to send along with the request, beyond the ones the provider sets itself.
    pub headers: Vec<(String, String)>,
    /// What this conversation is called, for a provider that caches a prompt against it.
    pub cache_key: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_blocks_round_trip_through_their_tag() {
        let block = ContentBlock::ToolCall {
            id: "call_1".into(),
            name: "read".into(),
            arguments: serde_json::json!({ "path": "a.txt" }),
            signature: None,
        };
        let encoded = serde_json::to_string(&block).unwrap();
        assert!(encoded.contains("\"type\":\"tool_call\""));
        assert_eq!(block, serde_json::from_str(&encoded).unwrap());
    }

    /// A session log written before a tool call could carry a signature has no such key.
    #[test]
    fn a_tool_call_recorded_without_a_signature_still_loads() {
        let line = r#"{"role":"assistant","content":[{"type":"tool_call","id":"call_1","name":"read","arguments":{"path":"a.txt"}}],"provider":"anthropic","model":"claude-opus-5","usage":{"input":1,"output":2,"cache_read":0,"cache_write":0},"stop_reason":"tool_use","timestamp":1786361585474}"#;

        let decoded: Message = serde_json::from_str(line).expect("an existing log line must load");
        let Message::Assistant(assistant) = &decoded else {
            panic!("expected an assistant message");
        };
        assert_eq!(
            assistant.content,
            vec![ContentBlock::ToolCall {
                id: "call_1".into(),
                name: "read".into(),
                arguments: serde_json::json!({ "path": "a.txt" }),
                signature: None,
            }]
        );
    }

    #[test]
    fn a_call_signature_is_omitted_from_the_log_when_absent() {
        let block = ContentBlock::ToolCall {
            id: "call_1".into(),
            name: "read".into(),
            arguments: serde_json::json!({}),
            signature: None,
        };
        assert!(!serde_json::to_string(&block).unwrap().contains("signature"));

        let signed = ContentBlock::ToolCall {
            id: "call_1".into(),
            name: "read".into(),
            arguments: serde_json::json!({}),
            signature: Some("sig".into()),
        };
        let encoded = serde_json::to_string(&signed).unwrap();
        assert!(encoded.contains(r#""signature":"sig""#));
        assert_eq!(signed, serde_json::from_str(&encoded).unwrap());
    }

    #[test]
    fn messages_round_trip_through_their_role() {
        let message = Message::tool_result("call_1", "read", "contents", false);
        let encoded = serde_json::to_string(&message).unwrap();
        assert!(encoded.contains("\"role\":\"tool_result\""));
        assert_eq!(message, serde_json::from_str(&encoded).unwrap());
    }

    #[test]
    fn thinking_signature_is_omitted_when_absent() {
        let block = ContentBlock::Thinking {
            thinking: "hmm".into(),
            signature: None,
        };
        let encoded = serde_json::to_string(&block).unwrap();
        assert!(!encoded.contains("signature"));
    }

    #[test]
    fn assistant_message_collects_tool_calls_in_order() {
        let message = AssistantMessage {
            charged: None,
            content: vec![
                ContentBlock::text("working"),
                ContentBlock::ToolCall {
                    id: "a".into(),
                    name: "ls".into(),
                    arguments: Value::Null,

                    signature: None,
                },
                ContentBlock::ToolCall {
                    id: "b".into(),
                    name: "read".into(),
                    arguments: Value::Null,

                    signature: None,
                },
            ],
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
            usage: Usage::default(),
            stop_reason: StopReason::ToolUse,
            error: None,
            timestamp: 0,
        };
        let ids: Vec<_> = message.tool_calls().iter().map(|(id, ..)| *id).collect();
        assert_eq!(ids, vec!["a", "b"]);
        assert_eq!(message.text(), "working");
    }
}
