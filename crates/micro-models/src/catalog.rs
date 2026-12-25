use std::collections::BTreeMap;
use std::sync::LazyLock;

use micro_types::ThinkingLevel;
use serde::{Deserialize, Serialize};

use crate::cost::{ModelCost, ModelPricingExt, RequestCost, TokenUsage};
use crate::error::{Error, Result};

/// Map an advertised list to selectable levels without assuming any unlisted levels.
pub(crate) fn advertised_efforts(
    efforts: impl IntoIterator<Item = String>,
) -> BTreeMap<String, Option<String>> {
    let mut map: BTreeMap<_, _> = ThinkingLevel::ALL
        .into_iter()
        .map(|level| (level.as_str().to_owned(), None))
        .collect();
    for effort in efforts {
        let level = match effort.as_str() {
            "none" => Some(ThinkingLevel::Off),
            "x_high" | "x-high" => Some(ThinkingLevel::XHigh),
            name => ThinkingLevel::named(name),
        };
        if let Some(level) = level {
            map.entry(level.as_str().to_owned())
                .or_default()
                .get_or_insert(effort);
        }
    }
    map
}

pub(crate) fn has_advertised_reasoning(thinking: &BTreeMap<String, Option<String>>) -> bool {
    thinking
        .iter()
        .any(|(level, wire)| level != ThinkingLevel::Off.as_str() && wire.is_some())
}

/// Providers are listed in this order wherever the catalog is presented as a whole.
const PROVIDER_ORDER: &[&str] = &[
    "openrouter",
    "github-copilot",
    "google",
    "anthropic",
    "openai-codex",
];

/// The wire protocol a model speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireApi {
    AnthropicMessages,
    OpenaiCompletions,
    OpenaiResponses,
    GoogleGenerativeAi,
    /// Amazon Bedrock's Converse Stream.
    BedrockConverseStream,
    /// Google Vertex AI: the Gemini shape, addressed under a project and a location.
    GoogleVertex,
    /// Image generation over OpenRouter's chat completions endpoint.
    OpenrouterImages,
    /// Image generation over OpenRouter’s dedicated images endpoint.
    OpenrouterImageGenerations,
    /// TypeSafe's System One classification protocol, which OpenRouter, Vercel AI Gateway and
    /// OpenCode also serve.
    TypesafeSystemOne,
    /// System One wrapped in Cloudflare Workers AI's run envelope.
    CloudflareWorkersAiSystemOne,
}

impl WireApi {
    /// What a model speaking this protocol is for.
    pub fn model_type(self) -> ModelType {
        match self {
            WireApi::OpenrouterImages | WireApi::OpenrouterImageGenerations => ModelType::Image,
            WireApi::TypesafeSystemOne | WireApi::CloudflareWorkersAiSystemOne => {
                ModelType::Classifier
            }
            _ => ModelType::Chat,
        }
    }
}

/// What a catalog entry is for, which decides the operation that accepts it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelType {
    /// A conversation partner: the models `/model` offers.
    #[default]
    Chat,
    /// Generates images from a prompt and optional input images.
    Image,
    /// Answers typed questions about JSON state with probabilities.
    Classifier,
}

impl ModelType {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelType::Chat => "chat",
            ModelType::Image => "image",
            ModelType::Classifier => "classifier",
        }
    }

    /// Read the name [`ModelType::as_str`] gives.
    pub fn parse(name: &str) -> Option<ModelType> {
        match name {
            "chat" => Some(ModelType::Chat),
            "image" => Some(ModelType::Image),
            "classifier" => Some(ModelType::Classifier),
            _ => None,
        }
    }
}

/// A kind of content a model accepts as input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modality {
    Text,
    Image,
    Audio,
    Video,
    Pdf,
}

#[cfg(test)]
use crate::cost::ModelCostTier;

/// A model plus everything needed to call it and to price the call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelDef {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub api: WireApi,
    pub base_url: String,
    pub context_window: u32,
    pub max_output_tokens: u32,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub input: Vec<Modality>,
    /// What an image model returns: always images, and text when it can also write.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output: Vec<Modality>,
    /// Extra headers this model requires, on top of authentication.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Short names a user may type instead of the full id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub cost: ModelCost,
    /// Where this service differs from the protocol it answers.
    #[serde(default, skip_serializing_if = "crate::CompatOverrides::is_empty")]
    pub compat: crate::CompatOverrides,
    /// What this model calls each thinking level.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub thinking: BTreeMap<String, Option<String>>,
}

impl ModelDef {
    pub fn display_name(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() {
            &self.id
        } else {
            name
        }
    }

    /// The `provider/id` form, which is unique across the catalog.
    pub fn qualified_id(&self) -> String {
        format!("{}/{}", self.provider, self.id)
    }

