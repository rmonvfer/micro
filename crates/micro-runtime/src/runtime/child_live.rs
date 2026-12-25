use micro_agent::Record;
use micro_types::{AgentEvent, AssistantMessage, ContentBlock, Message, StopReason, StreamEvent};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};

/// Completed messages in the current provider exchange and the latest
/// state of each open block or tool. A slow reader receives one snapshot.
#[derive(Clone, Debug, Default)]
pub struct ChildLiveSnapshot {
    pub completed_messages: usize,
    pub messages: Vec<Message>,
    pub events: Vec<AgentEvent>,
}

struct Live {
    snapshot: watch::Sender<Arc<ChildLiveSnapshot>>,
    stop: Option<oneshot::Sender<()>>,
    input: Option<mpsc::UnboundedSender<Message>>,
}

static RUNNING: LazyLock<Mutex<HashMap<String, Live>>> = LazyLock::new(Default::default);

pub fn watch_child(id: &str) -> Option<watch::Receiver<Arc<ChildLiveSnapshot>>> {
    RUNNING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .map(|child| child.snapshot.subscribe())
}

pub fn steer_child(id: &str, message: Message) -> bool {
    RUNNING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .and_then(|child| child.input.as_ref())
        .is_some_and(|input| input.send(message).is_ok())
}

pub fn child_can_steer(id: &str) -> bool {
    RUNNING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .and_then(|child| child.input.as_ref())
        .is_some_and(|input| !input.is_closed())
}

pub fn stop_child(id: &str) -> bool {
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(child) = running.get_mut(id) else {
        return false;
    };
    child.input.take();
    child.stop.take().is_some_and(|stop| stop.send(()).is_ok())
}

pub(super) struct Registration(String, watch::Sender<Arc<ChildLiveSnapshot>>);

impl Drop for Registration {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if running
            .get(&self.0)
            .is_some_and(|entry| entry.snapshot.same_channel(&self.1))
        {
            running.remove(&self.0);
        }
    }
}

pub(super) fn register(
    id: &str,
    records: mpsc::UnboundedSender<Record>,
) -> (
    mpsc::UnboundedSender<AgentEvent>,
    oneshot::Receiver<()>,
    mpsc::UnboundedReceiver<Message>,
    Registration,
) {
    let (events, mut receive) = mpsc::unbounded_channel();
    let (snapshot, _) = watch::channel(Arc::new(ChildLiveSnapshot::default()));
    let (cancel, stop) = oneshot::channel();
    let (input, prompts) = mpsc::unbounded_channel();
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).insert(
        id.to_owned(),
        Live {
            snapshot: snapshot.clone(),
            stop: Some(cancel),
            input: Some(input),
        },
    );
    let registration = Registration(id.to_owned(), snapshot.clone());
    tokio::spawn(async move {
        let mut current = Exchange::default();
        let mut frame = tokio::time::interval(Duration::from_millis(32));
        frame.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut dirty = false;
        loop {
            tokio::select! {
                event = receive.recv() => match event {
                    Some(event) => { dirty |= current.observe(event); }
                    None => break,
                },
                _ = frame.tick(), if dirty => {
                    snapshot.send_replace(Arc::new(current.snapshot()));
                    dirty = false;
                }
            }
        }
        if let Some(mut assistant) = current.assistant.take() {
            assistant.content = current.blocks.into_values().collect();
            if !assistant.content.is_empty() {
                assistant.stop_reason = StopReason::Aborted;
                let _ = records.send(Record::Message(Message::Assistant(assistant)));
            }
        }
    });
    (events, stop, prompts, registration)
}

const MAX_EXCHANGE_MESSAGES: usize = 257;
const MAX_OPEN_TOOLS: usize = 256;

#[derive(Default)]
struct Exchange {
    completed: usize,
    messages: VecDeque<Message>,
    assistant: Option<AssistantMessage>,
    blocks: BTreeMap<usize, ContentBlock>,
    tools: Vec<(String, AgentEvent, Option<AgentEvent>)>,
    retry: Option<AgentEvent>,
    provider_retry: Option<AgentEvent>,
    compaction: Option<AgentEvent>,
    declines: Vec<AgentEvent>,
    after_turn_start: bool,
    synthetic_summary: bool,
}

