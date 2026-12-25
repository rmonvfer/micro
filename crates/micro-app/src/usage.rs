//! Token usage and spend across micro's sessions. Each session is priced by
//! `micro bill`'s own reader, which uses the rates recorded in the ledger and
//! falls back to micro's model catalog; this module only dates the charges
//! and adds them up per day, per model and per session.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    sync::Arc,
};

use micro_commands::Bill;
use micro_models::Catalog;
use micro_session::{CustomEntry, SessionStore};
#[cfg(test)]
use micro_session::{Entry, LedgerLine};
use micro_types::{ChildAgentActivity, Usage};
#[cfg(test)]
use micro_types::{LedgerEvent, Message};
use tokio::task::JoinSet;

use crate::engine;

/// Number of local calendar days kept in a history, today included.
pub const WINDOW_DAYS: usize = 90;

const MS_PER_DAY: i64 = 86_400_000;
const SECONDS_PER_DAY: i64 = 86_400;
const CONCURRENT_SESSION_READS: usize = 8;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Tokens and dollars added up over some set of charges.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// US dollars.
    pub cost: f64,
}

impl Totals {
    pub fn tokens(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    fn add_usage(&mut self, usage: Usage, cost: f64) {
        self.input += usage.input;
        self.output += usage.output;
        self.cache_read += usage.cache_read;
        self.cache_write += usage.cache_write;
        self.cost += cost;
    }

    pub(super) fn add(&mut self, other: &Totals) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.cost += other.cost;
    }
}

/// One priced request: a turn, a summary, a model call, or a tool's own spend.
#[derive(Clone, Debug, PartialEq)]
pub struct Charge {
    pub session_id: String,
    /// Local calendar day, counted in days since 1970-01-01.
    pub day: i64,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    /// US dollars.
    pub cost: f64,
}

/// What the report shows about a session besides its spend.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    pub workspace: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DayUsage {
    /// Local calendar day, counted in days since 1970-01-01.
    pub day: i64,
    pub totals: Totals,
    pub providers: BTreeMap<String, Totals>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelUsage {
    pub provider: String,
    pub model: String,
    pub totals: Totals,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionUsage {
    pub id: String,
    pub title: String,
    /// The last component of the session's workspace path.
    pub workspace_name: String,
    pub totals: Totals,
}

/// Spend within the selected period and provider.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageReport {
    pub today: i64,
    /// One entry per day of the window, oldest first, days without spend included.
    pub days: Arc<[DayUsage]>,
    /// All matching models, most expensive first.
    pub models: Arc<[ModelUsage]>,
    /// All matching sessions, most expensive first.
    pub sessions: Arc<[SessionUsage]>,
}

impl UsageReport {
    /// Everything spent over the last `count` days, today included.
    pub fn last_days(&self, count: usize) -> Totals {
        let mut totals = Totals::default();
        for day in self.days.iter().rev().take(count) {
            totals.add(&day.totals);
        }
        totals
    }
}

/// Reads and prices every session active in the window. Reads the network
/// for live model listings, so run it on the engine's runtime.
pub async fn load(store: SessionStore) -> Result<UsageHistory, String> {
    let catalog = engine::full_catalog()
        .await
        .map_err(|error| format!("{error:#}"))?;
    let catalog = Arc::new(catalog);
    let now = micro_types::now_ms();
    let today = local_day(now);
    // A day of slack covers a local midnight that falls before the UTC one.
    let since = now - (WINDOW_DAYS as i64 + 1) * MS_PER_DAY;

    let listed = store.list().await.map_err(|error| error.to_string())?;
    let active: Vec<_> = listed
        .into_iter()
        .filter(|meta| meta.updated_at >= since)
        .collect();

    let included: Arc<BTreeSet<String>> =
        Arc::new(active.iter().map(|meta| meta.id.clone()).collect());
    let mut billing = JoinSet::new();
    let mut pending = active.iter();
    let mut charges = Vec::new();
    loop {
        for meta in pending
            .by_ref()
            .take(CONCURRENT_SESSION_READS - billing.len())
        {
            let store = store.clone();
            let catalog = catalog.clone();
            let included = included.clone();
            let id = meta.id.clone();
            let updated_at = meta.updated_at;
            billing.spawn(async move {
                let charges = session_charges(&store, &catalog, &id, updated_at, &included).await;
                (id, charges)
            });
        }
        let Some(joined) = billing.join_next().await else {
            break;
        };
        match joined {
            Ok((_, Ok(session))) => charges.extend(session),
            Ok((id, Err(error))) => log::warn!("usage: session {id}: {error}"),
            Err(error) => log::warn!("usage: billing task failed: {error}"),
        }
    }

    let sessions: Vec<SessionInfo> = active
        .into_iter()
        .map(|meta| SessionInfo {
            id: meta.id,
            title: meta.title,
            workspace: meta.workspace,
        })
        .collect();
    Ok(UsageHistory::new(charges, sessions, today))
}