    pub fn accepts(&self, modality: Modality) -> bool {
        self.input.contains(&modality)
    }

    /// What this model is for, which its protocol decides.
    pub fn kind(&self) -> ModelType {
        self.api.model_type()
    }

    /// Price a single request against this model.
    pub fn price(&self, usage: TokenUsage) -> RequestCost {
        self.cost.price(usage)
    }

    /// The thinking levels this model can be asked for, from least to most reasoning.
    pub fn thinking_levels(&self) -> Vec<micro_types::ThinkingLevel> {
        micro_types::supported_thinking_levels(self.reasoning, &self.thinking)
    }

    /// The runtime handle a provider needs in order to issue a request, reasoning at the level
    /// asked for when this model offers it and at the nearest level it offers otherwise.
    pub fn to_runtime(&self, thinking: micro_types::ThinkingLevel) -> micro_types::Model {
        micro_types::Model {
            id: self.id.clone(),
            provider: self.provider.clone(),
            base_url: self.base_url.clone(),
            max_tokens: self.max_output_tokens,
            thinking: micro_types::clamp_thinking_level(&self.thinking_levels(), thinking),
            reasoning: self.reasoning,
            compat: crate::compat::resolve(
                &self.provider,
                &self.base_url,
                &self.id,
                &self.compat,
                &self.thinking,
            ),
            headers: self.headers.clone(),
        }
    }
}

impl From<&ModelDef> for micro_types::Model {
    fn from(def: &ModelDef) -> Self {
        def.to_runtime(micro_types::ThinkingLevel::Off)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    /// The chat models, which is what everything that offers a conversation partner reads.
    models: Vec<ModelDef>,
    /// Image and classifier models, which only their own operations accept.
    typed: Vec<ModelDef>,
    /// User-declared Codex choices remain selectable independently of account discovery.
    configured_codex: BTreeMap<String, ModelDef>,
}

impl Catalog {
    /// The catalog compiled into the binary.
    pub fn bundled() -> Self {
        let mut catalog = Self::from_json(crate::bundled::CATALOG_JSON)
            .expect("the bundled catalog is validated by the test suite");
        catalog.configured_codex.clear();
        catalog
    }

    /// Parse a catalog document.
    pub fn from_json(json: &str) -> Result<Self> {
        let file: CatalogFile = serde_json::from_str(json)?;
        let mut catalog = Catalog::default();
        catalog.apply(file)?;
        Ok(catalog)
    }

    /// A catalog holding exactly these models, for a caller that has already decided which ones a
    /// workspace may use.
    pub fn from_models(models: Vec<ModelDef>) -> Self {
        let (models, typed): (Vec<ModelDef>, _) = models
            .into_iter()
            .partition(|model| model.kind() == ModelType::Chat);
        let configured_codex = models
            .iter()
            .filter(|m| m.provider == "openai-codex")
            .map(|m| (m.id.clone(), m.clone()))
            .collect();
        Catalog {
            models,
            typed,
            configured_codex,
        }
    }

    /// The chat models.
    pub fn models(&self) -> &[ModelDef] {
        &self.models
    }

    /// The models of one type, in presentation order.
    pub fn models_of_type(&self, kind: ModelType) -> Vec<&ModelDef> {
        match kind {
            ModelType::Chat => self.models.iter().collect(),
            _ => self.typed.iter().filter(|m| m.kind() == kind).collect(),
        }
    }

    /// Every model of every type: chat models first, then image and classifier models.
    pub fn all_models(&self) -> impl Iterator<Item = &ModelDef> {
        self.models.iter().chain(self.typed.iter())
    }

    /// A model of one type. A provider may list the same upstream id once per type.
    pub fn get_of_type(&self, kind: ModelType, provider: &str, id: &str) -> Option<&ModelDef> {
        match kind {
            ModelType::Chat => self.get(provider, id),
            _ => self
                .typed
                .iter()
                .find(|m| m.kind() == kind && m.provider == provider && m.id == id),
        }
    }

    /// Where a model of this type is kept.
    fn shelf(&mut self, kind: ModelType) -> &mut Vec<ModelDef> {
        match kind {
            ModelType::Chat => &mut self.models,
            _ => &mut self.typed,
        }
    }

