//! The llama.cpp router: a `llama-server` started without a model, which discovers GGUF files,
//! loads and unloads them on request, and downloads more from Hugging Face.
//!
//! Its loaded models are chat models under the `llama.cpp` provider, spoken to over the
//! OpenAI-compatible `/v1`, and each is also a classifier model with the same id.

pub mod config;
pub mod huggingface;

pub use config::configured_url;
pub use config::format_bytes;
pub use config::remember_context_windows;
pub use config::remember_url;
pub use config::remembered_context_windows;
pub use config::Connection;
pub use config::CONNECTION_FILE;
pub use config::CONTEXT_CACHE_FILE;

use micro_auth::AuthStore;
use micro_models::Modality;
use micro_models::ModelCost;
use micro_models::ModelDef;
use micro_models::WireApi;
use serde::Deserialize;
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// The provider id llama.cpp models are listed under.
pub const PROVIDER: &str = "llama.cpp";

/// Where a router is looked for when nothing says otherwise.
pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:8080";

/// The environment variables that point micro at a router and authenticate it.
pub const BASE_URL_ENV: &str = "LLAMA_BASE_URL";
pub const API_KEY_ENV: &str = "LLAMA_API_KEY";

/// The context window assumed of a model nothing says anything about.
const FALLBACK_CONTEXT_WINDOW: u32 = 128_000;

/// How long one request to the router may take before it is given up on.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// How often a load or a download is checked on.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Whether `provider` is served without any credential.
pub fn is_keyless(provider: &str) -> bool {
    provider == PROVIDER
}

/// The key a router was started with, when it was started with one.
pub fn api_key(store: &AuthStore) -> Option<String> {
    let stored = store
        .get(PROVIDER)
        .map(|credential| credential.token().to_string());
    stored
        .or_else(|| std::env::var(API_KEY_ENV).ok())
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
}

/// The router's root address: no trailing slash, no `/v1`, no query.
pub fn normalize_server_url(value: &str) -> Result<String, String> {
    let value = value.trim();
    let Some((scheme, rest)) = value.split_once("://") else {
        return Err(format!("{value} is not a server URL"));
    };
    if scheme != "http" && scheme != "https" {
        return Err("Server URL must use http or https".to_string());
    }
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let rest = rest.trim_end_matches('/');
    let rest = rest
        .strip_suffix("/v1")
        .unwrap_or(rest)
        .trim_end_matches('/');
    if rest.is_empty() {
        return Err(format!("{value} names no host"));
    }
    Ok(format!("{scheme}://{rest}"))
}

/// The OpenAI-compatible address chat requests go to.
pub fn inference_url(server_url: &str) -> String {
    format!("{server_url}/v1")
}

