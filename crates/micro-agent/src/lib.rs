//! The agent loop: stream a response, run the tools it asks for, repeat until the model stops
//! asking for tools.

mod delegation;
mod events;
mod nested;
mod retry;
mod summarizer;
mod tools;
mod types;
mod warming;
mod warming_display;

pub use delegation::ChildReceipt;
pub use delegation::ChildSession;
pub use delegation::ChildSessionHost;
pub use delegation::SubagentTool;
pub use retry::is_abandoned_tool_result;
pub use summarizer::ProviderSummarizer;
pub use types::Budget;
pub use types::CompactionRefusal;
pub use types::Hooks;
pub use types::LiveSection;
pub use types::ModelSource;
pub use types::ModelSwap;
pub use types::PartialResponse;
pub use types::PrefixControl;
pub use types::Record;
pub use types::SelectionChange;
pub use types::Steering;
pub use types::ToolDecision;
pub use types::DEFAULT_CONTEXT_WINDOW;
pub use warming::CacheWarming;
pub use warming::CacheWarmingMode;
pub use warming::WarmNotice;
pub use warming::WarmingAction;
pub use warming::WarmingDecision;
pub use warming::WarmingPhase;
pub use warming::WarmingState;
pub use warming::WarmingStatus;
pub use warming::WarmingWatch;
pub use warming_display::format_warm_notice;
pub use warming_display::format_warming_status;

use events::Fan;
use events::ProviderRetry;
use events::SettleGuard;
use micro_context::Compacted;
use micro_context::CompactionBudgets;
use micro_context::CompactionConfig;
use micro_context::Compactor;
use micro_context::Summarizer;
use micro_models::ModelCost;
use micro_models::ModelPricingExt;
use micro_provider::ApiKey;
use micro_provider::Provider;
use micro_tools::images::ImageLimitTable;
use micro_tools::Tool;
use micro_types::content_hash;
use micro_types::now_ms;
use micro_types::AgentEvent;
use micro_types::AssistantMessage;
use micro_types::CompactionActivity;
use micro_types::CompactionReason;
use micro_types::CompactionStatus;
use micro_types::ContentBlock;
use micro_types::Context;
use micro_types::LedgerEvent;
use micro_types::Message;
use micro_types::Model;
use micro_types::ModelPricing;
use micro_types::Prefix;
use micro_types::PrefixSpan;
use micro_types::ProviderRetryReason;
use micro_types::ProviderRetryStatus;
use micro_types::StopReason;
use micro_types::StreamEvent;
use micro_types::ThinkingLevel;
use micro_types::ToolDecline;
use micro_types::ToolExecutionMode;
use micro_types::Usage;
use retry::affordable_limit_for;
use retry::answer_abandoned_calls;
use retry::ends_unanswered;
use retry::retry_delay_ms;
use retry::retryable_status;
use retry::MAX_ATTEMPTS;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tools::EvaluatedDecision;
use types::text_of;

pub(crate) use retry::affordable_limit;

/// Manual compaction keeps the newest safe message boundary, so it remains useful well below the
/// model's context limit.
const MANUAL_COMPACTION_KEEP_RECENT_TOKENS: usize = 0;

pub struct Agent {
    provider: Arc<dyn Provider>,
    child_sessions: Option<Arc<dyn ChildSessionHost>>,
    tools: Vec<Arc<dyn Tool>>,
    model: Model,
    api_key: ApiKey,
    /// What every request opens with, and what identifies it.
    prefix: Prefix,
    /// How anything outside the run asks for the prefix to change.
    prefix_control: PrefixControl,
    /// Whether a run-scoped override is standing in for the settled prompt.
    overridden: bool,
    messages: Vec<Message>,
    recorder: Option<UnboundedSender<Record>>,
    /// Anything else watching the events this run produces.
    observer: Option<UnboundedSender<AgentEvent>>,
    /// Anything allowed to change what the run does.
    hooks: Option<Arc<dyn Hooks>>,
    /// Whoever is told each time the model or the reasoning level is set.
    selection_watch: Option<UnboundedSender<SelectionChange>>,
    /// What this conversation is called, for a provider that caches against it.
    cache_key: Option<String>,
    summarizer: Arc<dyn Summarizer>,
    /// Whether the caller installed a custom summarizer via [`Self::with_summarizer`].
    custom_summarizer: bool,
    compaction: Option<CompactionConfig>,
    /// Compaction budgets in tokens, ordinary and per model, laid over the compaction policy.
    compaction_budgets: CompactionBudgets,
    /// How large an image each model may be sent; images are fitted once, as they join the
    /// conversation.
    image_limits: ImageLimitTable,
    /// When to keep a prompt cache from expiring, and for how long each model holds one.
    cache_warming: CacheWarming,
    warmer: warming::Warmer,
    context_window: usize,
    /// The rates in force for requests made with the current model.
    model_cost: Option<ModelCost>,
    /// What has been said to the run while it was running.
    steering: Steering,
    /// Which tools the model may see and the agent may execute, when something has narrowed them.
    offered: Option<Arc<std::sync::RwLock<Option<Vec<String>>>>>,
    /// Tools that became callable after the agent was built, never declared to the model.
    arrivals: Option<micro_tools::Arrivals>,
    /// Parts of the system prompt that can change while the session runs, each with what the
    /// system prompt says for it.
    live_sections: Vec<(Arc<dyn LiveSection>, Option<String>)>,