/// Every charge one session made, dated by the ledger events behind it.
async fn session_charges(
    store: &SessionStore,
    catalog: &Catalog,
    id: &str,
    updated_at: i64,
    included: &BTreeSet<String>,
) -> Result<Vec<Charge>, String> {
    let detailed = micro_commands::bill_with_activity(store, catalog, id).await?;
    let mut stamps = Stamps::from_activity(detailed.activity);
    if !detailed.bill.tool_costs.is_empty()
        && let Ok(raw) = store.raw_log(id).await
    {
        stamps.delegated_calls = read_delegated_calls(&raw);
        stamps
            .delegated_calls
            .retain(|_, child| included.contains(child));
    }
    Ok(charges_from_bill(
        &detailed.bill,
        &stamps,
        updated_at,
        local_day,
    ))
}

fn read_delegated_calls(raw: &str) -> BTreeMap<String, String> {
    let mut calls = BTreeMap::new();
    for line in raw.lines().filter(|line| !line.trim().is_empty()) {
        if let Ok(custom) = serde_json::from_str::<CustomEntry>(line)
            && custom.custom_type == ChildAgentActivity::PARENT_RECORD
            && let Ok(child) = serde_json::from_value::<ChildAgentActivity>(custom.data)
        {
            calls.insert(child.tool_call_id, child.session_id);
        }
    }
    calls
}

/// When each kind of charge happened, in the order the log recorded them,
/// which is the order `micro bill` lists them in.
#[derive(Debug, Default, PartialEq)]
struct Stamps {
    /// `turn_usage` and `cache_warm` events, the source of a bill's turns.
    turns: Vec<i64>,
    /// Compactions that used tokens.
    compactions: Vec<i64>,
    model_calls: Vec<i64>,
    tool_costs: Vec<i64>,
    /// Costs of delegated tools are already billed by their child sessions.
    delegated_calls: BTreeMap<String, String>,
    /// Assistant messages that reported usage, which a session without a
    /// ledger is billed from.
    answers: Vec<i64>,
}

impl Stamps {
    fn from_activity(activity: micro_commands::BillActivity) -> Self {
        Self {
            turns: activity.turns,
            compactions: activity.compactions,
            model_calls: activity.model_calls,
            tool_costs: activity.tool_costs,
            delegated_calls: BTreeMap::new(),
            answers: activity.answers,
        }
    }

