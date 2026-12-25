use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use serde::Deserialize;

use crate::catalog::{advertised_efforts, has_advertised_reasoning, UNKNOWN_LIMIT};
use crate::{Error, Modality, ModelDef, Result, WireApi};

const PROVIDER: &str = "openai-codex";
const BASE_URL: &str = "https://chatgpt.com/backend-api";
const MODELS_URL: &str = "https://chatgpt.com/backend-api/codex/models";
/// The Codex protocol version implemented by the responses client. The catalog is version gated.
const CLIENT_VERSION: &str = "0.174.0";

#[derive(Deserialize)]
struct CatalogResponse {
    models: Vec<AccountModel>,
}

#[derive(Deserialize)]
struct AccountModel {
    slug: String,
    display_name: Option<String>,
    visibility: String,
    context_window: Option<u32>,
    max_output_tokens: Option<u32>,
    input_modalities: Option<Vec<String>>,
    supported_reasoning_levels: Option<Vec<Effort>>,
    supports_search_tool: Option<bool>,
}

#[derive(Deserialize)]
struct Effort {
    effort: String,
}

pub async fn fetch_codex(
    client: &reqwest::Client,
    token: &str,
    account: &str,
) -> Result<Vec<ModelDef>> {
    let response = client
        .get(MODELS_URL)
        .query(&[("client_version", CLIENT_VERSION)])
        .bearer_auth(token)
        .header("ChatGPT-Account-Id", account)
        .header("originator", "micro")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|source| Error::Http {
            url: MODELS_URL.into(),
            source,
        })?;
    if !response.status().is_success() {
        return Err(Error::ListingStatus {
            provider: PROVIDER,
            status: response.status().as_u16(),
        });
    }
    let body = response.text().await.map_err(|source| Error::Http {
        url: MODELS_URL.into(),
        source,
    })?;
    parse(&body)
}

