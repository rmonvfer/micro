//! `AuthStore`: credential resolution, single-flight refresh, and interactive login flows.

use crate::anthropic;
use crate::chatgpt;
use crate::codex;
use crate::copilot;
use crate::kimi;
use crate::lockfile;
use crate::oauth;
use crate::openrouter;
use crate::providers::auth_method;
use crate::providers::canonical_provider;
use crate::providers::env_names;
use crate::providers::env_value;
use crate::providers::expand;
use crate::providers::from_env;
use crate::providers::oauth_login;
use crate::providers::provider_entry;
use crate::providers::providers;
use crate::providers::AuthMethod;
use crate::providers::ANTHROPIC;
use crate::providers::API_KEY_LABEL;
use crate::providers::GITHUB_COPILOT;
use crate::providers::KIMI_CODING;
use crate::providers::METHOD_API_KEY;
use crate::providers::METHOD_COPY_CODE;
use crate::providers::METHOD_DEVICE_CODE;
use crate::providers::METHOD_OAUTH;
use crate::providers::OPENAI;
use crate::providers::OPENAI_CODEX;
use crate::providers::OPENROUTER;
use crate::providers::XAI;
use crate::storage::default_path;
use crate::storage::load;
use crate::storage::refresh_cache;
use crate::storage::revision_of;
use crate::storage::save;
use crate::storage::storage_error;
use crate::storage::Cache;
use crate::types::now_ms;
use crate::types::AuthError;
use crate::types::BrowserExchange;
use crate::types::Credential;
use crate::types::CredentialSource;
use crate::types::DeviceFlow;
use crate::types::Endpoints;
use crate::types::LoginFlow;
use crate::types::LoginOption;
use crate::types::LoginOptions;
use crate::types::OAuthCredential;
use crate::types::PendingBrowserLogin;
use crate::types::PendingDeviceLogin;
use crate::types::ProviderStatus;
use crate::types::Result;
use crate::xai;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

/// Refresh slightly ahead of the server's expiry so a request never races it.
pub(crate) const EXPIRY_SKEW_MS: i64 = 60_000;

/// The credential file, kept in memory and rewritten whenever an entry changes.
pub struct AuthStore {
    path: PathBuf,
    cache: Mutex<Cache>,
    /// Per-provider single-flight locks so concurrent in-process refreshes coalesce without
    /// holding file locks across HTTP `.await` calls.
    refresh_gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    http: reqwest::Client,
    endpoints: Endpoints,
    federation: anthropic::FederationCache,
}

impl AuthStore {
    /// Open the store at the default path, creating nothing until a credential is stored.
    pub fn open() -> Result<Self> {
        Self::open_at(default_path()?)
    }

    pub fn open_at(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let credentials = load(&path)?;
        let revision = revision_of(&path);
        Ok(AuthStore {
            path,
            cache: Mutex::new(Cache {
                credentials,
                revision,
            }),
            refresh_gates: Mutex::new(HashMap::new()),
            http: reqwest::Client::new(),
            endpoints: Endpoints::default(),
            federation: anthropic::FederationCache::default(),
        })
    }

    /// Send sign-ins and refreshes somewhere other than the providers' own services.
    pub fn with_endpoints(mut self, endpoints: Endpoints) -> Self {
        self.endpoints = endpoints;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, provider: &str) -> Option<Credential> {
        let mut cache = self.lock();
        refresh_cache(&self.path, &mut cache);
        cache.credentials.get(canonical_provider(provider)).cloned()
    }

    pub fn set(&self, provider: &str, credential: Credential) -> Result<()> {
        let provider = canonical_provider(provider).to_string();
        self.mutate(move |credentials| {
            credentials.insert(provider, credential);
        })
    }

    pub fn remove(&self, provider: &str) -> Result<()> {
        let provider = canonical_provider(provider).to_string();
        self.mutate(move |credentials| {
            credentials.remove(&provider);
        })
    }

    /// Every provider with a stored credential, sorted.
    pub fn providers(&self) -> Vec<String> {
        let mut cache = self.lock();
        refresh_cache(&self.path, &mut cache);
        cache.credentials.keys().cloned().collect()
    }

    /// Change the file while holding an OS advisory lock against every other process.
    fn mutate(&self, change: impl FnOnce(&mut BTreeMap<String, Credential>)) -> Result<()> {
        let mut cache = self.lock();
        let _held = lockfile::FileLock::acquire(&self.path)
            .map_err(|error| storage_error(&self.path, error))?;

        let mut latest = load(&self.path)?;
        change(&mut latest);
        save(&self.path, &latest)?;

        cache.credentials = latest;
        cache.revision = revision_of(&self.path);
        Ok(())
    }

