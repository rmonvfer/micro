use micro_agent::Agent;
use micro_session::Tree;
use micro_types::{
    AgentEvent, AssistantMessage, ChildAgentActivity, CompactionActivity, CompactionStatus,
    Message, ProviderRetryActivity, StopReason, ThinkingLevel, ToolDecline,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MARKER_KIND: &str = "thread_activity";

/// Visible response fragments from a provider request still in flight.
#[derive(Default)]
pub(super) struct PendingResponse {
    response: Option<(AssistantMessage, micro_agent::PartialResponse)>,
    compaction: Option<CompactionActivity>,
}

impl PendingResponse {
    pub(super) fn observe(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Compaction { activity } => {
                self.compaction =
                    matches!(activity.status, CompactionStatus::Running).then(|| activity.clone());
            }
            AgentEvent::MessageStart {
                message: Message::Assistant(message),
            } => {
                self.response = Some((message.clone(), Default::default()));
            }
            AgentEvent::MessageDelta { event } => {
                if let Some((_, partial)) = &mut self.response {
                    partial.apply(event);
                }
            }
            AgentEvent::MessageEnd {
                message: Message::Assistant(_),
            } => self.response = None,
            _ => {}
        }
    }

    pub(super) fn stopped_compaction(&mut self) -> Option<CompactionActivity> {
        let mut activity = self.compaction.take()?;
        activity.status = CompactionStatus::Stopped;
        Some(activity)
    }

    pub(super) fn interrupted(self) -> Option<Message> {
        let (mut message, partial) = self.response?;
        message.content = partial.blocks();
        if message.content.is_empty() {
            return None;
        }
        message.stop_reason = StopReason::Aborted;
        Some(Message::Assistant(message))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum TimelineMarker {
    ModelChanged {
        provider: String,
        model: String,
    },
    SelectionChanged {
        from: ModelSelection,
        to: ModelSelection,
    },
    Worked {
        seconds: u64,
    },
    Interrupted {
        seconds: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ModelSelection {
    pub provider: String,
    pub model: String,
    pub thinking: ThinkingLevel,
}

impl TimelineMarker {
    pub(super) fn record(&self, agent: &Agent) {
        if let Ok(data) = serde_json::to_value(self) {
            agent.record_custom(MARKER_KIND, data);
        }
    }
}

#[derive(Debug)]
pub(crate) enum HistoryItem {
    Message(Message),
    Compaction(String),
    CompactionActivity(CompactionActivity),
    ProviderRetry(ProviderRetryActivity),
    ToolDeclined(ToolDecline),
    Marker(TimelineMarker),
    Child(ChildAgentActivity),
}

/// Display history includes all messages on the selected branch, even those
/// the provider now receives as a summary.
#[derive(Debug, Default)]
pub(crate) struct History(pub Vec<HistoryItem>, pub TurnHistory);

#[derive(Clone, Debug, Default)]
pub(crate) struct TurnHistory {
    pub users: Vec<String>,
    pub checkpoints: Vec<super::TurnCheckpoint>,
    pub latest_checkpoint: Option<super::TurnCheckpoint>,
}

impl TurnHistory {
    pub(super) fn from_tree(tree: &Tree) -> Self {
        let users = tree
            .head()
            .and_then(|head| tree.path_to(head))
            .into_iter()
            .flatten()
            .filter(|entry| matches!(entry.message, Message::User { .. }))
            .map(|entry| entry.id.clone())
            .collect();
        let turns = super::checkpoint::TurnRecord::from_tree(tree);
        let latest_checkpoint = turns.last().and_then(|turn| turn.checkpoint.clone());
        let checkpoints = turns
            .into_iter()
            .filter_map(|record| record.checkpoint)
            .collect();
        Self {
            users,
            checkpoints,
            latest_checkpoint,
        }
    }
}

impl History {
    pub(crate) fn from_tree(tree: &Tree) -> Self {
        let mut after = HashMap::<&str, Vec<HistoryItem>>::new();
        for annotation in tree.annotations() {
            let (anchor, row) = match annotation {
                micro_session::Annotation::Custom(item) => {
                    let row = match item.custom_type.as_str() {
                        MARKER_KIND => serde_json::from_value(item.data.clone())
                            .ok()
                            .map(HistoryItem::Marker),
                        CompactionActivity::RECORD => serde_json::from_value(item.data.clone())
                            .ok()
                            .map(HistoryItem::CompactionActivity),
                        ProviderRetryActivity::RECORD => serde_json::from_value(item.data.clone())
                            .ok()
                            .map(HistoryItem::ProviderRetry),
                        ToolDecline::RECORD => serde_json::from_value(item.data.clone())
                            .ok()
                            .map(HistoryItem::ToolDeclined),
                        ChildAgentActivity::PARENT_RECORD => {
                            serde_json::from_value(item.data.clone())
                                .ok()
                                .map(HistoryItem::Child)
                        }
                        _ => None,
                    };
                    (item.parent_id.as_deref().unwrap_or_default(), row)
                }
                micro_session::Annotation::Compaction(item) => (
                    item.entry_id.as_str(),
                    Some(HistoryItem::Compaction(item.summary.clone())),
                ),
            };
            if let Some(row) = row {
                let activities = after.entry(anchor).or_default();
                if let HistoryItem::CompactionActivity(CompactionActivity {
                    status: CompactionStatus::Completed { summary, .. },
                    ..
                }) = &row
                    && matches!(activities.last(), Some(HistoryItem::Compaction(saved)) if saved == summary)
                {
                    activities.pop();
                }
                activities.push(row);
            }
        }
        let mut rows = Vec::new();
        let mut append = |anchor: &str, message: Option<&Message>| {
            if let Some(message) = message {
                rows.push(HistoryItem::Message(message.clone()));
            }
            if let Some(activities) = after.remove(anchor) {
                rows.extend(activities);
            }
        };
        append("", None);
        if let Some(path) = tree.head().and_then(|head| tree.path_to(head)) {
            for entry in path {
                append(&entry.id, Some(&entry.message));
            }
        }
        Self(rows, TurnHistory::from_tree(tree))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{Entry, ToolStatus, Transcript};
    use micro_agent::Record;
    use micro_runtime::runtime::persist;
    use micro_session::SessionStore;
    use micro_types::{
        CompactionReason, ContentBlock, NestedCallStatus, NestedToolCall, NestedToolCalls,
    };
    use micro_types::{ProviderRetryAttempt, ProviderRetryReason, ProviderRetryStatus};
    use serde_json::json;
    use std::sync::Arc;
    use tokio::sync::{mpsc, Mutex};

    #[tokio::test]
    async fn replay_folds_retry_updates_and_keeps_interrupted_waits() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path());
        let session = store.create(directory.path(), "a").await.unwrap();
        let id = session.id().to_owned();
        let held = Arc::new(Mutex::new(session));
        let (send, receive) = mpsc::unbounded_channel();
        let writer = persist(held, receive);
        let save = |activity: &ProviderRetryActivity| Record::Custom {
            kind: ProviderRetryActivity::RECORD.into(),
            data: serde_json::to_value(activity).unwrap(),
        };
        let mut recovered = ProviderRetryActivity {
            id: "retry-recovered".into(),
            max_attempts: 5,
            attempts: vec![ProviderRetryAttempt {
                attempt: 2,
                delay_ms: 1000,
                reason: ProviderRetryReason::Http { status: 429 },
            }],
            status: ProviderRetryStatus::Waiting,
        };
        send.send(Record::Message(Message::user("Retry the first request")))
            .unwrap();
        send.send(save(&recovered)).unwrap();
        recovered.status = ProviderRetryStatus::Recovered;
        send.send(save(&recovered)).unwrap();
        send.send(Record::Message(Message::Assistant(AssistantMessage {
            provider: "local".into(),
            model: "a".into(),
            usage: Default::default(),
            charged: None,
            stop_reason: StopReason::Stop,
            timestamp: 0,
            error: None,
            content: vec![ContentBlock::text("answer")],
        })))
        .unwrap();
        send.send(Record::Message(Message::user("Retry the next request")))
            .unwrap();
        let mut interrupted = ProviderRetryActivity {
            id: "retry-interrupted".into(),
            status: ProviderRetryStatus::Waiting,
            ..recovered.clone()
        };
        send.send(save(&interrupted)).unwrap();
        writer.finish().await;

        let saved = store.load(&id).await.unwrap();
        let transcript = Transcript::from_session(&History::from_tree(saved.session.tree()));
        interrupted.status = ProviderRetryStatus::Stopped;
        assert!(matches!(transcript.entries.as_slice(), [
            Entry::User { .. },
            Entry::ProviderRetry(first),
            Entry::Assistant { .. },
            Entry::User { .. },
            Entry::ProviderRetry(second),
        ] if first == &recovered && second == &interrupted));
        assert!(transcript.retry.is_none());
    }

    #[tokio::test]
    async fn replay_preserves_compacted_rows_nested_tools_model_changes_and_branch_outcomes() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path());
        let session = store.create(directory.path(), "a").await.unwrap();
        let id = session.id().to_owned();
        let held = Arc::new(Mutex::new(session));
        let (send, receive) = mpsc::unbounded_channel();
        let writer = persist(held.clone(), receive);
        let save = |marker| Record::Custom {
            kind: MARKER_KIND.to_owned(),
            data: serde_json::to_value(marker).unwrap(),
        };
        send.send(Record::Message(Message::user("original request")))
            .unwrap();
        send.send(Record::Message(Message::Assistant(AssistantMessage {
            provider: "local".into(),
            model: "a".into(),
            usage: Default::default(),
            charged: None,
            stop_reason: StopReason::ToolUse,
            timestamp: 0,
            error: None,
            content: vec![ContentBlock::ToolCall {
                id: "outer".into(),
                name: "script".into(),
                arguments: json!({}),
                signature: None,
            }],
        })))
        .unwrap();
        let mut result = Message::tool_result("outer", "script", "reported", false);
        if let Message::ToolResult { nested_calls, .. } = &mut result {
            *nested_calls = Some(NestedToolCalls {
                calls: vec![NestedToolCall {
                    id: "outer/1".into(),
                    name: "read".into(),
                    status: NestedCallStatus::Error,
                    arguments: Some(json!({"path":"gone"})),
                    arguments_bytes: None,
                    duration_ms: Some(5),
                    error: Some("missing".into()),
                }],
                complete: true,
            });
        }
        let decline = ToolDecline {
            id: "outer/1".into(),
            parent_id: Some("outer".into()),
            reason: "Read permission declined".into(),
        };
        send.send(Record::Custom {
            kind: ToolDecline::RECORD.into(),
            data: serde_json::to_value(decline).unwrap(),
        })
        .unwrap();
        send.send(Record::Message(result)).unwrap();
        send.send(Record::Compacted {
            summary: "saved summary".into(),
            kept: 1,
            cost: Default::default(),
        })
        .unwrap();
        let mut activity = CompactionActivity {
            id: "compact-1".into(),
            reason: CompactionReason::Requested,
            tokens_before: 32,
            status: CompactionStatus::Running,
        };
        let save_activity = |activity: &CompactionActivity| Record::Custom {
            kind: CompactionActivity::RECORD.into(),
            data: serde_json::to_value(activity).unwrap(),
        };
        send.send(save_activity(&activity)).unwrap();
        send.send(Record::Compacted {
            summary: "fresh summary".into(),
            kept: 1,
            cost: Default::default(),
        })
        .unwrap();
        activity.status = CompactionStatus::Completed {
            summary: "fresh summary".into(),
            tokens_after: 12,
        };
        send.send(save_activity(&activity)).unwrap();
        send.send(save(TimelineMarker::Worked { seconds: 17 }))
            .unwrap();
        writer.flush().await;
        let branch = held.lock().await.tree().head().unwrap().to_owned();
        send.send(Record::Message(Message::user("abandoned")))
            .unwrap();
        send.send(save(TimelineMarker::Interrupted { seconds: 6 }))
            .unwrap();
        writer.flush().await;
        held.lock().await.branch_from(&branch).await.unwrap();
        send.send(save(TimelineMarker::ModelChanged {
            provider: "local".into(),
            model: "b".into(),
        }))
        .unwrap();
        let from = ModelSelection {
            provider: "local".into(),
            model: "b".into(),
            thinking: ThinkingLevel::Low,
        };
        let to = ModelSelection {
            thinking: ThinkingLevel::High,
            ..from.clone()
        };
        send.send(save(TimelineMarker::SelectionChanged {
            from: from.clone(),
            to: to.clone(),
        }))
        .unwrap();
        send.send(Record::Message(Message::user("current")))
            .unwrap();
        send.send(save(TimelineMarker::Interrupted { seconds: 9 }))
            .unwrap();
        writer.finish().await;
        let saved = store.load(&id).await.unwrap();
        let transcript = Transcript::from_session(&History::from_tree(saved.session.tree()));
        assert!(
            matches!(transcript.entries.first(), Some(Entry::User { text, .. }) if text == "original request")
        );
        let Entry::Tool(tool) = &transcript.entries[1] else {
            panic!("expected tool")
        };
        assert_eq!(tool.nested[0].id, "outer/1");
        assert_eq!(tool.nested[0].output, "Read permission declined");
        assert_eq!(tool.nested[0].status, ToolStatus::Declined);
        assert!(transcript
            .entries
            .contains(&Entry::CompactionActivity(activity)));
        assert!(!transcript
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Compaction { summary } if summary == "fresh summary")));
        assert!(transcript
            .entries
            .contains(&Entry::SelectionChanged { from, to }));
        assert!(transcript
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Compaction { summary } if summary == "saved summary")));
        assert!(transcript
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Worked { seconds: 17 })));
        assert!(transcript
            .entries
            .iter()
            .any(|e| matches!(e, Entry::ModelChanged { model, .. } if model == "b")));
        assert!(!transcript
            .entries
            .iter()
            .any(|e| matches!(e, Entry::User { text, .. } if text == "abandoned")));
        assert!(matches!(
            transcript.entries.last(),
            Some(Entry::Interrupted { seconds: Some(9) })
        ));
        let fork = store
            .fork_loaded(
                &saved.session,
                directory.path(),
                saved.session.tree().head(),
            )
            .await
            .unwrap();
        let reopened = store.read_tree(fork.id()).await.unwrap();
        assert_eq!(
            Transcript::from_session(&History::from_tree(&reopened)),
            transcript
        );
    }

    #[tokio::test]
    async fn a_stored_approval_marker_is_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path());
        let session = store.create(directory.path(), "a").await.unwrap();
        let id = session.id().to_owned();
        let (send, receive) = mpsc::unbounded_channel();
        let writer = persist(Arc::new(Mutex::new(session)), receive);
        send.send(Record::Message(Message::user("Sync refs")))
            .unwrap();
        send.send(Record::Custom {
            kind: MARKER_KIND.into(),
            data: json!({
                "type": "sandbox_approval",
                "id": "1-0",
                "capability": "network",
                "reason": "Read the remote refs",
                "command": "git fetch",
                "status": "allowed_once",
            }),
        })
        .unwrap();
        send.send(Record::Message(Message::user("Now rebase")))
            .unwrap();
        writer.finish().await;

        let saved = store.load(&id).await.unwrap();
        let transcript = Transcript::from_session(&History::from_tree(saved.session.tree()));
        assert!(
            matches!(transcript.entries.as_slice(), [
                Entry::User { text: first, .. },
                Entry::User { text: second, .. },
            ] if first == "Sync refs" && second == "Now rebase"),
            "{:?}",
            transcript.entries
        );
    }
}
