use super::icon;
use crate::theme::{Appearance, Theme};
use gpui::{div, img, prelude::*, svg, AnyElement, FontWeight, Pixels, StyledImage};

/// Visual identity for a serving provider or a model in its catalog.
pub struct ProviderInstanceIcon<'a> {
    provider: &'a str,
    name: &'a str,
    model_id: Option<&'a str>,
}

impl<'a> ProviderInstanceIcon<'a> {
    pub fn provider(provider: &'a str, name: &'a str) -> Self {
        Self {
            provider,
            name,
            model_id: None,
        }
    }

    pub fn model(provider: &'a str, model_id: &'a str) -> Self {
        Self {
            provider,
            name: provider,
            model_id: Some(model_id),
        }
    }

    pub fn render(self, size: Pixels, theme: &Theme) -> AnyElement {
        let brand = self
            .model_id
            .and_then(|id| model_author(self.provider, id))
            .or_else(|| provider_brand(self.provider));
        if let Some(brand) = brand {
            return ProviderPackageIcon(brand).render(size, theme);
        }
        let name = if self.name.trim().is_empty() {
            self.provider
        } else {
            self.name
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size)
            .rounded(crate::theme::sizes::RADIUS_SM)
            .bg(theme.ghost_hover)
            .text_color(theme.text)
            .text_size(size * 0.62)
            .font_weight(FontWeight::SEMIBOLD)
            .child(initials(name))
            .into_any_element()
    }
}

/// Package logos retain their light/dark artwork; monochrome marks follow the interface.
struct ProviderPackageIcon(&'static str);

impl ProviderPackageIcon {
    fn render(self, size: Pixels, theme: &Theme) -> AnyElement {
        let bundled = match self.0 {
            "openai" => Some("provider-openai"),
            "claude" => Some("provider-claude"),
            "anthropic" => Some("provider-anthropic"),
            "openrouter" => Some("provider-openrouter"),
            "ollama" => Some("provider-ollama"),
            _ => None,
        };
        if let Some(asset) = bundled {
            let color = if self.0 == "claude" {
                gpui::rgb(0xd97757).into()
            } else {
                theme.text
            };
            return icon(asset, size, color).into_any_element();
        }
        if self.0 == "antigravity" {
            return img("providers/antigravity.png")
                .flex_none()
                .size(size)
                .into_any_element();
        }
        if matches!(self.0, "opencode" | "cursor" | "kiro" | "grok") {
            let mode = if theme.appearance == Appearance::Dark {
                "dark"
            } else {
                "light"
            };
            return img(format!("providers/{}-{mode}.svg", self.0))
                .flex_none()
                .size(size)
                .object_fit(gpui::ObjectFit::Contain)
                .into_any_element();
        }
        svg()
            .path(format!("providers/{}.svg", self.0))
            .flex_none()
            .size(size)
            .text_color(theme.text)
            .into_any_element()
    }
}

fn provider_brand(id: &str) -> Option<&'static str> {
    Some(match id {
        "openai" | "openai-codex" | "codex" => "openai",
        "anthropic" => "anthropic",
        "claude" | "claude-code" | "claudeAgent" => "claude",
        "antigravity" => "antigravity",
        "openrouter" => "openrouter",
        "ollama" => "ollama",
        "amazon-bedrock" => "amazon",
        "azure" | "azure-openai" | "azure-openai-responses" => "azure",
        "google-vertex" => "google-vertex",
        "google" | "gemini" => "google",
        "mistral" => "mistral",
        "github-copilot" | "copilot" => "copilot",
        "ant-ling" => "ant-ling",
        "cerebras" => "cerebras",
        "cloudflare-ai-gateway" | "cloudflare-workers-ai" => "cloudflare",
        "deepseek" => "deepseek",
        "fireworks" => "fireworks",
        "groq" => "groq",
        "huggingface" => "huggingface",
        "kimi-coding" => "kimi",
        "minimax" | "minimax-cn" => "minimax",
        "moonshotai" | "moonshotai-cn" => "moonshotai",
        "nvidia" => "nvidia",
        "opencode" | "opencode-go" => "opencode",
        "together" => "together",
        "vercel-ai-gateway" => "vercel",
        "xai" => "xai",
        "xiaomi" | "xiaomi-token-plan-ams" | "xiaomi-token-plan-cn" | "xiaomi-token-plan-sgp" => {
            "xiaomi"
        }
        "zai" | "zai-coding-cn" => "zai",
        "typesafe" => "typesafe",
        "cursor" => "cursor",
        "kiro" => "kiro",
        "grok" => "grok",
        _ => return None,
    })
}

fn namespace_brand(namespace: &str) -> Option<&'static str> {
    Some(match namespace {
        "amazon" => "amazon",
        "anthropic" => "anthropic",
        "openai" => "openai",
        "meta" | "meta-llama" => "meta",
        "mistralai" | "mistral" => "mistral",
        "google" => "google",
        "alibaba" | "qwen" => "alibaba",
        "deepseek" | "deepseek-ai" => "deepseek",
        "cohere" | "cohereforai" => "cohere",
        "xai" | "x-ai" => "xai",
        "z-ai" | "zai-org" | "zhipuai" => "zai",
        "moonshotai" => "moonshotai",
        "minimax" | "minimaxai" => "minimax",
        "arcee-ai" => "arcee",
        "perplexity" => "perplexity",
        "nvidia" => "nvidia",
        "poolside" => "poolside",
        "tencent" => "tencent",
        "typesafe" => "typesafe",
        "xiaomi" | "xiaomimimo" => "xiaomi",
        "stepfun" | "stepfun-ai" => "stepfun",
        "inception" => "inception",
        "inclusionai" => "ant-ling",
        "togethercomputer" => "together",
        _ => return None,
    })
}