    /// Async variant of `mutate` that performs file locking and disk I/O on a blocking thread.
    async fn mutate_async<F>(&self, change: F) -> Result<()>
    where
        F: FnOnce(&mut BTreeMap<String, Credential>) + Send + 'static,
    {
        let path = self.path.clone();
        let (latest, revision) = tokio::task::spawn_blocking(move || {
            let _held =
                lockfile::FileLock::acquire(&path).map_err(|error| storage_error(&path, error))?;
            let mut latest = load(&path)?;
            change(&mut latest);
            save(&path, &latest)?;
            let revision = revision_of(&path);
            Ok::<_, AuthError>((latest, revision))
        })
        .await
        .map_err(|error| AuthError::Storage {
            path: self.path.display().to_string(),
            message: error.to_string(),
        })??;

        let mut cache = self.lock();
        cache.credentials = latest;
        cache.revision = revision;
        Ok(())
    }

    async fn set_async(&self, provider: &str, credential: Credential) -> Result<()> {
        let provider = canonical_provider(provider).to_string();
        self.mutate_async(move |credentials| {
            credentials.insert(provider, credential);
        })
        .await
    }

    fn refresh_gate(&self, provider: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut gates = self
            .refresh_gates
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(gates.entry(provider.to_string()).or_default())
    }

    /// A credential ready to send: stored if present, otherwise from the environment, refreshed
    /// first if the provider's tokens expire.
    pub async fn resolve(&self, provider: &str) -> Result<Credential> {
        self.resolve_valid_for(provider, 0).await
    }

    /// A credential that stays valid for at least `min_validity_ms`, refreshing a stored OAuth
    /// token that would lapse sooner.
    pub async fn resolve_valid_for(
        &self,
        provider: &str,
        min_validity_ms: i64,
    ) -> Result<Credential> {
        let provider = canonical_provider(provider);

        if let Some(stored) = self.get(provider) {
            return self.prepare(provider, stored, true, min_validity_ms).await;
        }

        if let Some(value) = env_value(provider, |name| std::env::var(name).ok()) {
            return self
                .prepare(provider, from_env(provider, value), false, min_validity_ms)
                .await;
        }

        if provider == ANTHROPIC {
            if let Some(federation) =
                anthropic::Federation::from_env(|name| std::env::var(name).ok())
            {
                let token = self
                    .federation
                    .token(&self.http, &federation, &self.endpoints.anthropic_api)
                    .await?;
                return Ok(Credential::OAuth(OAuthCredential {
                    access_token: token.access_token,
                    refresh_token: String::new(),
                    expires: token.expires,
                    client_id: None,
                }));
            }
        }

        Err(AuthError::Missing {
            provider: provider.to_string(),
            env: env_names(provider).join(", "),
        })
    }

    /// Force a refresh of a stored OAuth credential, whatever its recorded expiry.
    pub async fn refresh(&self, provider: &str) -> Result<Credential> {
        let provider = canonical_provider(provider);
        let Some(Credential::OAuth(_)) = self.get(provider) else {
            return Err(AuthError::NoRefresh {
                provider: provider.to_string(),
            });
        };
        self.refresh_stored(provider, None).await
    }

    /// Exchange a stored refresh token using per-provider single-flight coordination in-process
    /// and a short-lived OS advisory lock only for the disk read-modify-write, never holding a
    /// file lock across network `.await` calls.
    async fn refresh_stored(
        &self,
        provider: &str,
        min_validity_ms: Option<i64>,
    ) -> Result<Credential> {
        let gate = self.refresh_gate(provider);
        let _single_flight = gate.lock().await;

        let path = self.path.clone();
        let provider_owned = provider.to_string();
        let current = tokio::task::spawn_blocking(move || {
            let latest = load(&path)?;
            match latest.get(&provider_owned) {
                Some(Credential::OAuth(oauth)) => Ok(oauth.clone()),
                _ => Err(AuthError::NoRefresh {
                    provider: provider_owned,
                }),
            }
        })
        .await
        .map_err(|error| AuthError::Storage {
            path: self.path.display().to_string(),
            message: error.to_string(),
        })??;

        if let Some(min_validity_ms) = min_validity_ms {
            if !needs_refresh(provider, &current, now_ms(), min_validity_ms) {
                return Ok(Credential::OAuth(current));
            }
        }

        // Perform the HTTP OAuth refresh without holding any file lock.
        let refreshed = Credential::OAuth(self.refresh_oauth(provider, &current).await?);

        // Acquire the OS advisory lock only for the brief read-modify-write of auth.json.
        self.set_async(provider, refreshed.clone()).await?;
        Ok(refreshed)
    }