impl Exchange {
    fn observe(&mut self, event: AgentEvent) -> bool {
        let turn_started = self.after_turn_start;
        if !matches!(event, AgentEvent::Compaction { .. }) {
            self.after_turn_start = matches!(event, AgentEvent::TurnStart);
        }
        match event {
            AgentEvent::MessageStart {
                message: Message::Assistant(assistant),
            } => {
                self.assistant = Some(assistant);
                self.blocks.clear();
                self.tools.clear();
                self.declines.clear();
                self.compaction = None;
                self.provider_retry = None;
                self.retry = None;
                let last = self.messages.pop_back();
                self.messages.clear();
                self.messages.extend(last);
            }
            AgentEvent::MessageStart { message } => {
                self.synthetic_summary = turn_started && micro_context::is_summary(&message);
            }
            AgentEvent::MessageDelta { event } => {
                self.retry = None;
                match event {
                    StreamEvent::TextDelta { index, delta } => {
                        let block = self
                            .blocks
                            .entry(index)
                            .or_insert_with(|| ContentBlock::text(""));
                        if let ContentBlock::Text { text } = block {
                            text.push_str(&delta);
                        }
                    }
                    StreamEvent::TextEnd { index, text } => {
                        self.blocks.insert(index, ContentBlock::text(text));
                    }
                    StreamEvent::ThinkingDelta { index, delta } => {
                        let block =
                            self.blocks
                                .entry(index)
                                .or_insert_with(|| ContentBlock::Thinking {
                                    thinking: String::new(),
                                    signature: None,
                                });
                        if let ContentBlock::Thinking { thinking, .. } = block {
                            thinking.push_str(&delta);
                        }
                    }
                    StreamEvent::ThinkingEnd { index, thinking } => {
                        self.blocks.insert(
                            index,
                            ContentBlock::Thinking {
                                thinking,
                                signature: None,
                            },
                        );
                    }
                    _ => return false,
                }
            }
            AgentEvent::MessageEnd { message } => {
                if std::mem::take(&mut self.synthetic_summary) {
                    return false;
                }
                if matches!(message, Message::Assistant(_)) {
                    self.assistant = None;
                    self.blocks.clear();
                    self.retry = None;
                }
                self.completed += 1;
                self.messages.push_back(message);
                if self.messages.len() > MAX_EXCHANGE_MESSAGES {
                    self.messages.pop_front();
                }
            }
            AgentEvent::ToolStart { ref id, .. } | AgentEvent::NestedToolStart { ref id, .. } => {
                if self.tools.len() < MAX_OPEN_TOOLS {
                    self.tools.push((id.clone(), event, None));
                }
            }
            AgentEvent::ToolUpdate { ref id, .. }
            | AgentEvent::ToolEnd { ref id, .. }
            | AgentEvent::NestedToolUpdate { ref id, .. }
            | AgentEvent::NestedToolEnd { ref id, .. } => {
                if let Some((_, _, latest)) = self.tools.iter_mut().find(|(key, _, _)| key == id) {
                    *latest = Some(event);
                }
            }
            AgentEvent::Compaction { .. } => self.compaction = Some(event),
            AgentEvent::ToolDeclined { .. } if self.declines.len() < MAX_OPEN_TOOLS => {
                self.declines.push(event);
            }
            AgentEvent::Retry { .. } => self.retry = Some(event),
            AgentEvent::ProviderRetry { .. } => self.provider_retry = Some(event),
            _ => return false,
        }
        true
    }

    fn snapshot(&self) -> ChildLiveSnapshot {
        let mut events: Vec<_> = self.compaction.iter().cloned().collect();
        if let Some(message) = &self.assistant {
            events.push(AgentEvent::MessageStart {
                message: Message::Assistant(message.clone()),
            });
        }
        events.extend(self.retry.iter().cloned());
        events.extend(self.provider_retry.iter().cloned());
        if self.assistant.is_some() {
            for (&index, block) in &self.blocks {
                let event = match block {
                    ContentBlock::Text { text } => StreamEvent::TextEnd {
                        index,
                        text: text.clone(),
                    },
                    ContentBlock::Thinking { thinking, .. } => StreamEvent::ThinkingEnd {
                        index,
                        thinking: thinking.clone(),
                    },
                    _ => continue,
                };
                events.push(AgentEvent::MessageDelta { event });
            }
        }
        for (_, start, latest) in &self.tools {
            events.push(start.clone());
            events.extend(latest.iter().cloned());
        }
        events.extend(self.declines.iter().cloned());
        ChildLiveSnapshot {
            completed_messages: self.completed,
            messages: self.messages.iter().cloned().collect(),
            events,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn late_tool_subscribers_get_one_start_and_latest_output_for_each_running_call() {
        let mut exchange = Exchange::default();
        exchange.observe(AgentEvent::ToolStart {
            id: "outer".into(),
            name: "script".into(),
            arguments: json!({}),
        });
        exchange.observe(AgentEvent::NestedToolStart {
            parent_id: "outer".into(),
            id: "inner".into(),
            name: "read".into(),
            arguments: json!({"path":"log"}),
        });
        for update in 0..1000 {
            exchange.observe(AgentEvent::ToolUpdate {
                id: "outer".into(),
                name: "script".into(),
                output: update.to_string(),
            });
            exchange.observe(AgentEvent::NestedToolUpdate {
                parent_id: "outer".into(),
                id: "inner".into(),
                name: "read".into(),
                output: update.to_string(),
            });
        }
        let snapshot = exchange.snapshot();
        assert_eq!(snapshot.events.len(), 4);
        assert!(matches!(&snapshot.events[1], AgentEvent::ToolUpdate{output,..} if output=="999"));
        assert!(
            matches!(&snapshot.events[3], AgentEvent::NestedToolUpdate{output,..} if output=="999")
        );
    }
}
