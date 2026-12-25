//! User-facing copy helpers for cache-warming status and notices.

use crate::warming::WarmNotice;
use crate::warming::WarmingDecision;
use crate::warming::WarmingPhase;
use crate::warming::WarmingState;
use crate::warming::WarmingStatus;
use crate::warming::MINIMUM_EXPECTED_SAVINGS;
use std::time::SystemTime;

fn dollars(value: f64) -> String {
    match value < 0.0 {
        true => format!("-${:.3}", value.abs()),
        false => format!("${value:.3}"),
    }
}

fn economics(decision: &WarmingDecision) -> String {
    if !decision.economics_available {
        return "cache economics unavailable".to_string();
    }
    let probability = (decision.continuation_probability * 100.0).round();
    let while_running = match decision.phase {
        WarmingPhase::Streaming => " while agent is running",
        WarmingPhase::Idle => "",
    };
    let comparison = match decision.warm {
        true => ">=",
        false => "<",
    };
    format!(
        "{probability}% continuation probability{while_running}, expected savings {} \
         {comparison} ${MINIMUM_EXPECTED_SAVINGS:.3}",
        dollars(decision.expected_savings)
    )
}

fn decision_time(next_warm_at: Option<SystemTime>, now: SystemTime) -> String {
    let remaining = next_warm_at
        .and_then(|at| at.duration_since(now).ok())
        .filter(|remaining| !remaining.is_zero());
    let Some(remaining) = remaining else {
        return "Decision now".to_string();
    };
    let mut seconds = (remaining.as_millis() as u64).div_ceil(1000);
    let hours = seconds / 3600;
    seconds %= 3600;
    let minutes = seconds / 60;
    seconds %= 60;
    let mut parts = Vec::new();
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes}m"));
    }
    if seconds > 0 || parts.is_empty() {
        parts.push(format!("{seconds}s"));
    }
    format!("Decision in {}", parts.join(" "))
}

/// The warmer's status on one line, as `/session` shows it.
pub fn format_warming_status(status: &WarmingStatus, now: SystemTime) -> String {
    // A decision is attached once micro or an extension acted on it; an inactive warmer without
    // one never got that far.
    let decision = match &status.decision {
        Some(decision)
            if status.state != WarmingState::Inactive
                || decision.economics_available
                || status.extension_override =>
        {
            decision
        }
        _ => {
            return format!(
                "Inactive ({})",
                status.reason.as_deref().unwrap_or("unknown reason")
            )
        }
    };
    let details = match status.extension_override {
        true => format!("extension override, {}", economics(decision)),
        false => format!("{} -> {}", economics(decision), decision.action().as_str()),
    };
    match status.state {
        WarmingState::Inactive => format!("Stopped ({details})"),
        WarmingState::Refreshing => format!("Warming cache ({details})"),
        WarmingState::Scheduled => {
            format!("{} ({details})", decision_time(status.next_warm_at, now))
        }
    }
}

/// The transcript's line for a refresh that went out: its cost to at least three decimals.
pub fn format_warm_notice(notice: &WarmNotice) -> String {
    let note = match notice.extension_override {
        true => " (extension override)",
        false => "",
    };
    let cost = format!("{:.6}", notice.cost);
    let (whole, fraction) = cost.split_once('.').unwrap_or((cost.as_str(), "000000"));
    let significant = fraction.trim_end_matches('0').len().max(3);
    format!("Cache warmed{note}: ${whole}.{}", &fraction[..significant])
}