fn parse(body: &str) -> Result<Vec<ModelDef>> {
    let response: CatalogResponse =
        serde_json::from_str(body).map_err(|error| Error::ListingShape {
            provider: PROVIDER,
            reason: error.to_string(),
        })?;
    let mut ids = HashSet::new();
    Ok(response
        .models
        .into_iter()
        .filter(|model| {
            model.visibility == "list"
                && !model.slug.trim().is_empty()
                && ids.insert(model.slug.clone())
        })
        .map(|model| {
            let thinking = model
                .supported_reasoning_levels
                .map(|levels| advertised_efforts(levels.into_iter().map(|level| level.effort)))
                .unwrap_or_default();
            let input = model.input_modalities.map_or_else(
                || vec![Modality::Text],
                |modes| {
                    modes
                        .into_iter()
                        .filter_map(|mode| match mode.as_str() {
                            "text" => Some(Modality::Text),
                            "image" => Some(Modality::Image),
                            _ => None,
                        })
                        .collect()
                },
            );
            ModelDef {
                name: model.display_name.unwrap_or_else(|| model.slug.clone()),
                id: model.slug,
                provider: PROVIDER.into(),
                api: WireApi::OpenaiResponses,
                base_url: BASE_URL.into(),
                context_window: model.context_window.unwrap_or(UNKNOWN_LIMIT),
                max_output_tokens: model.max_output_tokens.unwrap_or(UNKNOWN_LIMIT),
                reasoning: has_advertised_reasoning(&thinking),
                input,
                output: Vec::new(),
                headers: BTreeMap::new(),
                aliases: Vec::new(),
                cost: Default::default(),
                compat: crate::CompatOverrides {
                    supports_tool_search: model.supports_search_tool,
                    ..Default::default()
                },
                thinking,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Catalog;
    use micro_types::ThinkingLevel;
    #[test]
    fn refresh_removes_retired_account_models_and_preserves_known_and_custom_definitions() {
        let listed = |id: &str| {
            parse(&format!(r#"{{"models":[{{"slug":"{id}","display_name":"{id}","visibility":"list","supports_search_tool":true}}]}}"#)).unwrap()
        };
        let mut catalog = Catalog::bundled();
        let baseline = catalog.get(PROVIDER, "gpt-5.6-sol").unwrap().clone();
        catalog
            .apply_overrides(
                r#"{"providers":{"openai-codex":{"models":[
            {"id":"my-model","base_url":"https://private.example","compat":{"supportsStore":false}},
            {"id":"gpt-5.6-terra","name":"My Terra"}
        ]}}}"#,
            )
            .unwrap();
        let unrelated = catalog.by_provider("anthropic").count();
        catalog.apply_codex_listing(&listed("ephemeral"));
        assert!(catalog.get(PROVIDER, "ephemeral").is_some());
        assert!(catalog.get(PROVIDER, "gpt-5.6-sol").is_none());
        catalog.apply_codex_listing(&listed("gpt-5.6-sol"));
        assert!(catalog.get(PROVIDER, "ephemeral").is_none());
        let restored = catalog.get(PROVIDER, "gpt-5.6-sol").unwrap();
        assert_eq!(restored.cost, baseline.cost);
        assert_eq!(restored.max_output_tokens, baseline.max_output_tokens);
        let mut compat = baseline.compat;
        compat.supports_tool_search = Some(true);
        assert_eq!(restored.compat, compat);
        catalog.apply_codex_listing(&listed("my-model"));
        let custom = catalog.get(PROVIDER, "my-model").unwrap();
        assert_eq!(custom.base_url, "https://private.example");
        assert_eq!(custom.compat.supports_store, Some(false));
        assert_eq!(custom.compat.supports_tool_search, Some(true));
        catalog.apply_codex_listing(&[]);
        assert_eq!(
            catalog
                .get(PROVIDER, "my-model")
                .unwrap()
                .compat
                .supports_tool_search,
            None
        );
        assert!(catalog.get(PROVIDER, "gpt-5.6-terra").is_some());
        assert_eq!(catalog.by_provider("anthropic").count(), unrelated);
    }

    #[test]
    fn catalog_name_survives_blank_or_slug_only_account_labels() {
        let listing = parse(
            r#"{"models":[
            {"slug":"gpt-5.6-sol","display_name":"gpt-5.6-sol","visibility":"list"},
            {"slug":"gpt-5.6-terra","display_name":"  ","visibility":"list"},
            {"slug":"unlisted-model","visibility":"list"}
        ]}"#,
        )
        .unwrap();
        let mut catalog = Catalog::bundled();
        let labels = ["gpt-5.6-sol", "gpt-5.6-terra"].map(|id| {
            (
                id,
                catalog.get(PROVIDER, id).unwrap().display_name().to_owned(),
            )
        });
        catalog.apply_codex_listing(&listing);
        for (id, name) in labels {
            let model = catalog.get(PROVIDER, id).unwrap();
            assert_eq!(model.display_name(), name);
            assert_eq!(model.id, id);
        }
        let unknown = catalog.get(PROVIDER, "unlisted-model").unwrap();
        assert_eq!(unknown.display_name(), "unlisted-model");
    }

    #[test]
    fn account_listing_replaces_bundled_choices_and_keeps_model_specific_efforts() {
        let listing = parse(r#"{"models":[
            {"slug":"gpt-5.6-sol","display_name":"Known","visibility":"list","supported_reasoning_levels":[{"effort":"high"}]},
            {"slug":"new-codex","display_name":"Account model","visibility":"list","context_window":500000,"input_modalities":["text","image"],"supported_reasoning_levels":[{"effort":"none"},{"effort":"low"},{"effort":"x_high"},{"effort":"unrecognized"}]},
            {"slug":"internal","display_name":"Internal","visibility":"hide"}
        ]}"#).unwrap();
        let mut catalog = Catalog::bundled();
        let previous = catalog.get(PROVIDER, "gpt-5.6-sol").unwrap().clone();
        catalog.apply_codex_listing(&listing);
        let known = catalog.get(PROVIDER, "gpt-5.6-sol").unwrap();
        assert_eq!(known.cost, previous.cost);
        assert_eq!(known.display_name(), "Known");
        assert_eq!(known.thinking_levels(), [ThinkingLevel::High]);
        let model = catalog.get(PROVIDER, "new-codex").unwrap();
        assert_eq!(model.context_window, 500_000);
        assert!(model.accepts(Modality::Image));
        assert_eq!(
            model.thinking_levels(),
            [ThinkingLevel::Off, ThinkingLevel::Low, ThinkingLevel::XHigh]
        );
        assert_eq!(model.thinking["xhigh"].as_deref(), Some("x_high"));
        assert_eq!(model.thinking["off"].as_deref(), Some("none"));
        assert!(!model.thinking.contains_key("unrecognized"));
        assert!(catalog.get(PROVIDER, "internal").is_none());
        assert!(catalog.get(PROVIDER, "gpt-5.4").is_none());
        assert!(parse(r#"{"data":[]}"#).is_err());
    }

    #[test]
    fn missing_efforts_preserve_bundled_choices_but_an_empty_list_does_not() {
        let mut catalog = Catalog::bundled();
        let id = "gpt-5.6-sol";
        let before = catalog.get(PROVIDER, id).unwrap().thinking_levels();
        assert!(before.len() > 1);
        let listing = parse(r#"{"models":[{"slug":"gpt-5.6-sol","visibility":"list"}]}"#).unwrap();
        catalog.apply_codex_listing(&listing);
        assert_eq!(catalog.get(PROVIDER, id).unwrap().thinking_levels(), before);

        let listing = parse(r#"{"models":[{"slug":"gpt-5.6-sol","visibility":"list","supported_reasoning_levels":[]}]}"#).unwrap();
        catalog.apply_codex_listing(&listing);
        assert_eq!(
            catalog.get(PROVIDER, id).unwrap().thinking_levels(),
            [ThinkingLevel::Off]
        );
    }
}
