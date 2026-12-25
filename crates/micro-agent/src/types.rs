//! Core public value types, traits, and control handles for `micro-agent`.

use crate::warming::WarmingAction;
use crate::warming::WarmingDecision;
use micro_models::ModelCost;
use micro_provider::ApiKey;
use micro_provider::Provider;
use micro_types::AssistantMessage;
use micro_types::CompactionCost;
use micro_types::ContentBlock;
use micro_types::Context;
use micro_types::LedgerEvent;
use micro_types::Message;
use micro_types::Model;
use micro_types::PrefixSpan;
use micro_types::StreamEvent;
use micro_types::ThinkingLevel;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// The context window assumed when the caller does not supply the model's own.
pub const DEFAULT_CONTEXT_WINDOW: usize = 200_000;

/// A model to run from now on, and everything needed to reach it.
#[derive(Clone)]
pub struct ModelSwap {
    pub provider: Arc<dyn Provider>,
    pub model: Model,
    pub api_key: ApiKey,
    pub context_window: usize,
    /// What this model's tokens are charged at.
    pub cost: ModelCost,
    /// What the model is called where people read it.
    pub name: String,
    /// How the model came to be chosen.
    pub source: ModelSource,
}

/// How a model came to be chosen, in the words pi's `model_select` event uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelSource {
    /// Named outright.
    Set,
    /// Stepped to from the one before it.
    Cycle,
    /// Brought back with a session that was using it.
    Restore,
}

impl ModelSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            ModelSource::Set => "set",
            ModelSource::Cycle => "cycle",
            ModelSource::Restore => "restore",
        }
    }
}

/// What the agent answers with from now on, told to whoever watches it each time its model or
/// its reasoning level is set.
#[derive(Debug, Clone, PartialEq)]
pub enum SelectionChange {
    /// A model was set, carrying the reasoning level it allows nearest to the one asked for.
    Model {
        model: Model,
        name: String,
        context_window: usize,
        source: ModelSource,
    },
    /// The reasoning level was set, as near to the one asked for as the model allows.
    Thinking { level: ThinkingLevel },
}

impl std::fmt::Debug for ModelSwap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelSwap")
            .field("provider", &self.provider.name())
            .field("model", &self.model.id)
            .field("context_window", &self.context_window)
            .finish()
    }
}

impl PartialEq for ModelSwap {
    /// Two swaps are the same when they name the same model on the same provider.
    fn eq(&self, other: &Self) -> bool {
        self.provider.name() == other.provider.name()
            && self.model == other.model
            && self.context_window == other.context_window
    }
}

/// What a session may spend, what it has spent, and what its tokens are charged at.
#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    /// The ceiling for the whole session, in US dollars.
    pub limit: f64,

    pub spent: f64,
    /// What the model in use charges.
    pub cost: ModelCost,
}

impl Budget {
    /// A ceiling on a session that has spent nothing yet.
    pub fn new(limit: f64, cost: ModelCost) -> Budget {
        Budget {
            limit,
            spent: 0.0,
            cost,
        }
    }

    /// What a session had already spent before this run opened it.
    pub fn already_spent(mut self, spent: f64) -> Budget {
        self.spent = spent;
        self
    }

    /// Whether what has been spent has reached what was allowed.
    pub(crate) fn reached(&self) -> bool {
        self.spent >= self.limit
    }
}

/// Something a run produced that belongs in the session log.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Message(Message),
    /// Session metadata anchored to the last recorded message.
    Custom {
        kind: String,
        data: Value,
    },

    Compacted {
        summary: String,
        kept: usize,
        cost: CompactionCost,
    },
    /// A fact about the run, and the content it names by hash.
    Event {
        event: LedgerEvent,
        blobs: Vec<(String, Vec<u8>)>,
    },
}

/// A way to reach a run that is already going.
#[derive(Clone, Default)]
pub struct Steering {
    queues: Arc<std::sync::Mutex<Queues>>,
}

#[derive(Default)]
struct Queues {
    /// Taken at the start of the next turn.
    steering: Vec<Message>,

    follow_up: Vec<Message>,
}

impl Steering {
    /// Say something to the model at the next turn boundary.
    pub fn steer(&self, message: Message) {
        self.lock().steering.push(message);
    }