    turn: u64,
    /// Results written to answer tool calls a conversation arrived with unanswered, waiting for a
    /// run to report them.
    repairs: Vec<Message>,
    /// Content already handed to the recorder, by hash.
    stored_blobs: HashSet<String>,
    /// What this session is allowed to spend, when anything limits it.
    budget: Option<Arc<std::sync::Mutex<Budget>>>,
    /// Where nested calls to tools that must run alone wait their turn.
    nested_queue: tokio::sync::Mutex<()>,
}

impl Agent {
    pub fn new(
        provider: Arc<dyn Provider>,
        tools: Vec<Arc<dyn Tool>>,
        model: Model,
        api_key: impl Into<ApiKey>,
    ) -> Self {
        let api_key = api_key.into();
        let summarizer = Arc::new(ProviderSummarizer::new(
            provider.clone(),
            model.clone(),
            api_key.clone(),
        ));

        Agent {
            provider,
            child_sessions: None,
            tools,
            model,
            api_key,
            prefix: Prefix::default(),
            prefix_control: PrefixControl::default(),
            overridden: false,
            messages: Vec::new(),
            recorder: None,
            observer: None,
            hooks: None,
            selection_watch: None,
            cache_key: None,
            summarizer,
            custom_summarizer: false,
            compaction: Some(CompactionConfig::default()),
            compaction_budgets: CompactionBudgets::default(),
            image_limits: ImageLimitTable::default(),
            cache_warming: CacheWarming::default(),
            warmer: warming::Warmer::default(),
            context_window: DEFAULT_CONTEXT_WINDOW,
            model_cost: None,
            steering: Steering::default(),
            offered: None,
            arrivals: None,
            live_sections: Vec::new(),
            turn: 0,
            repairs: Vec::new(),
            stored_blobs: HashSet::new(),
            budget: None,
            nested_queue: tokio::sync::Mutex::new(()),
        }
    }

    /// A handle onto this agent's runs, for saying something to one while it lasts.
    pub fn steering(&self) -> Steering {
        self.steering.clone()
    }

    pub fn with_system_prompt(mut self, prompt: impl Into<String>) -> Self {
        let spans = self.prefix.spans().to_vec();
        self.prefix = self.prefix.with_system_prompt(prompt, spans);
        self.prefix_control.opened_with(
            self.prefix.system_prompt().unwrap_or_default(),
            self.prefix.spans(),
        );
        self
    }

    pub fn prefix_control(&self) -> PrefixControl {
        self.prefix_control.clone()
    }

    /// What every request this agent issues opens with.
    pub fn prefix(&self) -> &Prefix {
        &self.prefix
    }

    /// Point the agent at a different model, keeping the conversation.
    pub fn set_model(&mut self, swap: ModelSwap) {
        self.warmer.stop("model changed");
        self.provider = swap.provider;
        self.model = swap.model;
        self.model.thinking = self.model.clamp_thinking(self.model.thinking);
        self.api_key = swap.api_key;
        self.context_window = swap.context_window;
        self.model_cost = Some(swap.cost.clone());

        if let Some(mut budget) = self.active_budget() {
            budget.cost = swap.cost;
        }
        self.refresh_default_summarizer();
        self.tell_selection(SelectionChange::Model {
            model: self.model.clone(),
            name: swap.name,
            context_window: self.context_window,
            source: swap.source,
        });
    }

    fn tell_selection(&self, change: SelectionChange) {
        if let Some(watch) = &self.selection_watch {
            let _ = watch.send(change);
        }
    }

    fn refresh_default_summarizer(&mut self) {
        if !self.custom_summarizer {
            self.summarizer = self.provider_summarizer();
        }
    }

