//! Ledger parsing, pricing math, and activity timestamp models for session billing.

use micro_models::Catalog;
use micro_models::ModelCost;
use micro_models::ModelPricingExt;
use micro_models::RequestCost;
use micro_session::SessionStore;
use micro_types::ContentBlock;
use micro_types::EventSource;
use micro_types::LedgerEvent;
use micro_types::Message;
use micro_types::ModelPricing;
use micro_types::ToolDefinition;
use micro_types::Usage;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Bill {
    pub session_id: String,
    /// Every turn that the provider reported a price for, in the order they were issued.
    pub turns: Vec<TurnBill>,
    /// What summarizing the conversation cost, each time it was summarized.
    pub compactions: Vec<CompactionBill>,
    /// What extensions and scripts spent on image and classifier models.
    pub model_calls: Vec<ModelCallBill>,
    /// What tools said they spent on models themselves, as they priced it.
    pub tool_costs: Vec<ToolCostBill>,
    /// Models the catalog carries no price for, so their turns are billed at nothing.
    pub unpriced: Vec<String>,

    pub unmetered: Vec<String>,
    /// Every turn, every compaction and every model call, added up.
    pub total: f64,
    /// Spend on turns whose recorded message path is an ancestor of the current head.
    pub current_branch_total: f64,
    /// Attempts that returned no usage and therefore have unknown cost.
    pub unknown_attempts: Vec<UnknownAttempt>,
    /// Whether this was read from the ledger.
    pub from_ledger: bool,
}

/// Timestamps (milliseconds since epoch) for each billed activity, in the same order as
/// [`Bill`]'s corresponding vectors, so downstream consumers do not need to re-read `.jsonl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BillActivity {
    /// `TurnUsage` and `CacheWarm` event timestamps, matching `Bill::turns` when `from_ledger`.
    pub turns: Vec<i64>,
    /// Compaction event timestamps, matching `Bill::compactions`.
    pub compactions: Vec<i64>,
    /// Model call event timestamps, matching `Bill::model_calls`.
    pub model_calls: Vec<i64>,
    /// Tool cost event timestamps, matching `Bill::tool_costs`.
    pub tool_costs: Vec<i64>,
    /// Assistant message timestamps for pre-ledger sessions (`!from_ledger`).
    pub answers: Vec<i64>,
}

/// A session's [`Bill`] together with the timestamps of each billed activity.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailedBill {
    pub bill: Bill,
    pub activity: BillActivity,
}

/// One turn, priced, and where its money went.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnBill {
    pub turn: u64,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    /// What the provider billed, priced against the model's rates.
    pub cost: RequestCost,
    /// Whether this turn is on the branch at the session's current head.
    pub on_current_branch: bool,
    /// What each source contributed to that, adding up to [`RequestCost::total`].
    pub lines: Vec<BillLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownAttempt {
    pub turn: u64,
    pub attempt: u32,
    pub error: String,
}

impl TurnBill {
    /// Whether this turn recorded enough to say where its money went.
    pub fn itemized(&self) -> bool {
        !self.lines.is_empty()
    }

    /// What this turn cost in total.
    pub fn total(&self) -> f64 {
        self.cost.total()
    }
}

/// One source's share of one turn.
#[derive(Debug, Clone, PartialEq)]
pub struct BillLine {
    pub source: EventSource,
    pub side: Side,

    pub bytes: u64,
    pub amount: f64,
}

/// Which half of a request a line was billed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// What the model read: the prompt, the tool definitions, the conversation.
    Prompt,
    /// What the model wrote.
    Answer,
}

/// What one request to an image or classifier model cost.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelCallBill {
    /// `generate_images` or `classify`.
    pub operation: String,
    /// The extension or tool that made the request.
    pub requested_by: String,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    pub cost: RequestCost,
}

/// What one tool call said it spent on models, its nested calls included.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCostBill {
    pub tool_call_id: String,
    pub tool: String,
    pub usage: Usage,
    /// US dollars.
    pub cost: f64,
}