/// What the router says about one model.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RouterModel {
    pub id: String,
    pub status: RouterStatus,
    #[serde(default)]
    pub architecture: Option<RouterArchitecture>,
    /// Where the router found it: a file under `--models-dir`, a preset, or the cache.
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub meta: Option<RouterMeta>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RouterStatus {
    /// `unloaded`, `loading`, `loaded`, `downloading` or `sleeping`.
    pub value: String,
    /// The arguments the model's server was started with.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub failed: bool,
    #[serde(default)]
    pub exit_code: Option<i64>,
    /// Bytes done and expected per file, while downloading.
    #[serde(default)]
    pub progress: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct RouterArchitecture {
    #[serde(default)]
    pub input_modalities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct RouterMeta {
    /// The context window the model is running with.
    #[serde(default)]
    pub n_ctx: Option<u32>,
    /// The context window the model was trained for.
    #[serde(default)]
    pub n_ctx_train: Option<u32>,
    #[serde(default)]
    pub size: Option<u64>,
}

impl RouterModel {
    pub fn is_loaded(&self) -> bool {
        self.status.value == "loaded"
    }

    /// Whether a request may name it: loaded, asleep (a request wakes it), or a preset the router
    /// will load on first use.
    pub fn is_selectable(&self, autoload: bool) -> bool {
        match self.status.value.as_str() {
            "loaded" | "sleeping" => true,
            "unloaded" => {
                autoload && !self.status.failed && self.source.as_deref() == Some("preset")
            }
            _ => false,
        }
    }

    /// The `-c`/`--ctx-size` it was started with.
    fn configured_context_window(&self) -> Option<u32> {
        self.status
            .args
            .windows(2)
            .find(|pair| matches!(pair[0].as_str(), "--ctx-size" | "-c" | "-ctx"))
            .and_then(|pair| pair[1].parse::<u32>().ok())
            .filter(|window| *window > 0)
    }

    /// What the model holds: what it runs with, else what it was started with, else what an
    /// earlier run saw it run with, else what it was trained for.
    pub fn context_window(&self, cached: Option<u32>) -> u32 {
        let meta = self.meta.clone().unwrap_or_default();
        meta.n_ctx
            .filter(|window| *window > 0)
            .or_else(|| self.configured_context_window())
            .or(cached.filter(|window| *window > 0))
            .or(meta.n_ctx_train.filter(|window| *window > 0))
            .unwrap_or(FALLBACK_CONTEXT_WINDOW)
    }

    /// The window the model is actually running with, which is what is worth remembering.
    pub fn runtime_context_window(&self) -> Option<u32> {
        if !self.is_loaded() {
            return None;
        }
        self.meta
            .as_ref()
            .and_then(|meta| meta.n_ctx)
            .filter(|window| *window > 0)
            .or_else(|| self.configured_context_window())
    }

    /// Bytes downloaded so far and in all, across every file, when the router says.
    pub fn download_progress(&self) -> Option<(u64, u64)> {
        progress_totals(self.status.progress.as_ref()?)
    }
}

/// What the router says about itself.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct RouterProps {
    #[serde(default)]
    pub models_autoload: Option<bool>,
    #[serde(default)]
    pub chat_template: Option<String>,
}

/// How far a load or a download has got, for whoever is showing it.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub message: String,
    /// From 0 to 1, when the router says.
    pub ratio: Option<f64>,
    pub detail: Option<String>,
}

fn progress_totals(progress: &Value) -> Option<(u64, u64)> {
    let files = progress.get("progress").unwrap_or(progress).as_object()?;
    let (mut done, mut total) = (0u64, 0u64);
    for entry in files.values() {
        let (Some(file_done), Some(file_total)) = (
            entry.get("done").and_then(Value::as_u64),
            entry.get("total").and_then(Value::as_u64),
        ) else {
            continue;
        };
        done += file_done;
        total += file_total;
    }
    (total > 0).then_some((done, total))
}

/// A connection to one router.
#[derive(Clone)]
pub struct LlamaClient {
    server_url: String,
    api_key: Option<String>,
    http: reqwest::Client,
}

impl LlamaClient {
    pub fn new(server_url: &str, api_key: Option<String>) -> Result<LlamaClient, String> {
        Ok(LlamaClient {
            server_url: normalize_server_url(server_url)?,
            api_key: api_key.filter(|key| !key.trim().is_empty()),
            http: crate::http_client(),
        })
    }

