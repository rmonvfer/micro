//! A thread's conversation as the interface shows it, built from micro's
//! agent events or from a saved session's messages.

use std::{collections::BTreeMap, sync::Arc};

use crate::engine::{History, HistoryItem, ModelSelection, TimelineMarker};
use base64::Engine as _;
use gpui::{Image, ImageFormat};
use micro_types::{
    AgentEvent, ChildAgentActivity, ChildAgentStatus, CompactionActivity, CompactionStatus,
    ContentBlock, Message, NestedCallStatus, NestedToolCalls, ProviderRetryActivity,
    ProviderRetryStatus, StopReason, StreamEvent, ToolDecline, Usage,
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Running,
    Done,
    Failed,
    Stopped,
    Declined,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    pub output: String,
    pub status: ToolStatus,
    /// Calls this tool made to other tools while it ran.
    pub nested: Vec<ToolCall>,
    pub child: Option<ChildAgentActivity>,
}

impl ToolCall {
    pub(super) fn queued_child_task(&self) -> Option<&str> {
        if self.name == "subagent" && self.status == ToolStatus::Running && self.child.is_none() {
            return self
                .arguments
                .get("task")?
                .as_str()
                .filter(|task| !task.trim().is_empty());
        }
        None
    }

    fn new(id: String, name: String, arguments: Value) -> Self {
        Self {
            id,
            name,
            arguments,
            output: String::new(),
            status: ToolStatus::Running,
            nested: Vec::new(),
            child: None,
        }
    }

    fn settle(&mut self) {
        if let Some(child) = &mut self.child
            && child.status == ChildAgentStatus::Running
        {
            child.status = ChildAgentStatus::Interrupted;
        }
        if self.status == ToolStatus::Running {
            self.status = ToolStatus::Stopped;
            if self.output.is_empty() {
                self.output = "Stopped before it finished.".into();
            }
        }
        for child in &mut self.nested {
            child.settle();
        }
    }

    fn finish(&mut self, output: String, is_error: bool) {
        if self.status == ToolStatus::Declined {
            return;
        }
        self.output = output;
        self.status = if !is_error {
            ToolStatus::Done
        } else if micro_agent::is_abandoned_tool_result(&self.output) {
            ToolStatus::Stopped
        } else {
            ToolStatus::Failed
        };
    }
}

fn restore_nested(parent: &mut ToolCall, saved: &NestedToolCalls) {
    parent.nested = saved
        .calls
        .iter()
        .map(|record| {
            let mut call = ToolCall::new(
                record.id.clone(),
                record.name.clone(),
                record.arguments.clone().unwrap_or(Value::Null),
            );
            match record.status {
                NestedCallStatus::Ok => call.finish(String::new(), false),
                NestedCallStatus::Error => {
                    call.finish(record.error.clone().unwrap_or_default(), true)
                }
                NestedCallStatus::Unfinished => call.settle(),
            }
            call
        })
        .collect();
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text(String),
    Thinking(String),
    Image(Arc<Image>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Error,
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A prompt the user sent, with its attachments.
    User {
        timestamp: i64,
        text: String,
        images: Vec<Arc<Image>>,
        files: Vec<micro_types::FileAttachment>,
    },
    /// What the model said, in the order it said it. Streaming blocks are
    /// keyed by the provider's content index until the message completes.
    Assistant {
        blocks: Vec<Block>,
        streaming: BTreeMap<usize, Block>,
    },
    Tool(ToolCall),
    ToolImages(Vec<Arc<Image>>),
    Notice {
        text: String,
        kind: NoticeKind,
    },
    /// A turn ended after the agent worked this many seconds.
    Worked {
        seconds: u64,
    },
    Interrupted {
        seconds: Option<u64>,
    },
    Compaction {
        summary: String,
    },
    CompactionActivity(CompactionActivity),
    ProviderRetry(ProviderRetryActivity),
    ModelChanged {
        provider: String,
        model: String,
        previous: Option<(String, String)>,
    },
    SelectionChanged {
        from: ModelSelection,
        to: ModelSelection,
    },
}

impl Entry {
    /// The blocks to show, final or still streaming.
    pub fn assistant_blocks(&self) -> Vec<&Block> {
        match self {
            Entry::Assistant { blocks, streaming } if streaming.is_empty() => {
                blocks.iter().collect()
            }
            Entry::Assistant { streaming, .. } => streaming.values().collect(),
            _ => Vec::new(),
        }
    }
}

/// A transient condition shown under the transcript while a turn runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Retry {
    pub attempt: u32,
    pub max_attempts: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub entries: Vec<Entry>,
    pub usage: Usage,
    /// What the most recent model request used.
    pub last_usage: Usage,
    pub retry: Option<Retry>,
    model: Option<(String, String)>,
    awaiting_compaction_summary: bool,
}