    /// Where an entry of this type, provider and id sits on its shelf.
    fn position_of(&mut self, kind: ModelType, provider: &str, id: &str) -> Option<usize> {
        self.shelf(kind)
            .iter()
            .position(|m| m.kind() == kind && m.provider == provider && m.id == id)
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    pub fn get(&self, provider: &str, id: &str) -> Option<&ModelDef> {
        self.models
            .iter()
            .find(|m| m.provider == provider && m.id == id)
    }

    /// A model of `provider` that this catalog has never heard of, taken at its word.
    ///
    /// A provider serves what it serves, and a catalog compiled some time ago is in no position to
    /// say otherwise: it goes out of date the moment a model is released, renamed, or rolled out to
    /// one account before another. What matters is whether this build knows how to reach the
    /// provider at all — where it is, what wire it speaks, what headers it wants — and that is
    /// taken from the models of theirs it does know. What the model costs and how much it holds are
    /// left at the least this provider offers, until its own listing can be read.
    pub fn assume(&self, provider: &str, id: &str) -> Option<ModelDef> {
        let id = id.trim();
        if id.is_empty() {
            return None;
        }
        let known = self.by_provider(provider).next()?;

        Some(ModelDef {
            id: id.to_string(),
            name: id.to_string(),
            provider: provider.to_string(),
            api: crate::remote::assumed_api(provider, id).unwrap_or(known.api),
            base_url: known.base_url.clone(),
            context_window: self.least(provider, |model| model.context_window),
            max_output_tokens: self.least(provider, |model| model.max_output_tokens),
            reasoning: false,
            input: known.input.clone(),
            output: Vec::new(),
            headers: known.headers.clone(),
            aliases: Vec::new(),
            cost: ModelCost::default(),
            compat: known.compat.clone(),
            thinking: BTreeMap::new(),
        })
    }

    /// The smallest of something across a provider's models, which is what may be assumed of one
    /// that is not listed: promising less than the provider gives costs a little, promising more
    /// than it gives costs the request.
    fn least(&self, provider: &str, of: impl Fn(&ModelDef) -> u32) -> u32 {
        self.by_provider(provider)
            .map(of)
            .filter(|value| *value > 0)
            .min()
            .unwrap_or_default()
    }

    /// Provider ids in presentation order.
    pub fn providers(&self) -> Vec<&str> {
        let mut seen: Vec<&str> = Vec::new();
        for model in &self.models {
            if !seen.contains(&model.provider.as_str()) {
                seen.push(&model.provider);
            }
        }
        seen
    }

    pub fn by_provider<'a>(&'a self, provider: &'a str) -> impl Iterator<Item = &'a ModelDef> {
        self.models.iter().filter(move |m| m.provider == provider)
    }

    /// Drop every model whose provider is not in `keep`.
    pub fn retain_providers(&mut self, keep: &[&str]) {
        if !keep.contains(&"openai-codex") {
            self.configured_codex.clear();
        }
        self.models.retain(|m| keep.contains(&m.provider.as_str()));
        self.typed.retain(|m| keep.contains(&m.provider.as_str()));
    }

    /// Reconcile the bundled Codex chat models with the account listing. Explicitly configured
    /// model IDs stay available; a known model retains its pricing and limits.
    pub fn apply_codex_listing(&mut self, models: &[ModelDef]) {
        const PROVIDER: &str = "openai-codex";
        static BUNDLED: LazyLock<Catalog> = LazyLock::new(Catalog::bundled);
        let rank: BTreeMap<_, _> = models
            .iter()
            .enumerate()
            .map(|(index, model)| (model.id.as_str(), index))
            .collect();
        self.models.retain_mut(|model| {
            if model.provider != PROVIDER {
                return true;
            }
            if let Some(configured) = self.configured_codex.get(&model.id) {
                model.clone_from(configured);
                return true;
            }
            rank.contains_key(model.id.as_str())
        });
        let mut listing = Vec::with_capacity(models.len());
        for mut incoming in models.iter().cloned() {
            if let Some(known) = BUNDLED
                .get(PROVIDER, &incoming.id)
                .filter(|_| self.get(PROVIDER, &incoming.id).is_none())
            {
                self.models.push(known.clone());
            }
            if let Some(known) = self.get(PROVIDER, &incoming.id) {
                let tool_search = incoming.compat.supports_tool_search;
                incoming.compat = known.compat.clone();
                if tool_search.is_some() {
                    incoming.compat.supports_tool_search = tool_search;
                }
                if self.configured_codex.contains_key(&incoming.id) {
                    incoming.base_url.clone_from(&known.base_url);
                    incoming.api = known.api;
                }
            }
            listing.push(incoming);
        }
        self.merge_listing(listing);
        if let Some(first) = self
            .models
            .iter()
            .position(|model| model.provider == PROVIDER)
        {
            let count = self.models[first..]
                .iter()
                .take_while(|model| model.provider == PROVIDER)
                .count();
            self.models[first..first + count]
                .sort_by_key(|model| rank.get(model.id.as_str()).copied().unwrap_or(usize::MAX));
        }
    }

    /// Merge models discovered from a live provider listing.
    pub fn merge_listing(&mut self, listing: impl IntoIterator<Item = ModelDef>) {
        for mut incoming in listing {
            let kind = incoming.kind();
            if let Some(existing) = self.get_of_type(kind, &incoming.provider, &incoming.id) {
                if incoming.display_name() == incoming.id && existing.display_name() != existing.id
                {
                    incoming.name.clone_from(&existing.name);
                }
                if incoming.headers.is_empty() {
                    incoming.headers = existing.headers.clone();
                }
                if incoming.aliases.is_empty() {
                    incoming.aliases = existing.aliases.clone();
                }
                if incoming.cost.is_free() {
                    incoming.cost = existing.cost.clone();
                }
                if incoming.compat.is_empty() {
                    incoming.compat.clone_from(&existing.compat);
                }
                if incoming.thinking.is_empty()
                    && matches!(
                        incoming.provider.as_str(),
                        "openai-codex" | "github-copilot"
                    )
                {
                    incoming.reasoning = existing.reasoning;
                }
                let mut thinking = existing.thinking.clone();
                thinking.extend(std::mem::take(&mut incoming.thinking));
                incoming.thinking = thinking;
                if incoming.context_window == UNKNOWN_LIMIT {
                    incoming.context_window = existing.context_window;
                }
                if incoming.max_output_tokens == UNKNOWN_LIMIT {
                    incoming.max_output_tokens = existing.max_output_tokens;
                }
            }
            if incoming.context_window == UNKNOWN_LIMIT {
                incoming.context_window = DEFAULT_CONTEXT_WINDOW;
            }
            if incoming.max_output_tokens == UNKNOWN_LIMIT {
                incoming.max_output_tokens = DEFAULT_MAX_OUTPUT_TOKENS;
            }

            match self.position_of(kind, &incoming.provider, &incoming.id) {
                Some(index) => self.shelf(kind)[index] = incoming,
                None => self.shelf(kind).push(incoming),
            }
        }
        self.sort();
    }

    pub fn apply_overrides(&mut self, json: &str) -> Result<()> {
        let file: CatalogFile = serde_json::from_str(json)?;
        self.apply(file)
    }

    fn apply(&mut self, file: CatalogFile) -> Result<()> {
        for (provider, entry) in file.providers {
            self.apply_provider(&provider, entry)?;
        }
        self.sort();
        Ok(())
    }

    fn apply_provider(&mut self, provider: &str, entry: ProviderEntry) -> Result<()> {
        for model in self.models.iter_mut().filter(|m| m.provider == provider) {
            if let Some(base_url) = &entry.base_url {
                model.base_url = base_url.clone();
            }
            if let Some(api) = entry.api {
                model.api = api;
            }
            model.headers.extend(entry.headers.clone());
        }
        // A provider's chat protocol says nothing about how its image or classifier models are
        // reached, but where it is and what it wants to be told apply to all of them.
        for model in self.typed.iter_mut().filter(|m| m.provider == provider) {
            if let Some(base_url) = &entry.base_url {
                model.base_url = base_url.clone();
            }
            model.headers.extend(entry.headers.clone());
        }

        let defaults = self.provider_defaults(provider, &entry);
        for model in entry.models {
            let id = (provider == "openai-codex").then(|| model.id.clone());
            self.apply_model(provider, &defaults, model)?;
            if let Some(model) = id.and_then(|id| self.get(provider, &id)).cloned() {
                self.configured_codex.insert(model.id.clone(), model);
            }
        }
        Ok(())
    }

    fn provider_defaults(&self, provider: &str, entry: &ProviderEntry) -> ProviderDefaults {
        let existing = self
            .models
            .iter()
            .chain(self.typed.iter())
            .find(|m| m.provider == provider);
        let mut headers = existing.map(|m| m.headers.clone()).unwrap_or_default();
        headers.extend(entry.headers.clone());
        ProviderDefaults {
            base_url: entry
                .base_url
                .clone()
                .or_else(|| existing.map(|m| m.base_url.clone())),
            api: entry.api.or_else(|| existing.map(|m| m.api)),
            headers,
        }
    }

    fn apply_model(
        &mut self,
        provider: &str,
        defaults: &ProviderDefaults,
        entry: ModelEntry,
    ) -> Result<()> {
        let kind = entry
            .api
            .map(WireApi::model_type)
            .or(entry.kind)
            .unwrap_or_default();
        if let Some(index) = self.position_of(kind, provider, &entry.id) {
            let model = &mut self.shelf(kind)[index];
            if let Some(name) = entry.name {
                model.name = name;
            }
            if let Some(api) = entry.api {
                model.api = api;
            }
            if let Some(base_url) = entry.base_url {
                model.base_url = base_url;
            }
            if let Some(context_window) = entry.context_window {
                model.context_window = context_window;
            }
            if let Some(max_output_tokens) = entry.max_output_tokens {
                model.max_output_tokens = max_output_tokens;
            }
            if let Some(reasoning) = entry.reasoning {
                model.reasoning = reasoning;
            }
            if let Some(input) = entry.input {
                model.input = input;
            }
            if let Some(output) = entry.output {
                model.output = output;
            }
            if let Some(cost) = entry.cost {
                model.cost = cost;
            }
            if let Some(aliases) = entry.aliases {
                model.aliases = aliases;
            }
            if let Some(compat) = entry.compat {
                model.compat = compat;
            }
            if let Some(thinking) = entry.thinking {
                model.thinking = thinking;
            }
            model.headers.extend(entry.headers);
            return Ok(());
        }

        // A provider's default protocol is a chat protocol, so an image or classifier entry names
        // its own.
        let default_api = defaults.api.filter(|api| api.model_type() == kind);
        let (Some(api), Some(base_url)) = (
            entry.api.or(default_api),
            entry.base_url.clone().or_else(|| defaults.base_url.clone()),
        ) else {
            return Err(Error::IncompleteModel {
                provider: provider.to_string(),
                id: entry.id,
            });
        };

        let mut headers = defaults.headers.clone();
        headers.extend(entry.headers);

        let output = match (entry.output, kind) {
            (Some(output), _) => output,
            (None, ModelType::Image) => vec![Modality::Image],
            (None, _) => Vec::new(),
        };
        self.shelf(kind).push(ModelDef {
            name: entry.name.unwrap_or_else(|| entry.id.clone()),
            id: entry.id,
            provider: provider.to_string(),
            api,
            base_url,
            context_window: entry.context_window.unwrap_or(DEFAULT_CONTEXT_WINDOW),
            max_output_tokens: entry.max_output_tokens.unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS),
            reasoning: entry.reasoning.unwrap_or(false),
            input: entry.input.unwrap_or_else(|| vec![Modality::Text]),
            output,
            headers,
            aliases: entry.aliases.unwrap_or_default(),
            cost: entry.cost.unwrap_or_default(),
            compat: entry.compat.unwrap_or_default(),
            thinking: entry.thinking.unwrap_or_default(),
        });
        Ok(())
    }