/// What one summary cost.
#[derive(Debug, Clone, PartialEq)]
pub struct CompactionBill {
    /// The turn the conversation had reached when it was summarized.
    pub after_turn: u64,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    pub cost: RequestCost,
    pub on_current_branch: bool,
    pricing: Option<ModelPricing>,
    /// What the provider said it charged, when it said.
    charged: Option<f64>,
}

/// What a session cost, read out of its ledger and priced against the catalog.
pub async fn bill(
    store: &SessionStore,
    catalog: &Catalog,
    session_id: &str,
) -> Result<Bill, String> {
    bill_with_activity(store, catalog, session_id)
        .await
        .map(|detailed| detailed.bill)
}

/// What a session cost together with the activity timestamps recorded in its ledger/log.
pub async fn bill_with_activity(
    store: &SessionStore,
    catalog: &Catalog,
    session_id: &str,
) -> Result<DetailedBill, String> {
    let loaded = store
        .load(session_id)
        .await
        .map_err(|error| format!("cannot read session {session_id}: {error}"))?;
    let session = &loaded.session;
    let current_path = session.tree().path_entry_ids();

    let entries: HashMap<&str, &Message> = session
        .tree()
        .entries()
        .iter()
        .map(|entry| (entry.id.as_str(), &entry.message))
        .collect();

    let mut requests: Vec<(u64, Requested)> = Vec::new();
    let mut usages: Vec<(u64, Usage, Option<f64>, String, String)> = Vec::new();
    let mut compactions: Vec<CompactionBill> = Vec::new();
    let mut model_calls: Vec<(ModelCallBill, Option<ModelPricing>)> = Vec::new();
    let mut tool_costs: Vec<ToolCostBill> = Vec::new();
    let mut unknown_attempts = Vec::new();
    let mut activity = BillActivity::default();
    let mut reached = 0;

    for recorded in session.events() {
        match &recorded.event {
            LedgerEvent::TurnRequest {
                turn,
                provider,
                model,
                pricing,
                tools_blob,
                prefix_spans,
                message_entry_ids,
                ..
            } => {
                reached = reached.max(*turn);

                let described = Requested {
                    named: format!("{provider}/{model}"),
                    pricing: pricing.clone(),
                    tools_blob: tools_blob.clone(),
                    prefix_spans: prefix_spans
                        .iter()
                        .map(|span| (span.source.clone(), span.bytes))
                        .collect(),
                    message_entry_ids: message_entry_ids.clone(),
                };
                match requests.iter_mut().find(|(at, _)| at == turn) {
                    Some(found) => found.1 = described,
                    None => requests.push((*turn, described)),
                }
            }
            LedgerEvent::TurnUsage {
                turn,
                usage,
                charged,
                provider,
                model,
                ..
            } => {
                reached = reached.max(*turn);
                usages.push((*turn, *usage, *charged, provider.clone(), model.clone()));
                activity.turns.push(recorded.ts);
            }
            // Keeping a turn's cache warm is billed at that turn's rates, beside it.
            LedgerEvent::CacheWarm {
                turn,
                usage,
                charged,
                provider,
                model,
            } => {
                usages.push((*turn, *usage, *charged, provider.clone(), model.clone()));
                activity.turns.push(recorded.ts);
            }
            LedgerEvent::Compaction {
                cost,
                message_entry_ids,
                ..
            } if cost.usage.total_tokens() > 0 => {
                compactions.push(CompactionBill {
                    after_turn: reached,
                    provider: cost.provider.clone(),
                    model: cost.model.clone(),
                    usage: cost.usage,
                    charged: cost.charged,
                    cost: RequestCost::default(),
                    on_current_branch: message_entry_ids.len() <= current_path.len()
                        && current_path[..message_entry_ids.len()] == message_entry_ids[..],
                    pricing: cost.pricing.clone(),
                });
                activity.compactions.push(recorded.ts);
            }
            LedgerEvent::ToolCost {
                tool_call_id,
                tool,
                usage,
                cost,
            } => {
                tool_costs.push(ToolCostBill {
                    tool_call_id: tool_call_id.clone(),
                    tool: tool.clone(),
                    usage: *usage,
                    cost: *cost,
                });
                activity.tool_costs.push(recorded.ts);
            }
            LedgerEvent::ModelCall {
                operation,
                requested_by,
                provider,
                model,
                usage,
                pricing,
            } => {
                model_calls.push((
                    ModelCallBill {
                        operation: operation.clone(),
                        requested_by: requested_by.clone(),
                        provider: provider.clone(),
                        model: model.clone(),
                        usage: *usage,
                        cost: RequestCost::default(),
                    },
                    pricing.clone(),
                ));
                activity.model_calls.push(recorded.ts);
            }
            LedgerEvent::RequestAttemptFailed {
                turn,
                attempt,
                error,
                usage_unknown: true,
            } => unknown_attempts.push(UnknownAttempt {
                turn: *turn,
                attempt: *attempt,
                error: error.clone(),
            }),
            _ => {}
        }
    }

    let from_ledger = !requests.is_empty();
    let mut noted = Noted::default();
    let mut tools: HashMap<String, Vec<(EventSource, u64)>> = HashMap::new();
    let mut turns: Vec<TurnBill> = Vec::new();

    // What a provider said it charged is the cost; the rates only spread it over what was billed,
    // and price a request the provider said nothing about.
    for (turn, usage, charged, provider, model) in usages {
        let requested = requests.iter().find(|(at, _)| *at == turn);
        // The recorded rates are those of the model the request named. When another model
        // answered, as when a virtual model routed the request, that model's own rates apply.
        let answered = format!("{provider}/{model}");
        let recorded = requested
            .filter(|(_, requested)| requested.named == answered)
            .and_then(|(_, requested)| requested.pricing.as_ref());
        let cost = match (recorded, charged) {
            (Some(pricing), _) => {
                if pricing.is_free() && charged.is_none() {
                    Noted::name(&mut noted.unmetered, &provider, &model);
                }
                pricing.price(usage)
            }
            (None, None) => rates(catalog, &provider, &model, &mut noted).price(usage),
            // A charge the provider reported leaves nothing unpriced to note.
            (None, Some(_)) => {
                rates(catalog, &provider, &model, &mut Noted::default()).price(usage)
            }
        }
        .charged(charged);
        let lines = match requested {
            Some((_, requested)) => {
                let defined = match tools.get(&requested.tools_blob) {
                    Some(known) => known.clone(),
                    None => {
                        let read = tool_weights(store, session_id, &requested.tools_blob).await;
                        tools.insert(requested.tools_blob.clone(), read.clone());
                        read
                    }
                };
                itemize(&cost, requested, &defined, &entries)
            }
            None => Vec::new(),
        };
        let on_current_branch = match requested {
            Some((_, requested)) => {
                requested.message_entry_ids.len() <= current_path.len()
                    && current_path[..requested.message_entry_ids.len()]
                        == requested.message_entry_ids[..]
            }
            None => true,
        };
        turns.push(TurnBill {
            turn,
            provider,
            model,
            usage,
            cost,
            on_current_branch,
            lines,
        });
    }

    if !from_ledger && turns.is_empty() {
        for (index, entry) in session.tree().entries().iter().enumerate() {
            let Message::Assistant(assistant) = &entry.message else {
                continue;
            };
            if assistant.usage.total_tokens() == 0 {
                continue;
            }
            let priced = rates(catalog, &assistant.provider, &assistant.model, &mut noted);
            turns.push(TurnBill {
                turn: index as u64 + 1,
                provider: assistant.provider.clone(),
                model: assistant.model.clone(),
                usage: assistant.usage,
                cost: priced.price(assistant.usage),
                on_current_branch: true,
                lines: Vec::new(),
            });
            activity.answers.push(entry.timestamp);
        }
    }

    for summarized in &mut compactions {
        summarized.cost = match (summarized.pricing.as_ref(), summarized.charged) {
            (Some(pricing), charged) => {
                if pricing.is_free() && charged.is_none() {
                    Noted::name(
                        &mut noted.unmetered,
                        &summarized.provider,
                        &summarized.model,
                    );
                }
                pricing.price(summarized.usage)
            }
            (None, None) => rates(catalog, &summarized.provider, &summarized.model, &mut noted)
                .price(summarized.usage),
            (None, Some(_)) => rates(
                catalog,
                &summarized.provider,
                &summarized.model,
                &mut Noted::default(),
            )
            .price(summarized.usage),
        }
        .charged(summarized.charged);
    }

    // A model call is priced at the rates recorded with it. Without them it is priced from the
    // catalog, which lists image and classifier models apart from chat models.
    let model_calls: Vec<ModelCallBill> = model_calls
        .into_iter()
        .map(|(mut call, pricing)| {
            let priced = match pricing {
                Some(pricing) => pricing,
                None => catalog
                    .all_models()
                    .find(|model| model.provider == call.provider && model.id == call.model)
                    .map(|model| model.cost.clone())
                    .unwrap_or_default(),
            };
            call.cost = priced.price(call.usage);
            call
        })
        .collect();
    let calls_total = model_calls
        .iter()
        .map(|call| call.cost.total())
        .sum::<f64>()
        + tool_costs.iter().map(|spent| spent.cost).sum::<f64>();

    let total = turns.iter().map(TurnBill::total).sum::<f64>()
        + compactions
            .iter()
            .map(|summarized| summarized.cost.total())
            .sum::<f64>()
        + calls_total;
    let current_branch_total = turns
        .iter()
        .filter(|turn| turn.on_current_branch)
        .map(TurnBill::total)
        .sum::<f64>()
        + compactions
            .iter()
            .filter(|summarized| summarized.on_current_branch)
            .map(|summarized| summarized.cost.total())
            .sum::<f64>()
        + calls_total;

    Ok(DetailedBill {
        bill: Bill {
            session_id: session_id.to_string(),
            unpriced: noted.unpriced,
            unmetered: noted.unmetered,
            turns,
            compactions,
            model_calls,
            tool_costs,
            total,
            current_branch_total,
            unknown_attempts,
            from_ledger,
        },
        activity,
    })
}