impl Transcript {
    pub(super) fn delegated_agents(&self) -> Vec<&ChildAgentActivity> {
        fn collect<'a>(call: &'a ToolCall, agents: &mut Vec<&'a ChildAgentActivity>) {
            agents.extend(call.child.as_ref());
            for nested in &call.nested {
                collect(nested, agents);
            }
        }
        let mut agents = Vec::new();
        for entry in &self.entries {
            if let Entry::Tool(call) = entry {
                collect(call, &mut agents);
            }
        }
        agents
    }

    /// Rebuild the transcript of a saved session.
    #[cfg(test)]
    pub fn from_history(messages: &[Message]) -> Self {
        let mut transcript = Self::default();
        for message in messages {
            transcript.push_message(message);
        }
        // A call with no result in the log was cut off with its session.
        transcript.settle();
        transcript
    }

    pub fn from_session(history: &History) -> Self {
        let mut transcript = Self::session_rows(history);
        transcript.settle();
        transcript
    }

    pub fn from_live_child(
        history: &History,
        live: &micro_runtime::runtime::ChildLiveSnapshot,
    ) -> Self {
        let mut transcript = Self::session_rows(history);
        let durable = history
            .0
            .iter()
            .filter(|item| matches!(item, HistoryItem::Message(_)))
            .count();
        if durable > live.completed_messages {
            return transcript;
        }
        let first = live.completed_messages.saturating_sub(live.messages.len());
        for message in live.messages.iter().skip(durable.saturating_sub(first)) {
            transcript.push_message(message);
        }
        for event in &live.events {
            match event {
                AgentEvent::ToolStart { id, .. } if transcript.tool_mut(id).is_some() => {}
                AgentEvent::NestedToolStart { parent_id, id, .. }
                    if transcript.nested_mut(parent_id, id).is_some() => {}
                event => transcript.apply(event.clone()),
            }
        }
        transcript
    }

    fn session_rows(history: &History) -> Self {
        let mut transcript = Self::default();
        let mut children = BTreeMap::new();
        let mut declined = Vec::new();
        for item in &history.0 {
            match item {
                HistoryItem::Message(message) => transcript.push_message(message),
                HistoryItem::Compaction(summary) => {
                    transcript.entries.push(Entry::Compaction {
                        summary: summary.clone(),
                    });
                }
                HistoryItem::CompactionActivity(activity) => {
                    transcript.compaction_activity(activity.clone())
                }
                HistoryItem::ProviderRetry(activity) => transcript.provider_retry(activity.clone()),
                HistoryItem::ToolDeclined(decline) if decline.parent_id.is_none() => {
                    transcript.decline_tool(decline)
                }
                HistoryItem::ToolDeclined(decline) => declined.push(decline),
                HistoryItem::Marker(marker) => transcript.apply_marker(marker),
                HistoryItem::Child(activity) => {
                    children.insert(&activity.tool_call_id, activity);
                }
            }
        }
        for decline in declined {
            transcript.decline_tool(decline);
        }
        for activity in children.into_values() {
            transcript.child_activity(activity.clone());
        }
        transcript
    }

    pub fn apply_marker(&mut self, marker: &TimelineMarker) {
        match marker {
            TimelineMarker::Worked { seconds } => self.worked(*seconds),
            TimelineMarker::Interrupted { seconds } => self.interrupted(Some(*seconds)),
            TimelineMarker::ModelChanged { provider, model } => {
                self.observe_model(provider, model, true);
            }
            TimelineMarker::SelectionChanged { from, to } => {
                self.model = Some((to.provider.clone(), to.model.clone()));
                if self.has_messages() && from != to {
                    self.entries.push(Entry::SelectionChanged {
                        from: from.clone(),
                        to: to.clone(),
                    });
                }
            }
        }
    }

    pub(super) fn has_messages(&self) -> bool {
        self.entries.iter().any(|entry| {
            matches!(
                entry,
                Entry::User { .. }
                    | Entry::Assistant { .. }
                    | Entry::Tool(_)
                    | Entry::ToolImages(_)
            )
        })
    }

    fn observe_model(&mut self, provider: &str, model: &str, selected: bool) {
        if provider.is_empty() || model.is_empty() {
            return;
        }
        if self
            .model
            .as_ref()
            .is_some_and(|(p, m)| p == provider && m == model)
        {
            return;
        }
        if (selected || self.model.is_some()) && self.has_messages() {
            self.entries.push(Entry::ModelChanged {
                provider: provider.to_owned(),
                model: model.to_owned(),
                previous: self.model.clone(),
            });
        }
        self.model = Some((provider.to_owned(), model.to_owned()));
    }

    fn push_message(&mut self, message: &Message) {
        match message {
            Message::User { content, timestamp } => {
                self.entries.push(user_entry(content, *timestamp))
            }
            Message::Assistant(message) => {
                self.observe_model(&message.provider, &message.model, false);
                self.usage = self.usage.plus(message.usage);
                self.last_usage = message.usage;
                let blocks = self.assistant_blocks(&message.content);
                if !blocks.is_empty() {
                    self.entries.push(Entry::Assistant {
                        blocks,
                        streaming: BTreeMap::new(),
                    });
                }
                for (id, name, arguments) in message.tool_calls() {
                    self.entries.push(Entry::Tool(ToolCall::new(
                        id.to_string(),
                        name.to_string(),
                        arguments.clone(),
                    )));
                }
                self.push_failure(message.stop_reason, message.error.as_deref());
            }
            Message::ToolResult {
                tool_call_id,
                content,
                is_error,
                nested_calls,
                ..
            } => {
                if let Some(call) = self.tool_mut(tool_call_id) {
                    call.finish(text_of(content), *is_error);
                    if let Some(saved) = nested_calls {
                        restore_nested(call, saved);
                    }
                }
                self.push_tool_images(content);
            }
        }
    }

    fn image_shown_in_turn(&self, image: &Image) -> bool {
        self.entries
            .iter()
            .rev()
            .take_while(|entry| {
                !matches!(
                    entry,
                    Entry::User { .. } | Entry::Worked { .. } | Entry::Interrupted { .. }
                )
            })
            .any(|entry| match entry {
                Entry::ToolImages(images) => images.iter().any(|shown| same_image(shown, image)),
                Entry::Assistant { blocks, .. } => blocks
                    .iter()
                    .any(|block| matches!(block, Block::Image(shown) if same_image(shown, image))),
                _ => false,
            })
    }

    fn assistant_blocks(&self, content: &[ContentBlock]) -> Vec<Block> {
        let mut blocks = Vec::new();
        for block in content.iter().filter_map(block_of) {
            if let Block::Image(image) = &block
                && (self.image_shown_in_turn(image)
                    || blocks.iter().any(
                        |block| matches!(block, Block::Image(shown) if same_image(shown, image)),
                    ))
            {
                continue;
            }
            blocks.push(block);
        }
        blocks
    }

    fn push_tool_images(&mut self, content: &[ContentBlock]) {
        let mut images: Vec<Arc<Image>> = Vec::new();
        for image in content.iter().filter_map(image_of) {
            if !self.image_shown_in_turn(&image)
                && !images.iter().any(|shown| same_image(shown, &image))
            {
                images.push(image);
            }
        }
        if !images.is_empty() {
            self.entries.push(Entry::ToolImages(images));
        }
    }

    fn push_failure(&mut self, stop_reason: StopReason, error: Option<&str>) {
        match stop_reason {
            StopReason::Error => self.notice(
                error.unwrap_or("The model request failed.").to_string(),
                NoticeKind::Error,
            ),
            StopReason::Aborted => self.interrupted(None),
            StopReason::Length => self.notice(
                "The response hit the model's output limit.".to_string(),
                NoticeKind::Info,
            ),
            StopReason::Stop | StopReason::ToolUse => {}
        }
    }

    pub(super) fn interrupted(&mut self, duration: Option<u64>) {
        self.stop_compaction();
        if let Some(Entry::Interrupted { seconds }) = self.entries.last_mut() {
            *seconds = duration.or(*seconds);
        } else {
            self.entries.push(Entry::Interrupted { seconds: duration });
        }
    }

    /// Tokens the last model request read, which is how much of the
    /// context the conversation fills.
    pub fn last_input_tokens(&self) -> Option<u64> {
        let tokens = self
            .last_usage
            .input
            .saturating_add(self.last_usage.cache_read)
            .saturating_add(self.last_usage.cache_write);
        (tokens > 0).then_some(tokens)
    }

    /// Mark the end of a turn that took `seconds`.
    pub fn worked(&mut self, seconds: u64) {
        self.entries.push(Entry::Worked { seconds });
    }

    pub fn notice(&mut self, text: String, kind: NoticeKind) {
        let text = match kind {
            NoticeKind::Error => readable_error(&text),
            NoticeKind::Info => text,
        };
        self.entries.push(Entry::Notice { text, kind });
    }

    fn tool_mut(&mut self, id: &str) -> Option<&mut ToolCall> {
        fn find<'a>(call: &'a mut ToolCall, id: &str) -> Option<&'a mut ToolCall> {
            if call.id == id {
                return Some(call);
            }
            call.nested.iter_mut().find_map(|nested| find(nested, id))
        }

        self.entries.iter_mut().rev().find_map(|entry| match entry {
            Entry::Tool(call) => find(call, id),
            _ => None,
        })
    }

    fn nested_mut(&mut self, parent_id: &str, id: &str) -> Option<&mut ToolCall> {
        if id
            .rsplit_once('/')
            .is_some_and(|(parent, _)| parent == parent_id)
        {
            // Persisted nested calls are recorded in execution order under the root call.
            return self.tool_mut(id);
        }
        self.tool_mut(parent_id)?
            .nested
            .iter_mut()
            .find(|call| call.id == id)
    }

    fn child_activity(&mut self, activity: ChildAgentActivity) {
        fn assign(call: &mut ToolCall, activity: &ChildAgentActivity) -> bool {
            if call.id == activity.tool_call_id {
                call.child = Some(activity.clone());
                return true;
            }
            call.nested
                .iter_mut()
                .any(|nested| assign(nested, activity))
        }
        self.entries.iter_mut().rev().any(|entry| match entry {
            Entry::Tool(call) => assign(call, &activity),
            _ => false,
        });
    }

    fn streaming_assistant(&mut self) -> Option<&mut BTreeMap<usize, Block>> {
        match self.entries.last_mut() {
            Some(Entry::Assistant { streaming, blocks }) if blocks.is_empty() => Some(streaming),
            _ => None,
        }
    }

    fn decline_tool(&mut self, decline: &ToolDecline) {
        let call = match &decline.parent_id {
            Some(parent_id) => self.nested_mut(parent_id, &decline.id),
            None => self.tool_mut(&decline.id),
        };
        if let Some(call) = call {
            call.status = ToolStatus::Declined;
            call.output = decline.reason.clone();
        }
    }

    pub(super) fn compaction_activity(&mut self, activity: CompactionActivity) {
        let existing = self.entries.iter_mut().rev().find_map(|entry| match entry {
            Entry::CompactionActivity(saved) if saved.id == activity.id => Some(saved),
            _ => None,
        });
        if let Some(existing) = existing {
            if !matches!(activity.status, CompactionStatus::Running) {
                *existing = activity;
            }
        } else {
            self.entries.push(Entry::CompactionActivity(activity));
        }
    }

    fn stop_compaction(&mut self) {
        for entry in self.entries.iter_mut().rev() {
            if let Entry::CompactionActivity(activity) = entry
                && matches!(activity.status, CompactionStatus::Running)
            {
                activity.status = CompactionStatus::Stopped;
            }
        }
    }

    fn provider_retry(&mut self, activity: ProviderRetryActivity) {
        if let Some(saved) = self.entries.iter_mut().rev().find_map(|entry| match entry {
            Entry::ProviderRetry(saved) if saved.id == activity.id => Some(saved),
            _ => None,
        }) {
            *saved = activity;
        } else {
            // Keep the pending response last so the stream still has its original entry.
            let index = if self.streaming_assistant().is_some() {
                self.entries.len() - 1
            } else {
                self.entries.len()
            };
            self.entries.insert(index, Entry::ProviderRetry(activity));
        }
    }

    /// Stop showing anything as still running, after a turn ended.
    pub fn settle(&mut self) {
        self.retry = None;
        self.stop_compaction();
        for entry in &mut self.entries {
            match entry {
                Entry::Tool(call) => call.settle(),
                Entry::ProviderRetry(activity) if activity.status.is_active() => {
                    activity.status = ProviderRetryStatus::Stopped;
                }
                Entry::Assistant { blocks, streaming } if !streaming.is_empty() => {
                    *blocks = std::mem::take(streaming).into_values().collect();
                }
                _ => {}
            }
        }
        self.entries.retain(|entry| match entry {
            Entry::Assistant { blocks, streaming } => !blocks.is_empty() || !streaming.is_empty(),
            _ => true,
        });
    }

    pub fn apply(&mut self, event: AgentEvent) {
        let awaiting_summary = std::mem::take(&mut self.awaiting_compaction_summary);
        match event {
            AgentEvent::ChildAgent { activity } => self.child_activity(activity),
            AgentEvent::Compaction { activity } => {
                self.awaiting_compaction_summary =
                    matches!(activity.status, CompactionStatus::Completed { .. });
                self.compaction_activity(activity);
            }
            AgentEvent::MessageStart { message }
                if awaiting_summary && micro_context::is_summary(&message) => {}
            AgentEvent::MessageStart { message } => match message {
                Message::User { content, timestamp } => {
                    self.entries.push(user_entry(&content, timestamp))
                }
                Message::Assistant(message) => {
                    self.observe_model(&message.provider, &message.model, false);
                    self.entries.push(Entry::Assistant {
                        blocks: Vec::new(),
                        streaming: BTreeMap::new(),
                    });
                }
                Message::ToolResult { .. } => {}
            },
            AgentEvent::MessageDelta { event } => {
                self.retry = None;
                self.apply_stream(event);
            }
            AgentEvent::MessageEnd {
                message: Message::Assistant(message),
            } => {
                self.retry = None;
                self.usage = self.usage.plus(message.usage);
                self.last_usage = message.usage;
                let blocks = self.assistant_blocks(&message.content);
                match self.entries.last_mut() {
                    Some(Entry::Assistant {
                        blocks: shown,
                        streaming,
                    }) if shown.is_empty() => {
                        *shown = if blocks.is_empty()
                            && matches!(
                                message.stop_reason,
                                StopReason::Error | StopReason::Aborted
                            ) {
                            std::mem::take(streaming).into_values().collect()
                        } else {
                            streaming.clear();
                            blocks
                        };
                    }
                    _ if !blocks.is_empty() => self.entries.push(Entry::Assistant {
                        blocks,
                        streaming: BTreeMap::new(),
                    }),
                    _ => {}
                }
                if let Some(Entry::Assistant { blocks, .. }) = self.entries.last()
                    && blocks.is_empty()
                {
                    self.entries.pop();
                }
                self.push_failure(message.stop_reason, message.error.as_deref());
            }
            AgentEvent::MessageEnd {
                message: Message::ToolResult { content, .. },
            } => self.push_tool_images(&content),
            AgentEvent::MessageEnd { .. } => {}
            AgentEvent::ToolStart {
                id,
                name,
                arguments,
            } => self
                .entries
                .push(Entry::Tool(ToolCall::new(id, name, arguments))),
            AgentEvent::ToolUpdate { id, output, .. } => {
                if let Some(call) = self.tool_mut(&id) {
                    call.output = output;
                }
            }
            AgentEvent::ToolEnd {
                id,
                output,
                is_error,
                ..
            } => {
                if let Some(call) = self.tool_mut(&id) {
                    call.finish(output, is_error);
                }
            }
            AgentEvent::NestedToolStart {
                parent_id,
                id,
                name,
                arguments,
            } => {
                if let Some(parent) = self.tool_mut(&parent_id) {
                    parent.nested.push(ToolCall::new(id, name, arguments));
                }
            }
            AgentEvent::NestedToolUpdate {
                parent_id,
                id,
                output,
                ..
            } => {
                if let Some(call) = self.nested_mut(&parent_id, &id) {
                    call.output = output;
                }
            }
            AgentEvent::NestedToolEnd {
                parent_id,
                id,
                output,
                is_error,
                ..
            } => {
                if let Some(call) = self.nested_mut(&parent_id, &id) {
                    call.finish(output, is_error);
                }
            }
            AgentEvent::ProviderRetry { activity } => {
                self.retry = activity
                    .attempts
                    .last()
                    .filter(|_| activity.status.is_active())
                    .map(|attempt| Retry {
                        attempt: attempt.attempt,
                        max_attempts: activity.max_attempts,
                    });
                self.provider_retry(activity);
            }
            AgentEvent::Retry {
                attempt,
                max_attempts,
                ..
            } => {
                self.retry = Some(Retry {
                    attempt,
                    max_attempts,
                })
            }
            AgentEvent::AgentStart
            | AgentEvent::TurnStart
            | AgentEvent::TurnEnd { .. }
            | AgentEvent::AgentEnd { .. }
            | AgentEvent::AgentSettled => {}
        }
    }

    fn apply_stream(&mut self, event: StreamEvent) {
        let Some(streaming) = self.streaming_assistant() else {
            return;
        };
        match event {
            StreamEvent::TextStart { index } => {
                streaming.insert(index, Block::Text(String::new()));
            }
            StreamEvent::TextDelta { index, delta } => {
                match streaming
                    .entry(index)
                    .or_insert_with(|| Block::Text(String::new()))
                {
                    Block::Text(text) | Block::Thinking(text) => text.push_str(&delta),
                    Block::Image(_) => {}
                }
            }
            StreamEvent::TextEnd { index, text } => {
                streaming.insert(index, Block::Text(text));
            }
            StreamEvent::ThinkingStart { index } => {
                streaming.insert(index, Block::Thinking(String::new()));
            }
            StreamEvent::ThinkingDelta { index, delta } => {
                match streaming
                    .entry(index)
                    .or_insert_with(|| Block::Thinking(String::new()))
                {
                    Block::Text(text) | Block::Thinking(text) => text.push_str(&delta),
                    Block::Image(_) => {}
                }
            }
            StreamEvent::ThinkingEnd { index, thinking } => {
                streaming.insert(index, Block::Thinking(thinking));
            }
            StreamEvent::Start
            | StreamEvent::ToolCallStart { .. }
            | StreamEvent::ToolCallDelta { .. }
            | StreamEvent::ToolCallEnd { .. }
            | StreamEvent::Done { .. }
            | StreamEvent::Error { .. } => {}
        }
    }
}