    /// Order by provider priority, then by the order models were registered within a provider.
    fn sort(&mut self) {
        let rank = |provider: &str| {
            PROVIDER_ORDER
                .iter()
                .position(|p| *p == provider)
                .unwrap_or(PROVIDER_ORDER.len())
        };
        let order = |a: &ModelDef, b: &ModelDef| {
            rank(&a.provider)
                .cmp(&rank(&b.provider))
                .then_with(|| a.provider.cmp(&b.provider))
        };
        self.models.sort_by(order);
        self.typed.sort_by(order);
    }
}

const DEFAULT_CONTEXT_WINDOW: u32 = 128_000;
const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 16_384;

/// A limit a provider listing did not state.
pub(crate) const UNKNOWN_LIMIT: u32 = 0;

struct ProviderDefaults {
    base_url: Option<String>,
    api: Option<WireApi>,
    headers: BTreeMap<String, String>,
}

/// On-disk catalog format, shared by the bundled catalog and user overrides.
#[derive(Debug, Deserialize)]
struct CatalogFile {
    #[serde(default)]
    providers: BTreeMap<String, ProviderEntry>,
}

#[derive(Debug, Deserialize)]
struct ProviderEntry {
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api: Option<WireApi>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    models: Vec<ModelEntry>,
}

/// A model as written in a catalog document.
#[derive(Debug, Deserialize)]
struct ModelEntry {
    id: String,
    /// What the entry is for, when its protocol does not already say.
    #[serde(default, rename = "type")]
    kind: Option<ModelType>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    api: Option<WireApi>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    context_window: Option<u32>,
    #[serde(default)]
    max_output_tokens: Option<u32>,
    #[serde(default)]
    reasoning: Option<bool>,
    #[serde(default)]
    input: Option<Vec<Modality>>,
    #[serde(default)]
    output: Option<Vec<Modality>>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    aliases: Option<Vec<String>>,
    #[serde(default)]
    cost: Option<ModelCost>,
    #[serde(default)]
    compat: Option<crate::CompatOverrides>,
    #[serde(default)]
    thinking: Option<BTreeMap<String, Option<String>>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_costs_are_unified_with_model_pricing() {
        let cost = ModelCost {
            input: 1.25,
            output: 5.0,
            cache_read: 0.1,
            cache_write: 1.5,
            tiers: vec![ModelCostTier {
                input_tokens_above: 200_000,
                input: 2.5,
                output: 7.5,
                cache_read: 0.2,
                cache_write: 2.0,
            }],
        };

        let recorded: micro_types::ModelPricing = cost.clone();
        assert_eq!(recorded, cost);
    }