/// What one turn's request was built from, as far as pricing it cares.
pub(super) struct Requested {
    /// The model the request named, as `provider/id`, which for a virtual model is not the one
    /// that answered.
    pub(super) named: String,
    pub(super) pricing: Option<ModelPricing>,
    pub(super) tools_blob: String,
    pub(super) prefix_spans: Vec<(EventSource, u64)>,
    pub(super) message_entry_ids: Vec<String>,
}

/// The models a bill has something to say about beyond what they charged.
#[derive(Default)]
struct Noted {
    unpriced: Vec<String>,
    unmetered: Vec<String>,
}

impl Noted {
    fn name(list: &mut Vec<String>, provider: &str, model: &str) {
        let named = format!("{provider}/{model}");
        if !list.contains(&named) {
            list.push(named);
        }
    }
}

/// The rates a turn was billed at, noting a model that charged nothing and why.
fn rates<'a>(
    catalog: &'a Catalog,
    provider: &str,
    model: &str,
    noted: &mut Noted,
) -> &'a ModelCost {
    /// Stands in for a model the catalog does not carry, which bills every turn at nothing.
    static UNKNOWN: ModelCost = ModelCost {
        input: 0.0,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tiers: Vec::new(),
    };

    match catalog.get(provider, model) {
        Some(found) => {
            if found.cost.is_free() {
                Noted::name(&mut noted.unmetered, provider, model);
            }
            &found.cost
        }
        None => {
            Noted::name(&mut noted.unpriced, provider, model);
            &UNKNOWN
        }
    }
}