    #[cfg(test)]
    fn read(raw: &str, with_answers: bool) -> Self {
        let mut stamps = Stamps::default();
        for line in raw.lines().filter(|line| !line.trim().is_empty()) {
            if let Ok(recorded) = serde_json::from_str::<LedgerLine>(line) {
                match recorded.event {
                    LedgerEvent::TurnUsage { .. } | LedgerEvent::CacheWarm { .. } => {
                        stamps.turns.push(recorded.ts)
                    }
                    LedgerEvent::Compaction { cost, .. } if cost.usage.total_tokens() > 0 => {
                        stamps.compactions.push(recorded.ts)
                    }
                    LedgerEvent::ModelCall { .. } => stamps.model_calls.push(recorded.ts),
                    LedgerEvent::ToolCost { .. } => stamps.tool_costs.push(recorded.ts),
                    _ => {}
                }
            } else if let Ok(custom) = serde_json::from_str::<CustomEntry>(line)
                && custom.custom_type == ChildAgentActivity::PARENT_RECORD
                && let Ok(child) = serde_json::from_value::<ChildAgentActivity>(custom.data)
            {
                stamps
                    .delegated_calls
                    .insert(child.tool_call_id, child.session_id);
            } else if with_answers
                && let Ok(entry) = serde_json::from_str::<Entry>(line)
                && let Message::Assistant(answer) = &entry.message
                && answer.usage.total_tokens() > 0
            {
                stamps.answers.push(entry.timestamp);
            }
        }
        stamps
    }
}

/// The bill's charges, each dated by its matching stamp. A list whose stamps
/// do not line up with the bill is dated at `fallback_ms` instead.
fn charges_from_bill(
    bill: &Bill,
    stamps: &Stamps,
    fallback_ms: i64,
    day_of: impl Fn(i64) -> i64,
) -> Vec<Charge> {
    let turn_stamps = if stamps.turns.len() == bill.turns.len() {
        &stamps.turns
    } else {
        &stamps.answers
    };
    let turn_days = days(turn_stamps, bill.turns.len(), fallback_ms, &day_of);
    let compaction_days = days(
        &stamps.compactions,
        bill.compactions.len(),
        fallback_ms,
        &day_of,
    );
    let call_days = days(
        &stamps.model_calls,
        bill.model_calls.len(),
        fallback_ms,
        &day_of,
    );
    let tool_days = days(
        &stamps.tool_costs,
        bill.tool_costs.len(),
        fallback_ms,
        &day_of,
    );

    let charge = |day: i64, provider: &str, model: &str, usage: Usage, cost: f64| Charge {
        session_id: bill.session_id.clone(),
        day,
        provider: provider.to_string(),
        model: model.to_string(),
        usage,
        cost,
    };
    let turns = bill
        .turns
        .iter()
        .zip(turn_days)
        .map(|(turn, day)| charge(day, &turn.provider, &turn.model, turn.usage, turn.total()));
    let compactions = bill
        .compactions
        .iter()
        .zip(compaction_days)
        .map(|(summary, day)| {
            charge(
                day,
                &summary.provider,
                &summary.model,
                summary.usage,
                summary.cost.total(),
            )
        });
    let calls = bill.model_calls.iter().zip(call_days).map(|(call, day)| {
        charge(
            day,
            &call.provider,
            &call.model,
            call.usage,
            call.cost.total(),
        )
    });
    // A tool reports its spend without naming the models behind it.
    let tools = bill
        .tool_costs
        .iter()
        .zip(tool_days)
        .filter(|(spent, _)| !stamps.delegated_calls.contains_key(&spent.tool_call_id))
        .map(|(spent, day)| charge(day, "tool", &spent.tool, spent.usage, spent.cost));
    turns.chain(compactions).chain(calls).chain(tools).collect()
}

/// The day of each of `count` charges: from `stamps` when there is one per
/// charge, otherwise all on the day of `fallback_ms`.
fn days(stamps: &[i64], count: usize, fallback_ms: i64, day_of: &impl Fn(i64) -> i64) -> Vec<i64> {
    if stamps.len() == count {
        stamps.iter().map(|&ms| day_of(ms)).collect()
    } else {
        vec![day_of(fallback_ms); count]
    }
}

#[derive(Default)]
struct ProviderDay {
    totals: Totals,
    models: BTreeMap<String, Totals>,
    sessions: BTreeMap<String, Totals>,
}

/// Priced daily activity shared by every date and provider filter.
pub struct UsageHistory {
    today: i64,
    by_day: Vec<BTreeMap<String, ProviderDay>>,
    providers: Vec<String>,
    sessions: HashMap<String, SessionInfo>,
    reports: RefCell<HashMap<(usize, Option<String>), UsageReport>>,
}