    #[test]
    fn bundled_catalog_parses() {
        let catalog = Catalog::bundled();
        assert!(!catalog.is_empty());
    }

    #[test]
    fn bundled_catalog_covers_the_providers_that_matter() {
        let catalog = Catalog::bundled();
        for provider in ["openrouter", "github-copilot", "google", "anthropic"] {
            assert!(
                catalog.by_provider(provider).next().is_some(),
                "no models for {provider}"
            );
        }
    }

    #[test]
    fn bundled_catalog_has_the_current_claude_family() {
        let catalog = Catalog::bundled();
        for id in [
            "claude-opus-5",
            "claude-sonnet-5",
            "claude-fable-5",
            "claude-haiku-4-5-20251001",
        ] {
            assert!(
                catalog.get("anthropic", id).is_some(),
                "anthropic/{id} missing"
            );
        }
    }

    #[test]
    fn bundled_catalog_has_no_duplicate_models() {
        let catalog = Catalog::bundled();
        let mut seen = Vec::new();
        for model in catalog.models() {
            let key = model.qualified_id();
            assert!(!seen.contains(&key), "duplicate entry {key}");
            seen.push(key);
        }
    }

    #[test]
    fn copilot_models_carry_the_editor_headers() {
        let catalog = Catalog::bundled();
        for model in catalog.by_provider("github-copilot") {
            assert_eq!(
                model
                    .headers
                    .get("Copilot-Integration-Id")
                    .map(String::as_str),
                Some("vscode-chat"),
                "{} is missing the Copilot integration header",
                model.qualified_id()
            );
        }
    }

