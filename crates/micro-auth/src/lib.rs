//! Credentials for the providers micro talks to.

pub mod anthropic;
pub mod chatgpt;
pub mod codex;
pub mod copilot;
pub mod kimi;
pub mod lockfile;
pub mod oauth;
pub mod openrouter;
pub mod xai;

mod providers;
mod storage;
mod store;
mod types;

pub use providers::auth_method;
pub use providers::canonical_provider;
pub use providers::credential_kind;
pub use providers::env_names;
pub use providers::oauth_login;
pub use providers::provider_entry;
pub use providers::provider_table;
pub use providers::providers;
pub use providers::AuthMethod;
pub use providers::OAuthLogin;
pub use providers::ProviderEntry;
pub use providers::ANTHROPIC;
pub use providers::GITHUB_COPILOT;
pub use providers::GOOGLE;
pub use providers::KIMI_CODING;
pub use providers::METHOD_API_KEY;
pub use providers::METHOD_BROWSER;
pub use providers::METHOD_COPY_CODE;
pub use providers::METHOD_DEVICE_CODE;
pub use providers::METHOD_OAUTH;
pub use providers::OPENAI;
pub use providers::OPENAI_CODEX;
pub use providers::OPENROUTER;
pub use providers::XAI;

pub use storage::default_path;
pub use storage::write_private;

pub use store::AuthStore;

pub use types::now_ms;
pub use types::AuthError;
pub use types::Credential;
pub use types::CredentialSource;
pub use types::Endpoints;
pub use types::LoginFlow;
pub use types::LoginOption;
pub use types::LoginOptions;
pub use types::OAuthCredential;
pub use types::PendingBrowserLogin;
pub use types::PendingDeviceLogin;
pub use types::ProviderStatus;
pub use types::Result;

#[cfg(test)]
mod tests;