    /// Begin an interactive login, asking which way in when the provider has more than one.
    pub async fn begin_login(&self, provider: &str) -> Result<LoginFlow> {
        self.begin_login_with(provider, None, &LoginOptions::default())
            .await
    }

    /// Begin an interactive login by the method with this id, or ask for one when `method` is
    /// `None` and there is a choice to make.
    pub async fn begin_login_with(
        &self,
        provider: &str,
        method: Option<&str>,
        options: &LoginOptions,
    ) -> Result<LoginFlow> {
        let provider = canonical_provider(provider).to_string();
        let login = oauth_login(&provider);
        let unknown = |method: &str| AuthError::UnknownMethod {
            provider: provider.clone(),
            method: method.to_string(),
        };

        let method = match (method, login) {
            (Some(METHOD_API_KEY), Some(login)) if !login.api_key => {
                return Err(unknown(METHOD_API_KEY))
            }
            (Some(METHOD_API_KEY), _) | (None, None) => {
                return Ok(LoginFlow::ApiKey {
                    env_names: env_names(&provider),
                    provider,
                })
            }
            (Some(method), None) => return Err(unknown(method)),
            (None, Some(login)) if login.api_key => {
                return Ok(LoginFlow::Choose {
                    title: format!(
                        "Select authentication method for {}:",
                        provider_entry(&provider)
                            .map(|entry| entry.name.as_str())
                            .unwrap_or(&provider)
                    ),
                    options: vec![
                        LoginOption {
                            id: METHOD_OAUTH.into(),
                            label: login.label.into(),
                        },
                        LoginOption {
                            id: METHOD_API_KEY.into(),
                            label: API_KEY_LABEL.into(),
                        },
                    ],
                    provider,
                })
            }
            (None | Some(METHOD_OAUTH), Some(login)) if !login.methods.is_empty() => {
                return Ok(LoginFlow::Choose {
                    title: format!("Select {} login method:", login.name),
                    options: login
                        .methods
                        .iter()
                        .map(|(id, label)| LoginOption {
                            id: id.to_string(),
                            label: label.to_string(),
                        })
                        .collect(),
                    provider,
                })
            }
            (None | Some(METHOD_OAUTH), Some(_)) => None,
            (Some(method), Some(login)) => {
                if !login.methods.iter().any(|(id, _)| *id == method) {
                    return Err(unknown(method));
                }
                Some(method)
            }
        };

        match (provider.as_str(), method) {
            (GITHUB_COPILOT, _) => Ok(LoginFlow::DeviceCode(PendingDeviceLogin {
                authorization: copilot::start_device_flow(&self.http).await?,
                flow: DeviceFlow::Copilot,
                provider,
            })),
            (ANTHROPIC, Some(METHOD_COPY_CODE)) => Ok(LoginFlow::Browser(anthropic_copy_code())),
            (ANTHROPIC, _) => Ok(LoginFlow::Browser(anthropic_browser().await)),
            (OPENAI_CODEX, Some(METHOD_DEVICE_CODE)) => {
                Ok(LoginFlow::DeviceCode(PendingDeviceLogin {
                    authorization: codex::start_device_flow(&self.http, &self.endpoints.codex)
                        .await?,
                    flow: DeviceFlow::Codex,
                    provider,
                }))
            }
            (OPENAI_CODEX, _) => Ok(LoginFlow::Browser(codex_browser().await)),
            (OPENAI, _) => Ok(LoginFlow::Browser(chatgpt_browser(options).await?)),
            (OPENROUTER, _) => Ok(LoginFlow::Browser(openrouter_browser().await?)),
            (XAI, _) => Ok(LoginFlow::DeviceCode(PendingDeviceLogin {
                authorization: xai::start_device_flow(&self.http, &self.endpoints.xai).await?,
                flow: DeviceFlow::Xai,
                provider,
            })),
            (KIMI_CODING, _) => {
                let host = self.endpoints.kimi_host();
                Ok(LoginFlow::DeviceCode(PendingDeviceLogin {
                    authorization: kimi::start_device_flow(&self.http, &host).await?,
                    flow: DeviceFlow::Kimi { host },
                    provider,
                }))
            }
            (_, method) => Err(unknown(method.unwrap_or(METHOD_OAUTH))),
        }
    }