    #[test]
    fn copilot_serves_claude_over_the_anthropic_wire_shape() {
        let catalog = Catalog::bundled();
        let opus = catalog.get("github-copilot", "claude-opus-5.5").unwrap();
        assert_eq!(opus.api, WireApi::AnthropicMessages);
        let gpt = catalog.get("github-copilot", "gpt-5.3-codex").unwrap();
        assert_eq!(gpt.api, WireApi::OpenaiResponses);
    }

    #[test]
    fn providers_are_listed_in_priority_order() {
        let catalog = Catalog::bundled();
        let listed = catalog.providers();

        assert_eq!(
            listed.iter().take(5).copied().collect::<Vec<_>>(),
            vec![
                "openrouter",
                "github-copilot",
                "google",
                "anthropic",
                "openai-codex"
            ]
        );

        let rest: Vec<&str> = listed.into_iter().skip(5).collect();
        let mut sorted = rest.clone();
        sorted.sort_unstable();
        assert_eq!(rest, sorted);
    }

    /// A provider serves what it serves. A model of theirs that no catalog here has heard of is
    /// still one this build can put a request to, addressed the way that provider's models are.
    #[test]
    fn a_model_the_catalog_has_never_heard_of_is_taken_at_its_word() {
        let catalog = Catalog::bundled();
        assert!(catalog.get("github-copilot", "gemini-3.7-flash").is_none());

        let assumed = catalog
            .assume("github-copilot", "gemini-3.7-flash")
            .expect("the provider is known even when the model is not");
        let known = catalog.get("github-copilot", "gemini-3.8-flash").unwrap();

        assert_eq!(assumed.qualified_id(), "github-copilot/gemini-3.7-flash");
        assert_eq!(assumed.base_url, known.base_url);
        assert_eq!(assumed.headers, known.headers);
        assert!(assumed.cost.is_free(), "nothing is known of what it costs");
    }

    /// Copilot says in a model's name what wire it speaks, so an unlisted one is addressed by the
    /// same rule as a listed one rather than by whatever its neighbour happens to use.
    #[test]
    fn an_assumed_model_speaks_the_wire_its_name_calls_for() {
        let catalog = Catalog::bundled();

        assert_eq!(
            catalog.assume("github-copilot", "gpt-5.9").unwrap().api,
            WireApi::OpenaiResponses
        );
        assert_eq!(
            catalog
                .assume("github-copilot", "gemini-3.7-flash")
                .unwrap()
                .api,
            WireApi::OpenaiCompletions
        );
    }

    /// What it holds is the least the provider offers: promising less than a model gives costs a
    /// compaction, promising more costs the request.
    #[test]
    fn an_assumed_model_claims_no_more_room_than_its_provider_gives() {
        let catalog = Catalog::bundled();
        let assumed = catalog
            .assume("github-copilot", "gemini-3.7-flash")
            .unwrap();

        let smallest = catalog
            .by_provider("github-copilot")
            .map(|model| model.context_window)
            .min()
            .unwrap();
        assert_eq!(assumed.context_window, smallest);
    }

    /// A provider this build has no way of reaching cannot be taken at anyone's word.
    #[test]
    fn a_provider_that_is_not_known_is_not_assumed() {
        let catalog = Catalog::bundled();
        assert_eq!(catalog.assume("nowhere-at-all", "some-model"), None);
        assert_eq!(catalog.assume("github-copilot", "  "), None);
    }