fn model_author(provider: &str, model: &str) -> Option<&'static str> {
    // A custom endpoint owns its name and icon even when it offers a familiar model ID.
    if !matches!(
        provider,
        "openrouter"
            | "amazon-bedrock"
            | "azure-openai-responses"
            | "google-vertex"
            | "github-copilot"
            | "cloudflare-workers-ai"
            | "cloudflare-ai-gateway"
            | "cerebras"
            | "nvidia"
            | "together"
            | "fireworks"
            | "groq"
            | "huggingface"
            | "opencode"
            | "opencode-go"
            | "vercel-ai-gateway"
            | "ollama"
    ) {
        return None;
    }
    let lower = model.to_ascii_lowercase();
    let mut id = lower.trim_start_matches('~');
    if provider == "cloudflare-workers-ai" {
        id = id.strip_prefix("@cf/").unwrap_or(id);
    }
    if provider == "fireworks" {
        id = id.strip_prefix("accounts/fireworks/models/").unwrap_or(id);
    }
    if provider == "amazon-bedrock" {
        let mut parts = id.split('.');
        let mut namespace = parts.next()?;
        if matches!(namespace, "us" | "eu" | "apac" | "global") {
            namespace = parts.next()?;
        }
        return namespace_brand(namespace);
    }
    if let Some((namespace, _)) = id.split_once('/') {
        // Explicit model owners take precedence over a familiar family in a fine-tune's name.
        return namespace_brand(namespace);
    }
    for (family, brand) in [
        ("claude-", "anthropic"),
        ("gpt-", "openai"),
        ("o1-", "openai"),
        ("o3-", "openai"),
        ("o4-", "openai"),
        ("gemini-", "google"),
        ("gemma-", "google"),
        ("llama-", "meta"),
        ("llama3", "meta"),
        ("mistral-", "mistral"),
        ("codestral-", "mistral"),
        ("devstral-", "mistral"),
        ("deepseek-", "deepseek"),
        ("kimi-", "moonshotai"),
        ("qwen", "alibaba"),
        ("glm-", "zai"),
        ("minimax-", "minimax"),
        ("grok-", "xai"),
        ("mimo-", "xiaomi"),
        ("step-", "stepfun"),
    ] {
        if id.starts_with(family) {
            return Some(brand);
        }
    }
    match id {
        "o1" | "o3" => Some("openai"),
        _ => None,
    }
}

fn initials(name: &str) -> String {
    let mut words = name
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .map(|w| w.trim_matches(['\'', '’']))
        .filter(|w| !w.is_empty());
    let Some(first) = words.next() else {
        return String::new();
    };
    let mut letters = first.chars();
    let lead = letters.next().unwrap();
    let next = if let Some(word) = words.next() {
        word.chars().next()
    } else {
        first
            .chars()
            .zip(letters.clone())
            .find(|(a, b)| a.is_lowercase() && b.is_uppercase())
            .map(|(_, b)| b)
            .or_else(|| letters.next())
    };
    std::iter::once(lead)
        .chain(next)
        .collect::<String>()
        .to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use gpui::AssetSource;

    #[test]
    fn bundled_providers_have_packaged_artwork() {
        for provider in micro_models::Catalog::bundled().providers() {
            let brand =
                provider_brand(provider).unwrap_or_else(|| panic!("missing brand for {provider}"));
            let path = match brand {
                "openai" | "anthropic" | "ollama" | "claude" | "openrouter" => {
                    format!("icons/provider-{brand}.svg")
                }
                "opencode" => "providers/opencode-light.svg".into(),
                _ => format!("providers/{brand}.svg"),
            };
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
    }

    #[test]
    fn routed_models_resolve_author_while_unknown_models_keep_the_serving_provider() {
        for (provider, id, brand) in [
            ("openrouter", "~anthropic/claude-fable-latest", "anthropic"),
            ("amazon-bedrock", "eu.meta.llama3-70b-instruct-v1:0", "meta"),
            ("github-copilot", "gemini-3.5-flash", "google"),
            ("cloudflare-workers-ai", "@cf/google/gemma-4", "google"),
            (
                "fireworks",
                "accounts/fireworks/models/gpt-oss-120b",
                "openai",
            ),
            ("huggingface", "XiaomiMiMo/MiMo-7B", "xiaomi"),
        ] {
            assert_eq!(model_author(provider, id), Some(brand));
        }
        assert_eq!(
            model_author("huggingface", "community/gpt-oss-custom"),
            None
        );
        assert_eq!(model_author("my-endpoint", "openai/gpt-4"), None);
        assert_eq!(initials("LocalProxy"), "LP");
        assert_eq!(initials("my proxy"), "MP");
        assert_eq!(initials("acme"), "AC");
    }
}