/// What each tool's definition contributed to a prompt, read out of the blob the turn named them
/// by.
async fn tool_weights(
    store: &SessionStore,
    session_id: &str,
    blob: &str,
) -> Vec<(EventSource, u64)> {
    let Ok(raw) = store.blob(session_id, blob).await else {
        return Vec::new();
    };
    let Ok(defined) = serde_json::from_slice::<Vec<ToolDefinition>>(&raw) else {
        return Vec::new();
    };
    defined
        .iter()
        .map(|tool| {
            let bytes = serde_json::to_vec(tool).map(|body| body.len()).unwrap_or(0);
            (EventSource::Tool(tool.name.clone()), bytes as u64)
        })
        .collect()
}

/// Share one turn's price out between everything that put bytes into it.
pub(super) fn itemize(
    cost: &RequestCost,
    requested: &Requested,
    tools: &[(EventSource, u64)],
    entries: &HashMap<&str, &Message>,
) -> Vec<BillLine> {
    let mut weights: Vec<(EventSource, u64)> = Vec::new();
    let mut weigh = |source: EventSource, bytes: u64| match weights
        .iter_mut()
        .find(|(known, _)| *known == source)
    {
        Some(found) => found.1 += bytes,
        None => weights.push((source, bytes)),
    };

    for (source, bytes) in &requested.prefix_spans {
        weigh(source.clone(), *bytes);
    }
    for (source, bytes) in tools {
        weigh(source.clone(), *bytes);
    }
    for id in &requested.message_entry_ids {
        if let Some(message) = entries.get(id.as_str()) {
            weigh(spoken_by(message), message_bytes(message));
        }
    }

    let carrying: u64 = weights.iter().map(|(_, bytes)| bytes).sum();
    if carrying == 0 {
        return Vec::new();
    }

    let prompt = cost.input + cost.cache_read + cost.cache_write;
    let mut lines: Vec<BillLine> = weights
        .into_iter()
        .map(|(source, bytes)| BillLine {
            source,
            side: Side::Prompt,
            bytes,
            amount: prompt * (bytes as f64 / carrying as f64),
        })
        .collect();

    let shared: f64 = lines.iter().map(|line| line.amount).sum();
    if let Some(largest) = lines
        .iter_mut()
        .max_by(|left, right| left.amount.total_cmp(&right.amount))
    {
        largest.amount += prompt - shared;
    }

    lines.push(BillLine {
        source: EventSource::Model,
        side: Side::Answer,
        bytes: 0,
        amount: cost.output,
    });
    lines
}

