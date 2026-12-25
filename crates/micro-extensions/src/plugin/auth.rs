//! Signing in to the services a plugin talks to.
//!
//! Credentials live in `plugin-auth.json` beside micro's own `auth.json`, written the same
//! owner-only way by the same store, so they stay out of the provider list and out of the plugin's
//! own memory: the plugin names a provider and micro adds the credential to its requests.

use super::manifest::MethodDescriptor;
use super::manifest::ProviderDescriptor;
use micro_auth::oauth;
use micro_auth::AuthStore;
use micro_auth::Credential;
use micro_auth::OAuthCredential;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// A token this close to lapsing is exchanged before it is used.
const REFRESH_SKEW_MS: i64 = 60_000;
/// How long the browser is waited for after a PKCE sign-in starts.
const PKCE_WAIT: Duration = Duration::from_secs(300);

/// Where a provider's credential stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthStatus {
    pub connected: bool,
    /// `api_key` or `oauth`.
    pub method: Option<String>,
    /// `stored`, `environment` or `missing`.
    pub source: &'static str,
    /// Milliseconds since the Unix epoch, when the stored token lapses.
    pub expires: Option<i64>,
}

impl AuthStatus {
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "connected": self.connected,
            "method": self.method,
            "source": self.source,
            "expires": self.expires,
        })
    }
}

/// A device authorization waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDevice {
    pub verification_uri: String,
    pub user_code: String,
    pub expires_in_secs: u64,
    interval_secs: u64,
    device_code: String,
    client_id: String,
    token_url: String,
}

/// A browser sign-in waiting for the browser to come back.
pub struct PendingBrowser {
    pub url: String,
    server: oauth::CallbackServer,
    pkce: oauth::Pkce,
    state: String,
    redirect_uri: String,
    client_id: String,
    token_url: String,
}

/// The plugin credential store.
pub struct PluginAuth {
    store: Arc<AuthStore>,
    http: reqwest::Client,
}

impl PluginAuth {
    /// The store in micro's configuration directory.
    pub fn open() -> Result<PluginAuth, String> {
        let directory = micro_dirs::config_dir()
            .ok_or_else(|| "micro has no configuration directory".to_string())?;
        PluginAuth::open_at(directory.join("plugin-auth.json"))
    }

    pub fn open_at(path: impl Into<std::path::PathBuf>) -> Result<PluginAuth, String> {
        Ok(PluginAuth {
            store: Arc::new(AuthStore::open_at(path).map_err(|error| error.to_string())?),
            http: reqwest::Client::new(),
        })
    }

    pub fn status(&self, provider: &ProviderDescriptor) -> AuthStatus {
        self.status_with(provider, |name| std::env::var(name).ok())
    }

    fn status_with(
        &self,
        provider: &ProviderDescriptor,
        environment: impl Fn(&str) -> Option<String>,
    ) -> AuthStatus {
        match self.store.get(&provider.credential_key()) {
            Some(Credential::ApiKey { .. }) => AuthStatus {
                connected: true,
                method: Some("api_key".into()),
                source: "stored",
                expires: None,
            },
            Some(Credential::OAuth(oauth)) => AuthStatus {
                connected: true,
                method: Some("oauth".into()),
                source: "stored",
                expires: (oauth.expires > 0).then_some(oauth.expires),
            },
            None if environment_key(provider, &environment).is_some() => AuthStatus {
                connected: true,
                method: Some("api_key".into()),
                source: "environment",
                expires: None,
            },
            None => AuthStatus {
                connected: false,
                method: None,
                source: "missing",
                expires: None,
            },
        }
    }

    /// The bearer value to send, refreshing an OAuth token that is about to lapse.
    pub async fn token(&self, provider: &ProviderDescriptor) -> Result<String, String> {
        self.token_with(provider, |name| std::env::var(name).ok())
            .await
    }