    #[test]
    fn models_inherit_provider_settings() {
        let catalog = Catalog::from_json(
            r#"{"providers": {"local": {
                "base_url": "http://localhost:11434/v1",
                "api": "openai-completions",
                "headers": {"X-Trace": "on"},
                "models": [{"id": "qwen3-coder"}]
            }}}"#,
        )
        .unwrap();

        let model = catalog.get("local", "qwen3-coder").unwrap();
        assert_eq!(model.base_url, "http://localhost:11434/v1");
        assert_eq!(model.api, WireApi::OpenaiCompletions);
        assert_eq!(model.headers.get("X-Trace").map(String::as_str), Some("on"));
        assert_eq!(model.name, "qwen3-coder");
        assert_eq!(model.input, vec![Modality::Text]);
    }

    #[test]
    fn a_model_may_override_its_provider_settings() {
        let catalog = Catalog::from_json(
            r#"{"providers": {"mixed": {
                "base_url": "https://a.example/v1",
                "api": "openai-completions",
                "models": [
                    {"id": "plain"},
                    {"id": "special", "api": "anthropic-messages", "base_url": "https://b.example"}
                ]
            }}}"#,
        )
        .unwrap();

        assert_eq!(
            catalog.get("mixed", "plain").unwrap().api,
            WireApi::OpenaiCompletions
        );
        let special = catalog.get("mixed", "special").unwrap();
        assert_eq!(special.api, WireApi::AnthropicMessages);
        assert_eq!(special.base_url, "https://b.example");
    }

    #[test]
    fn a_model_without_endpoint_details_is_rejected() {
        let error = Catalog::from_json(r#"{"providers": {"mystery": {"models": [{"id": "x"}]}}}"#)
            .unwrap_err();
        assert!(
            matches!(error, Error::IncompleteModel { ref provider, ref id } if provider == "mystery" && id == "x"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn overrides_patch_only_the_fields_they_name() {
        let mut catalog = Catalog::bundled();
        let before = catalog.get("anthropic", "claude-opus-5").unwrap().clone();

        catalog
            .apply_overrides(
                r#"{"providers": {"anthropic": {"models": [
                    {"id": "claude-opus-5", "max_output_tokens": 32000}
                ]}}}"#,
            )
            .unwrap();

        let after = catalog.get("anthropic", "claude-opus-5").unwrap();
        assert_eq!(after.max_output_tokens, 32_000);
        assert_eq!(after.context_window, before.context_window);
        assert_eq!(after.cost, before.cost);
        assert_eq!(after.name, before.name);
    }

    #[test]
    fn overrides_repoint_a_whole_provider() {
        let mut catalog = Catalog::bundled();
        catalog
            .apply_overrides(
                r#"{"providers": {"anthropic": {
                    "base_url": "https://proxy.internal/anthropic",
                    "headers": {"X-Org": "acme"}
                }}}"#,
            )
            .unwrap();

        for model in catalog.by_provider("anthropic") {
            assert_eq!(model.base_url, "https://proxy.internal/anthropic");
            assert_eq!(model.headers.get("X-Org").map(String::as_str), Some("acme"));
        }
    }

    #[test]
    fn overrides_add_a_model_to_a_known_provider() {
        let mut catalog = Catalog::bundled();
        catalog
            .apply_overrides(
                r#"{"providers": {"anthropic": {"models": [
                    {"id": "claude-experimental", "context_window": 500000}
                ]}}}"#,
            )
            .unwrap();

        let added = catalog.get("anthropic", "claude-experimental").unwrap();
        assert_eq!(added.base_url, "https://api.anthropic.com");
        assert_eq!(added.api, WireApi::AnthropicMessages);
        assert_eq!(added.context_window, 500_000);
    }

    #[test]
    fn overrides_register_a_brand_new_provider() {
        let mut catalog = Catalog::bundled();
        catalog
            .apply_overrides(
                r#"{"providers": {"ollama": {
                    "base_url": "http://localhost:11434/v1",
                    "api": "openai-completions",
                    "models": [{"id": "qwen3-coder:30b", "name": "Qwen3 Coder 30B"}]
                }}}"#,
            )
            .unwrap();

        let model = catalog.get("ollama", "qwen3-coder:30b").unwrap();
        assert_eq!(model.name, "Qwen3 Coder 30B");
        assert!(model.cost.is_free());

        let listed = catalog.providers();
        let ollama = listed.iter().position(|name| *name == "ollama").unwrap();
        let ranked = listed
            .iter()
            .position(|name| !PROVIDER_ORDER.contains(name))
            .unwrap();
        assert!(ollama >= ranked, "{listed:?}");
    }

    #[test]
    fn merging_a_listing_keeps_local_headers_and_aliases() {
        let mut catalog = Catalog::bundled();
        let fresh = ModelDef {
            id: "claude-opus-5.5".into(),
            name: "Claude Opus 5.5".into(),
            provider: "github-copilot".into(),
            api: WireApi::AnthropicMessages,
            base_url: "https://api.individual.githubcopilot.com".into(),
            context_window: 2_000_000,
            max_output_tokens: 64_000,
            reasoning: true,
            input: vec![Modality::Text],
            output: Vec::new(),
            headers: BTreeMap::new(),
            aliases: Vec::new(),
            cost: ModelCost::default(),
            compat: Default::default(),
            thinking: Default::default(),
        };

        catalog.merge_listing([fresh]);

        let merged = catalog.get("github-copilot", "claude-opus-5.5").unwrap();
        assert_eq!(merged.context_window, 2_000_000);
        assert!(merged.headers.contains_key("Copilot-Integration-Id"));
    }

    #[test]
    fn merging_a_listing_adds_unknown_models() {
        let mut catalog = Catalog::bundled();
        let before = catalog.len();
        catalog.merge_listing([ModelDef {
            id: "brand-new".into(),
            name: "Brand New".into(),
            provider: "openrouter".into(),
            api: WireApi::OpenaiCompletions,
            base_url: "https://openrouter.ai/api/v1".into(),
            context_window: 128_000,
            max_output_tokens: 8_192,
            reasoning: false,
            input: vec![Modality::Text],
            output: Vec::new(),
            headers: BTreeMap::new(),
            aliases: Vec::new(),
            cost: ModelCost::default(),
            compat: Default::default(),
            thinking: Default::default(),
        }]);
        assert_eq!(catalog.len(), before + 1);
        assert!(catalog.get("openrouter", "brand-new").is_some());
    }

    #[test]
    fn retain_providers_narrows_the_catalog() {
        let mut catalog = Catalog::bundled();
        catalog.retain_providers(&["openrouter", "github-copilot"]);
        assert_eq!(catalog.providers(), vec!["openrouter", "github-copilot"]);
    }

    #[test]
    fn converts_to_a_runtime_model() {
        let catalog = Catalog::bundled();
        let def = catalog.get("anthropic", "claude-opus-5").unwrap();

        let runtime = def.to_runtime(micro_types::ThinkingLevel::High);
        assert_eq!(runtime.id, "claude-opus-5");
        assert_eq!(runtime.provider, "anthropic");
        assert_eq!(runtime.base_url, "https://api.anthropic.com");
        assert_eq!(runtime.max_tokens, def.max_output_tokens);
        assert_eq!(runtime.thinking, micro_types::ThinkingLevel::High);

        let default: micro_types::Model = def.into();
        assert_eq!(default.thinking, micro_types::ThinkingLevel::Off);
    }

    #[test]
    fn a_runtime_model_reasons_only_at_a_level_it_offers() {
        let catalog = Catalog::bundled();
        let sonnet = catalog.get("anthropic", "claude-opus-4-5").unwrap();
        assert_eq!(
            sonnet
                .to_runtime(micro_types::ThinkingLevel::XHigh)
                .thinking,
            micro_types::ThinkingLevel::High,
            "xhigh is not offered, so the nearest level below it is used"
        );

        let opus = catalog.get("anthropic", "claude-opus-4-7").unwrap();
        assert!(opus
            .thinking_levels()
            .contains(&micro_types::ThinkingLevel::XHigh));
        assert_eq!(
            opus.to_runtime(micro_types::ThinkingLevel::XHigh).thinking,
            micro_types::ThinkingLevel::XHigh
        );

        let gpt4o = catalog.get("openai", "gpt-4o").unwrap();
        assert_eq!(
            gpt4o.thinking_levels(),
            vec![micro_types::ThinkingLevel::Off]
        );
        assert_eq!(
            gpt4o.to_runtime(micro_types::ThinkingLevel::High).thinking,
            micro_types::ThinkingLevel::Off
        );

        let gpt5 = catalog.get("openai", "gpt-5").unwrap();
        assert!(!gpt5
            .thinking_levels()
            .contains(&micro_types::ThinkingLevel::Off));
        assert_eq!(
            gpt5.to_runtime(micro_types::ThinkingLevel::Off).thinking,
            micro_types::ThinkingLevel::Minimal,
            "a model that cannot stop reasoning does the least it can"
        );
    }

    #[test]
    fn model_defs_round_trip_through_json() {
        let catalog = Catalog::bundled();
        let def = catalog.get("github-copilot", "claude-opus-5.5").unwrap();
        let json = serde_json::to_string(def).unwrap();
        let back: ModelDef = serde_json::from_str(&json).unwrap();
        assert_eq!(&back, def);
    }
}