    /// Say something once the run would otherwise be over.
    pub fn follow_up(&self, message: Message) {
        self.lock().follow_up.push(message);
    }

    /// Whether anything is waiting, for a caller deciding whether to start a new run.
    pub fn is_empty(&self) -> bool {
        self.waiting() == 0
    }

    /// How many messages are waiting to be said.
    pub fn waiting(&self) -> usize {
        let held = self.lock();
        held.steering.len() + held.follow_up.len()
    }

    /// Forget everything waiting, for a run that was abandoned: what was queued behind it was
    /// queued behind the thing that is now gone.
    pub fn take_all(&self) -> Vec<Message> {
        let mut held = self.lock();
        let mut all = std::mem::take(&mut held.steering);
        all.extend(std::mem::take(&mut held.follow_up));
        all
    }

    /// Take everything waiting, steering messages and follow-ups apart, for a caller handing the
    /// queue back to whoever wrote it.
    pub fn take_queued(&self) -> (Vec<Message>, Vec<Message>) {
        let mut held = self.lock();
        (
            std::mem::take(&mut held.steering),
            std::mem::take(&mut held.follow_up),
        )
    }

    pub(crate) fn take_steering(&self) -> Vec<Message> {
        std::mem::take(&mut self.lock().steering)
    }

    pub(crate) fn take_follow_up(&self) -> Vec<Message> {
        std::mem::take(&mut self.lock().follow_up)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Queues> {
        self.queues
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A way to change what the model is told before the conversation, from outside the run.
#[derive(Clone, Default)]
pub struct PrefixControl {
    asked: Arc<std::sync::Mutex<Asked>>,
}

#[derive(Default)]
struct Asked {
    prompt: String,
    spans: Vec<PrefixSpan>,
    /// Why the prompt above is not the one in force yet.
    reason: Option<String>,
    /// A prompt standing in for the one above, for a single run only.
    overriding: Option<(String, Vec<PrefixSpan>, String)>,
}

impl PrefixControl {
    /// What the model is being told before the conversation, including a change that has been asked
    /// for and not yet taken effect, but never a run-scoped override.
    pub fn system_prompt(&self) -> String {
        self.lock().prompt.clone()
    }

    /// Tell the model this instead, from the next turn on, and say why.
    pub fn change(
        &self,
        prompt: impl Into<String>,
        spans: Vec<PrefixSpan>,
        reason: impl Into<String>,
    ) {
        let mut asked = self.lock();
        asked.prompt = prompt.into();
        asked.spans = spans;
        asked.reason = Some(reason.into());
    }

    /// Tell the model this for the run about to start, and say why. The prompt settled with
    /// [`Self::change`] returns once that run ends.
    pub fn override_run(
        &self,
        prompt: impl Into<String>,
        spans: Vec<PrefixSpan>,
        reason: impl Into<String>,
    ) {
        let mut asked = self.lock();
        asked.overriding = Some((prompt.into(), spans, reason.into()));
    }

    pub(crate) fn opened_with(&self, prompt: &str, spans: &[PrefixSpan]) {
        let mut asked = self.lock();
        asked.prompt = prompt.to_string();
        asked.spans = spans.to_vec();
    }

    /// The change that is waiting, if one is, taken so it is applied once.
    pub(crate) fn take(&self) -> Option<(String, Vec<PrefixSpan>, String)> {
        let mut asked = self.lock();
        let reason = asked.reason.take()?;
        Some((asked.prompt.clone(), asked.spans.clone(), reason))
    }

    /// The stand-in for the coming run, if one was asked for, taken so it is applied once.
    pub(crate) fn take_override(&self) -> Option<(String, Vec<PrefixSpan>, String)> {
        self.lock().overriding.take()
    }

    /// The settled prompt and its spans, unaffected by any run-scoped override.
    pub(crate) fn settled(&self) -> (String, Vec<PrefixSpan>) {
        let asked = self.lock();
        (asked.prompt.clone(), asked.spans.clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Asked> {
        self.asked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Accumulate streamed deltas into the text shown so far.
#[derive(Debug, Default, Clone)]
pub struct PartialResponse {
    pub text: String,
    pub thinking: String,
    pub tool_calls: Vec<(String, String)>,
    blocks: BTreeMap<usize, ContentBlock>,
}

impl PartialResponse {
    pub fn apply(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::TextDelta { index, delta } => {
                self.text.push_str(delta);
                let block = self
                    .blocks
                    .entry(*index)
                    .or_insert_with(|| ContentBlock::text(""));
                if let ContentBlock::Text { text } = block {
                    text.push_str(delta);
                }
            }
            StreamEvent::TextEnd { index, text } => {
                self.blocks.insert(*index, ContentBlock::text(text));
            }
            StreamEvent::ThinkingDelta { index, delta } => {
                self.thinking.push_str(delta);
                let block = self
                    .blocks
                    .entry(*index)
                    .or_insert_with(|| ContentBlock::Thinking {
                        thinking: String::new(),
                        signature: None,
                    });
                if let ContentBlock::Thinking { thinking, .. } = block {
                    thinking.push_str(delta);
                }
            }
            StreamEvent::ThinkingEnd { index, thinking } => {
                self.blocks.insert(
                    *index,
                    ContentBlock::Thinking {
                        thinking: thinking.clone(),
                        signature: None,
                    },
                );
            }
            StreamEvent::ToolCallStart { id, name, .. } => {
                self.tool_calls.push((id.clone(), name.clone()))
            }
            _ => {}
        }
    }

    pub fn blocks(&self) -> Vec<ContentBlock> {
        self.blocks.values().cloned().collect()
    }
}

/// Why a conversation was not summarized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionRefusal {
    /// There is not enough behind the recent messages to be worth giving up.
    TooSmall,
    /// The model would not write a summary.
    Failed(String),
}

impl fmt::Display for CompactionRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompactionRefusal::TooSmall => {
                formatter.write_str("Nothing to compact (session too small)")
            }
            CompactionRefusal::Failed(message) => write!(formatter, "Compaction failed: {message}"),
        }
    }
}

/// What something watching the run decided about a tool call.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolDecision {
    /// Run the call as the model wrote it.
    Proceed,
    /// Run it with these arguments in place of the ones the model wrote.
    Rewrite(Value),
    /// Do not run it.
    Refuse(String),
    /// Do not run it, and when every call in its batch is stopped this way, end the run instead of
    /// asking the model again.
    Terminate(String),
}

/// A part of the system prompt that can change while a session runs, such as the list of MCP
/// servers. Rewriting the system prompt would throw away the prefix the provider cached, so each
/// run compares what the section reads now with what the conversation last said, and adds a
/// change to the conversation instead.
pub trait LiveSection: Send + Sync {
    /// The section's name, which marks its updates in the conversation.
    fn name(&self) -> &str;