    async fn token_with(
        &self,
        provider: &ProviderDescriptor,
        environment: impl Fn(&str) -> Option<String>,
    ) -> Result<String, String> {
        let key = provider.credential_key();
        match self.store.get(&key) {
            Some(Credential::ApiKey { key }) => Ok(key),
            Some(Credential::OAuth(credential)) => {
                let lapsing = credential.expires > 0
                    && credential.expires - REFRESH_SKEW_MS <= micro_auth::now_ms();
                if !lapsing {
                    return Ok(credential.access_token);
                }
                self.refresh(provider, credential).await
            }
            None => environment_key(provider, &environment).ok_or_else(|| {
                format!(
                    "{} is not signed in; sign in from Settings → Integrations",
                    provider.name
                )
            }),
        }
    }

    async fn refresh(
        &self,
        provider: &ProviderDescriptor,
        credential: OAuthCredential,
    ) -> Result<String, String> {
        let method = provider
            .methods
            .iter()
            .find(|method| method.token_url().is_some())
            .ok_or_else(|| "this provider has nothing to refresh".to_string())?;
        if credential.refresh_token.is_empty() {
            return Err(format!(
                "{}'s sign-in expired and cannot be renewed; sign in again",
                provider.name
            ));
        }
        let client_id = credential
            .client_id
            .clone()
            .or_else(|| method.client_id().map(str::to_string))
            .unwrap_or_default();
        let reply = oauth::post_form(
            &self.http,
            method.token_url().unwrap_or_default(),
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", credential.refresh_token.as_str()),
                ("client_id", client_id.as_str()),
            ],
        )
        .await
        .map_err(|error| error.to_string())?;
        let body = reply.json();
        let Some(access) =
            oauth::string_field(&body, "access_token").filter(|_| reply.is_success())
        else {
            return Err(format!(
                "{}'s sign-in could not be renewed: {}",
                provider.name,
                oauth::refusal(&reply.body)
            ));
        };
        let renewed = OAuthCredential {
            access_token: access.clone(),
            refresh_token: oauth::string_field(&body, "refresh_token")
                .unwrap_or(credential.refresh_token),
            expires: expiry(&body),
            client_id: Some(client_id),
        };
        self.store
            .set(&provider.credential_key(), Credential::OAuth(renewed))
            .map_err(|error| error.to_string())?;
        Ok(access)
    }

    pub fn store_api_key(&self, provider: &ProviderDescriptor, key: &str) -> Result<(), String> {
        let key = key.trim();
        if key.is_empty() {
            return Err("no key given".to_string());
        }
        self.store
            .set(&provider.credential_key(), Credential::api_key(key))
            .map_err(|error| error.to_string())
    }

    pub fn logout(&self, provider: &ProviderDescriptor) -> Result<(), String> {
        self.store
            .remove(&provider.credential_key())
            .map_err(|error| error.to_string())
    }

    /// Ask the service for a device code.
    pub async fn begin_device(&self, method: &MethodDescriptor) -> Result<PendingDevice, String> {
        let MethodDescriptor::OAuthDevice {
            client_id,
            device_authorization_url,
            token_url,
            scopes,
        } = method
        else {
            return Err("that is not a device-code sign-in".to_string());
        };
        let scope = scopes.join(" ");
        let reply = oauth::post_form(
            &self.http,
            device_authorization_url,
            &[("client_id", client_id.as_str()), ("scope", scope.as_str())],
        )
        .await
        .map_err(|error| error.to_string())?;
        let body = reply.json();
        let (Some(device_code), Some(user_code), Some(verification_uri)) = (
            oauth::string_field(&body, "device_code").filter(|_| reply.is_success()),
            oauth::string_field(&body, "user_code"),
            oauth::string_field(&body, "verification_uri")
                .or_else(|| oauth::string_field(&body, "verification_url")),
        ) else {
            return Err(format!(
                "the service did not start a sign-in: {}",
                oauth::refusal(&reply.body)
            ));
        };
        let verification_uri = oauth::trusted_url(&verification_uri, false)
            .ok_or_else(|| "the service named a sign-in page that is not https".to_string())?;
        Ok(PendingDevice {
            verification_uri,
            user_code,
            expires_in_secs: oauth::positive_number(&body, "expires_in").unwrap_or(900.0) as u64,
            interval_secs: oauth::positive_number(&body, "interval").unwrap_or(5.0) as u64,
            device_code,
            client_id: client_id.clone(),
            token_url: token_url.clone(),
        })
    }

    /// Wait for the user to authorize the device code, then keep the token.
    pub async fn complete_device(
        &self,
        provider: &ProviderDescriptor,
        pending: &PendingDevice,
    ) -> Result<(), String> {
        let schedule = oauth::PollSchedule {
            interval_secs: Some(pending.interval_secs),
            expires_in_secs: pending.expires_in_secs,
            wait_first: true,
        };
        let credential = oauth::poll_device_code(schedule, || async {
            let reply = oauth::post_form(
                &self.http,
                &pending.token_url,
                &[
                    ("client_id", pending.client_id.as_str()),
                    ("device_code", pending.device_code.as_str()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ],
            )
            .await?;
            let body = reply.json();
            if let Some(access) = oauth::string_field(&body, "access_token") {
                return Ok(oauth::DevicePoll::Complete(OAuthCredential {
                    access_token: access,
                    refresh_token: oauth::string_field(&body, "refresh_token").unwrap_or_default(),
                    expires: expiry(&body),
                    client_id: Some(pending.client_id.clone()),
                }));
            }
            Ok(match oauth::string_field(&body, "error").as_deref() {
                Some("authorization_pending") => oauth::DevicePoll::Pending,
                Some("slow_down") => oauth::DevicePoll::SlowDown {
                    interval_secs: oauth::positive_number(&body, "interval").map(|n| n as u64),
                },
                Some("access_denied") => {
                    oauth::DevicePoll::Failed("the sign-in was declined".to_string())
                }
                Some("expired_token") => {
                    oauth::DevicePoll::Failed("the device code expired".to_string())
                }
                _ => oauth::DevicePoll::Failed(oauth::refusal(&reply.body)),
            })
        })
        .await
        .map_err(|error| error.to_string())?;
        self.store
            .set(&provider.credential_key(), Credential::OAuth(credential))
            .map_err(|error| error.to_string())
    }

    /// Start listening for the browser and build the page the user signs in on.
    pub async fn begin_browser(
        &self,
        provider: &ProviderDescriptor,
        method: &MethodDescriptor,
    ) -> Result<PendingBrowser, String> {
        let MethodDescriptor::OAuthPkce {
            client_id,
            authorization_url,
            token_url,
            scopes,
        } = method
        else {
            return Err("that is not a browser sign-in".to_string());
        };
        let pkce = oauth::Pkce::generate();
        let state = oauth::random_hex(16);
        let host = oauth::callback_host();
        let server = oauth::CallbackServer::start(oauth::CallbackOptions {
            provider_name: provider.name.clone(),
            host,
            port: 0,
            path: "/callback".to_string(),
            redirect_host: Some("localhost".to_string()),
            state: Some(state.clone()),
        })
        .await
        .map_err(|error| format!("cannot listen for the browser: {error}"))?;
        let redirect_uri = server.redirect_uri().to_string();
        let scope = scopes.join(" ");
        let url = oauth::url_with_query(
            authorization_url,
            &[
                ("response_type", "code"),
                ("client_id", client_id.as_str()),
                ("redirect_uri", redirect_uri.as_str()),
                ("scope", scope.as_str()),
                ("state", state.as_str()),
                ("code_challenge", pkce.challenge.as_str()),
                ("code_challenge_method", "S256"),
            ],
        );
        Ok(PendingBrowser {
            url,
            server,
            pkce,
            state,
            redirect_uri,
            client_id: client_id.clone(),
            token_url: token_url.clone(),
        })
    }

    /// Wait for the browser to come back, exchange its code, and keep the token.
    pub async fn complete_browser(
        &self,
        provider: &ProviderDescriptor,
        pending: &PendingBrowser,
    ) -> Result<(), String> {
        let params = tokio::time::timeout(PKCE_WAIT, pending.server.wait())
            .await
            .map_err(|_| "the browser did not come back in time".to_string())?
            .map_err(|error| error.to_string())?;
        if params.get("state").map(String::as_str) != Some(pending.state.as_str()) {
            return Err("the browser came back with the wrong state".to_string());
        }
        let code = params
            .get("code")
            .ok_or_else(|| "the browser came back without a code".to_string())?;
        let reply = oauth::post_form(
            &self.http,
            &pending.token_url,
            &[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", pending.redirect_uri.as_str()),
                ("client_id", pending.client_id.as_str()),
                ("code_verifier", pending.pkce.verifier.as_str()),
            ],
        )
        .await
        .map_err(|error| error.to_string())?;
        let body = reply.json();
        let Some(access) =
            oauth::string_field(&body, "access_token").filter(|_| reply.is_success())
        else {
            return Err(format!(
                "the service refused the sign-in: {}",
                oauth::refusal(&reply.body)
            ));
        };
        self.store
            .set(
                &provider.credential_key(),
                Credential::OAuth(OAuthCredential {
                    access_token: access,
                    refresh_token: oauth::string_field(&body, "refresh_token").unwrap_or_default(),
                    expires: expiry(&body),
                    client_id: Some(pending.client_id.clone()),
                }),
            )
            .map_err(|error| error.to_string())
    }
}