    fn provider_summarizer(&self) -> Arc<dyn Summarizer> {
        let mut summarizer = ProviderSummarizer::new(
            self.provider.clone(),
            self.model.clone(),
            self.api_key.clone(),
        )
        .for_conversation(self.cache_key.clone())
        .with_context_window(self.context_window);
        if let Some(cost) = &self.model_cost {
            summarizer = summarizer.with_pricing(cost.clone());
        }
        Arc::new(summarizer)
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The provider client serving the current model.
    pub fn provider_name(&self) -> &str {
        self.provider.name()
    }

    /// The current model's compaction limit.
    pub fn context_window(&self) -> usize {
        self.context_window
    }

    /// The rates captured when the current model was selected.
    pub fn model_cost(&self) -> Option<&ModelCost> {
        self.model_cost.as_ref()
    }

    /// Reason this hard from the next turn on, or as near to it as the model offers.
    pub fn set_thinking(&mut self, level: ThinkingLevel) {
        self.model.thinking = self.model.clamp_thinking(level);
        self.tell_selection(SelectionChange::Thinking {
            level: self.model.thinking,
        });
    }

    /// The model's context window in tokens, which decides when compaction fires.
    pub fn with_context_window(mut self, tokens: usize) -> Self {
        self.context_window = tokens;
        self.refresh_default_summarizer();
        self
    }

    /// Record the rates selected with the model so ledger entries keep their original price.
    pub fn with_model_cost(mut self, cost: ModelCost) -> Self {
        self.model_cost = Some(cost.clone());
        if let Some(mut budget) = self.active_budget() {
            budget.cost = cost;
        }
        self.refresh_default_summarizer();
        self
    }

    /// Compaction budgets in tokens, ordinary and per model, in place of the policy's fractions.
    pub fn with_compaction_budgets(mut self, budgets: CompactionBudgets) -> Self {
        self.compaction_budgets = budgets;
        self
    }

    /// When to keep a prompt cache from expiring between requests.
    pub fn with_cache_warming(mut self, warming: CacheWarming) -> Self {
        self.warmer.set_mode(warming.mode);
        self.cache_warming = warming;
        self
    }

    /// A handle onto what the cache warmer is doing.
    pub fn cache_warming_watch(&self) -> WarmingWatch {
        self.warmer.watch()
    }

    /// How large an image each model may be sent.
    pub fn with_image_limits(mut self, limits: ImageLimitTable) -> Self {
        self.image_limits = limits;
        self
    }

    /// The `provider/model` the run is using now, which per-model settings are keyed by.
    fn qualified_model(&self) -> String {
        format!("{}/{}", self.model.provider, self.model.id)
    }

    /// The compaction policy in force for the current model.
    fn compaction_for_model(&self, config: CompactionConfig) -> CompactionConfig {
        config.with_budget(self.compaction_budgets.for_model(&self.qualified_model()))
    }

    /// A message from outside the model with its images fitted to the current model's limits.
    pub(crate) async fn fitted(&self, message: Message) -> Message {
        let limits = self.image_limits.for_model(&self.qualified_model());
        micro_tools::images::fit_message(message, limits).await
    }

    pub fn with_compaction(mut self, config: CompactionConfig) -> Self {
        self.compaction = Some(config);
        self
    }

    /// Let the conversation grow unchecked, for a caller that manages the window itself.
    pub fn without_compaction(mut self) -> Self {
        self.compaction = None;
        self
    }

    /// Turn compaction on or off while the agent is running.
    pub fn set_auto_compaction(&mut self, enabled: bool) {
        self.compaction = match enabled {
            true => Some(self.compaction.unwrap_or_default()),
            false => None,
        };
    }

    /// Summarize with something other than the model the agent is running, which is how a caller
    /// routes summaries to a cheaper model.
    pub fn with_summarizer(mut self, summarizer: Arc<dyn Summarizer>) -> Self {
        self.summarizer = summarizer;
        self.custom_summarizer = true;
        self
    }

    /// Send every finalized message to `recorder` as it is produced.
    pub fn with_recorder(mut self, recorder: UnboundedSender<Record>) -> Self {
        self.recorder = Some(recorder);
        self
    }

    /// Stop this session once it has spent what `budget` allows.
    pub fn with_budget(mut self, budget: Budget) -> Self {
        if self.model_cost.is_none() {
            self.model_cost = Some(budget.cost.clone());
            self.refresh_default_summarizer();
        }
        self.budget = Some(Arc::new(std::sync::Mutex::new(budget)));
        self
    }

    /// Name the conversation, so a provider that caches a prompt can recognise it again.
    pub fn with_cache_key(mut self, key: impl Into<String>) -> Self {
        self.cache_key = Some(key.into());
        self.refresh_default_summarizer();
        self
    }

    pub fn with_prefix_spans(mut self, spans: Vec<PrefixSpan>) -> Self {
        self.prefix = Prefix::new(
            self.prefix.system_prompt().map(str::to_string),
            self.prefix.tools().to_vec(),
            spans,
        );
        self.prefix_control.opened_with(
            self.prefix.system_prompt().unwrap_or_default(),
            self.prefix.spans(),
        );
        self
    }

    pub fn with_offered_tools(
        mut self,
        offered: Arc<std::sync::RwLock<Option<Vec<String>>>>,
    ) -> Self {
        self.offered = Some(offered);
        self
    }

    /// Also call tools that arrive while the session runs, once a search has named them.
    pub fn with_arrivals(mut self, arrivals: micro_tools::Arrivals) -> Self {
        self.arrivals = Some(arrivals);
        self
    }

    /// Take tools away for good, for a run that outlived whoever provided them.
    pub fn remove_tools(&mut self, names: &[String]) {
        self.tools
            .retain(|tool| !names.contains(&tool.definition().name));
    }

    /// Keep `section` current: the system prompt says `in_system_prompt` for it, and a run that
    /// finds it reading otherwise adds the change to the conversation ahead of its prompt.
    pub fn with_live_section(
        mut self,
        section: Arc<dyn LiveSection>,
        in_system_prompt: Option<String>,
    ) -> Self {
        self.live_sections.push((section, in_system_prompt));
        self
    }

    /// The messages saying which live sections read otherwise than the conversation last said.
    fn section_updates(&self) -> Vec<Message> {
        self.live_sections
            .iter()
            .filter_map(|(section, in_system_prompt)| {
                let name = section.name();
                let said = self
                    .messages
                    .iter()
                    .rev()
                    .filter_map(|message| match message {
                        Message::User { content, .. } => {
                            micro_types::read_section_update(&text_of(content))
                        }
                        _ => None,
                    })
                    .find(|update| update.name == name)
                    .map(|update| update.body)
                    .unwrap_or_else(|| in_system_prompt.clone());
                let now = section.render();
                (now != said)
                    .then(|| Message::user(micro_types::section_update(name, now.as_deref())))
            })
            .collect()
    }

    pub fn with_hooks(mut self, hooks: Arc<dyn Hooks>) -> Self {
        self.hooks = Some(hooks);
        self
    }

    /// Send every event to `observer` as well as to whoever asked for the turn.
    pub fn with_observer(mut self, observer: UnboundedSender<AgentEvent>) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Tell `watch` the model and reasoning level each time either is set.
    pub fn with_selection_watch(mut self, watch: UnboundedSender<SelectionChange>) -> Self {
        self.selection_watch = Some(watch);
        self
    }

    /// Seed the conversation with prior history, for resuming a saved session.
    pub fn with_history(mut self, history: Vec<Message>) -> Self {
        self.set_messages(history);
        self
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Run the agent's shell tool under the same policy as model-requested shell calls.
    pub async fn execute_bash(&self, command: &str) -> Result<Vec<ContentBlock>, String> {
        let tool = self
            .tools
            .iter()
            .find(|tool| tool.definition().name == "bash")
            .cloned()
            .ok_or_else(|| "tool `bash` is not available in this run".to_string())?;
        tool.execute_content(
            &serde_json::json!({ "command": command }),
            &micro_tools::Progress::default(),
        )
        .await
    }

    /// Summarize the conversation now, whether or not it has grown enough to trigger on its own,
    /// and continue from the summary.
    pub async fn compact_now(&mut self) -> std::result::Result<Message, CompactionRefusal> {
        self.compact_now_with_instructions(None).await
    }

    pub async fn compact_now_with_instructions(
        &mut self,
        instructions: Option<&str>,
    ) -> std::result::Result<Message, CompactionRefusal> {
        let config = self.compaction_for_model(self.compaction.unwrap_or_default());
        let keep_recent_tokens = config
            .budget
            .keep_recent_tokens
            .unwrap_or(MANUAL_COMPACTION_KEEP_RECENT_TOKENS);
        let compactor = Compactor::new(self.summarizer.clone(), config);
        let compacted = compactor
            .compact_with_instructions(&self.messages, keep_recent_tokens, instructions)
            .await
            .map_err(|error| match error {
                micro_context::ContextError::NothingToCompact => CompactionRefusal::TooSmall,
                error => CompactionRefusal::Failed(error.to_string()),
            })?;

        let summary = compacted.messages[0].clone();
        self.record_compaction(&compacted);
        self.charge_with(
            compacted.cost.usage,
            compacted.cost.charged,
            compacted.cost.pricing.as_ref(),
        );
        self.warmer.stop("conversation compacted");
        self.messages = compacted.messages;
        Ok(summary)
    }

    /// Put the agent in a different conversation.
    pub fn set_messages(&mut self, messages: Vec<Message>) {
        self.warmer.stop("conversation replaced");
        self.messages = messages;

        self.repairs = answer_abandoned_calls(&mut self.messages);
    }

    /// Put a message into the conversation without asking the model anything.
    pub fn record(&mut self, message: Message) {
        if let Some(recorder) = &self.recorder {
            let _ = recorder.send(Record::Message(message.clone()));
        }
        self.messages.push(message);
    }

    /// Add what the user queued for after the run to the conversation, saying whether there was
    /// anything.
    async fn commit_follow_ups(&mut self, events: &Fan<'_>, produced: &mut Vec<Message>) -> bool {
        let queued = self.steering.take_follow_up();
        if queued.is_empty() {
            return false;
        }
        for said in queued {
            let said = self.fitted(said).await;
            events.send(AgentEvent::MessageStart {
                message: said.clone(),
            });
            events.send(AgentEvent::MessageEnd {
                message: said.clone(),
            });
            self.commit(said, produced);
        }
        true
    }

    /// Both places an event goes, as one thing to send to.
    pub(crate) fn fan<'a>(&self, events: &'a UnboundedSender<AgentEvent>) -> Fan<'a> {
        Fan {
            primary: events,
            observer: self.observer.clone(),
        }
    }