impl UsageHistory {
    fn new(charges: Vec<Charge>, sessions: Vec<SessionInfo>, today: i64) -> Self {
        let first = today - WINDOW_DAYS as i64 + 1;
        let mut by_day: Vec<BTreeMap<String, ProviderDay>> =
            (0..WINDOW_DAYS).map(|_| BTreeMap::new()).collect();
        for charge in charges {
            if !(first..=today).contains(&charge.day) {
                continue;
            }
            let provider = by_day[(charge.day - first) as usize]
                .entry(charge.provider)
                .or_default();
            provider.totals.add_usage(charge.usage, charge.cost);
            provider
                .models
                .entry(charge.model)
                .or_default()
                .add_usage(charge.usage, charge.cost);
            provider
                .sessions
                .entry(charge.session_id)
                .or_default()
                .add_usage(charge.usage, charge.cost);
        }
        let providers = by_day
            .iter()
            .flat_map(|day| day.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect();
        Self {
            today,
            providers,
            by_day,
            sessions: sessions
                .into_iter()
                .map(|session| (session.id.clone(), session))
                .collect(),
            reports: RefCell::default(),
        }
    }

    pub fn providers(&self) -> &[String] {
        &self.providers
    }

    pub fn report(&self, days: usize, provider: Option<&str>) -> UsageReport {
        let count = days.min(WINDOW_DAYS);
        self.reports
            .borrow_mut()
            .entry((count, provider.map(str::to_owned)))
            .or_insert_with(|| self.aggregate(count, provider))
            .clone()
    }

    fn aggregate(&self, count: usize, provider: Option<&str>) -> UsageReport {
        let first = self.today - count as i64 + 1;
        let mut days = Vec::with_capacity(count);
        let mut models: HashMap<(&str, &str), Totals> = HashMap::new();
        let mut by_session: HashMap<&str, Totals> = HashMap::new();

        for (index, buckets) in self.by_day[WINDOW_DAYS - count..].iter().enumerate() {
            let mut day = DayUsage {
                day: first + index as i64,
                totals: Totals::default(),
                providers: BTreeMap::new(),
            };
            for (name, activity) in buckets {
                if provider.is_some_and(|provider| provider != name) {
                    continue;
                }
                day.totals.add(&activity.totals);
                day.providers.insert(name.clone(), activity.totals);
                for (model, totals) in &activity.models {
                    models.entry((name, model)).or_default().add(totals);
                }
                for (session, totals) in &activity.sessions {
                    by_session.entry(session).or_default().add(totals);
                }
            }
            days.push(day);
        }

        let mut models: Vec<ModelUsage> = models
            .into_iter()
            .map(|((provider, model), totals)| ModelUsage {
                provider: provider.to_string(),
                model: model.to_string(),
                totals,
            })
            .collect();
        models.sort_by(|a, b| {
            b.totals
                .cost
                .total_cmp(&a.totals.cost)
                .then(b.totals.tokens().cmp(&a.totals.tokens()))
                .then(a.model.cmp(&b.model))
                .then(a.provider.cmp(&b.provider))
        });

        let mut sessions: Vec<SessionUsage> = by_session
            .into_iter()
            .map(|(id, totals)| {
                let known = self.sessions.get(id);
                SessionUsage {
                    id: id.to_string(),
                    title: known
                        .map(|session| session.title.clone())
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| "Untitled".to_string()),
                    workspace_name: known
                        .and_then(|session| session.workspace.file_name())
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    totals,
                }
            })
            .collect();
        sessions.sort_by(|a, b| {
            b.totals
                .cost
                .total_cmp(&a.totals.cost)
                .then(b.totals.tokens().cmp(&a.totals.tokens()))
                .then(a.id.cmp(&b.id))
        });

        UsageReport {
            today: self.today,
            days: days.into(),
            models: models.into(),
            sessions: sessions.into(),
        }
    }
}