/// When a token lapses, from the `expires_in` the service gave; zero when it gave none.
fn expiry(body: &Value) -> i64 {
    oauth::positive_number(body, "expires_in")
        .map(|seconds| micro_auth::now_ms() + (seconds * 1000.0) as i64)
        .unwrap_or(0)
}

fn environment_key(
    provider: &ProviderDescriptor,
    environment: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    provider
        .env_names()
        .into_iter()
        .find_map(|name| environment(&name).filter(|value| !value.trim().is_empty()))
}

#[cfg(test)]
mod tests {
    use super::super::manifest::PluginManifest;
    use super::*;
    use serde_json::json;
    use std::path::Path;
    use tokio::io::AsyncReadExt;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    fn descriptor(token_url: &str) -> ProviderDescriptor {
        let mut provider = PluginManifest::from_package(
            Path::new("/x"),
            &json!({
                "name": "@micro/demo",
                "micro": { "authProviders": { "demo": {
                    "name": "Demo",
                    "methods": [
                        { "type": "api_key", "env": ["DEMO_TOKEN"] },
                        { "type": "oauth_device", "clientId": "cid",
                          "deviceAuthorizationUrl": "https://demo.example/device",
                          "tokenUrl": "https://demo.example/token" }
                    ]
                } } }
            }),
        )
        .unwrap()
        .auth_providers
        .remove(0);
        if let MethodDescriptor::OAuthDevice { token_url: url, .. } = &mut provider.methods[1] {
            *url = token_url.to_string();
        }
        provider
    }

