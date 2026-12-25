use crate::AssistantMessage;
use crate::Message;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Lifecycle of a delegated agent with its own durable session.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildAgentStatus {
    Running,
    Completed,
    Failed,
    Interrupted,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChildAgentActivity {
    pub session_id: String,
    pub parent_session_id: String,
    pub tool_call_id: String,
    pub task: String,
    pub model: String,
    #[serde(default)]
    pub thinking: Option<crate::ThinkingLevel>,
    pub provider: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub status: ChildAgentStatus,
    pub error: Option<String>,
}

impl ChildAgentActivity {
    pub const CHILD_RECORD: &'static str = "child_agent_session";
    pub const PARENT_RECORD: &'static str = "child_agent_run";
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionReason {
    Automatic,
    Requested,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CompactionStatus {
    Running,
    Completed {
        summary: String,
        tokens_after: usize,
    },
    Failed {
        error: String,
    },
    Stopped,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CompactionActivity {
    pub id: String,
    pub reason: CompactionReason,
    pub tokens_before: usize,
    pub status: CompactionStatus,
}

impl CompactionActivity {
    pub const RECORD: &'static str = "compaction_activity";
}

/// A safe description of why the backend decided to retry.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ProviderRetryReason {
    Http { status: u16 },
    OutputBudget { max_tokens: u32 },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderRetryAttempt {
    /// The upcoming request number, including the original request in the count.
    pub attempt: u32,
    pub delay_ms: u64,
    pub reason: ProviderRetryReason,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderRetryStatus {
    Waiting,
    Running,
    Recovered,
    Failed,
    Exhausted,
    Stopped,
}

impl ProviderRetryStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Waiting | Self::Running)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderRetryActivity {
    pub id: String,
    pub max_attempts: u32,
    pub attempts: Vec<ProviderRetryAttempt>,
    pub status: ProviderRetryStatus,
}

impl ProviderRetryActivity {
    pub const RECORD: &'static str = "provider_retry";
}

/// A tool call that was refused, as a session records it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolDecline {
    pub id: String,
    pub parent_id: Option<String>,
    pub reason: String,
}

impl ToolDecline {
    pub const RECORD: &'static str = "tool_decline";
}

/// What a provider emits while a response streams in.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    /// The response has begun; no content has arrived yet.
    Start,
    TextStart {
        index: usize,
    },
    TextDelta {
        index: usize,
        delta: String,
    },
    TextEnd {
        index: usize,
        text: String,
    },
    ThinkingStart {
        index: usize,
    },
    ThinkingDelta {
        index: usize,
        delta: String,
    },
    ThinkingEnd {
        index: usize,
        thinking: String,
    },
    ToolCallStart {
        index: usize,
        id: String,
        name: String,
    },
    /// A fragment of the tool call's JSON arguments, streamed as raw text.
    ToolCallDelta {
        index: usize,
        delta: String,
    },
    ToolCallEnd {
        index: usize,
        id: String,
        name: String,
        arguments: Value,
    },
    /// Terminal: the complete assembled message.
    Done {
        message: AssistantMessage,
    },
    /// Terminal: the request failed.
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    ChildAgent {
        activity: ChildAgentActivity,
    },
    Compaction {
        activity: CompactionActivity,
    },
    AgentStart,
    TurnStart,
    /// One exchange with the model is over, along with everything it produced.
    TurnEnd {
        messages: Vec<Message>,
    },
    /// A message entered the conversation.
    MessageStart {
        message: Message,
    },
    /// A streaming fragment of the assistant message currently being produced.
    MessageDelta {
        event: StreamEvent,
    },
    /// A message is complete and final.
    MessageEnd {
        message: Message,
    },
    ToolStart {
        id: String,
        name: String,
        arguments: Value,
    },
    ToolEnd {
        id: String,
        name: String,
        output: String,
        is_error: bool,
    },
    /// A failed request is being tried again after `delay_ms`.
    Retry {
        attempt: u32,
        max_attempts: u32,
        delay_ms: u64,
        /// What is asked differently this time, when the request is changed to get past the
        /// failure rather than only repeated.
        #[serde(skip_serializing_if = "Option::is_none")]
        adjustment: Option<String>,
    },
    ProviderRetry {
        activity: ProviderRetryActivity,
    },
    /// A tool has said what it has done so far.
    ToolUpdate {
        id: String,
        name: String,
        output: String,
    },
    /// A tool started a call to another tool while it ran.
    NestedToolStart {
        /// The call that made this one.
        parent_id: String,
        id: String,
        name: String,
        arguments: Value,
    },
    /// A call a tool made has said what it has done so far.
    NestedToolUpdate {
        parent_id: String,
        id: String,
        name: String,
        output: String,
    },
    /// A call a tool made has answered.
    NestedToolEnd {
        parent_id: String,
        id: String,
        name: String,
        output: String,
        is_error: bool,
    },
    /// Terminal: every message the loop produced this run.
    AgentEnd {
        messages: Vec<Message>,
    },
    /// The agent has nothing left to do and nothing queued behind it.
    AgentSettled,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_compaction_recorded_with_a_detail_still_reads() {
        for detail in [r#""the user stopped it""#, "null"] {
            let line = format!(
                r#"{{"id":"c1","reason":"requested","tokens_before":90,"status":{{"status":"stopped","detail":{detail}}}}}"#
            );
            let activity: CompactionActivity = serde_json::from_str(&line).unwrap();
            assert_eq!(activity.status, CompactionStatus::Stopped);
        }
    }
}
