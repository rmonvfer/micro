//! Provider catalog, aliases, authentication methods, and environment variable lookup.

use crate::types::Credential;
use crate::types::OAuthCredential;
use serde::Deserialize;

pub const ANTHROPIC: &str = "anthropic";
pub const GOOGLE: &str = "google";
pub const GITHUB_COPILOT: &str = "github-copilot";
pub const OPENAI: &str = "openai";
pub const OPENROUTER: &str = "openrouter";
pub const XAI: &str = "xai";
pub const KIMI_CODING: &str = "kimi-coding";
pub const OPENAI_CODEX: &str = "openai-codex";

/// One service micro can authenticate.
#[derive(Debug, Clone, Deserialize)]
pub struct ProviderEntry {
    /// The canonical id: the key its credential is stored under, and the name a UI hands back.
    pub id: String,
    /// The name to show a person.
    pub name: String,
    /// Environment variables that supply its key, in the order they are tried.
    pub env: Vec<String>,
    /// What to call the credential when asking for it.
    pub key: String,
}

/// Every provider micro can authenticate, generated alongside the model catalog so the two always
/// name the same services.
static TABLE: &str = include_str!("../data/providers.json");

pub fn provider_table() -> &'static [ProviderEntry] {
    static PARSED: std::sync::OnceLock<Vec<ProviderEntry>> = std::sync::OnceLock::new();
    PARSED.get_or_init(|| serde_json::from_str(TABLE).expect("the generated provider table parses"))
}

/// One provider by any name it answers to.
pub fn provider_entry(name: &str) -> Option<&'static ProviderEntry> {
    let id = canonical_provider(name);
    provider_table().iter().find(|entry| entry.id == id)
}

/// Every provider id, in the order a picker should show them.
pub fn providers() -> Vec<&'static str> {
    provider_table()
        .iter()
        .map(|entry| entry.id.as_str())
        .collect()
}

/// Other names a user might type, mapped onto the canonical id.
const ALIASES: &[(&str, &str)] = &[
    ("claude", ANTHROPIC),
    ("copilot", GITHUB_COPILOT),
    ("github", GITHUB_COPILOT),
    ("gemini", GOOGLE),
    ("codex", OPENAI_CODEX),
    ("chatgpt", OPENAI_CODEX),
];

/// Fold a name onto the id everything else uses.
pub fn canonical_provider(name: &str) -> &str {
    let trimmed = name.trim();
    for (alias, canonical) in ALIASES {
        if trimmed.eq_ignore_ascii_case(alias) {
            return canonical;
        }
    }
    for entry in provider_table() {
        if trimmed.eq_ignore_ascii_case(&entry.id) {
            return entry.id.as_str();
        }
    }
    trimmed
}

/// How a provider expects to be authenticated, which decides the login a UI presents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    /// The user pastes a key.
    ApiKey,
    /// The user authorizes micro in a browser, through a browser redirect or a device code.
    OAuth,
}

/// The login a provider presents first: an account sign-in for a provider that has nothing else,
/// a key otherwise.
pub fn auth_method(provider: &str) -> AuthMethod {
    match oauth_login(provider) {
        Some(login) if !login.api_key => AuthMethod::OAuth,
        _ => AuthMethod::ApiKey,
    }
}

/// Paste a key.
pub const METHOD_API_KEY: &str = "api_key";
/// Sign in with the provider's account, by whichever method it has.
pub const METHOD_OAUTH: &str = "oauth";
/// Sign in through a browser that returns to a loopback listener.
pub const METHOD_BROWSER: &str = "browser";
/// Sign in through a browser on another machine, pasting the code it shows.
pub const METHOD_COPY_CODE: &str = "copy_code";
/// Sign in by typing a code into a page opened anywhere.
pub const METHOD_DEVICE_CODE: &str = "device_code";

/// How a provider's account sign-in is described and offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OAuthLogin {
    /// The name of the account, such as `Anthropic (Claude Pro/Max)`.
    pub name: &'static str,
    /// What the option that starts it says.
    pub label: &'static str,
    /// Whether the account is a paid subscription rather than an account of another kind.
    pub subscription: bool,
    /// The ways in, as `(id, label)`, when there is more than one.
    pub methods: &'static [(&'static str, &'static str)],
    /// Whether the provider also takes an API key.
    pub api_key: bool,
}