    fn auth() -> (PluginAuth, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        (
            PluginAuth::open_at(directory.path().join("plugin-auth.json")).unwrap(),
            directory,
        )
    }

    #[tokio::test]
    async fn a_key_is_stored_read_and_forgotten() {
        let (auth, _directory) = auth();
        let provider = descriptor("https://demo.example/token");
        assert!(!auth.status_with(&provider, |_| None).connected);
        assert!(auth.token_with(&provider, |_| None).await.is_err());

        auth.store_api_key(&provider, "  abc  ").unwrap();
        let status = auth.status_with(&provider, |_| None);
        assert_eq!(status.source, "stored");
        assert_eq!(status.method.as_deref(), Some("api_key"));
        assert_eq!(auth.token_with(&provider, |_| None).await.unwrap(), "abc");

        auth.logout(&provider).unwrap();
        assert!(!auth.status_with(&provider, |_| None).connected);
        assert!(auth.store_api_key(&provider, "   ").is_err());
    }

    #[tokio::test]
    async fn the_environment_stands_in_for_a_key_that_was_never_stored() {
        let (auth, _directory) = auth();
        let provider = descriptor("https://demo.example/token");
        let environment = |name: &str| (name == "DEMO_TOKEN").then(|| "from-env".to_string());
        assert_eq!(
            auth.status_with(&provider, environment).source,
            "environment"
        );
        assert_eq!(
            auth.token_with(&provider, environment).await.unwrap(),
            "from-env"
        );
        // A stored key wins over the environment.
        auth.store_api_key(&provider, "stored").unwrap();
        assert_eq!(
            auth.token_with(&provider, environment).await.unwrap(),
            "stored"
        );
    }

