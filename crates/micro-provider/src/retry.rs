//! What a provider says about when to ask again.

use reqwest::header::HeaderMap;
use serde_json::Value;
use std::time::Duration;
use std::time::SystemTime;

/// Introduces the wait a provider asked for, at the end of the error its refusal is reported as.
const RETRY_AFTER_MARKER: &str = "[retry after ";

/// How OpenRouter states the output an account can still pay for when it refuses a request for
/// asking more than that.
const AFFORDABLE_MARKER: &str = "can only afford ";

/// How long a provider asked to be left alone before the request is tried again.
///
/// `retry-after-ms` is read first, then `retry-after` as a number of seconds or an HTTP date. A
/// date already past asks for no wait at all. A value that is none of these says nothing.
pub fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };

    if let Some(milliseconds) = header("retry-after-ms").and_then(non_negative) {
        return Some(Duration::from_secs_f64(milliseconds / 1000.0));
    }

    let value = header("retry-after")?;
    if let Some(seconds) = non_negative(value) {
        return Some(Duration::from_secs_f64(seconds));
    }
    let at = httpdate::parse_http_date(value).ok()?;
    Some(at.duration_since(now).unwrap_or_default())
}

fn non_negative(value: &str) -> Option<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && *number >= 0.0)
}

/// Structured retry and affordability metadata extracted from a provider failure.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderErrorInfo {
    /// HTTP status code returned by the provider, if any.
    pub status: Option<u16>,
    /// Delay requested by the provider via `retry-after` / `retry-after-ms`, if any.
    pub retry_after: Option<Duration>,
    /// Maximum output tokens the account can still afford, when refused for credits.
    pub affordable_output_tokens: Option<u32>,
}

/// Structured HTTP refusal from a provider.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{label} returned {status}: {message}{}", format_retry_after(*.retry_after))]
pub struct ProviderRefusal {
    pub label: String,
    pub status: u16,
    pub message: String,
    pub retry_after: Option<Duration>,
    pub affordable_output_tokens: Option<u32>,
}

impl ProviderRefusal {
    pub fn info(&self) -> ProviderErrorInfo {
        ProviderErrorInfo {
            status: Some(self.status),
            retry_after: self.retry_after,
            affordable_output_tokens: self.affordable_output_tokens,
        }
    }
}

fn format_retry_after(wait: Option<Duration>) -> String {
    match wait {
        Some(wait) => format!(" {RETRY_AFTER_MARKER}{}ms]", wait.as_millis()),
        None => String::new(),
    }
}

/// Build a structured [`ProviderRefusal`] from an unsuccessful HTTP response.
pub(crate) async fn refusal_details(label: &str, response: reqwest::Response) -> ProviderRefusal {
    let status = response.status().as_u16();
    let wait = retry_after(response.headers(), SystemTime::now());
    let body = response.text().await.unwrap_or_default();
    let message = said(&body);
    let affordable = affordable_output_tokens(&message);
    ProviderRefusal {
        label: label.to_string(),
        status,
        message,
        retry_after: wait,
        affordable_output_tokens: affordable,
    }
}

/// The error an unsuccessful response is reported as: who refused, with what status and what it
/// said, and how long it asked to be left alone when it said.
pub(crate) async fn refusal(label: &str, response: reqwest::Response) -> String {
    refusal_details(label, response).await.to_string()
}

/// What a refusal's body says, read from the error message services wrap in JSON, with the
/// upstream detail OpenRouter attaches when it only relays a failure. A body with no message in
/// that shape is given whole.
fn said(body: &str) -> String {
    let body = body.trim();
    let Ok(json) = serde_json::from_str::<Value>(body) else {
        return body.to_string();
    };
    let error = json.get("error").unwrap_or(&json);
    let Some(message) = error.get("message").and_then(Value::as_str) else {
        return body.to_string();
    };
    match error
        .pointer("/metadata/raw")
        .and_then(Value::as_str)
        .filter(|raw| !raw.trim().is_empty())
    {
        Some(raw) => format!("{message}: {}", raw.trim()),
        None => message.to_string(),
    }
}