pub(crate) const ACCOUNT_LABEL: &str = "Sign in with an account";
pub(crate) const API_KEY_LABEL: &str = "Sign in with an API key";
const BROWSER_METHOD: (&str, &str) = (METHOD_BROWSER, "Browser login (default)");

/// The account sign-in a provider offers, if any.
pub fn oauth_login(provider: &str) -> Option<OAuthLogin> {
    let login = match canonical_provider(provider) {
        ANTHROPIC => OAuthLogin {
            name: "Anthropic (Claude Pro/Max)",
            label: ACCOUNT_LABEL,
            subscription: true,
            methods: &[
                BROWSER_METHOD,
                (METHOD_COPY_CODE, "Copy code login (headless)"),
            ],
            api_key: true,
        },
        OPENAI => OAuthLogin {
            name: "OpenAI (ChatGPT subscription)",
            label: "Sign in with ChatGPT",
            subscription: true,
            methods: &[],
            api_key: true,
        },
        OPENAI_CODEX => OAuthLogin {
            name: "OpenAI (ChatGPT Plus/Pro)",
            label: ACCOUNT_LABEL,
            subscription: true,
            methods: &[
                BROWSER_METHOD,
                (METHOD_DEVICE_CODE, "Device code login (headless)"),
            ],
            api_key: false,
        },
        GITHUB_COPILOT => OAuthLogin {
            name: "GitHub Copilot",
            label: ACCOUNT_LABEL,
            subscription: true,
            methods: &[],
            api_key: false,
        },
        OPENROUTER => OAuthLogin {
            name: "OpenRouter OAuth",
            label: "Sign in with OpenRouter",
            subscription: false,
            methods: &[],
            api_key: true,
        },
        XAI => OAuthLogin {
            name: "xAI (Grok/X subscription)",
            label: "Sign in with SuperGrok or X Premium",
            subscription: true,
            methods: &[],
            api_key: true,
        },
        KIMI_CODING => OAuthLogin {
            name: "Kimi Code (subscription)",
            label: "Sign in with Kimi Code",
            subscription: true,
            methods: &[],
            api_key: true,
        },
        _ => return None,
    };
    Some(login)
}

/// What a credential of this kind is called: `API key`, or `subscription` or `account` for a
/// sign-in, depending on whether the provider's account is a subscription.
pub fn credential_kind(provider: &str, oauth: bool) -> &'static str {
    match (oauth, oauth_login(provider)) {
        (false, _) => "API key",
        (true, Some(login)) if !login.subscription => "account",
        (true, _) => "subscription",
    }
}

/// A Copilot token found in the environment is a GitHub OAuth token.
pub(crate) fn from_env(provider: &str, value: String) -> Credential {
    match provider {
        GITHUB_COPILOT => Credential::OAuth(OAuthCredential {
            access_token: String::new(),
            refresh_token: value,
            expires: 0,
            client_id: None,
        }),
        _ => Credential::ApiKey { key: value },
    }
}

/// Environment variables to try for a provider, in order.
pub fn env_names(provider: &str) -> Vec<String> {
    match provider_entry(provider) {
        Some(entry) if !entry.env.is_empty() => entry.env.clone(),
        _ => vec![format!(
            "{}_API_KEY",
            canonical_provider(provider)
                .to_uppercase()
                .replace('-', "_")
        )],
    }
}

pub(crate) fn env_value(provider: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    env_names(provider)
        .into_iter()
        .find_map(|name| get(&name).filter(|value| !value.trim().is_empty()))
}

/// A stored key may point at the environment as `$VAR`.
pub(crate) fn expand(raw: &str, get: impl Fn(&str) -> Option<String>) -> String {
    match raw.strip_prefix('$') {
        Some(name) if !name.is_empty() => get(name).unwrap_or_else(|| raw.to_string()),
        _ => raw.to_string(),
    }
}