    /// Wait for the user to finish authorizing in the browser, then store the credential.
    pub async fn complete_device_login(&self, pending: &PendingDeviceLogin) -> Result<Credential> {
        let authorization = &pending.authorization;
        let credential = Credential::OAuth(match &pending.flow {
            DeviceFlow::Copilot => copilot::poll_for_token(&self.http, authorization).await?,
            DeviceFlow::Codex => {
                codex::poll_device_flow(&self.http, &self.endpoints.codex, authorization).await?
            }
            DeviceFlow::Xai => {
                xai::poll_device_flow(&self.http, &self.endpoints.xai, authorization).await?
            }
            DeviceFlow::Kimi { host } => {
                kimi::poll_device_flow(&self.http, host, authorization).await?
            }
        });
        self.set_async(&pending.provider, credential.clone())
            .await?;
        Ok(credential)
    }

    /// Wait for the browser to return, or for `manual` to yield what the user pasted, then redeem
    /// the code and store the credential. `manual` yields nothing when the user dismissed the
    /// prompt, which leaves only the browser to finish the sign-in.
    pub async fn complete_browser_login<M>(
        &self,
        pending: &PendingBrowserLogin,
        manual: M,
    ) -> Result<Credential>
    where
        M: std::future::Future<Output = Option<String>>,
    {
        let returned = oauth::callback_or_manual(pending.callback.as_ref(), manual).await?;
        let credential = Credential::OAuth(self.redeem(&pending.exchange, returned).await?);
        self.set_async(&pending.provider, credential.clone())
            .await?;
        Ok(credential)
    }

    async fn redeem(
        &self,
        exchange: &BrowserExchange,
        returned: oauth::CallbackOrManual,
    ) -> Result<OAuthCredential> {
        use oauth::CallbackOrManual::Callback;
        use oauth::CallbackOrManual::Manual;
        let missing = || AuthError::OAuth("missing authorization code".into());

        match exchange {
            BrowserExchange::Anthropic { pkce, redirect_uri } => {
                let (code, state) = match returned {
                    Callback(params) => (params.get("code").cloned(), pkce.verifier.clone()),
                    Manual(input) => {
                        let parsed = oauth::parse_authorization_input(&input);
                        if parsed
                            .state
                            .as_ref()
                            .is_some_and(|state| *state != pkce.verifier)
                        {
                            return Err(AuthError::OAuth("OAuth state mismatch".into()));
                        }
                        (
                            parsed.code,
                            parsed.state.unwrap_or_else(|| pkce.verifier.clone()),
                        )
                    }
                };
                let code = code.ok_or_else(missing)?;
                anthropic::exchange_code(
                    &self.http,
                    &self.endpoints.anthropic_token,
                    &code,
                    &state,
                    &pkce.verifier,
                    redirect_uri,
                )
                .await
            }
            BrowserExchange::Codex { pkce, state } => {
                let code = match returned {
                    Callback(params) => params.get("code").cloned(),
                    Manual(input) => {
                        let parsed = oauth::parse_authorization_input(&input);
                        if parsed.state.as_ref().is_some_and(|sent| sent != state) {
                            return Err(AuthError::OAuth("OAuth state mismatch".into()));
                        }
                        parsed.code
                    }
                };
                let code = code.ok_or_else(missing)?;
                codex::exchange_code(
                    &self.http,
                    &self.endpoints.codex,
                    &code,
                    &pkce.verifier,
                    codex::redirect_uri(),
                )
                .await
            }
            BrowserExchange::ChatGpt { pkce, state } => {
                let authorization = match returned {
                    Callback(params) => chatgpt::authorization_from_callback(&params, state)?,
                    Manual(input) => chatgpt::authorization_from_pasted(&input, state)?,
                };
                chatgpt::exchange_code(
                    &self.http,
                    &self.endpoints.chatgpt_token,
                    &authorization,
                    &pkce.verifier,
                )
                .await
            }
            BrowserExchange::OpenRouter { pkce } => {
                let code = match returned {
                    Callback(params) => params.get("code").cloned(),
                    Manual(input) => openrouter::code_from_pasted(&input),
                };
                let code = code.ok_or_else(missing)?;
                openrouter::exchange_code(
                    &self.http,
                    &self.endpoints.openrouter_token,
                    &code,
                    &pkce.verifier,
                )
                .await
            }
        }
    }

