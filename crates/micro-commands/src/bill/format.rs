//! CLI / Markdown report formatting and `/bill` command handler.

use super::model::bill;
use super::model::Bill;
use super::model::BillLine;
use super::model::CompactionBill;
use super::model::Side;
use super::model::TurnBill;
use crate::session::thousands;
use crate::CommandContext;
use crate::CommandOutcome;
use crate::InspectionItem;
use micro_models::RequestCost;
use micro_types::EventSource;
use micro_types::Usage;

impl Bill {
    /// The fixed part of the interactive bill.
    pub fn summary(&self) -> String {
        let mut cost = RequestCost::default();
        for part in self
            .turns
            .iter()
            .map(|turn| turn.cost)
            .chain(self.compactions.iter().map(|compaction| compaction.cost))
            .chain(self.model_calls.iter().map(|call| call.cost))
        {
            cost += part;
        }
        let mut out = format!(
            "Session {}\n\n{:<28}{}\n",
            self.session_id,
            "Total spent",
            money(self.total),
        );
        if (self.total - self.current_branch_total).abs() > f64::EPSILON {
            out.push_str(&format!(
                "{:<28}{}\n{:<28}{}\n",
                "Current branch",
                money(self.current_branch_total),
                "Other branches",
                money(self.total - self.current_branch_total),
            ));
        }
        out.push_str(&format!(
            "{:<28}{}\n{:<28}{}\n{:<28}{}\n{:<28}{}\n",
            "Input",
            money(cost.input),
            "Cache reads",
            money(cost.cache_read),
            "Cache writes",
            money(cost.cache_write),
            "Output",
            money(cost.output),
        ));
        out
    }

    pub fn inspection_items(&self) -> Vec<InspectionItem> {
        self.turns
            .iter()
            .map(|turn| {
                let prompt = turn.usage.input + turn.usage.cache_read + turn.usage.cache_write;
                let cache = if prompt == 0 {
                    0.0
                } else {
                    (turn.usage.cache_read as f64 / prompt as f64) * 100.0
                };
                InspectionItem {
                    label: format!(
                        "turn {:<4}  {:<28}  {}  cache {:.0}%",
                        turn.turn,
                        format!("{}/{}", turn.provider, turn.model),
                        money(turn.total()),
                        cache,
                    ),
                    detail: self.added_by(turn.turn).unwrap_or_else(|error| error),
                }
            })
            .collect()
    }

    /// The whole bill, as it should be read.
    pub fn report(&self) -> String {
        let mut out = format!("Bill for session {}\n", self.session_id);

        if self.turns.is_empty()
            && self.unknown_attempts.is_empty()
            && self.model_calls.is_empty()
            && self.tool_costs.is_empty()
        {
            out.push_str("\nNothing was billed: no turn of this session reported any usage.\n");
            return out;
        }

        let mut summaries = self.compactions.iter().peekable();
        for turn in &self.turns {
            while let Some(summarized) =
                summaries.next_if(|summarized| summarized.after_turn < turn.turn)
            {
                out.push_str(&summary_row(summarized));
            }
            out.push('\n');
            out.push_str(&self.turn_header(turn));
            for line in &turn.lines {
                out.push_str(&item(line));
            }
        }
        for summarized in summaries {
            out.push_str(&summary_row(summarized));
        }
        if !self.model_calls.is_empty() {
            out.push_str("\nModel calls\n");
            for call in &self.model_calls {
                out.push_str(&format!(
                    "  {:<42}{}\n",
                    format!(
                        "{} {}/{} ({})",
                        call.operation, call.provider, call.model, call.requested_by
                    ),
                    money(call.cost.total())
                ));
            }
        }
        if !self.tool_costs.is_empty() {
            out.push_str("\nTools that ran models\n");
            for spent in &self.tool_costs {
                out.push_str(&format!(
                    "  {:<42}{}\n",
                    format!("{} ({})", spent.tool, spent.tool_call_id),
                    money(spent.cost)
                ));
            }
        }

        out.push_str(&format!(
            "\n{:<44}{}\n",
            "Total session cost",
            money(self.total)
        ));
        if (self.total - self.current_branch_total).abs() > f64::EPSILON {
            out.push_str(&format!(
                "{:<44}{}\n{:<44}{}\n",
                "Current branch",
                money(self.current_branch_total),
                "Other branches",
                money(self.total - self.current_branch_total),
            ));
        }
        for attempt in &self.unknown_attempts {
            out.push_str(&format!(
                "turn {} attempt {}: usage unknown ({})\n",
                attempt.turn, attempt.attempt, attempt.error
            ));
        }
        out.push_str(&format!("\n{}\n", self.tokens()));

        if !self.unmetered.is_empty() {
            out.push_str(&format!(
                "\n{} uses subscription billing; this report excludes the plan charge.\n",
                self.unmetered.join(", ")
            ));
        }
        if !self.unpriced.is_empty() {
            out.push_str(&format!(
                "\nNo catalog price for {}.\n",
                self.unpriced.join(", ")
            ));
        }
        out.push_str(&format!("\n{}\n", self.caveat()));
        out
    }

