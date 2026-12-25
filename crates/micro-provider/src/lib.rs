//! Provider clients.

mod anthropic;
mod bedrock;
mod classify;
mod codex;
mod constrained_sampling;
mod credential;
mod eventstream;
mod gemini;
mod images;
mod json;
pub mod llama_cpp;
mod observe;
mod openai;
mod registry;
mod request;
mod retry;
mod runtime;
mod sigv4;
mod sse;
mod typed;
mod vertex;

pub use anthropic::Anthropic;
pub use classify::classify;
pub use codex::Codex;
pub use codex::Transport;
pub use credential::ApiKey;
pub use gemini::Gemini;
pub use images::generate_images;
pub use observe::watch_provider_events;
pub use observe::ProviderEvent;
pub use openai::OpenAi;
pub use registry::client_for;
pub use registry::client_for_model;
pub use registry::known_providers;
pub use registry::provider_info;
pub use registry::resolve;
pub use registry::ProviderInfo;
pub use registry::ResolveError;
pub use registry::ResolvedProvider;
pub use retry::affordable_output_tokens;
pub use retry::classify_error;
pub use retry::requested_retry_delay;
pub use retry::retry_after;
pub use retry::ProviderErrorInfo;
pub use retry::ProviderRefusal;
pub use runtime::model_call_event;
pub use runtime::ModelRuntime;
pub use sse::SseEvent;
pub use typed::AssistantImages;
pub use typed::BoolCriteria;
pub use typed::ClassifierAnswer;
pub use typed::ClassifierContext;
pub use typed::ClassifierQuestion;
pub use typed::ClassifierResult;
pub use typed::ClassifyOptions;
pub use typed::ImagesContent;
pub use typed::ImagesContext;
pub use typed::Ordered;
pub use typed::Outcome;
pub use typed::PricedUsage;
pub use typed::UsageCost;

/// Re-exported so a caller that renders a provider picker needs only this crate.
pub use micro_auth::AuthMethod;

use micro_types::Context;
use micro_types::Model;
use micro_types::StreamEvent;
use tokio::sync::mpsc::UnboundedReceiver;

/// Starts streaming requests against one wire format.
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;

    fn stream(
        &self,
        model: Model,
        context: Context,
        api_key: String,
    ) -> UnboundedReceiver<StreamEvent>;

    /// Prepare the provider body for this credential.
    fn request_payload(
        &self,
        model: &Model,
        context: &Context,
        api_key: &str,
    ) -> Result<serde_json::Value, String> {
        let _ = api_key;
        Ok(self.payload(model, context))
    }

    /// Send an already-prepared payload.
    fn stream_prepared(
        &self,
        model: Model,
        context: Context,
        api_key: String,
        payload: serde_json::Value,
    ) -> UnboundedReceiver<StreamEvent> {
        let _ = payload;
        self.stream(model, context, api_key)
    }

    /// The body [`Provider::stream`] would send for this model and this context.
    fn payload(&self, model: &Model, context: &Context) -> serde_json::Value;
}

pub(crate) fn error_stream(message: String) -> UnboundedReceiver<StreamEvent> {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let _ = sender.send(StreamEvent::Error { message });
    receiver
}

/// Shared `Provider::stream` implementation: prepare the payload, then delegate to
/// `stream_prepared` (or return an error stream if payload preparation fails).
pub(crate) fn stream_with_payload<P: Provider + ?Sized>(
    provider: &P,
    model: Model,
    context: Context,
    api_key: String,
) -> UnboundedReceiver<StreamEvent> {
    let payload = match provider.request_payload(&model, &context, &api_key) {
        Ok(payload) => payload,
        Err(error) => return error_stream(error),
    };
    provider.stream_prepared(model, context, api_key, payload)
}

/// Spawn a streaming provider task, forwarding any `Err` as [`StreamEvent::Error`].
pub(crate) fn spawn_stream<F, Fut>(work: F) -> UnboundedReceiver<StreamEvent>
where
    F: FnOnce(tokio::sync::mpsc::UnboundedSender<StreamEvent>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        if let Err(message) = work(sender.clone()).await {
            let _ = sender.send(StreamEvent::Error { message });
        }
    });
    receiver
}

/// How long a request may go without producing anything before it is given up on.
static IDLE_TIMEOUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(120);

/// Set the idle timeout every provider built from here on will use.
pub fn set_idle_timeout(seconds: u64) {
    IDLE_TIMEOUT.store(seconds.max(1), std::sync::atomic::Ordering::Relaxed);
}

pub fn idle_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(IDLE_TIMEOUT.load(std::sync::atomic::Ordering::Relaxed))
}

/// An HTTP client that gives up on a connection that has gone quiet, pooled per timeout setting.
pub fn http_client() -> reqwest::Client {
    static POOL: std::sync::Mutex<Option<(u64, reqwest::Client)>> = std::sync::Mutex::new(None);
    let timeout_secs = IDLE_TIMEOUT.load(std::sync::atomic::Ordering::Relaxed);
    let mut guard = POOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_secs, client)) = guard.as_ref() {
        if *cached_secs == timeout_secs {
            return client.clone();
        }
    }
    let client = reqwest::Client::builder()
        .read_timeout(std::time::Duration::from_secs(timeout_secs))
        .build()
        .unwrap_or_default();
    *guard = Some((timeout_secs, client.clone()));
    client
}