    #[tokio::test]
    async fn credentials_stay_out_of_the_provider_list() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("plugin-auth.json");
        let auth = PluginAuth::open_at(&path).unwrap();
        let provider = descriptor("https://demo.example/token");
        auth.store_api_key(&provider, "abc").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("plugin:@micro/demo:demo"), "{raw}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{mode:o}");
        }
    }

    /// A token endpoint that answers every request with `reply`, recording each body.
    async fn token_endpoint(
        reply: String,
    ) -> (String, std::sync::Arc<tokio::sync::Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://127.0.0.1:{}/token",
            listener.local_addr().unwrap().port()
        );
        let seen = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let recorded = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buffer = vec![0u8; 8192];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                recorded
                    .lock()
                    .await
                    .push(String::from_utf8_lossy(&buffer[..read]).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (url, seen)
    }

    #[tokio::test]
    async fn a_token_about_to_lapse_is_exchanged_and_kept() {
        let (auth, _directory) = auth();
        let (url, seen) = token_endpoint(
            json!({ "access_token": "fresh", "refresh_token": "r2", "expires_in": 3600 })
                .to_string(),
        )
        .await;
        let provider = descriptor(&url);
        auth.store
            .set(
                &provider.credential_key(),
                Credential::OAuth(OAuthCredential {
                    access_token: "old".into(),
                    refresh_token: "r1".into(),
                    expires: micro_auth::now_ms() + 1_000,
                    client_id: Some("cid".into()),
                }),
            )
            .unwrap();

        assert_eq!(auth.token_with(&provider, |_| None).await.unwrap(), "fresh");
        let request = seen.lock().await[0].clone();
        assert!(request.contains("grant_type=refresh_token"), "{request}");
        assert!(request.contains("refresh_token=r1"), "{request}");
        // The renewed token is now what is kept, and is not exchanged again.
        assert_eq!(auth.token_with(&provider, |_| None).await.unwrap(), "fresh");
        assert_eq!(seen.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn a_token_that_never_expires_is_used_as_it_is() {
        let (auth, _directory) = auth();
        let provider = descriptor("http://127.0.0.1:1/token");
        auth.store
            .set(
                &provider.credential_key(),
                Credential::OAuth(OAuthCredential {
                    access_token: "forever".into(),
                    refresh_token: String::new(),
                    expires: 0,
                    client_id: None,
                }),
            )
            .unwrap();
        assert_eq!(
            auth.token_with(&provider, |_| None).await.unwrap(),
            "forever"
        );
    }

    #[tokio::test]
    async fn a_device_code_that_is_authorized_becomes_a_credential() {
        let (auth, _directory) = auth();
        let (url, seen) = token_endpoint(
            json!({ "access_token": "device-token", "token_type": "bearer" }).to_string(),
        )
        .await;
        let provider = descriptor(&url);
        let pending = PendingDevice {
            verification_uri: "https://demo.example/activate".into(),
            user_code: "ABCD-1234".into(),
            expires_in_secs: 30,
            interval_secs: 1,
            device_code: "dc".into(),
            client_id: "cid".into(),
            token_url: url.clone(),
        };
        auth.complete_device(&provider, &pending).await.unwrap();
        let request = seen.lock().await[0].clone();
        assert!(request.contains("device_code=dc"), "{request}");
        assert!(
            request.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"),
            "{request}"
        );
        assert_eq!(
            auth.token_with(&provider, |_| None).await.unwrap(),
            "device-token"
        );
        assert_eq!(
            auth.status_with(&provider, |_| None).method.as_deref(),
            Some("oauth")
        );
    }

    #[tokio::test]
    async fn a_declined_device_code_is_reported() {
        let (auth, _directory) = auth();
        let (url, _) = token_endpoint(json!({ "error": "access_denied" }).to_string()).await;
        let provider = descriptor(&url);
        let pending = PendingDevice {
            verification_uri: "https://demo.example/activate".into(),
            user_code: "X".into(),
            expires_in_secs: 30,
            interval_secs: 1,
            device_code: "dc".into(),
            client_id: "cid".into(),
            token_url: url,
        };
        let error = auth.complete_device(&provider, &pending).await.unwrap_err();
        assert!(error.contains("declined"), "{error}");
    }
}