    pub fn server_url(&self) -> &str {
        &self.server_url
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.server_url))
            .timeout(REQUEST_TIMEOUT);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("cannot reach llama.cpp at {}: {error}", self.server_url))?;
        let status = response.status();
        let payload: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let message = payload
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("llama.cpp returned HTTP {}", status.as_u16()));
            return Err(message);
        }
        Ok(payload)
    }

    /// Every model the router knows, and what state each is in. `reload` has it look at its model
    /// directory again first.
    pub async fn list(&self, reload: bool) -> Result<Vec<RouterModel>, String> {
        let path = match reload {
            true => "/models?reload=1",
            false => "/models",
        };
        let payload = self.request(reqwest::Method::GET, path, None).await?;
        let data = payload
            .get("data")
            .and_then(Value::as_array)
            .ok_or("llama.cpp returned an invalid model catalog")?;
        data.iter()
            .map(|entry| {
                serde_json::from_value::<RouterModel>(entry.clone())
                    .map_err(|_| "Server is not running in llama.cpp router mode".to_string())
            })
            .collect()
    }

    /// What the router, or one model's server, says about itself, without loading anything.
    pub async fn props(&self, model: Option<&str>) -> Result<RouterProps, String> {
        let path = match model {
            Some(model) => format!("/props?model={}&autoload=false", encode(model)),
            None => "/props".to_string(),
        };
        let payload = self.request(reqwest::Method::GET, &path, None).await?;
        Ok(serde_json::from_value(payload).unwrap_or_default())
    }

    pub async fn load(&self, model: &str) -> Result<(), String> {
        self.request(
            reqwest::Method::POST,
            "/models/load",
            Some(json!({ "model": model })),
        )
        .await
        .map(|_| ())
    }

    pub async fn unload(&self, model: &str) -> Result<(), String> {
        self.request(
            reqwest::Method::POST,
            "/models/unload",
            Some(json!({ "model": model })),
        )
        .await
        .map(|_| ())
    }

    /// Have the router fetch `owner/repository[:quant]` from Hugging Face.
    pub async fn download(&self, model: &str) -> Result<(), String> {
        self.request(
            reqwest::Method::POST,
            "/models",
            Some(json!({ "model": model })),
        )
        .await
        .map(|_| ())
    }

    /// Unload `model` and wait until the router says it is.
    pub async fn unload_and_wait(&self, model: &str) -> Result<(), String> {
        self.unload(model).await?;
        loop {
            let listed = self.list(false).await?;
            match listed.iter().find(|entry| entry.id == model) {
                Some(entry) if entry.status.value != "unloaded" => {
                    tokio::time::sleep(POLL_INTERVAL).await
                }
                _ => return Ok(()),
            }
        }
    }

    /// Load `model` and wait until it is serving, reporting each state it passes through.
    pub async fn load_and_wait(
        &self,
        model: &str,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<RouterModel, String> {
        self.load(model).await?;
        on_progress(Progress {
            message: "Loading model".to_string(),
            ratio: None,
            detail: None,
        });
        loop {
            let listed = self.list(false).await?;
            let Some(entry) = listed.into_iter().find(|entry| entry.id == model) else {
                return Err(format!("the router no longer lists {model}"));
            };
            if entry.is_loaded() {
                return Ok(entry);
            }
            if entry.status.failed {
                return Err(match entry.status.exit_code {
                    Some(code) => format!("Model exited with code {code}"),
                    None => "Model failed to load".to_string(),
                });
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    /// Download `model` and wait until the router lists it, reporting the bytes as they arrive.
    pub async fn download_and_wait(
        &self,
        model: &str,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<Vec<RouterModel>, String> {
        self.download(model).await?;
        on_progress(Progress {
            message: "Downloading model".to_string(),
            ratio: None,
            detail: None,
        });
        let mut seen_downloading = false;
        let mut polls = 0;
        loop {
            let listed = self.list(false).await?;
            polls += 1;
            let entry = listed.iter().find(|entry| entry.id == model);
            match entry {
                Some(entry) if entry.status.value == "downloading" => {
                    seen_downloading = true;
                    if let Some((done, total)) = entry.download_progress() {
                        on_progress(Progress {
                            message: "Downloading model".to_string(),
                            ratio: Some(done as f64 / total as f64),
                            detail: Some(format!(
                                "{} / {}",
                                format_bytes(done),
                                format_bytes(total)
                            )),
                        });
                    }
                }
                Some(entry) if entry.status.failed => {
                    return Err(format!("the router could not download {model}"));
                }
                Some(_) if seen_downloading || polls >= 2 => return self.list(true).await,
                _ => {}
            }
            tokio::time::sleep(POLL_INTERVAL * 2).await;
        }
    }

    /// The router's models as catalog entries: a chat model and a classifier model for each one a
    /// request may name, with the context windows remembered from earlier runs filling in what an
    /// unloaded model cannot say.
    pub async fn catalog_models(
        &self,
        remembered: &BTreeMap<String, u32>,
    ) -> Result<Vec<ModelDef>, String> {
        let listed = self.list(false).await?;
        let autoload = match listed.iter().any(|model| {
            model.status.value == "unloaded" && model.source.as_deref() == Some("preset")
        }) {
            true => self
                .props(None)
                .await
                .ok()
                .and_then(|props| props.models_autoload)
                .unwrap_or(false),
            false => false,
        };

        let mut models = Vec::new();
        for model in listed.iter().filter(|model| model.is_selectable(autoload)) {
            // Only a loaded model gives its template without being woken or loaded for it.
            let props = match model.is_loaded() {
                true => self.props(Some(&model.id)).await.ok(),
                false => None,
            };
            let cached = remembered.get(&model.id).copied();
            models.push(chat_model(model, &self.server_url, props.as_ref(), cached));
            models.push(classifier_model(model, &self.server_url, cached));
        }
        Ok(models)
    }
}

/// One router model as a chat model.
pub fn chat_model(
    model: &RouterModel,
    server_url: &str,
    props: Option<&RouterProps>,
    cached_context_window: Option<u32>,
) -> ModelDef {
    let context_window = model.context_window(cached_context_window);
    let reasoning = props
        .and_then(|props| props.chat_template.as_deref())
        .is_some_and(|template| template.contains("enable_thinking"));
    let images = model
        .architecture
        .as_ref()
        .is_some_and(|architecture| architecture.input_modalities.iter().any(|m| m == "image"));
    let mut thinking = BTreeMap::new();
    if reasoning {
        for (level, value) in [
            ("off", Some("off")),
            ("minimal", None),
            ("low", None),
            ("medium", Some("medium")),
            ("high", None),
            ("xhigh", None),
        ] {
            thinking.insert(level.to_string(), value.map(str::to_string));
        }
    }
    // llama-server takes `max_tokens`, reports usage while streaming, and switches thinking through
    // the chat template rather than a reasoning effort.
    let compat = micro_models::CompatOverrides {
        supports_store: Some(false),
        supports_developer_role: Some(false),
        supports_reasoning_effort: Some(false),
        supports_usage_in_streaming: Some(true),
        supports_strict_mode: Some(false),
        max_tokens_field: Some(micro_types::MaxTokensField::MaxTokens),
        thinking_format: reasoning.then_some(micro_types::ThinkingFormat::QwenChatTemplate),
        ..Default::default()
    };
    ModelDef {
        id: model.id.clone(),
        name: model.id.clone(),
        provider: PROVIDER.to_string(),
        api: WireApi::OpenaiCompletions,
        base_url: inference_url(server_url),
        context_window,
        max_output_tokens: context_window,
        reasoning,
        input: match images {
            true => vec![Modality::Text, Modality::Image],
            false => vec![Modality::Text],
        },
        output: Vec::new(),
        headers: BTreeMap::new(),
        aliases: Vec::new(),
        cost: ModelCost::default(),
        compat,
        thinking,
    }
}

/// The same router model as a classifier, read from next-token label probabilities.
pub fn classifier_model(
    model: &RouterModel,
    server_url: &str,
    cached_context_window: Option<u32>,
) -> ModelDef {
    let context_window = model.context_window(cached_context_window);
    ModelDef {
        id: model.id.clone(),
        name: model.id.clone(),
        provider: PROVIDER.to_string(),
        api: WireApi::LlamaCppClassify,
        base_url: server_url.to_string(),
        context_window,
        max_output_tokens: 1,
        reasoning: false,
        input: vec![Modality::Text],
        output: Vec::new(),
        headers: BTreeMap::new(),
        aliases: Vec::new(),
        cost: ModelCost::default(),
        compat: Default::default(),
        thinking: BTreeMap::new(),
    }
}

/// Percent-encode one query value.
pub(crate) fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn router_model(value: Value) -> RouterModel {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_server_url_is_reduced_to_its_root() {
        assert_eq!(
            normalize_server_url("http://127.0.0.1:8080/v1/").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_server_url(" https://llama.local/?x=1 ").unwrap(),
            "https://llama.local"
        );
        assert!(normalize_server_url("ftp://x").is_err());
        assert!(normalize_server_url("nothing").is_err());
    }

    /// What a model runs with beats what it was started with, which beats what an earlier run saw,
    /// which beats what it was trained for.
    #[test]
    fn the_context_window_comes_from_the_best_source_at_hand() {
        let running = router_model(json!({
            "id": "a", "status": { "value": "loaded", "args": ["-c", "8192"] },
            "meta": { "n_ctx": 16384, "n_ctx_train": 131072 },
        }));
        assert_eq!(running.context_window(Some(4096)), 16384);
        assert_eq!(running.runtime_context_window(), Some(16384));

        let started = router_model(json!({
            "id": "a", "status": { "value": "unloaded", "args": ["--ctx-size", "8192"] },
        }));
        assert_eq!(started.context_window(Some(4096)), 8192);
        assert_eq!(started.runtime_context_window(), None);

        let preset = router_model(json!({
            "id": "a", "status": { "value": "unloaded" }, "meta": { "n_ctx_train": 131072 },
        }));
        assert_eq!(preset.context_window(Some(32768)), 32768);
        assert_eq!(preset.context_window(None), 131072);
    }

    #[test]
    fn only_models_a_request_can_reach_are_selectable() {
        let model = |status: &str, source: &str| {
            router_model(json!({ "id": "a", "status": { "value": status }, "source": source }))
        };
        assert!(model("loaded", "dir").is_selectable(false));
        assert!(model("sleeping", "dir").is_selectable(false));
        assert!(!model("unloaded", "dir").is_selectable(true));
        assert!(!model("unloaded", "preset").is_selectable(false));
        assert!(model("unloaded", "preset").is_selectable(true));
        assert!(!model("loading", "dir").is_selectable(true));
    }

    #[test]
    fn a_router_model_is_a_chat_model_and_a_classifier() {
        let model = router_model(json!({
            "id": "qwen3", "status": { "value": "loaded" },
            "architecture": { "input_modalities": ["text", "image"] },
            "meta": { "n_ctx": 32768 },
        }));
        let props = RouterProps {
            models_autoload: None,
            chat_template: Some("{% if enable_thinking %}".into()),
        };
        let chat = chat_model(&model, "http://127.0.0.1:8080", Some(&props), None);
        assert_eq!(chat.base_url, "http://127.0.0.1:8080/v1");
        assert_eq!(chat.context_window, 32768);
        assert!(chat.reasoning);
        assert_eq!(chat.input, vec![Modality::Text, Modality::Image]);
        assert_eq!(chat.kind(), micro_models::ModelType::Chat);

        let classifier = classifier_model(&model, "http://127.0.0.1:8080", None);
        assert_eq!(classifier.kind(), micro_models::ModelType::Classifier);
        assert_eq!(classifier.base_url, "http://127.0.0.1:8080");
    }

    #[test]
    fn download_progress_adds_up_every_file() {
        let model = router_model(json!({
            "id": "a",
            "status": { "value": "downloading", "progress": {
                "a.gguf": { "done": 512, "total": 1024 },
                "b.gguf": { "done": 0, "total": 1024 },
            }},
        }));
        assert_eq!(model.download_progress(), Some((512, 2048)));
        assert_eq!(format_bytes(2048), "2.00 KiB");
        assert_eq!(format_bytes(20 * 1024 * 1024), "20.0 MiB");
    }

    #[test]
    fn running_context_windows_are_remembered_between_runs() {
        let dir = std::env::temp_dir().join(format!("micro-llama-context-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loaded = router_model(json!({
            "id": "a", "status": { "value": "loaded" }, "meta": { "n_ctx": 8192 },
        }));
        let unloaded = router_model(json!({ "id": "b", "status": { "value": "unloaded" } }));
        remember_context_windows(&dir, &[loaded, unloaded]).unwrap();

        let remembered = remembered_context_windows(&dir);
        assert_eq!(remembered.get("a"), Some(&8192));
        assert_eq!(remembered.get("b"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