/// Attach a model's declared custom headers onto a request.
pub(crate) fn with_model_headers(
    mut request: reqwest::RequestBuilder,
    model: &Model,
) -> reqwest::RequestBuilder {
    for (name, value) in &model.headers {
        request = request.header(name.as_str(), value.as_str());
    }
    request
}

/// Whether a provider/base_url pair targets GitHub Copilot.
pub(crate) fn is_copilot_endpoint(provider: &str, base_url: &str) -> bool {
    provider == micro_auth::GITHUB_COPILOT || base_url.contains("githubcopilot.com")
}

/// Who initiated the latest message for GitHub Copilot billing headers.
pub(crate) fn copilot_initiator(messages: &[micro_types::Message]) -> &'static str {
    match messages.last() {
        Some(micro_types::Message::User { .. }) => "user",
        _ => "agent",
    }
}

/// Whether any message in the conversation carries an image block.
pub(crate) fn carries_images(messages: &[micro_types::Message]) -> bool {
    messages.iter().any(|message| match message {
        micro_types::Message::User { content, .. }
        | micro_types::Message::ToolResult { content, .. } => content
            .iter()
            .any(|block| matches!(block, micro_types::ContentBlock::Image { .. })),
        micro_types::Message::Assistant(_) => false,
    })
}

/// Attach GitHub Copilot initiator/intent/vision headers when targeting Copilot.
pub(crate) fn with_copilot_headers(
    mut request: reqwest::RequestBuilder,
    provider: &str,
    base_url: &str,
    messages: &[micro_types::Message],
) -> reqwest::RequestBuilder {
    if !is_copilot_endpoint(provider, base_url) {
        return request;
    }
    request = request
        .header("x-initiator", copilot_initiator(messages))
        .header("openai-intent", "conversation-edits");
    if carries_images(messages) {
        request = request.header("copilot-vision-request", "true");
    }
    request
}

/// What micro tells a service about itself.
pub fn attribution(base_url: &str) -> &'static [(&'static str, &'static str)] {
    const OPENROUTER: &[(&str, &str)] = &[
        ("HTTP-Referer", "https://github.com/rmonvfer/micro"),
        ("X-OpenRouter-Title", "micro"),
        ("X-OpenRouter-Categories", "cli-agent"),
    ];
    const NVIDIA: &[(&str, &str)] = &[("X-BILLING-INVOKE-ORIGIN", "micro")];
    const CLOUDFLARE: &[(&str, &str)] = &[("User-Agent", "micro")];

    match host_of(base_url).as_deref() {
        Some("openrouter.ai") => OPENROUTER,
        Some("integrate.api.nvidia.com") => NVIDIA,
        Some("api.cloudflare.com" | "gateway.ai.cloudflare.com") => CLOUDFLARE,
        _ => &[],
    }
}

/// The host an address names, for deciding what a service is without matching on the whole of its
/// URL.
fn host_of(base_url: &str) -> Option<String> {
    let rest = base_url.split_once("://").map(|(_, rest)| rest)?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = host.split_once(':').map_or(host, |(host, _)| host);
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Say which program is asking, where the service reads it.
pub(crate) fn with_attribution(
    mut request: reqwest::RequestBuilder,
    base_url: &str,
) -> reqwest::RequestBuilder {
    for (name, value) in attribution(base_url) {
        request = request.header(*name, *value);
    }
    request
}

/// Say which program is asking, then put the caller's own headers on top.
pub(crate) fn with_carried_headers(
    request: reqwest::RequestBuilder,
    context: &micro_types::Context,
    base_url: &str,
) -> reqwest::RequestBuilder {
    let mut request = with_attribution(request, base_url);
    for (name, value) in &context.headers {
        request = request.header(name.as_str(), value.as_str());
    }
    request
}

#[cfg(test)]
mod attribution_tests {
    use super::*;

    /// A service that reads which client is asking is told micro, and one that does not is told
    /// nothing.
    #[test]
    fn a_request_says_which_program_made_it() {
        let named =
            |url: &str| -> Vec<&str> { attribution(url).iter().map(|(name, _)| *name).collect() };

        assert_eq!(
            named("https://openrouter.ai/api/v1"),
            vec![
                "HTTP-Referer",
                "X-OpenRouter-Title",
                "X-OpenRouter-Categories"
            ]
        );
        assert_eq!(
            attribution("https://openrouter.ai/api/v1")[1].1,
            "micro",
            "listed under its own name"
        );
        assert_eq!(
            named("https://integrate.api.nvidia.com/v1"),
            vec!["X-BILLING-INVOKE-ORIGIN"]
        );
        assert_eq!(
            named("https://gateway.ai.cloudflare.com/v1/x/y"),
            vec!["User-Agent"]
        );
        assert!(named("https://api.anthropic.com/v1").is_empty());
        assert!(named("https://api.openai.com/v1").is_empty());
    }

    /// The host decides.
    #[test]
    fn the_host_is_read_from_the_address_and_nothing_else() {
        assert_eq!(
            host_of("https://openrouter.ai:443/api").as_deref(),
            Some("openrouter.ai")
        );
        assert_eq!(
            host_of("https://user@OpenRouter.AI/api").as_deref(),
            Some("openrouter.ai")
        );
        assert_eq!(host_of("not a url").as_deref(), None);
        assert!(attribution("https://example.test/openrouter.ai").is_empty());
    }
}