    /// What one turn added to the bill, and why it cost what it did.
    pub fn added_by(&self, turn: u64) -> Result<String, String> {
        let Some(position) = self.turns.iter().position(|billed| billed.turn == turn) else {
            return Err(format!(
                "session {} has no billed turn {turn}",
                self.session_id
            ));
        };
        let billed = &self.turns[position];
        let before: f64 = self.turns[..position]
            .iter()
            .map(TurnBill::total)
            .sum::<f64>()
            + self
                .compactions
                .iter()
                .filter(|summarized| summarized.after_turn < turn)
                .map(|summarized| summarized.cost.total())
                .sum::<f64>();

        let mut out = format!(
            "Turn {turn} of session {}  {}/{}\n\n{:<44}{}\n",
            self.session_id,
            billed.provider,
            billed.model,
            "What it added",
            money(billed.total()),
        );
        if !billed.itemized() {
            out.push_str("  (recorded before the ledger existed: no split)\n");
        }
        for line in &billed.lines {
            out.push_str(&item(line));
        }
        out.push_str(&format!(
            "\n{:<44}{}\n{:<44}{}\n",
            "running total before",
            money(before),
            "running total after",
            money(before + billed.total()),
        ));

        out.push_str("\nWhy it cost that\n");
        for reason in self.reasons(position) {
            out.push_str(&format!("  - {reason}\n"));
        }
        Ok(out)
    }

    /// A turn's own line: which model answered it, and what it came to.
    fn turn_header(&self, turn: &TurnBill) -> String {
        let header = format!(
            "{:<32}{:>10}  {}\n",
            format!("turn {}", turn.turn),
            format!("{}/{}", turn.provider, turn.model),
            money(turn.total()),
        );
        match turn.itemized() {
            true => header,
            false => format!("{header}  (recorded before the ledger existed: no split)\n"),
        }
    }

    /// Everything that explains what one turn added, against the turn before it.
    fn reasons(&self, position: usize) -> Vec<String> {
        let billed = &self.turns[position];
        let mut reasons = Vec::new();

        let Some(previous) = position.checked_sub(1).map(|before| &self.turns[before]) else {
            reasons.push(
                "this is the session's first billed turn, so everything it sent was new"
                    .to_string(),
            );
            return reasons;
        };

        for summarized in self.compactions.iter().filter(|summarized| {
            summarized.after_turn >= previous.turn && summarized.after_turn < billed.turn
        }) {
            reasons.push(format!(
                "the conversation was summarized after turn {}, which cost {} and left the \
                 prompt to be read fresh",
                summarized.after_turn,
                money(summarized.cost.total()),
            ));
        }

        if billed.usage.cache_write > 0 {
            reasons.push(format!(
                "{} tokens were written into the provider's cache, which is charged above \
                 the plain input rate and is what makes the next turn cheap",
                thousands(billed.usage.cache_write),
            ));
        }
        let read = billed.usage.cache_read;
        let sent = read + billed.usage.input + billed.usage.cache_write;
        if read > 0 && sent > 0 {
            reasons.push(format!(
                "{} of the {} tokens it sent came back out of cache ({:.0}%)",
                thousands(read),
                thousands(sent),
                (read as f64 / sent as f64) * 100.0,
            ));
        }

        if let Some(grown) = grown_most(billed, previous) {
            reasons.push(grown);
        }
        if reasons.is_empty() {
            reasons.push(format!(
                "it sent what turn {} sent, and was billed accordingly",
                previous.turn
            ));
        }
        reasons
    }