    /// Record client metadata in the same order as the messages it describes.
    pub fn record_custom(&self, kind: &str, data: Value) {
        if let Some(recorder) = &self.recorder {
            let _ = recorder.send(Record::Custom {
                kind: kind.to_owned(),
                data,
            });
        }
    }

    /// Capture the reason and estimated context size before compacting.
    pub fn compaction_activity(&self, reason: CompactionReason) -> CompactionActivity {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        CompactionActivity {
            id: format!("{}-{id}", micro_types::now_ms()),
            reason,
            tokens_before: micro_context::estimate_context_tokens(&self.messages),
            status: CompactionStatus::Running,
        }
    }

    /// Persist the progress of a compaction alongside its message boundary.
    pub fn record_compaction_activity(&self, activity: &CompactionActivity) {
        if let Ok(data) = serde_json::to_value(activity) {
            self.record_custom(CompactionActivity::RECORD, data);
        }
    }

    /// Record the summary and the conversation boundary it replaces.
    fn record_compaction(&self, compacted: &Compacted) {
        let Some(recorder) = &self.recorder else {
            return;
        };
        let Some(summary) = compacted
            .messages
            .first()
            .and_then(micro_context::summary_text)
        else {
            return;
        };
        let _ = recorder.send(Record::Compacted {
            summary: summary.to_string(),
            kept: compacted.messages.len().saturating_sub(1),
            cost: compacted.cost.clone(),
        });
    }

    /// Take up whatever was asked of the prefix while the last turn ran.
    fn settle_prefix(&mut self) {
        if let Some((prompt, spans, reason)) = self.prefix_control.take() {
            let asked = self.prefix.with_system_prompt(prompt, spans);
            self.adopt_prefix(asked, &reason);
            self.overridden = false;
        }
        if let Some((prompt, spans, reason)) = self.prefix_control.take_override() {
            let asked = self.prefix.with_system_prompt(prompt, spans);
            self.adopt_prefix(asked, &reason);
            self.overridden = true;
        }

        let offered = self.tool_definitions();
        if offered != self.prefix.tools() {
            let narrowed = self.prefix.with_tools(offered);
            self.adopt_prefix(narrowed, "tools");
        }
    }