    /// Store a key the user pasted.
    pub fn store_api_key(&self, provider: &str, key: &str) -> Result<Credential> {
        let key = key.trim();
        if key.is_empty() {
            return Err(AuthError::EmptyKey {
                provider: canonical_provider(provider).to_string(),
            });
        }
        let credential = Credential::api_key(key);
        self.set(provider, credential.clone())?;
        Ok(credential)
    }

    /// Forget a provider's stored credential.
    pub fn logout(&self, provider: &str) -> Result<()> {
        self.remove(provider)
    }

    /// Where every provider stands, for a UI to render.
    pub fn status(&self) -> Vec<ProviderStatus> {
        let known = providers();
        let stored = self.providers();
        let extra = stored
            .iter()
            .map(String::as_str)
            .filter(|provider| !known.contains(provider));

        known
            .iter()
            .copied()
            .chain(extra)
            .map(|provider| self.status_of(provider))
            .collect()
    }

    pub fn status_of(&self, provider: &str) -> ProviderStatus {
        let provider = canonical_provider(provider).to_string();

        let (method, source, expires, needs_refresh) = match self.get(&provider) {
            Some(Credential::OAuth(oauth)) => (
                AuthMethod::OAuth,
                CredentialSource::Stored,
                (oauth.expires > 0 && oauth.expires < openrouter::NEVER_EXPIRES)
                    .then_some(oauth.expires),
                needs_refresh(&provider, &oauth, now_ms(), 0),
            ),
            Some(Credential::ApiKey { .. }) => {
                (AuthMethod::ApiKey, CredentialSource::Stored, None, false)
            }
            None => {
                let method = auth_method(&provider);
                let variable = env_names(&provider)
                    .into_iter()
                    .find(|name| std::env::var(name).is_ok_and(|value| !value.trim().is_empty()));
                let federated = provider == ANTHROPIC
                    && anthropic::Federation::from_env(|name| std::env::var(name).ok()).is_some();
                match (variable, federated) {
                    (Some(variable), _) => (
                        method,
                        CredentialSource::Environment { variable },
                        None,
                        false,
                    ),
                    (None, true) => (method, CredentialSource::Federation, None, false),
                    (None, false) => (method, CredentialSource::Missing, None, false),
                }
            }
        };

        ProviderStatus {
            provider,
            method,
            source,
            expires,
            needs_refresh,
        }
    }

    /// Only credentials that came from the file are written back; an environment token is the
    /// user's to manage.
    async fn prepare(
        &self,
        provider: &str,
        credential: Credential,
        persist: bool,
        min_validity_ms: i64,
    ) -> Result<Credential> {
        match credential {
            Credential::ApiKey { key } => Ok(Credential::ApiKey {
                key: expand(&key, |name| std::env::var(name).ok()),
            }),
            Credential::OAuth(oauth)
                if needs_refresh(provider, &oauth, now_ms(), min_validity_ms) =>
            {
                match persist {
                    true => self.refresh_stored(provider, Some(min_validity_ms)).await,
                    false => Ok(Credential::OAuth(
                        self.refresh_oauth(provider, &oauth).await?,
                    )),
                }
            }
            other => Ok(other),
        }
    }