    /// The tokens the whole session ran through, which is the other number a reader wants.
    fn tokens(&self) -> String {
        let mut total = Usage::default();
        for usage in self
            .turns
            .iter()
            .map(|turn| turn.usage)
            .chain(self.compactions.iter().map(|summarized| summarized.usage))
        {
            total.input += usage.input;
            total.output += usage.output;
            total.cache_read += usage.cache_read;
            total.cache_write += usage.cache_write;
        }
        format!(
            "{} turns  {} in  {} out  {} read from cache  {} written to it",
            self.turns.len(),
            thousands(total.input),
            thousands(total.output),
            thousands(total.cache_read),
            thousands(total.cache_write),
        )
    }

    fn caveat(&self) -> &'static str {
        match self.from_ledger {
            true => {
                "What each turn cost is exact: it is what the provider billed, at the\n\
                 rates the model charges. How a turn is shared out between its sources\n\
                 is an estimate, worked out from the bytes each one put into the prompt\n\
                 — but the shares always add up to the turn."
            }
            false => {
                "This session was recorded before the ledger existed, so it holds what\n\
                 each answer reported and nothing about where the prompt came from. The\n\
                 turn totals are what the provider billed; there is nothing to split\n\
                 them by."
            }
        }
    }
}

/// Which source grew the most since the turn before, when one did.
fn grown_most(billed: &TurnBill, previous: &TurnBill) -> Option<String> {
    let mut worst: Option<(&EventSource, u64)> = None;
    for line in billed.lines.iter().filter(|line| line.side == Side::Prompt) {
        let had = previous
            .lines
            .iter()
            .find(|before| before.source == line.source)
            .map_or(0, |before| before.bytes);
        let grew = line.bytes.saturating_sub(had);
        if grew > 0 && worst.is_none_or(|(_, most)| grew > most) {
            worst = Some((&line.source, grew));
        }
    }

    let (source, grew) = worst?;
    Some(format!(
        "{source} put {} more bytes into the prompt than at turn {}, the largest growth of \
         any source",
        thousands(grew),
        previous.turn,
    ))
}

/// What one summary cost, as a row of its own.
fn summary_row(summarized: &CompactionBill) -> String {
    format!(
        "\n{:<32}{:>10}  {}\n",
        format!("compaction after turn {}", summarized.after_turn),
        format!("{}/{}", summarized.provider, summarized.model),
        money(summarized.cost.total()),
    )
}

/// One share of one turn, as a row.
fn item(line: &BillLine) -> String {
    let (named, measured) = match line.side {
        Side::Prompt => (line.source.as_str(), format!("{} B", thousands(line.bytes))),
        Side::Answer => (format!("{} (output)", line.source), String::new()),
    };
    format!("  {named:<30}{measured:>10}  {}\n", money(line.amount))
}

/// An amount of money, in the unit token prices are actually quoted in.
fn money(amount: f64) -> String {
    format!("${amount:.6}")
}

/// `/bill [turn]`.
pub(crate) async fn command(
    argument: Option<&str>,
    context: &CommandContext<'_>,
) -> CommandOutcome {
    let Some(session_id) = context.session_id else {
        return CommandOutcome::error("nothing to bill: this conversation is not being recorded");
    };

    let turn = match argument.map(str::trim).filter(|turn| !turn.is_empty()) {
        Some(argument) => match argument.parse::<u64>() {
            Ok(turn) => Some(turn),
            Err(_) => return CommandOutcome::error(format!("{argument} is not a turn number")),
        },
        None => None,
    };

    let billed = match bill(context.sessions, context.catalog, session_id).await {
        Ok(billed) => billed,
        Err(reason) => return CommandOutcome::error(reason),
    };
    match turn {
        Some(turn) => match billed.added_by(turn) {
            Ok(report) => CommandOutcome::inspect("Session bill", report),
            Err(reason) => CommandOutcome::error(reason),
        },
        None => CommandOutcome::inspect_items(
            "Session bill",
            billed.summary(),
            billed.inspection_items(),
        ),
    }
}