/// The output tokens a provider said the account can still pay for, when it refused a request for
/// asking for more.
pub fn affordable_output_tokens(error: &str) -> Option<u32> {
    let start = error.find(AFFORDABLE_MARKER)? + AFFORDABLE_MARKER.len();
    let digits: String = error[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The wait a provider asked for, as `refusal` recorded it in an error.
pub fn requested_retry_delay(error: &str) -> Option<Duration> {
    let start = error.rfind(RETRY_AFTER_MARKER)? + RETRY_AFTER_MARKER.len();
    let milliseconds = error[start..].strip_suffix("ms]")?.parse::<u64>().ok()?;
    Some(Duration::from_millis(milliseconds))
}

/// Extract structured retry/affordability metadata from a provider error string.
///
/// Centralizes fallback parsing of formatted [`ProviderRefusal`] messages so downstream
/// crates (such as `micro-agent`) never scrape wire error strings directly.
pub fn classify_error(error: &str) -> ProviderErrorInfo {
    let status = error
        .split("returned ")
        .nth(1)
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|digits| digits.parse::<u16>().ok());
    ProviderErrorInfo {
        status,
        retry_after: requested_retry_delay(error),
        affordable_output_tokens: affordable_output_tokens(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    #[test]
    fn seconds_are_read_as_a_wait() {
        let now = SystemTime::now();
        assert_eq!(
            retry_after(&headers(&[("retry-after", "7")]), now),
            Some(Duration::from_secs(7))
        );
        assert_eq!(
            retry_after(&headers(&[("retry-after", "1.5")]), now),
            Some(Duration::from_millis(1500))
        );
    }

    #[test]
    fn milliseconds_are_preferred_over_seconds() {
        let wait = retry_after(
            &headers(&[("retry-after-ms", "250"), ("retry-after", "9")]),
            SystemTime::now(),
        );
        assert_eq!(wait, Some(Duration::from_millis(250)));
    }

    #[test]
    fn an_http_date_is_read_as_the_time_until_it() {
        let now = httpdate::parse_http_date("Wed, 21 Oct 2026 07:28:00 GMT").unwrap();
        let wait = retry_after(
            &headers(&[("retry-after", "Wed, 21 Oct 2026 07:28:30 GMT")]),
            now,
        );
        assert_eq!(wait, Some(Duration::from_secs(30)));

        let past = retry_after(
            &headers(&[("retry-after", "Wed, 21 Oct 2026 07:27:00 GMT")]),
            now,
        );
        assert_eq!(past, Some(Duration::ZERO));
    }

    #[test]
    fn an_unreadable_value_says_nothing() {
        let now = SystemTime::now();
        assert_eq!(
            retry_after(&headers(&[("retry-after", "soon-ish")]), now),
            None
        );
        assert_eq!(retry_after(&headers(&[("retry-after", "-3")]), now), None);
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
    }

    #[test]
    fn a_refusal_gives_the_message_a_service_wraps_in_json() {
        assert_eq!(
            said(r#"{"error":{"message":"Reasoning is mandatory for this endpoint.","code":400}}"#),
            "Reasoning is mandatory for this endpoint."
        );
        assert_eq!(
            said(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#),
            "Overloaded"
        );
        assert_eq!(said(r#"{"message":"Too many tokens"}"#), "Too many tokens");
    }

    #[test]
    fn a_relayed_failure_keeps_the_upstream_detail() {
        let body = r#"{"error":{"message":"Provider returned error","code":400,
            "metadata":{"raw":"{\"detail\":\"bad tool schema\"}","provider_name":"Z.AI"}}}"#;
        assert_eq!(
            said(body),
            r#"Provider returned error: {"detail":"bad tool schema"}"#
        );
    }

    #[test]
    fn a_body_without_a_message_is_given_whole() {
        assert_eq!(said("  upstream timed out \n"), "upstream timed out");
        assert_eq!(said(r#"{"detail":"nope"}"#), r#"{"detail":"nope"}"#);
    }

    #[test]
    fn the_affordable_output_is_read_from_a_credit_refusal() {
        let error = "openrouter returned 402: This request requires more credits, or fewer \
                     max_tokens. You requested up to 532855 tokens, but can only afford 120362. \
                     To increase, visit https://openrouter.ai/settings/credits";
        assert_eq!(affordable_output_tokens(error), Some(120_362));
        assert_eq!(
            affordable_output_tokens("openrouter returned 402: no credits"),
            None
        );
    }

    #[test]
    fn the_recorded_wait_is_read_back_from_the_error() {
        let error = "Anthropic returned 429: {\"error\":\"slow down\"} [retry after 12000ms]";
        assert_eq!(
            requested_retry_delay(error),
            Some(Duration::from_millis(12_000))
        );
        assert_eq!(
            requested_retry_delay("Anthropic returned 429: slow down"),
            None
        );
    }
}