/// The local calendar day `ms` falls on, counted in days since 1970-01-01.
pub fn local_day(ms: i64) -> i64 {
    let seconds = ms.div_euclid(1000);
    (seconds + utc_offset_seconds(seconds)).div_euclid(SECONDS_PER_DAY)
}

/// How far local time is ahead of UTC at `seconds` since the epoch.
fn utc_offset_seconds(seconds: i64) -> i64 {
    use chrono::{DateTime, Local, Offset};
    DateTime::from_timestamp(seconds, 0)
        .map(|dt| i64::from(dt.with_timezone(&Local).offset().fix().local_minus_utc()))
        .unwrap_or(0)
}

/// The year, month (1 to 12) and day of month of a day counted since 1970-01-01.
fn civil_date(day: i64) -> (i64, u32, u32) {
    // Howard Hinnant's days-to-civil conversion.
    let shifted = day + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day_of_month = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day_of_month)
}

/// A short date such as "Oct 5".
pub fn day_label(day: i64) -> String {
    let (_, month, day_of_month) = civil_date(day);
    format!("{} {day_of_month}", MONTHS[month as usize - 1])
}

/// Dollars with cents, and more precision for amounts under a cent.
pub fn format_cost(dollars: f64) -> String {
    if dollars > 0. && dollars < 0.01 {
        format!("${dollars:.4}")
    } else {
        format!("${dollars:.2}")
    }
}

