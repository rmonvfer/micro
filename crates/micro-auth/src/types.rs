//! Core auth data types, login flows, and errors.

use crate::anthropic;
use crate::chatgpt;
use crate::codex;
use crate::kimi;
use crate::oauth;
use crate::openrouter;
use crate::providers::AuthMethod;
use crate::xai;
use serde::Deserialize;
use serde::Serialize;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

/// What a login needs from the application that starts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoginOptions {
    /// This installation's stable UUID, which Sign in with ChatGPT registers the host under.
    pub device_id: Option<String>,
}

/// Where sign-ins and refreshes are sent. Every field defaults to the provider's real service.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub anthropic_token: String,
    /// Where workload identity federation exchanges an identity token.
    pub anthropic_api: String,
    pub codex: codex::Endpoints,
    pub chatgpt_token: String,
    pub openrouter_token: String,
    pub xai: xai::Endpoints,
    /// The Kimi authorization host, or the one the environment names.
    pub kimi_host: Option<String>,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            anthropic_token: anthropic::TOKEN_URL.to_string(),
            anthropic_api: anthropic::API_BASE_URL.to_string(),
            codex: codex::Endpoints::default(),
            chatgpt_token: chatgpt::TOKEN_URL.to_string(),
            openrouter_token: openrouter::TOKEN_URL.to_string(),
            xai: xai::Endpoints::default(),
            kimi_host: None,
        }
    }
}

impl Endpoints {
    pub(crate) fn kimi_host(&self) -> String {
        self.kimi_host
            .clone()
            .unwrap_or_else(|| kimi::oauth_host(|name| std::env::var(name).ok()))
    }
}

pub type Result<T, E = AuthError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("no credential stored for `{provider}`; log in or set one of: {env}")]
    Missing { provider: String, env: String },

    #[error("`{provider}` credentials cannot be refreshed automatically")]
    NoRefresh { provider: String },

    #[error("no key given for `{provider}`")]
    EmptyKey { provider: String },

    #[error("cannot import from {path}: {message}")]
    Import { path: String, message: String },

    #[error("credential store {path}: {message}")]
    Storage { path: String, message: String },

    #[error("device authorization failed: {0}")]
    DeviceFlow(String),

    #[error("Copilot token exchange failed: {0}")]
    TokenExchange(String),

    #[error("{0}")]
    OAuth(String),

    #[error("Anthropic workload identity federation: {0}")]
    Federation(String),

    #[error("login cancelled")]
    Cancelled,

    #[error("`{provider}` has no login method `{method}`")]
    UnknownMethod { provider: String, method: String },

    #[error("`{provider}` is not signed in with an account, so it has no bearer token")]
    NotOAuth { provider: String },
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// An OAuth credential.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthCredential {
    pub access_token: String,
    pub refresh_token: String,
    /// Milliseconds since the Unix epoch.
    pub expires: i64,
    /// The client the provider issued for this sign-in, which refreshes must be made as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Credential {
    #[serde(rename = "api_key")]
    ApiKey { key: String },
    #[serde(rename = "oauth")]
    OAuth(OAuthCredential),
}

impl Credential {
    pub fn api_key(key: impl Into<String>) -> Self {
        Credential::ApiKey { key: key.into() }
    }

    /// The bearer value to send to the provider.
    pub fn token(&self) -> &str {
        match self {
            Credential::ApiKey { key } => key,
            Credential::OAuth(oauth) => &oauth.access_token,
        }
    }
}

/// What a UI must do next to log a provider in.
pub enum LoginFlow {
    /// Prompt for a key, then hand it to [`crate::AuthStore::store_api_key`].
    ApiKey {
        provider: String,
        env_names: Vec<String>,
    },
    /// Ask which way in, then begin again with [`crate::AuthStore::begin_login_with`] and the chosen id.
    Choose {
        provider: String,
        title: String,
        options: Vec<LoginOption>,
    },
    /// Show the URL and code, then await [`crate::AuthStore::complete_device_login`].
    DeviceCode(PendingDeviceLogin),
    /// Open the URL, offer to take what the browser shows, and await
    /// [`crate::AuthStore::complete_browser_login`].
    Browser(PendingBrowserLogin),
}

/// One way into a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginOption {
    pub id: String,
    pub label: String,
}

/// Which service a device code is redeemed with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeviceFlow {
    Copilot,
    Codex,
    Xai,
    Kimi { host: String },
}

/// A device authorization waiting to be redeemed.
pub struct PendingDeviceLogin {
    pub provider: String,
    pub authorization: oauth::DeviceAuthorization,
    pub(crate) flow: DeviceFlow,
}

impl PendingDeviceLogin {
    /// The page the user opens.
    pub fn verification_uri(&self) -> &str {
        &self.authorization.verification_uri
    }

    /// The code the user types into that page.
    pub fn user_code(&self) -> &str {
        &self.authorization.user_code
    }

    /// Seconds the code stays valid.
    pub fn expires_in_secs(&self) -> u64 {
        self.authorization.expires_in_secs
    }
}

/// How a browser sign-in's code is redeemed, and what it was started with.
pub(crate) enum BrowserExchange {
    Anthropic {
        pkce: oauth::Pkce,
        redirect_uri: String,
    },
    Codex {
        pkce: oauth::Pkce,
        state: String,
    },
    ChatGpt {
        pkce: oauth::Pkce,
        state: String,
    },
    OpenRouter {
        pkce: oauth::Pkce,
    },
}

/// A browser sign-in waiting for the browser to come back, or for the user to paste what it shows.
pub struct PendingBrowserLogin {
    pub provider: String,
    pub(crate) url: String,
    pub(crate) instructions: String,
    pub(crate) prompt: String,
    pub(crate) placeholder: String,
    pub(crate) note: Option<String>,
    pub(crate) callback: Option<oauth::CallbackServer>,
    pub(crate) exchange: BrowserExchange,
}

impl PendingBrowserLogin {
    /// The page the user signs in on.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// What to tell the user about finishing the sign-in.
    pub fn instructions(&self) -> &str {
        &self.instructions
    }

    /// What to ask when offering to take a pasted code or redirect URL.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// An example of what may be pasted.
    pub fn placeholder(&self) -> &str {
        &self.placeholder
    }

    /// Something the user should know before signing in, such as a callback that could not listen.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Whether the browser can finish the sign-in without anything pasted.
    pub fn listens(&self) -> bool {
        self.callback.is_some()
    }
}

impl std::fmt::Debug for PendingBrowserLogin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PendingBrowserLogin")
            .field("provider", &self.provider)
            .field("url", &self.url)
            .field("listens", &self.listens())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialSource {
    /// The credential file.
    Stored,
    /// An environment variable, which micro reads but never writes.
    Environment {
        variable: String,
    },
    /// Anthropic workload identity federation, configured in the environment.
    Federation,
    Missing,
}

/// One provider's standing, for a UI to render without touching the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatus {
    pub provider: String,
    pub method: AuthMethod,
    pub source: CredentialSource,
    /// When the stored token lapses, in milliseconds since the Unix epoch.
    pub expires: Option<i64>,
    /// The stored token is past its expiry and will be exchanged on the next request.
    pub needs_refresh: bool,
}

impl ProviderStatus {
    pub fn is_authenticated(&self) -> bool {
        !matches!(self.source, CredentialSource::Missing)
    }
}
