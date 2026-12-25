//! Retry classification, backoff math, and abandoned-call conversation repair.

use micro_provider::ProviderErrorInfo;
use micro_types::Message;

pub(crate) const MAX_ATTEMPTS: u32 = 5;
pub(crate) const MAX_RETRY_DELAY_MS: u64 = 30_000;
/// The longest wait a provider may ask for before a retry; a request told to wait longer fails
/// instead of waiting it out.
const MAX_REQUESTED_DELAY_MS: u64 = 60_000;

/// The least output worth asking for again when the account can pay for no more: below it, the
/// credit refusal is reported instead.
const MIN_AFFORDABLE_OUTPUT: u32 = 1_024;

const RETRYABLE_STATUSES: [u16; 8] = [408, 409, 425, 429, 500, 502, 503, 504];

/// What an abandoned tool call is told, so the model understands why it has no output.
const ABANDONED_CALL: &str =
    "This tool call was interrupted and never ran, so it produced no result. Request it \
     again if the work still needs doing.";

/// Whether a failed result was synthesized to repair an interrupted call.
pub fn is_abandoned_tool_result(output: &str) -> bool {
    output == ABANDONED_CALL
}

/// Give every tool call that was never answered a failed result, in place.
pub(crate) fn answer_abandoned_calls(messages: &mut Vec<Message>) -> Vec<Message> {
    let mut repairs = Vec::new();
    let mut index = 0;

    while index < messages.len() {
        let calls: Vec<(String, String)> = match &messages[index] {
            Message::Assistant(assistant) => assistant
                .tool_calls()
                .into_iter()
                .map(|(id, name, _)| (id.to_string(), name.to_string()))
                .collect(),
            _ => Vec::new(),
        };

        if calls.is_empty() {
            index += 1;
            continue;
        }

        let mut end = index + 1;
        let mut answered = Vec::new();
        while let Some(Message::ToolResult { tool_call_id, .. }) = messages.get(end) {
            answered.push(tool_call_id.clone());
            end += 1;
        }

        let missing: Vec<Message> = calls
            .into_iter()
            .filter(|(id, _)| !answered.contains(id))
            .map(|(id, name)| Message::tool_result(id, name, ABANDONED_CALL, true))
            .collect();

        let inserted = missing.len();
        for (offset, repair) in missing.into_iter().enumerate() {
            messages.insert(end + offset, repair.clone());
            repairs.push(repair);
        }
        index = end + inserted;
    }

    repairs
}

/// Whether the conversation ends on tool calls that nothing answered.
pub(crate) fn ends_unanswered(messages: &[Message]) -> bool {
    let Some(last) = messages
        .iter()
        .rposition(|message| matches!(message, Message::Assistant(_)))
    else {
        return false;
    };
    let Message::Assistant(assistant) = &messages[last] else {
        unreachable!("the position above is an assistant message");
    };

    let answered: Vec<&str> = messages[last + 1..]
        .iter()
        .filter_map(|message| match message {
            Message::ToolResult { tool_call_id, .. } => Some(tool_call_id.as_str()),
            _ => None,
        })
        .collect();
    assistant
        .tool_calls()
        .iter()
        .any(|(id, ..)| !answered.contains(id))
}

/// The output limit to ask for again after a provider refused a request for asking for more output
/// than the account can pay for: what it said the account can afford, less a tenth, since the price
/// differs between the services a router sends the request to. Nothing when that is no less than
/// what was asked, or too little to answer with.
pub(crate) fn affordable_limit_for(asked: u32, info: &ProviderErrorInfo) -> Option<u32> {
    let affordable = info.affordable_output_tokens?;
    let limit = affordable - affordable / 10;
    (limit >= MIN_AFFORDABLE_OUTPUT && limit < asked).then_some(limit)
}

/// Convenience wrapper for tests and callers holding a formatted provider error string.
pub(crate) fn affordable_limit(asked: u32, error: &str) -> Option<u32> {
    affordable_limit_for(asked, &micro_provider::classify_error(error))
}

/// Extract a transient HTTP status from structured provider error metadata.
pub(crate) fn retryable_status(info: &ProviderErrorInfo) -> Option<u16> {
    info.status
        .filter(|status| RETRYABLE_STATUSES.contains(status))
}

/// How long to wait before trying again: what the provider asked for when it said, otherwise
/// exponential backoff. Nothing when the provider asked for longer than is worth waiting.
pub(crate) fn retry_delay_ms(attempt: u32, info: &ProviderErrorInfo) -> Option<u64> {
    match info.retry_after {
        Some(requested) => {
            let requested_ms = u64::try_from(requested.as_millis()).unwrap_or(u64::MAX);
            (requested_ms <= MAX_REQUESTED_DELAY_MS).then_some(requested_ms)
        }
        None => Some(backoff_ms(attempt)),
    }
}

/// Exponential backoff: 1s, 2s, 4s, … capped at 30s.
pub(crate) fn backoff_ms(attempt: u32) -> u64 {
    (1000u64 << (attempt.saturating_sub(1)).min(20)).min(MAX_RETRY_DELAY_MS)
}