    async fn refresh_oauth(
        &self,
        provider: &str,
        credential: &OAuthCredential,
    ) -> Result<OAuthCredential> {
        let http = &self.http;
        let endpoints = &self.endpoints;
        match provider {
            GITHUB_COPILOT => copilot::exchange_token(http, &credential.refresh_token).await,
            ANTHROPIC => {
                anthropic::refresh(http, &endpoints.anthropic_token, &credential.refresh_token)
                    .await
            }
            OPENAI_CODEX => codex::refresh(http, &endpoints.codex, &credential.refresh_token).await,
            OPENAI => chatgpt::refresh(http, &endpoints.chatgpt_token, credential).await,
            XAI => xai::refresh(http, &endpoints.xai, &credential.refresh_token).await,
            KIMI_CODING => {
                kimi::refresh(http, &endpoints.kimi_host(), &credential.refresh_token).await
            }
            _ => Err(AuthError::NoRefresh {
                provider: provider.to_string(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Anthropic's browser sign-in, with a loopback listener when its port is free.
async fn anthropic_browser() -> PendingBrowserLogin {
    let pkce = oauth::Pkce::generate();
    let redirect_uri = anthropic::browser_redirect_uri();
    let callback = anthropic::start_callback(&pkce).await;
    PendingBrowserLogin {
        provider: ANTHROPIC.into(),
        url: anthropic::authorize_url(&pkce, &redirect_uri),
        instructions: "Complete login in your browser. If the browser is on another machine, \
                       paste the final redirect URL here."
            .into(),
        prompt: "Complete login in your browser, or paste the authorization code / redirect URL \
                 here:"
            .into(),
        placeholder: redirect_uri.clone(),
        note: None,
        callback,
        exchange: BrowserExchange::Anthropic { pkce, redirect_uri },
    }
}

/// Anthropic's sign-in for a browser on another machine: it shows a code to paste back.
fn anthropic_copy_code() -> PendingBrowserLogin {
    let pkce = oauth::Pkce::generate();
    let redirect_uri = anthropic::copy_code_redirect_uri().to_string();
    PendingBrowserLogin {
        provider: ANTHROPIC.into(),
        url: anthropic::authorize_url(&pkce, &redirect_uri),
        instructions: "Complete login in your browser, then copy the code Anthropic shows and \
                       paste it here."
            .into(),
        prompt: "Paste the code Anthropic shows after you sign in:".into(),
        placeholder: "code#state".into(),
        note: None,
        callback: None,
        exchange: BrowserExchange::Anthropic { pkce, redirect_uri },
    }
}

async fn codex_browser() -> PendingBrowserLogin {
    let pkce = oauth::Pkce::generate();
    let state = oauth::random_hex(16);
    let callback = codex::start_callback(&state).await;
    PendingBrowserLogin {
        provider: OPENAI_CODEX.into(),
        url: codex::authorize_url(&pkce, &state),
        instructions: "A browser window should open. Complete login to finish.".into(),
        prompt: "Complete login in your browser, or paste the authorization code / redirect URL \
                 here:"
            .into(),
        placeholder: codex::redirect_uri().into(),
        note: None,
        callback,
        exchange: BrowserExchange::Codex { pkce, state },
    }
}

async fn chatgpt_browser(options: &LoginOptions) -> Result<PendingBrowserLogin> {
    let host_id = chatgpt::agent_host_id(options.device_id.as_deref().unwrap_or_default())?;
    let pkce = oauth::Pkce::generate();
    let state = oauth::random_base64url(32);
    let nonce = oauth::random_base64url(32);
    let (callback, note) = match chatgpt::start_callback(&state).await {
        Ok(callback) => (Some(callback), None),
        Err(error) => (
            None,
            Some(format!(
                "Could not listen on {}; paste the final redirect URL to continue. {error}",
                chatgpt::redirect_uri()
            )),
        ),
    };
    Ok(PendingBrowserLogin {
        provider: OPENAI.into(),
        url: chatgpt::authorize_url(&pkce, &state, &nonce, &host_id),
        instructions: "Complete sign-in in your browser. If the callback does not complete, \
                       paste the final redirect URL here."
            .into(),
        prompt: "Complete login in your browser, or paste the final redirect URL here:".into(),
        placeholder: chatgpt::redirect_uri().into(),
        note,
        callback,
        exchange: BrowserExchange::ChatGpt { pkce, state },
    })
}

async fn openrouter_browser() -> Result<PendingBrowserLogin> {
    let pkce = oauth::Pkce::generate();
    let callback = openrouter::start_callback().await.map_err(|error| {
        AuthError::OAuth(format!(
            "cannot listen for the OpenRouter callback: {error}"
        ))
    })?;
    let redirect_uri = callback.redirect_uri().to_string();
    Ok(PendingBrowserLogin {
        provider: OPENROUTER.into(),
        url: openrouter::authorize_url(&pkce, &redirect_uri),
        instructions: "Complete sign-in in your browser. If the browser is on another machine, \
                       paste the final redirect URL here."
            .into(),
        prompt: "Complete sign-in in your browser, or paste the authorization code / redirect \
                 URL here:"
            .into(),
        placeholder: redirect_uri.clone(),
        note: Some(format!(
            "Listening for the OpenRouter callback on {redirect_uri}"
        )),
        callback: Some(callback),
        exchange: BrowserExchange::OpenRouter { pkce },
    })
}

/// Whether an OAuth credential must be exchanged before it can be used for `min_validity_ms`.
pub(crate) fn needs_refresh(
    provider: &str,
    credential: &OAuthCredential,
    now: i64,
    min_validity_ms: i64,
) -> bool {
    let horizon = now + EXPIRY_SKEW_MS.max(min_validity_ms);
    match provider {
        GITHUB_COPILOT => credential.expires <= horizon,
        _ => credential.expires > 0 && credential.expires <= horizon,
    }
}