/// A token count shortened to thousands or millions.
pub fn format_tokens(tokens: u64) -> String {
    match tokens {
        0..1_000 => tokens.to_string(),
        1_000..1_000_000 => format!("{:.1}k", tokens as f64 / 1_000.),
        _ => format!("{:.1}M", tokens as f64 / 1_000_000.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use micro_commands::{ToolCostBill, TurnBill};
    use micro_models::RequestCost;

    const TODAY: i64 = 20_000;

    fn usage(input: u64, output: u64) -> Usage {
        Usage {
            input,
            output,
            cache_read: 10,
            cache_write: 0,
        }
    }

    fn charge(session: &str, day: i64, model: &str, cost: f64) -> Charge {
        Charge {
            session_id: session.to_string(),
            day,
            provider: "anthropic".to_string(),
            model: model.to_string(),
            usage: usage(100, 20),
            cost,
        }
    }

    fn turn(model: &str, cost: f64) -> TurnBill {
        TurnBill {
            turn: 1,
            provider: "anthropic".to_string(),
            model: model.to_string(),
            usage: usage(100, 20),
            cost: RequestCost {
                input: cost,
                ..RequestCost::default()
            },
            on_current_branch: true,
            lines: Vec::new(),
        }
    }

    fn bill(turns: Vec<TurnBill>, tool_costs: Vec<ToolCostBill>) -> Bill {
        Bill {
            session_id: "s1".to_string(),
            turns,
            compactions: Vec::new(),
            model_calls: Vec::new(),
            tool_costs,
            unpriced: Vec::new(),
            unmetered: Vec::new(),
            total: 0.,
            current_branch_total: 0.,
            unknown_attempts: Vec::new(),
            from_ledger: true,
        }
    }

    #[test]
    fn days_cover_the_window_oldest_first() {
        let report = UsageHistory::new(vec![], vec![], TODAY).report(WINDOW_DAYS, None);
        assert_eq!(report.days.len(), WINDOW_DAYS);
        assert_eq!(report.days[0].day, TODAY - WINDOW_DAYS as i64 + 1);
        assert_eq!(report.days.last().unwrap().day, TODAY);
    }

    #[test]
    fn charges_outside_the_window_are_left_out() {
        let charges = [
            charge("a", TODAY, "opus", 1.),
            charge("a", TODAY - WINDOW_DAYS as i64, "opus", 5.),
            charge("a", TODAY + 1, "opus", 7.),
        ];
        let report = UsageHistory::new(charges.into(), vec![], TODAY).report(WINDOW_DAYS, None);
        assert_eq!(report.last_days(WINDOW_DAYS).cost, 1.);
        assert_eq!(report.models[0].totals.cost, 1.);
    }

    #[test]
    fn trailing_windows_add_up_their_days() {
        let charges = [
            charge("a", TODAY, "opus", 1.),
            charge("a", TODAY - 6, "opus", 2.),
            charge("b", TODAY - 7, "haiku", 4.),
        ];
        let report = UsageHistory::new(charges.into(), vec![], TODAY).report(WINDOW_DAYS, None);
        assert_eq!(report.last_days(1).cost, 1.);
        assert_eq!(report.last_days(7).cost, 3.);
        assert_eq!(report.last_days(30).cost, 7.);
        assert_eq!(report.last_days(1).tokens(), 130);
        assert_eq!(report.last_days(1).cache_read, 10);
    }

    #[test]
    fn models_and_sessions_rank_by_cost() {
        let charges = [
            charge("a", TODAY, "opus", 1.),
            charge("b", TODAY, "haiku", 0.5),
            charge("b", TODAY - 1, "opus", 3.),
        ];
        let sessions = [SessionInfo {
            id: "b".to_string(),
            title: "Fix the parser".to_string(),
            workspace: PathBuf::from("/code/micro"),
        }];
        let report =
            UsageHistory::new(charges.into(), sessions.into(), TODAY).report(WINDOW_DAYS, None);
        let models: Vec<_> = report.models.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(models, ["opus", "haiku"]);
        assert_eq!(report.models[0].totals.cost, 4.);
        assert_eq!(report.sessions[0].id, "b");
        assert_eq!(report.sessions[0].title, "Fix the parser");
        assert_eq!(report.sessions[0].workspace_name, "micro");
        assert_eq!(report.sessions[0].totals.cost, 3.5);
        assert_eq!(report.sessions[1].title, "Untitled");
    }

    #[test]
    fn model_and_session_breakdowns_include_every_match() {
        let charges: Vec<Charge> = (0..15)
            .map(|index| {
                charge(
                    &format!("s{index}"),
                    TODAY,
                    &format!("m{index}"),
                    index as f64,
                )
            })
            .collect();
        let report = UsageHistory::new(charges, vec![], TODAY).report(1, None);
        assert_eq!(report.models.len(), 15);
        assert_eq!(report.sessions.len(), 15);
        assert_eq!(report.sessions[0].id, "s14");
    }

    #[test]
    fn periods_and_providers_filter_the_chart_models_and_sessions_together() {
        let mut openai = charge("shared", TODAY, "same-model", 2.);
        openai.provider = "openai".into();
        openai.usage.cache_write = 35;
        let mut expired = charge("expired", TODAY - 90, "expired-model", 100.);
        expired.provider = "expired-provider".into();
        let history = UsageHistory::new(
            vec![
                openai,
                expired,
                charge("shared", TODAY, "same-model", 1.),
                charge("week", TODAY - 6, "week-model", 4.),
                charge("month", TODAY - 29, "month-model", 8.),
                charge("quarter", TODAY - 89, "quarter-model", 16.),
            ],
            vec![],
            TODAY,
        );
        assert_eq!(history.providers(), ["anthropic", "openai"]);
        for (period, cost, sessions) in [(1, 3., 1), (7, 7., 2), (30, 15., 3), (90, 31., 4)] {
            let report = history.report(period, None);
            assert_eq!(report.days.len(), period);
            assert_eq!(report.last_days(period).cost, cost);
            assert_eq!(report.sessions.len(), sessions);
            assert_eq!(report.models.len(), sessions + 1);
            let today = report.days.last().unwrap();
            assert_eq!(today.providers["openai"].cost, 2.);
            assert_eq!(today.providers["anthropic"].cost, 1.);
            assert_eq!(today.totals.cache_write, 35);
        }
        let report = history.report(7, Some("anthropic"));
        assert_eq!(report.last_days(7).cost, 5.);
        assert_eq!(report.last_days(7).cache_write, 0);
        assert_eq!(
            report
                .sessions
                .iter()
                .map(|session| session.id.as_str())
                .collect::<Vec<_>>(),
            ["week", "shared"]
        );
        assert_eq!(report.sessions[1].totals.tokens(), 130);
        assert!(report
            .models
            .iter()
            .all(|model| model.provider == "anthropic"));
        assert!(report
            .days
            .iter()
            .all(|day| !day.providers.contains_key("openai")));
        assert!(Arc::ptr_eq(
            &report.days,
            &history.report(7, Some("anthropic")).days
        ));
        assert!(history.report(30, Some("absent")).sessions.is_empty());
    }

    #[test]
    fn bill_charges_take_the_day_of_their_ledger_event() {
        let billed = bill(
            vec![turn("opus", 0.25), turn("opus", 0.5)],
            vec![ToolCostBill {
                tool_call_id: "t1".to_string(),
                tool: "image".to_string(),
                usage: usage(5, 5),
                cost: 0.1,
            }],
        );
        let stamps = Stamps {
            turns: vec![MS_PER_DAY, 2 * MS_PER_DAY],
            tool_costs: vec![3 * MS_PER_DAY],
            ..Stamps::default()
        };
        let charges = charges_from_bill(&billed, &stamps, 0, |ms| ms / MS_PER_DAY);
        let dated: Vec<_> = charges
            .iter()
            .map(|charge| (charge.day, charge.model.as_str(), charge.cost))
            .collect();
        assert_eq!(
            dated,
            [(1, "opus", 0.25), (2, "opus", 0.5), (3, "image", 0.1)]
        );
        assert_eq!(charges[2].provider, "tool");
    }

    #[test]
    fn unaligned_stamps_fall_back_to_the_session_date() {
        let billed = bill(vec![turn("opus", 1.), turn("opus", 1.)], Vec::new());
        let stamps = Stamps {
            turns: vec![MS_PER_DAY],
            ..Stamps::default()
        };
        let charges = charges_from_bill(&billed, &stamps, 9 * MS_PER_DAY, |ms| ms / MS_PER_DAY);
        assert!(charges.iter().all(|charge| charge.day == 9));
    }

    #[test]
    fn sessions_without_a_ledger_are_dated_by_their_answers() {
        let billed = bill(vec![turn("opus", 1.)], Vec::new());
        let stamps = Stamps {
            answers: vec![4 * MS_PER_DAY],
            ..Stamps::default()
        };
        let charges = charges_from_bill(&billed, &stamps, 0, |ms| ms / MS_PER_DAY);
        assert_eq!(charges[0].day, 4);
    }

    #[test]
    fn stamps_come_from_ledger_lines_in_order() {
        let raw = [
            r#"{"v":1,"seq":1,"ts":1000,"event":{"type":"turn_usage","turn":1,"usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"stop_reason":"tool_use","provider":"anthropic","model":"opus"}}"#,
            "",
            "not json",
            r#"{"v":1,"seq":2,"ts":2000,"event":{"type":"tool_cost","tool_call_id":"t","tool":"image","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"cost":0.5}}"#,
        ]
        .join("\n");
        let stamps = Stamps::read(&raw, false);
        assert_eq!(stamps.turns, [1000]);
        assert_eq!(stamps.tool_costs, [2000]);
    }

    #[test]
    fn civil_dates_match_the_calendar() {
        assert_eq!(civil_date(0), (1970, 1, 1));
        assert_eq!(civil_date(11_016), (2000, 2, 29));
        assert_eq!(civil_date(20_731), (2026, 10, 5));
        assert_eq!(day_label(20_731), "Oct 5");
    }

    #[test]
    fn amounts_are_formatted_compactly() {
        assert_eq!(format_cost(0.), "$0.00");
        assert_eq!(format_cost(0.0042), "$0.0042");
        assert_eq!(format_cost(12.346), "$12.35");
        assert_eq!(format_tokens(950), "950");
        assert_eq!(format_tokens(12_400), "12.4k");
        assert_eq!(format_tokens(3_240_000), "3.2M");
    }
}