/// An error as a person reads it: a provider's JSON body is replaced by the
/// message inside it, so "gemini returned 400: {\"error\": {\"message\":
/// \"Bad level\"}}" reads "gemini returned 400: Bad level".
pub(super) fn readable_error(text: &str) -> String {
    if text.trim().starts_with("gemini stream failed:") {
        return "Gemini’s response was interrupted. Try again.".into();
    }
    let Some(start) = text.find('{') else {
        return text.trim().to_string();
    };
    let Ok(body) = serde_json::from_str::<Value>(text[start..].trim()) else {
        return text.trim().to_string();
    };
    match find_message(&body) {
        Some(message) => {
            let prefix = text[..start].trim().trim_end_matches(':').trim();
            match prefix.is_empty() {
                true => message.to_string(),
                false => format!("{prefix}: {message}"),
            }
        }
        None => text.trim().to_string(),
    }
}

/// The first `message` string in a JSON error body, however deep.
fn find_message(value: &Value) -> Option<&str> {
    match value {
        Value::Object(object) => object
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| object.values().find_map(find_message)),
        Value::Array(items) => items.iter().find_map(find_message),
        _ => None,
    }
}

/// The entry for a user message. Its text leaves out the notes micro adds
/// about images it resized or dropped, which are for the model.
fn user_entry(content: &[ContentBlock], timestamp: i64) -> Entry {
    let text = content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } if !is_image_note(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let images = content.iter().filter_map(image_of).collect();
    let files = content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::File { attachment } => Some(attachment.clone()),
            _ => None,
        })
        .collect();
    Entry::User {
        timestamp,
        text,
        images,
        files,
    }
}