    /// What the section reads now, or `None` when it has nothing to say.
    fn render(&self) -> Option<String>;
}

/// The text of a message's blocks, joined.
pub(crate) fn text_of(content: &[ContentBlock]) -> String {
    content.iter().map(ContentBlock::as_text).collect()
}

#[async_trait::async_trait]
pub trait Hooks: Send + Sync {
    /// Called before a tool runs, with the chance to change the call or refuse it.
    async fn before_tool(&self, id: &str, name: &str, arguments: &Value) -> ToolDecision {
        let _ = (id, name, arguments);
        ToolDecision::Proceed
    }

    /// Called once a tool has answered, before the model reads it.
    async fn after_tool(
        &self,
        id: &str,
        name: &str,
        output: String,
        is_error: bool,
    ) -> (String, bool) {
        let _ = (id, name);
        (output, is_error)
    }

    /// Called with the prompt a run is about to start on.
    async fn before_agent_start(&self, prompt: &Message) -> Option<Message> {
        let _ = prompt;
        None
    }

    /// Called with everything about to be sent to the model, which may be changed.
    async fn before_request(&self, context: Context) -> Context {
        context
    }

    /// Called with the answer, once it is complete.
    async fn after_response(&self, message: &AssistantMessage) {
        let _ = message;
    }

    /// Called before each prompt-cache refresh with micro's decision; an action returned
    /// overrules it.
    async fn cache_warming_decision(&self, decision: &WarmingDecision) -> Option<WarmingAction> {
        let _ = decision;
        None
    }
}