    /// Run on this prefix from now on, recording that the cacheable head moved.
    fn adopt_prefix(&mut self, prefix: Prefix, reason: &str) {
        let from_hash = self.prefix.hash().to_string();
        let moved = prefix.hash() != from_hash;
        self.prefix = prefix;
        if moved && self.turn > 0 {
            self.record_event(LedgerEvent::PrefixChanged {
                reason: reason.to_string(),
                from_hash,
                to_hash: self.prefix.hash().to_string(),
            });
        }
    }

    /// Record a fact about the run that refers to nothing outside itself.
    pub(crate) fn record_event(&self, event: LedgerEvent) {
        if let Some(recorder) = &self.recorder {
            let _ = recorder.send(Record::Event {
                event,
                blobs: Vec::new(),
            });
        }
    }

    /// Count a dollar charge directly against the session's budget.
    pub(crate) fn charge_dollars(&self, dollars: f64) {
        if let Some(mut budget) = self.active_budget() {
            budget.spent += dollars;
        }
    }

    /// Count a request against the budget: what the provider said it charged, or what the
    /// explicit pricing (or selected model's rates) make of its usage when it said nothing.
    fn charge_with(&self, usage: Usage, charged: Option<f64>, pricing: Option<&ModelPricing>) {
        let Some(mut budget) = self.active_budget() else {
            return;
        };
        budget.spent += match charged {
            Some(charged) => charged,
            None => match pricing {
                Some(pricing) => pricing.price(usage).total(),
                None => budget.cost.price(usage).total(),
            },
        };
    }