fn is_image_note(text: &str) -> bool {
    text.starts_with("[Image: original ") || text.starts_with("[Image omitted: ")
}

/// An image block's picture, when its type and data can be read.
pub(super) fn decode_image(data: &str, mime_type: &str) -> Option<Arc<Image>> {
    let format = ImageFormat::from_mime_type(mime_type)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

fn text_of(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn image_of(block: &ContentBlock) -> Option<Arc<Image>> {
    match block {
        ContentBlock::Image { data, mime_type } => decode_image(data, mime_type),
        _ => None,
    }
}

fn same_image(left: &Image, right: &Image) -> bool {
    left.id() == right.id() && left == right
}

fn block_of(block: &ContentBlock) -> Option<Block> {
    match block {
        ContentBlock::Text { text } if !text.trim().is_empty() => Some(Block::Text(text.clone())),
        ContentBlock::Thinking { thinking, .. } if !thinking.trim().is_empty() => {
            Some(Block::Thinking(thinking.clone()))
        }
        _ => image_of(block).map(Block::Image),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use micro_types::AssistantMessage;
    use serde_json::json;

    fn assistant(content: Vec<ContentBlock>, stop_reason: StopReason) -> AssistantMessage {
        AssistantMessage {
            content,
            provider: "test".into(),
            model: "test".into(),
            usage: Usage {
                input: 10,
                output: 5,
                cache_read: 0,
                cache_write: 0,
            },
            charged: None,
            stop_reason,
            error: None,
            timestamp: 0,
        }
    }

    fn delta(event: StreamEvent) -> AgentEvent {
        AgentEvent::MessageDelta { event }
    }

    fn png() -> ContentBlock {
        ContentBlock::Image {
            data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==".into(),
            mime_type: "image/png".into(),
        }
    }

    #[test]
    fn assistant_images_keep_their_order_live_and_after_replay() {
        let response = Message::Assistant(assistant(
            vec![
                ContentBlock::text("Before"),
                png(),
                ContentBlock::text("After"),
            ],
            StopReason::Stop,
        ));
        let mut live = Transcript::default();
        live.apply(AgentEvent::MessageStart {
            message: Message::Assistant(assistant(Vec::new(), StopReason::Stop)),
        });
        live.apply(AgentEvent::MessageEnd {
            message: response.clone(),
        });
        let restored = Transcript::from_history(&[response]);
        assert_eq!(live.entries, restored.entries);
        assert!(matches!(
            restored.entries[0].assistant_blocks().as_slice(),
            [Block::Text(before), Block::Image(image), Block::Text(after)]
                if before == "Before" && after == "After" && image.format == ImageFormat::Png
        ));
    }

    #[test]
    fn tool_images_are_deduplicated_within_a_turn_live_and_after_replay() {
        let prompt = Message::User {
            content: vec![ContentBlock::text("Show image")],
            timestamp: 0,
        };
        let result = Message::ToolResult {
            tool_call_id: "read".to_owned(),
            tool_name: "read".to_owned(),
            content: vec![png(), png()],
            is_error: false,
            timestamp: 1,
            nested_calls: None,
            usage: None,
        };
        let response = Message::Assistant(assistant(
            vec![png(), ContentBlock::text("Done")],
            StopReason::Stop,
        ));
        let mut live = Transcript::default();
        live.apply(AgentEvent::MessageStart {
            message: prompt.clone(),
        });
        live.apply(AgentEvent::MessageEnd {
            message: result.clone(),
        });
        live.apply(AgentEvent::MessageEnd {
            message: response.clone(),
        });
        let restored = Transcript::from_history(&[prompt.clone(), result.clone(), response]);
        assert_eq!(live.entries, restored.entries);
        assert!(matches!(&restored.entries[1], Entry::ToolImages(images) if images.len() == 1));
        assert!(matches!(
            restored.entries[2].assistant_blocks().as_slice(),
            [Block::Text(_)]
        ));

        live.apply(AgentEvent::MessageStart { message: prompt });
        live.apply(AgentEvent::MessageEnd { message: result });
        assert!(
            matches!(live.entries.last(), Some(Entry::ToolImages(images)) if images.len() == 1)
        );
    }

    #[test]
    fn context_usage_includes_cache_writes_and_excludes_output() {
        let mut transcript = Transcript::default();
        transcript.last_usage.output = 80;
        assert_eq!(transcript.last_input_tokens(), None);
        transcript.last_usage.cache_write = 120;
        assert_eq!(transcript.last_input_tokens(), Some(120));
        transcript.last_usage.input = 40;
        transcript.last_usage.cache_read = 60;
        assert_eq!(transcript.last_input_tokens(), Some(220));
    }

    #[test]
    fn streams_text_and_thinking_then_settles_on_the_final_message() {
        let mut transcript = Transcript::default();
        transcript.apply(AgentEvent::MessageStart {
            message: Message::user("hi"),
        });
        let final_message = assistant(
            vec![
                ContentBlock::Thinking {
                    thinking: "pondering".into(),
                    signature: None,
                },
                ContentBlock::text("Hello there"),
            ],
            StopReason::Stop,
        );
        transcript.apply(AgentEvent::MessageStart {
            message: Message::Assistant(assistant(Vec::new(), StopReason::Stop)),
        });
        transcript.apply(delta(StreamEvent::ThinkingStart { index: 0 }));
        transcript.apply(delta(StreamEvent::ThinkingDelta {
            index: 0,
            delta: "ponder".into(),
        }));
        transcript.apply(delta(StreamEvent::TextDelta {
            index: 1,
            delta: "Hello".into(),
        }));
        assert_eq!(
            transcript.entries[1].assistant_blocks(),
            vec![
                &Block::Thinking("ponder".into()),
                &Block::Text("Hello".into())
            ]
        );

        transcript.apply(AgentEvent::MessageEnd {
            message: Message::Assistant(final_message),
        });
        assert_eq!(transcript.entries.len(), 2);
        assert_eq!(
            transcript.entries[1].assistant_blocks(),
            vec![
                &Block::Thinking("pondering".into()),
                &Block::Text("Hello there".into())
            ]
        );
        assert_eq!(transcript.usage.input, 10);
    }

    #[test]
    fn tool_calls_follow_start_update_and_end() {
        let mut transcript = Transcript::default();
        transcript.apply(AgentEvent::ToolStart {
            id: "t1".into(),
            name: "bash".into(),
            arguments: json!({ "command": "ls" }),
        });
        transcript.apply(AgentEvent::NestedToolStart {
            parent_id: "t1".into(),
            id: "n1".into(),
            name: "read".into(),
            arguments: json!({}),
        });
        transcript.apply(AgentEvent::ToolUpdate {
            id: "t1".into(),
            name: "bash".into(),
            output: "partial".into(),
        });
        transcript.apply(AgentEvent::NestedToolEnd {
            parent_id: "t1".into(),
            id: "n1".into(),
            name: "read".into(),
            output: "file".into(),
            is_error: false,
        });
        transcript.apply(AgentEvent::ToolEnd {
            id: "t1".into(),
            name: "bash".into(),
            output: "a\nb".into(),
            is_error: true,
        });
        let Entry::Tool(call) = &transcript.entries[0] else {
            panic!("expected a tool entry");
        };
        assert_eq!(call.output, "a\nb");
        assert_eq!(call.status, ToolStatus::Failed);
        assert_eq!(call.nested[0].status, ToolStatus::Done);
    }

    #[test]
    fn an_assistant_message_with_only_tool_calls_leaves_no_empty_entry() {
        let mut transcript = Transcript::default();
        transcript.apply(AgentEvent::MessageStart {
            message: Message::Assistant(assistant(Vec::new(), StopReason::ToolUse)),
        });
        transcript.apply(AgentEvent::MessageEnd {
            message: Message::Assistant(assistant(
                vec![ContentBlock::ToolCall {
                    id: "t1".into(),
                    name: "bash".into(),
                    arguments: json!({}),
                    signature: None,
                }],
                StopReason::ToolUse,
            )),
        });
        assert!(transcript.entries.is_empty());
    }

    #[test]
    fn a_failed_request_becomes_an_error_notice() {
        let mut transcript = Transcript::default();
        let mut failed = assistant(Vec::new(), StopReason::Error);
        failed.error = Some("rate limited".into());
        transcript.apply(AgentEvent::MessageEnd {
            message: Message::Assistant(failed),
        });
        assert_eq!(
            transcript.entries,
            vec![Entry::Notice {
                text: "rate limited".into(),
                kind: NoticeKind::Error
            }]
        );
    }

    #[test]
    fn a_terminal_stream_error_preserves_rendered_text_and_settles_nested_tools() {
        let mut transcript = Transcript::default();
        let mut outer = ToolCall::new("parent".into(), "task".into(), json!({}));
        outer
            .nested
            .push(ToolCall::new("child".into(), "read".into(), json!({})));
        transcript.entries.push(Entry::Tool(outer));
        transcript.apply(AgentEvent::MessageStart {
            message: Message::Assistant(assistant(Vec::new(), StopReason::Stop)),
        });
        transcript.apply(delta(StreamEvent::TextDelta {
            index: 0,
            delta: "Partial response".into(),
        }));
        let mut failed = assistant(Vec::new(), StopReason::Error);
        failed.error = Some("Connection reset".into());
        transcript.apply(AgentEvent::MessageEnd {
            message: Message::Assistant(failed),
        });
        transcript.settle();
        assert_eq!(
            transcript.entries[1].assistant_blocks(),
            vec![&Block::Text("Partial response".into())]
        );
        let Entry::Tool(outer) = &transcript.entries[0] else {
            panic!("expected tool work")
        };
        assert_eq!(outer.status, ToolStatus::Stopped);
        assert_eq!(outer.nested[0].status, ToolStatus::Stopped);
        assert_eq!(outer.nested[0].output, "Stopped before it finished.");
    }

    #[test]
    fn provider_errors_read_as_their_message() {
        assert_eq!(
            readable_error(
                "summarization failed: gemini returned 400: {\n \"error\": {\"code\": 400, \"message\": \"Thinking level MINIMAL is not supported.\"}}"
            ),
            "summarization failed: gemini returned 400: Thinking level MINIMAL is not supported."
        );
        assert_eq!(
            readable_error("gemini stream failed: error decoding response body"),
            "Gemini’s response was interrupted. Try again."
        );
        assert_eq!(readable_error("plain failure"), "plain failure");
        assert_eq!(readable_error("bad {json"), "bad {json");
    }

    #[test]
    fn history_pairs_tool_results_with_their_calls() {
        let messages = vec![
            Message::user("list files"),
            Message::Assistant(assistant(
                vec![
                    ContentBlock::text("Looking."),
                    ContentBlock::ToolCall {
                        id: "t1".into(),
                        name: "bash".into(),
                        arguments: json!({ "command": "ls" }),
                        signature: None,
                    },
                ],
                StopReason::ToolUse,
            )),
            Message::tool_result("t1", "bash", "Cargo.toml", false),
        ];
        let transcript = Transcript::from_history(&messages);
        assert_eq!(transcript.entries.len(), 3);
        let Entry::Tool(call) = &transcript.entries[2] else {
            panic!("expected a tool entry");
        };
        assert_eq!(call.output, "Cargo.toml");
        assert_eq!(call.status, ToolStatus::Done);
    }

    #[test]
    fn user_messages_keep_their_images_and_drop_image_notes() {
        let message = Message::User {
            content: vec![
                ContentBlock::Image {
                    data: "iVBORw0KGgo=".into(),
                    mime_type: "image/png".into(),
                },
                ContentBlock::text(
                    "[Image: original 4000x3000, displayed at 2000x1500. Multiply coordinates by 2.00 to map to original image.]",
                ),
                ContentBlock::Image {
                    data: "not base64!".into(),
                    mime_type: "image/png".into(),
                },
                ContentBlock::text("what is this"),
            ],
            timestamp: 0,
        };
        let transcript = Transcript::from_history(&[message]);
        let Entry::User { text, images, .. } = &transcript.entries[0] else {
            panic!("expected a user entry");
        };
        assert_eq!(text, "what is this");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].format, ImageFormat::Png);
        assert_eq!(images[0].bytes, b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn first_explicit_model_switch_preserves_both_selections() {
        let from = ModelSelection {
            provider: "provider".into(),
            model: "first".into(),
            thinking: micro_types::ThinkingLevel::Low,
        };
        let to = ModelSelection {
            model: "second".into(),
            ..from.clone()
        };
        let mut transcript = Transcript::default();
        let marker = TimelineMarker::SelectionChanged {
            from: from.clone(),
            to: to.clone(),
        };
        transcript.apply_marker(&TimelineMarker::ModelChanged {
            provider: from.provider.clone(),
            model: from.model.clone(),
        });
        transcript.apply_marker(&marker);
        assert!(transcript.entries.is_empty());
        transcript.push_message(&Message::user("Start the conversation"));
        transcript.apply_marker(&TimelineMarker::SelectionChanged {
            from: to.clone(),
            to: from.clone(),
        });
        let mut response = assistant(vec![ContentBlock::text("answer")], StopReason::Stop);
        response.provider = from.provider.clone();
        response.model = from.model.clone();
        transcript.push_message(&Message::Assistant(response));
        assert_eq!(transcript.entries.len(), 3);
        assert_eq!(
            transcript.entries[1],
            Entry::SelectionChanged { from: to, to: from }
        );
    }

    #[test]
    fn compaction_updates_one_row_and_interruption_settles_pending_compaction() {
        let mut activity = CompactionActivity {
            id: "active".into(),
            reason: micro_types::CompactionReason::Automatic,
            tokens_before: 100,
            status: CompactionStatus::Running,
        };
        let mut transcript = Transcript::default();
        transcript.apply(AgentEvent::Compaction {
            activity: activity.clone(),
        });
        assert_eq!(
            transcript.entries,
            vec![Entry::CompactionActivity(activity.clone())]
        );
        activity.status = CompactionStatus::Failed {
            error: "provider timed out".into(),
        };
        transcript.apply(AgentEvent::Compaction {
            activity: activity.clone(),
        });
        assert_eq!(
            transcript.entries,
            vec![Entry::CompactionActivity(activity.clone())]
        );
        activity.id = "pending".into();
        activity.status = CompactionStatus::Running;
        transcript.apply(AgentEvent::Compaction {
            activity: activity.clone(),
        });
        transcript.interrupted(Some(3));
        activity.status = CompactionStatus::Stopped;
        assert_eq!(transcript.entries[1], Entry::CompactionActivity(activity));
    }

    #[test]
    fn settling_stops_running_tools_and_keeps_streamed_text() {
        let mut transcript = Transcript::default();
        transcript.apply(AgentEvent::MessageStart {
            message: Message::Assistant(assistant(Vec::new(), StopReason::Stop)),
        });
        transcript.apply(delta(StreamEvent::TextDelta {
            index: 0,
            delta: "half".into(),
        }));
        transcript.apply(AgentEvent::ToolStart {
            id: "t1".into(),
            name: "bash".into(),
            arguments: json!({}),
        });
        transcript.settle();
        assert_eq!(
            transcript.entries[0].assistant_blocks(),
            vec![&Block::Text("half".into())]
        );
        let Entry::Tool(call) = &transcript.entries[1] else {
            panic!("expected a tool entry");
        };
        assert_eq!(call.status, ToolStatus::Stopped);
    }
}