pub(super) fn spoken_by(message: &Message) -> EventSource {
    match message {
        Message::User { .. } => EventSource::User,
        Message::Assistant(_) => EventSource::Model,
        Message::ToolResult { tool_name, .. } => EventSource::Tool(tool_name.clone()),
    }
}

/// How many bytes of a message the model actually read.
pub(super) fn message_bytes(message: &Message) -> u64 {
    let content = match message {
        Message::User { content, .. } => content,
        Message::Assistant(assistant) => &assistant.content,
        Message::ToolResult { content, .. } => content,
    };
    let named = match message {
        Message::ToolResult { tool_name, .. } => tool_name.len(),
        _ => 0,
    };
    let carried: usize = content
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } => text.len(),
            ContentBlock::File { attachment } => attachment.reference().len(),
            ContentBlock::Thinking { thinking, .. } => thinking.len(),
            ContentBlock::RedactedThinking { data } => data.len(),
            ContentBlock::Image { data, .. } => data.len(),
            ContentBlock::ToolCall {
                name,
                arguments,
                signature,
                ..
            } => {
                name.len() + arguments.to_string().len() + signature.as_ref().map_or(0, String::len)
            }
        })
        .sum();
    (named + carried) as u64
}

impl Bill {
    /// What each model was paid, most expensive first: every turn, summary and model call goes to
    /// the model that served it, which for a virtual model is the physical model it was routed to.
    pub fn by_model(&self) -> Vec<(String, f64)> {
        let mut spent: Vec<(String, f64)> = Vec::new();
        let billed = self
            .turns
            .iter()
            .map(|turn| (&turn.provider, &turn.model, turn.cost.total()))
            .chain(self.compactions.iter().map(|summarized| {
                (
                    &summarized.provider,
                    &summarized.model,
                    summarized.cost.total(),
                )
            }))
            .chain(
                self.model_calls
                    .iter()
                    .map(|call| (&call.provider, &call.model, call.cost.total())),
            );
        let tools = self
            .tool_costs
            .iter()
            .map(|spent| (format!("{} tool", spent.tool), spent.cost));
        let billed = billed
            .map(|(provider, model, amount)| (format!("{provider}/{model}"), amount))
            .chain(tools);
        for (name, amount) in billed {
            match spent.iter_mut().find(|(known, _)| *known == name) {
                Some((_, total)) => *total += amount,
                None => spent.push((name, amount)),
            }
        }
        spent.sort_by(|left, right| right.1.total_cmp(&left.1));
        spent
    }
}