    pub(crate) fn active_budget(&self) -> Option<std::sync::MutexGuard<'_, Budget>> {
        self.budget
            .as_ref()
            .map(|budget| budget.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The ceiling and what has been spent against it, once the spending has reached it.
    fn budget_reached(&self) -> Option<(f64, f64)> {
        let budget = self.active_budget().filter(|budget| budget.reached())?;
        let reached = (budget.limit, budget.spent);
        self.record_event(LedgerEvent::BudgetStop {
            limit: reached.0,
            spent: reached.1,
        });
        Some(reached)
    }

    /// Say why the run stopped, in the shape a turn that failed is already said in.
    fn say_stopped(
        &mut self,
        events: &Fan<'_>,
        produced: &mut Vec<Message>,
        limit: f64,
        spent: f64,
    ) {
        let message = Message::Assistant(self.empty_assistant(
            StopReason::Error,
            Some(format!(
                "Stopped: this session has spent ${spent:.4} of its ${limit:.4} budget. Raise \
                 the budget to carry on, or set it to 0 to run without a ceiling."
            )),
        ));
        events.send(AgentEvent::MessageStart {
            message: message.clone(),
        });
        events.send(AgentEvent::MessageEnd {
            message: message.clone(),
        });
        self.commit(message, produced);
    }

    fn record_request(&mut self, context: &Context, attempt: u32, payload: &serde_json::Value) {
        if self.recorder.is_none() {
            return;
        }

        let tools = serde_json::to_vec(&context.tools).unwrap_or_default();
        let described = serde_json::to_vec(&self.model).unwrap_or_default();
        let body = serde_json::to_vec(payload).unwrap_or_default();

        let sent = Prefix::new(
            context.system_prompt.clone(),
            context.tools.clone(),
            self.prefix.spans().to_vec(),
        );

        let mut blobs = Vec::new();
        let system_prompt_blob = context
            .system_prompt
            .as_ref()
            .map(|prompt| self.blob(&mut blobs, prompt.as_bytes()));
        let tools_blob = self.blob(&mut blobs, &tools);
        let model_blob = self.blob(&mut blobs, &described);
        let request_body_blob = Some(self.blob(&mut blobs, &body));

        let event = LedgerEvent::TurnRequest {
            turn: self.turn,
            provider: self.model.provider.clone(),
            model: self.model.id.clone(),
            pricing: self.model_cost.clone(),
            prefix_hash: sent.hash().to_string(),
            request_hash: content_hash(&body),
            request_body_blob,
            system_prompt_blob,
            tools_blob,
            model_blob,
            prefix_spans: sent.spans().to_vec(),
            message_entry_ids: Vec::new(),
            attempt,
        };
        if let Some(recorder) = &self.recorder {
            let _ = recorder.send(Record::Event { event, blobs });
        }
    }

    /// Name a piece of content by the hash of its bytes, carrying the content itself along the
    /// first time that name is used.
    fn blob(&mut self, carried: &mut Vec<(String, Vec<u8>)>, content: &[u8]) -> String {
        let hash = content_hash(content);
        if self.stored_blobs.insert(hash.clone()) {
            carried.push((hash.clone(), content.to_vec()));
        }
        hash
    }

    fn announce(&self, messages: Vec<Message>, events: &Fan<'_>, produced: &mut Vec<Message>) {
        for message in messages {
            if let Some(recorder) = &self.recorder {
                let _ = recorder.send(Record::Message(message.clone()));
            }
            events.send(AgentEvent::MessageStart {
                message: message.clone(),
            });
            events.send(AgentEvent::MessageEnd {
                message: message.clone(),
            });
            produced.push(message);
        }
    }

    fn commit(&mut self, message: Message, produced: &mut Vec<Message>) {
        if let Some(recorder) = &self.recorder {
            let _ = recorder.send(Record::Message(message.clone()));
        }
        self.messages.push(message.clone());
        produced.push(message);
    }

    /// Run one exchange to completion.
    pub async fn run(
        &mut self,
        prompt: Message,
        events: &UnboundedSender<AgentEvent>,
    ) -> Vec<Message> {
        let events = &self.fan(events);
        let mut settle = SettleGuard::armed(events.clone_for_updates());
        let mut produced = Vec::new();
        self.run_turns(prompt, events, &mut produced, true).await;

        events.send(AgentEvent::AgentEnd {
            messages: produced.clone(),
        });
        events.send(AgentEvent::AgentSettled);
        settle.disarm();
        produced
    }

    /// Execute turns for `prompt`, optionally emitting [`AgentEvent::AgentStart`] when opening a
    /// new agent cycle. Used by both [`Self::run`] and delegated child sessions so follow-up
    /// prompts in a delegated session stay inside a single `AgentStart`/`AgentEnd` cycle.
    pub(crate) async fn run_turns(
        &mut self,
        prompt: Message,
        events: &Fan<'_>,
        produced: &mut Vec<Message>,
        emit_start: bool,
    ) {
        // A prompt overridden for one run does not outlive it.
        if self.overridden {
            let (prompt, spans) = self.prefix_control.settled();
            let restored = self.prefix.with_system_prompt(prompt, spans);
            self.adopt_prefix(restored, "override ended");
            self.overridden = false;
        }

        let _running = self.warmer.run_started();
        let prompt = match &self.hooks {
            Some(hooks) => hooks.before_agent_start(&prompt).await.unwrap_or(prompt),
            None => prompt,
        };
        let prompt = self.fitted(prompt).await;

        let installed = std::mem::take(&mut self.repairs);
        self.announce(installed, events, produced);

        if ends_unanswered(&self.messages) {
            let repairs = answer_abandoned_calls(&mut self.messages);
            self.announce(repairs, events, produced);
        }

        if emit_start {
            events.send(AgentEvent::AgentStart);
        }
        for update in self.section_updates() {
            events.send(AgentEvent::MessageStart {
                message: update.clone(),
            });
            events.send(AgentEvent::MessageEnd {
                message: update.clone(),
            });
            self.commit(update, produced);
        }
        events.send(AgentEvent::MessageStart {
            message: prompt.clone(),
        });
        events.send(AgentEvent::MessageEnd {
            message: prompt.clone(),
        });
        self.commit(prompt, produced);

        let mut turns_in_run: usize = 0;
        loop {
            for said in self.steering.take_steering() {
                let said = self.fitted(said).await;
                events.send(AgentEvent::MessageStart {
                    message: said.clone(),
                });
                events.send(AgentEvent::MessageEnd {
                    message: said.clone(),
                });
                self.commit(said, produced);
            }

            events.send(AgentEvent::TurnStart);

            if turns_in_run > 0 {
                if let Some((limit, spent)) = self.budget_reached() {
                    self.say_stopped(events, produced, limit, spent);
                    events.send(AgentEvent::TurnEnd {
                        messages: produced.clone(),
                    });
                    break;
                }
            }
            turns_in_run += 1;

            self.settle_prefix();
            if let Err(error) = self.compact_if_needed(events).await {
                let message = Message::Assistant(self.empty_assistant(
                    StopReason::Error,
                    Some(format!("Automatic compaction failed: {error}")),
                ));
                events.send(AgentEvent::MessageStart {
                    message: message.clone(),
                });
                events.send(AgentEvent::MessageEnd {
                    message: message.clone(),
                });
                self.commit(message, produced);
                events.send(AgentEvent::TurnEnd {
                    messages: produced.clone(),
                });
                break;
            }

            let assistant = self.stream_once(events).await;
            if let Some(hooks) = &self.hooks {
                hooks.after_response(&assistant).await;
            }
            self.commit(Message::Assistant(assistant.clone()), produced);

            if matches!(
                assistant.stop_reason,
                StopReason::Error | StopReason::Aborted
            ) {
                events.send(AgentEvent::TurnEnd {
                    messages: produced.clone(),
                });
                break;
            }

            if let Some((limit, spent)) = self.budget_reached() {
                self.say_stopped(events, produced, limit, spent);
                events.send(AgentEvent::TurnEnd {
                    messages: produced.clone(),
                });
                break;
            }

            let calls: Vec<(String, String, serde_json::Value)> = assistant
                .tool_calls()
                .into_iter()
                .map(|(id, name, arguments)| (id.to_string(), name.to_string(), arguments.clone()))
                .collect();

            if calls.is_empty() {
                events.send(AgentEvent::TurnEnd {
                    messages: produced.clone(),
                });

                if !self.commit_follow_ups(events, produced).await {
                    break;
                }
                continue;
            }

            let truncated = assistant.stop_reason == StopReason::Length;

            let sequential = calls.iter().any(|(_, name, _)| {
                self.find_tool(name).is_some_and(|tool| {
                    tool.execution_mode() == Some(ToolExecutionMode::Sequential)
                })
            });

            let mut prepared = Vec::with_capacity(calls.len());
            let mut terminating = !truncated;
            for (id, name, arguments) in calls {
                let mut arguments = arguments;
                let mut settled = None;
                let mut runnable = None;
                let mut declined = None;
                if truncated {
                    settled = Some((
                        format!(
                            "Tool call \"{name}\" was not executed: the response hit the output \
                             token limit, so its arguments may be truncated. Re-issue the call \
                             with complete arguments."
                        ),
                        true,
                    ));
                } else {
                    match self.evaluate_tool_decision(&id, &name, &arguments).await {
                        EvaluatedDecision::Denied { reason, terminate } => {
                            terminating &= terminate;
                            declined = Some(reason.clone());
                            settled = Some((reason, true));
                        }
                        EvaluatedDecision::Allowed { rewritten } => {
                            terminating = false;
                            if let Some(replacement) = rewritten {
                                arguments = replacement;
                            }
                            match self.resolve_tool(&name).await {
                                Some(tool) => runnable = Some(tool),
                                None => settled = Some((format!("tool not found: {name}"), true)),
                            }
                        }
                    }
                }

                events.send(AgentEvent::ToolStart {
                    id: id.clone(),
                    name: name.clone(),
                    arguments: arguments.clone(),
                });

                if let Some(reason) = declined {
                    self.decline_tool(
                        ToolDecline {
                            id: id.clone(),
                            parent_id: None,
                            reason,
                        },
                        events,
                    );
                }
                prepared.push((id, name, arguments, settled, runnable));
            }

            if sequential {
                for (id, name, arguments, settled, runnable) in prepared {
                    let result = self
                        .finish_call(id, name, arguments, settled, runnable, events)
                        .await;
                    events.send(AgentEvent::MessageStart {
                        message: result.clone(),
                    });
                    events.send(AgentEvent::MessageEnd {
                        message: result.clone(),
                    });
                    self.commit(result, produced);
                }
            } else {
                let agent = &*self;
                let ran = futures::future::join_all(prepared.into_iter().map(
                    |(id, name, arguments, settled, runnable)| {
                        agent.finish_call(id, name, arguments, settled, runnable, events)
                    },
                ))
                .await;

                for result in ran {
                    events.send(AgentEvent::MessageStart {
                        message: result.clone(),
                    });
                    events.send(AgentEvent::MessageEnd {
                        message: result.clone(),
                    });
                    self.commit(result, produced);
                }
            }

            if let Some((limit, spent)) = self.budget_reached() {
                self.say_stopped(events, produced, limit, spent);
                events.send(AgentEvent::TurnEnd {
                    messages: produced.clone(),
                });
                break;
            }

            events.send(AgentEvent::TurnEnd {
                messages: produced.clone(),
            });

            if terminating && !self.commit_follow_ups(events, produced).await {
                break;
            }
        }
    }

    /// Replace the older part of the conversation with a summary once it approaches the context
    /// window.
    async fn compact_if_needed(&mut self, events: &Fan<'_>) -> std::result::Result<(), String> {
        let Some(config) = self.compaction else {
            return Ok(());
        };
        let config = self.compaction_for_model(config);

        let compactor = Compactor::new(self.summarizer.clone(), config);
        let keep = config.keep_recent_tokens(self.context_window);
        if !compactor.should_compact(&self.messages, self.context_window)
            || micro_context::find_cut(&self.messages, keep) == 0
        {
            return Ok(());
        }
        let mut activity = self.compaction_activity(CompactionReason::Automatic);
        self.record_compaction_activity(&activity);
        events.send(AgentEvent::Compaction {
            activity: activity.clone(),
        });
        let compacted = match compactor
            .compact_with_keep_recent_tokens(&self.messages, keep)
            .await
        {
            Ok(compacted) => compacted,
            Err(error) => {
                let error = error.to_string();
                activity.status = CompactionStatus::Failed {
                    error: error.clone(),
                };
                self.record_compaction_activity(&activity);
                events.send(AgentEvent::Compaction { activity });
                return Err(error);
            }
        };

        let summary = compacted.messages[0].clone();
        self.record_compaction(&compacted);
        activity.status = CompactionStatus::Completed {
            summary: compacted.summary.trim().to_owned(),
            tokens_after: compacted.tokens_after,
        };
        self.record_compaction_activity(&activity);
        events.send(AgentEvent::Compaction { activity });
        self.charge_with(
            compacted.cost.usage,
            compacted.cost.charged,
            compacted.cost.pricing.as_ref(),
        );
        self.warmer.stop("conversation compacted");
        self.messages = compacted.messages;

        events.send(AgentEvent::MessageStart {
            message: summary.clone(),
        });
        events.send(AgentEvent::MessageEnd { message: summary });
        Ok(())
    }

    /// Issue one model request, forwarding stream events and retrying transient failures that
    /// happen before any content is shown.
    async fn stream_once(&mut self, events: &Fan<'_>) -> AssistantMessage {
        self.warmer.stop("a request is in flight");
        let context = self
            .prefix
            .ahead_of(self.messages.clone(), self.cache_key.clone());

        let context = match &self.hooks {
            Some(hooks) => hooks.before_request(context).await,
            None => context,
        };

        self.turn += 1;
        let turn = self.turn;

        let mut model = self.model.clone();
        model.max_tokens =
            micro_context::output_budget(&context, self.context_window, model.max_tokens);

        let mut attempt = 0;
        let mut retry = ProviderRetry::new(events, self.recorder.clone());

        events.send(AgentEvent::MessageStart {
            message: Message::Assistant(self.empty_assistant(StopReason::Stop, None)),
        });

        loop {
            attempt += 1;
            retry.start();

            // A request with nothing to authenticate it is not worth sending: the provider can only
            // answer that the header is malformed, which says nothing about the credential that is
            // missing behind it.
            let prepared = match self.api_key.current().await {
                Ok(api_key) => self
                    .provider
                    .request_payload(&model, &context, &api_key)
                    .map(|payload| (api_key, payload)),
                Err(error) => Err(error),
            };
            let (api_key, payload) = match prepared {
                Ok(prepared) => prepared,
                Err(error) => {
                    self.record_event(LedgerEvent::RequestAttemptFailed {
                        turn,
                        attempt,
                        error: error.clone(),
                        usage_unknown: false,
                    });
                    let message = self.empty_assistant(StopReason::Error, Some(error));
                    retry.fail(attempt);
                    events.send(AgentEvent::MessageEnd {
                        message: Message::Assistant(message.clone()),
                    });
                    return message;
                }
            };

            self.record_request(&context, attempt, &payload);
            let mut stream =
                self.provider
                    .stream_prepared(model.clone(), context.clone(), api_key, payload);

            let mut emitted_content = false;
            let mut partial = PartialResponse::default();
            let mut outcome: Option<Result<AssistantMessage, String>> = None;

            while let Some(event) = stream.recv().await {
                match event {
                    StreamEvent::Done { message } => {
                        outcome = Some(Ok(message));
                        break;
                    }
                    StreamEvent::Error { message } => {
                        outcome = Some(Err(message));
                        break;
                    }
                    other => {
                        partial.apply(&other);
                        if matches!(
                            other,
                            StreamEvent::TextDelta { .. } | StreamEvent::ThinkingDelta { .. }
                        ) {
                            emitted_content = true;
                        }
                        events.send(AgentEvent::MessageDelta { event: other });
                    }
                }
            }

            let result = outcome
                .unwrap_or_else(|| Err("provider closed the stream without a result".to_string()));

            match result {
                Ok(message) => {
                    self.record_event(LedgerEvent::TurnUsage {
                        charged: message.charged,
                        turn,
                        usage: message.usage,
                        stop_reason: message.stop_reason,
                        provider: message.provider.clone(),
                        model: message.model.clone(),
                    });
                    self.charge_with(message.usage, message.charged, None);
                    self.keep_warm(&context, turn, message.usage);
                    match message.stop_reason {
                        StopReason::Error => retry.fail(attempt),
                        StopReason::Aborted => retry.finish(ProviderRetryStatus::Stopped),
                        _ => retry.finish(ProviderRetryStatus::Recovered),
                    }
                    events.send(AgentEvent::MessageEnd {
                        message: Message::Assistant(message.clone()),
                    });
                    return message;
                }
                Err(error) => {
                    self.record_event(LedgerEvent::RequestAttemptFailed {
                        turn,
                        attempt,
                        error: error.clone(),
                        usage_unknown: true,
                    });
                    let info = micro_provider::classify_error(&error);
                    if !emitted_content && attempt < MAX_ATTEMPTS {
                        if let Some(limit) = affordable_limit_for(model.max_tokens, &info) {
                            model.max_tokens = limit;
                            events.send(AgentEvent::Retry {
                                attempt,
                                max_attempts: MAX_ATTEMPTS,
                                delay_ms: 0,
                                adjustment: Some(format!(
                                    "{} credits cannot cover the output asked for; asking for at \
                                     most {limit} tokens",
                                    model.provider
                                )),
                            });
                            retry.schedule(
                                attempt + 1,
                                0,
                                ProviderRetryReason::OutputBudget { max_tokens: limit },
                            );
                            continue;
                        }
                    }

                    let retry_delay = if !emitted_content && attempt < MAX_ATTEMPTS {
                        retryable_status(&info).and_then(|status| {
                            retry_delay_ms(attempt, &info).map(|delay_ms| (status, delay_ms))
                        })
                    } else {
                        None
                    };
                    if let Some((status, delay_ms)) = retry_delay {
                        events.send(AgentEvent::Retry {
                            attempt,
                            max_attempts: MAX_ATTEMPTS,
                            delay_ms,
                            adjustment: None,
                        });
                        retry.schedule(attempt + 1, delay_ms, ProviderRetryReason::Http { status });
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        continue;
                    }

                    let mut message = self.empty_assistant(StopReason::Error, Some(error));
                    message.content = partial.blocks();
                    retry.fail(attempt);
                    events.send(AgentEvent::MessageEnd {
                        message: Message::Assistant(message.clone()),
                    });
                    return message;
                }
            }
        }
    }

    /// Keep the cache entry the request just answered warm until the next one is sent.
    fn keep_warm(&mut self, context: &Context, turn: u64, usage: Usage) {
        let Some(cost) = self.model_cost.clone() else {
            return;
        };
        self.warmer.start(
            &self.cache_warming,
            warming::WarmRequest {
                provider: Arc::clone(&self.provider),
                model: self.model.clone(),
                context: context.clone(),
                api_key: self.api_key.clone(),
                turn,
                usage,
                cost,
                recorder: self.recorder.clone(),
                hooks: self.hooks.clone(),
            },
        );
    }

    fn empty_assistant(&self, stop_reason: StopReason, error: Option<String>) -> AssistantMessage {
        AssistantMessage {
            charged: None,
            content: Vec::new(),
            provider: self.model.provider.clone(),
            model: self.model.id.clone(),
            usage: Usage::default(),
            stop_reason,
            error,
            timestamp: now_ms(),
        }
    }
}

#[cfg(test)]
mod tests;
