//! The requests a plugin makes of micro beyond the extension host's original API: storage of its
//! own, HTTP through micro, sign-ins, and its settings.
//!
//! Each is answered here so every interface, terminal or desktop, answers them the same way.

use crate::extensions::Broker;
use micro_extensions::Capability;
use micro_plugin::Credentials;
use micro_plugin::EntityLink;
use micro_plugin::FetchRequest;
use micro_plugin::Fetcher;
use micro_plugin::HostPolicy;
use micro_plugin::LinkIndex;
use micro_plugin::MethodDescriptor;
use micro_plugin::PluginAuth;
use micro_plugin::PluginManifest;
use micro_plugin::PluginStores;
use micro_plugin::ProviderDescriptor;
use serde_json::json;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;

/// Where a request's answer is told to the person at the interface, such as a sign-in code.
pub type Notice<'a> = &'a (dyn Fn(String, Option<String>) + Send + Sync);

/// The services plugin requests are answered with.
pub struct Platform {
    stores: Option<PluginStores>,
    auth: Result<PluginAuth, String>,
    fetcher: Fetcher,
    links: Option<LinkIndex>,
    manifests: Mutex<HashMap<String, Option<Arc<PluginManifest>>>>,
}

impl Platform {
    /// The services every session in this process shares.
    pub fn shared() -> &'static Platform {
        static SHARED: OnceLock<Platform> = OnceLock::new();
        SHARED.get_or_init(|| Platform::new(PluginStores::in_data_dir(), PluginAuth::open()))
    }

    pub fn new(stores: Option<PluginStores>, auth: Result<PluginAuth, String>) -> Platform {
        // The links belong to the harness itself, so they live in a store of its own.
        let links = stores
            .as_ref()
            .and_then(|stores| stores.get("_harness").ok())
            .and_then(|store| LinkIndex::open(store).ok());
        Platform {
            stores,
            auth,
            fetcher: Fetcher::new(),
            links,
            manifests: Mutex::new(HashMap::new()),
        }
    }

    /// Which threads are linked to what.
    pub fn links(&self) -> Option<&LinkIndex> {
        self.links.as_ref()
    }

    /// The manifest of the package an extension file belongs to, if it has one.
    pub fn manifest(&self, extension: &str) -> Option<Arc<PluginManifest>> {
        let mut manifests = self
            .manifests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        manifests
            .entry(extension.to_string())
            .or_insert_with(|| PluginManifest::for_entry(Path::new(extension)).map(Arc::new))
            .clone()
    }

    /// What storage and credentials are kept under: the package name, or the file's name.
    pub fn plugin_name(&self, extension: &str) -> String {
        match self.manifest(extension) {
            Some(manifest) => manifest.name.clone(),
            None => format!(
                "file-{}",
                Path::new(extension)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
        }
    }

    #[allow(dead_code)]
    pub fn stores(&self) -> Option<&PluginStores> {
        self.stores.as_ref()
    }

    pub fn auth(&self) -> Result<&PluginAuth, String> {
        self.auth.as_ref().map_err(Clone::clone)
    }

    /// Answer a request, or say it is not one of these with `None`.
    pub async fn handle(
        &self,
        request: &str,
        payload: &Value,
        extension: Option<&str>,
        broker: &Broker,
        notice: Notice<'_>,
    ) -> Option<Value> {
        self.handle_with_backend(request, payload, extension, broker, notice, None)
            .await
    }

    /// Answer a request using an explicitly injected harness backend when provided.
    pub async fn handle_with_backend(
        &self,
        request: &str,
        payload: &Value,
        extension: Option<&str>,
        broker: &Broker,
        notice: Notice<'_>,
        harness_backend: Option<&Arc<dyn crate::harness::HarnessBackend>>,
    ) -> Option<Value> {
        let answer = match request {
            "storage_kv_get" | "storage_kv_set" | "storage_kv_delete" | "storage_kv_list"
            | "storage_sql_exec" | "storage_sql_query" => self.storage(request, payload, extension),
            "fetch" => self.fetch(payload, extension, broker).await,
            "auth_status" | "auth_sign_in" | "auth_sign_out" | "auth_set_key"
            | "auth_token_present" => {
                self.sign_in_request(request, payload, extension, broker, notice)
                    .await
            }
            "settings_get" | "settings_set" | "settings_list" => {
                self.settings(request, payload, extension)
            }
            "harness_call"
            | "harness_links_link"
            | "harness_links_unlink"
            | "harness_links_for_session"
            | "harness_links_for_entity"
            | "harness_links_list_by_kind" => {
                self.harness(request, payload, extension, broker, harness_backend)
                    .await
            }
            _ => return None,
        };
        Some(match answer {
            Ok(value) => value,
            Err(error) => json!({ "error": error }),
        })
    }

    async fn harness(
        &self,
        request: &str,
        payload: &Value,
        extension: Option<&str>,
        broker: &Broker,
        harness_backend: Option<&Arc<dyn crate::harness::HarnessBackend>>,
    ) -> Result<Value, String> {
        let method = payload
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (needs, name) = match request {
            "harness_links_link" | "harness_links_unlink" => (Capability::HarnessControl, request),
            "harness_call" if crate::harness::CONTROL_METHODS.contains(&method) => {
                (Capability::HarnessControl, method)
            }
            "harness_call" if crate::harness::READ_METHODS.contains(&method) => {
                (Capability::HarnessRead, method)
            }
            "harness_call" => return Err(format!("micro has no harness method `{method}`")),
            _ => (Capability::HarnessRead, request),
        };
        if !broker.allows(extension, needs, name) {
            return Err(broker.refusal(extension, needs));
        }
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(Value::as_str)
                .ok_or(format!("`{key}` is missing"))
        };
        let links = || {
            self.links()
                .ok_or_else(|| "micro has no data directory to keep links in".to_string())
        };
        let listed = |found: Vec<EntityLink>| json!({ "links": found.iter().map(EntityLink::to_json).collect::<Vec<_>>() });
        match request {
            "harness_call" => {
                let caller = crate::harness::Caller {
                    extension: extension.map(str::to_string),
                    plugin: extension
                        .map(|path| self.plugin_name(path))
                        .unwrap_or_default(),
                };
                let args = payload.get("args").cloned().unwrap_or(Value::Null);
                let value = crate::harness::resolve_backend(harness_backend)
                    .call(method, &args, &caller)
                    .await?;
                Ok(json!({ "value": value }))
            }
            "harness_links_link" => {
                let session = text("sessionId")?;
                let entity = payload.get("entity").ok_or("`entity` is missing")?;
                let mut project = entity
                    .get("projectRoot")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if project.is_none() {
                    let thread = crate::harness::resolve_backend(harness_backend)
                        .call(
                            "threads.get",
                            &json!({ "sessionId": session }),
                            &Default::default(),
                        )
                        .await
                        .unwrap_or(Value::Null);
                    project = thread
                        .get("projectRoot")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
                let link = EntityLink::from_json(session, project.as_deref(), entity)?;
                Ok(json!({ "link": links()?.link(link)?.to_json() }))
            }
            "harness_links_unlink" => Ok(json!({
                "removed": links()?.unlink(text("sessionId")?, text("kind")?, text("key")?)?
            })),
            "harness_links_for_session" => Ok(listed(links()?.for_session(text("sessionId")?)?)),
            "harness_links_for_entity" => {
                Ok(listed(links()?.for_entity(text("kind")?, text("key")?)?))
            }
            "harness_links_list_by_kind" => Ok(listed(links()?.list_by_kind(
                text("kind")?,
                payload.get("projectRoot").and_then(Value::as_str),
            )?)),
            other => Err(format!("micro cannot answer `{other}`")),
        }
    }

    fn store_for(&self, extension: Option<&str>) -> Result<Arc<micro_plugin::PluginStore>, String> {
        let extension =
            extension.ok_or_else(|| "storage needs to know which plugin asked".to_string())?;
        self.stores
            .as_ref()
            .ok_or_else(|| "micro has no data directory to keep plugin storage in".to_string())?
            .get(&self.plugin_name(extension))
    }

    fn storage(
        &self,
        request: &str,
        payload: &Value,
        extension: Option<&str>,
    ) -> Result<Value, String> {
        let store = self.store_for(extension)?;
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("`{key}` is missing"))
        };
        let scope = || -> Result<&str, String> {
            let scope = payload
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("global");
            valid_scope(scope)?;
            Ok(scope)
        };
        let params = || -> Vec<Value> {
            payload
                .get("params")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        match request {
            "storage_kv_get" => Ok(json!({ "value": store.kv_get(scope()?, text("key")?)? })),
            "storage_kv_set" => {
                store.kv_set(
                    scope()?,
                    text("key")?,
                    payload.get("value").unwrap_or(&Value::Null),
                )?;
                Ok(json!({ "ok": true }))
            }
            "storage_kv_delete" => {
                Ok(json!({ "deleted": store.kv_delete(scope()?, text("key")?)? }))
            }
            "storage_kv_list" => {
                let prefix = payload.get("prefix").and_then(Value::as_str).unwrap_or("");
                let entries: Vec<Value> = store
                    .kv_list(scope()?, prefix)?
                    .into_iter()
                    .map(|(key, value)| json!({ "key": key, "value": value }))
                    .collect();
                Ok(json!({ "entries": entries }))
            }
            "storage_sql_exec" => {
                let changes = store.sql_exec(text("sql")?, &params())?;
                Ok(json!({
                    "changes": changes.changes,
                    "lastInsertRowid": changes.last_insert_rowid,
                }))
            }
            "storage_sql_query" => Ok(json!({ "rows": store.sql_query(text("sql")?, &params())? })),
            other => Err(format!("micro cannot answer `{other}`")),
        }
    }

    async fn fetch(
        &self,
        payload: &Value,
        extension: Option<&str>,
        broker: &Broker,
    ) -> Result<Value, String> {
        let request: FetchRequest = serde_json::from_value(payload.clone())
            .map_err(|error| format!("that is not a fetch request: {error}"))?;
        let hosts = broker.grants.scoped(extension, "network");
        let providers = broker.grants.scoped(extension, "auth");
        let host = url::Url::parse(&request.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .unwrap_or_default();
        let policy = HostPolicy::new(hosts);
        let credentials = PluginCredentials {
            platform: self,
            extension,
        };
        let outcome = self
            .fetcher
            .fetch(&request, &policy, &providers, &credentials)
            .await;
        broker.record(
            extension,
            "network",
            &host,
            outcome.is_ok(),
            Some(json!({
                "method": request.method.as_deref().unwrap_or("GET"),
                "status": outcome.as_ref().ok().map(|reply| reply.status),
                "authenticated": request.auth.is_some(),
            })),
        );
        outcome.map(|reply| reply.to_json())
    }

    fn provider_for(
        &self,
        payload: &Value,
        extension: Option<&str>,
        broker: &Broker,
    ) -> Result<(Arc<PluginManifest>, ProviderDescriptor), String> {
        let extension =
            extension.ok_or_else(|| "sign-in needs to know which plugin asked".to_string())?;
        let name = payload
            .get("provider")
            .and_then(Value::as_str)
            .ok_or_else(|| "`provider` is missing".to_string())?;
        if !broker
            .grants
            .scoped(Some(extension), "auth")
            .iter()
            .any(|granted| granted == name)
        {
            broker.record(Some(extension), "auth", name, false, None);
            return Err(format!("capability 'auth:{name}' not granted"));
        }
        let manifest = self
            .manifest(extension)
            .ok_or_else(|| "this plugin has no package.json to declare providers in".to_string())?;
        let provider = manifest
            .provider(name)
            .cloned()
            .ok_or_else(|| format!("this plugin declares no provider `{name}`"))?;
        Ok((manifest, provider))
    }

    async fn sign_in_request(
        &self,
        request: &str,
        payload: &Value,
        extension: Option<&str>,
        broker: &Broker,
        notice: Notice<'_>,
    ) -> Result<Value, String> {
        let (_, provider) = self.provider_for(payload, extension, broker)?;
        let auth = self.auth()?;
        match request {
            "auth_status" | "auth_token_present" => Ok(auth.status(&provider).to_json()),
            "auth_sign_out" => {
                auth.logout(&provider)?;
                broker.record(
                    extension,
                    "auth",
                    &provider.id,
                    true,
                    Some(json!({ "action": "sign_out" })),
                );
                Ok(json!({ "connected": false }))
            }
            "auth_set_key" => {
                let key = payload.get("key").and_then(Value::as_str).unwrap_or("");
                auth.store_api_key(&provider, key)?;
                broker.record(
                    extension,
                    "auth",
                    &provider.id,
                    true,
                    Some(json!({ "action": "set_key" })),
                );
                Ok(auth.status(&provider).to_json())
            }
            "auth_sign_in" => {
                let method = payload.get("method").and_then(Value::as_str);
                self.sign_in(&provider, method, notice).await?;
                broker.record(
                    extension,
                    "auth",
                    &provider.id,
                    true,
                    Some(json!({ "action": "sign_in" })),
                );
                Ok(auth.status(&provider).to_json())
            }
            other => Err(format!("micro cannot answer `{other}`")),
        }
    }

    /// Run a provider's sign-in start to finish, telling the person where to go as it goes.
    ///
    /// An API key cannot be asked for here, so a provider that offers only a key answers with what
    /// to do instead.
    pub async fn sign_in(
        &self,
        provider: &ProviderDescriptor,
        method: Option<&str>,
        notice: Notice<'_>,
    ) -> Result<(), String> {
        let auth = self.auth()?;
        let chosen = provider
            .methods
            .iter()
            .find(|candidate| match method {
                Some(id) => candidate.id() == id,
                None => !matches!(candidate, MethodDescriptor::ApiKey { .. }),
            })
            .ok_or_else(|| match method {
                Some(id) => format!("{} has no sign-in `{id}`", provider.name),
                None => format!(
                    "{} signs in with an API key; add one in Settings → Integrations",
                    provider.name
                ),
            })?;
        match chosen {
            MethodDescriptor::ApiKey { .. } => Err(format!(
                "{} signs in with an API key; add one in Settings → Integrations",
                provider.name
            )),
            MethodDescriptor::OAuthDevice { .. } => {
                let pending = auth.begin_device(chosen).await?;
                notice(
                    format!("Sign in to {}", provider.name),
                    Some(format!(
                        "Open {} and enter the code {}",
                        pending.verification_uri, pending.user_code
                    )),
                );
                micro_auth::oauth::open_browser(&pending.verification_uri);
                auth.complete_device(provider, &pending).await
            }
            MethodDescriptor::OAuthPkce { .. } => {
                let pending = auth.begin_browser(provider, chosen).await?;
                notice(
                    format!("Sign in to {}", provider.name),
                    Some(format!("Continue in your browser: {}", pending.url)),
                );
                micro_auth::oauth::open_browser(&pending.url);
                auth.complete_browser(provider, &pending).await
            }
        }
    }

    fn settings(
        &self,
        request: &str,
        payload: &Value,
        extension: Option<&str>,
    ) -> Result<Value, String> {
        let extension =
            extension.ok_or_else(|| "settings need to know which plugin asked".to_string())?;
        let manifest = self.manifest(extension);
        let definitions = manifest
            .as_ref()
            .map(|manifest| manifest.settings.as_slice())
            .unwrap_or(&[]);
        let store = self.store_for(Some(extension))?;
        let definition = |key: &str| definitions.iter().find(|definition| definition.key == key);
        let current = |key: &str| -> Result<Value, String> {
            Ok(store
                .kv_get("settings", key)?
                .or_else(|| definition(key).and_then(|definition| definition.default.clone()))
                .unwrap_or(Value::Null))
        };
        match request {
            "settings_get" => {
                let key = payload
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or("`key` is missing")?;
                definition(key)
                    .ok_or_else(|| format!("this plugin declares no setting `{key}`"))?;
                Ok(json!({ "value": current(key)? }))
            }
            "settings_set" => {
                let key = payload
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or("`key` is missing")?;
                let definition = definition(key)
                    .ok_or_else(|| format!("this plugin declares no setting `{key}`"))?;
                let value = payload.get("value").cloned().unwrap_or(Value::Null);
                let fits = match definition.kind.as_str() {
                    "boolean" => value.is_boolean(),
                    "number" => value.is_number(),
                    "select" => value.as_str().is_some_and(|chosen| {
                        definition
                            .options
                            .iter()
                            .any(|option| option.value == chosen)
                    }),
                    _ => value.is_string(),
                };
                if !fits {
                    return Err(format!("that is not a valid value for `{key}`"));
                }
                store.kv_set("settings", key, &value)?;
                Ok(json!({ "value": value }))
            }
            "settings_list" => {
                let mut listed = Vec::new();
                for definition in definitions {
                    listed.push(json!({
                        "key": definition.key,
                        "type": definition.kind,
                        "label": definition.label,
                        "value": current(&definition.key)?,
                        "default": definition.default,
                    }));
                }
                Ok(json!({ "settings": listed }))
            }
            other => Err(format!("micro cannot answer `{other}`")),
        }
    }
}

/// Scopes a plugin may keep data under: everywhere, or one project or session.
fn valid_scope(scope: &str) -> Result<(), String> {
    match scope {
        "global" => Ok(()),
        scope if scope.starts_with("project:") || scope.starts_with("session:") => Ok(()),
        // Plugin settings are reached through their own requests.
        _ => Err(format!(
            "`{scope}` is not a storage scope; use global, project:<root> or session:<id>"
        )),
    }
}

struct PluginCredentials<'a> {
    platform: &'a Platform,
    extension: Option<&'a str>,
}

impl Credentials for PluginCredentials<'_> {
    fn bearer(&self, provider: &str) -> micro_plugin::fetch::BoxFuture<'_, Result<String, String>> {
        let provider = provider.to_string();
        Box::pin(async move {
            let extension = self
                .extension
                .ok_or("a credential needs to know which plugin asked")?;
            let manifest = self
                .platform
                .manifest(extension)
                .ok_or("this plugin has no package.json to declare providers in")?;
            let descriptor = manifest
                .provider(&provider)
                .ok_or_else(|| format!("this plugin declares no provider `{provider}`"))?;
            self.platform.auth()?.token(descriptor).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use micro_extensions::Capability;
    use micro_extensions::Grant;
    use micro_extensions::Grants;
    use std::collections::BTreeSet;
    use tokio::io::AsyncReadExt;
    use tokio::io::AsyncWriteExt;

    struct Fixture {
        platform: Platform,
        directory: tempfile::TempDir,
        entry: String,
    }

    fn setup(capabilities: &[&str], scopes: &[&str]) -> (Fixture, Broker) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("pkg");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("package.json"),
            r#"{ "name": "@micro/demo", "version": "1.0.0", "micro": {
                "capabilities": [],
                "settings": [
                    { "key": "filter", "type": "select", "default": "open",
                      "options": [{ "value": "open" }, { "value": "closed" }] },
                    { "key": "auto", "type": "boolean", "default": true }
                ],
                "authProviders": { "demo": { "name": "Demo", "methods": [
                    { "type": "api_key", "env": ["MICRO_DEMO_TEST_TOKEN"] }
                ] } }
            } }"#,
        )
        .unwrap();
        let entry = root.join("index.ts").display().to_string();
        let platform = Platform::new(
            Some(PluginStores::new(directory.path().join("stores"))),
            PluginAuth::open_at(directory.path().join("plugin-auth.json")),
        );
        let allowed: BTreeSet<Capability> = capabilities
            .iter()
            .filter_map(|name| Capability::parse(name))
            .collect();
        let broker = Broker {
            grants: Arc::new(Grants::new(vec![Grant {
                path: entry.clone(),
                name: "demo".into(),
                declared: true,
                allowed,
                scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            }])),
            crossings: None,
        };
        (
            Fixture {
                platform,
                directory,
                entry,
            },
            broker,
        )
    }

    async fn ask(fixture: &Fixture, broker: &Broker, request: &str, payload: Value) -> Value {
        fixture
            .platform
            .handle(request, &payload, Some(&fixture.entry), broker, &|_, _| {})
            .await
            .expect("a platform request")
    }

    #[tokio::test]
    async fn other_requests_are_not_the_platforms() {
        let (fixture, broker) = setup(&[], &[]);
        assert!(fixture
            .platform
            .handle(
                "exec",
                &json!({}),
                Some(&fixture.entry),
                &broker,
                &|_, _| {}
            )
            .await
            .is_none());
    }

    #[tokio::test]
    async fn storage_round_trips_through_requests_and_is_kept_per_plugin() {
        let (fixture, broker) = setup(&["storage"], &[]);
        let set = ask(
            &fixture,
            &broker,
            "storage_kv_set",
            json!({ "key": "a", "value": { "n": 1 } }),
        )
        .await;
        assert_eq!(set["ok"], true);
        let got = ask(&fixture, &broker, "storage_kv_get", json!({ "key": "a" })).await;
        assert_eq!(got["value"], json!({ "n": 1 }));
        let other_scope = ask(
            &fixture,
            &broker,
            "storage_kv_get",
            json!({ "key": "a", "scope": "project:/x" }),
        )
        .await;
        assert_eq!(other_scope["value"], Value::Null);
        let listed = ask(
            &fixture,
            &broker,
            "storage_kv_list",
            json!({ "prefix": "" }),
        )
        .await;
        assert_eq!(listed["entries"][0]["key"], "a");

        let created = ask(
            &fixture,
            &broker,
            "storage_sql_exec",
            json!({ "sql": "CREATE TABLE t (x INTEGER)" }),
        )
        .await;
        assert!(created.get("error").is_none(), "{created}");
        ask(
            &fixture,
            &broker,
            "storage_sql_exec",
            json!({ "sql": "INSERT INTO t VALUES (?1)", "params": [5] }),
        )
        .await;
        let rows = ask(
            &fixture,
            &broker,
            "storage_sql_query",
            json!({ "sql": "SELECT x FROM t" }),
        )
        .await;
        assert_eq!(rows["rows"], json!([{ "x": 5 }]));
        assert!(fixture
            .directory
            .path()
            .join("stores/micro-demo/store.db")
            .exists());

        let bad = ask(
            &fixture,
            &broker,
            "storage_kv_get",
            json!({ "key": "a", "scope": "settings" }),
        )
        .await;
        assert!(
            bad["error"]
                .as_str()
                .unwrap()
                .contains("not a storage scope"),
            "{bad}"
        );
    }

    #[tokio::test]
    async fn fetch_is_limited_to_the_hosts_the_manifest_named() {
        let (fixture, broker) = setup(&[], &["network:api.example.com"]);
        let refused = ask(
            &fixture,
            &broker,
            "fetch",
            json!({ "url": "https://evil.example/x" }),
        )
        .await;
        assert!(
            refused["error"]
                .as_str()
                .unwrap()
                .contains("network:evil.example"),
            "{refused}"
        );

        let (fixture, broker) = fixture_none();
        let nothing = ask(
            &fixture,
            &broker,
            "fetch",
            json!({ "url": "https://api.example.com/x" }),
        )
        .await;
        assert!(nothing["error"].is_string(), "{nothing}");
    }

    fn fixture_none() -> (Fixture, Broker) {
        setup(&[], &[])
    }

    #[tokio::test]
    async fn fetch_reaches_an_allowed_host_with_the_providers_credential() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(tokio::sync::Mutex::new(String::new()));
        let recorded = Arc::clone(&seen);
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0u8; 4096];
            let read = stream.read(&mut buffer).await.unwrap_or(0);
            *recorded.lock().await = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi")
                .await;
        });
        let (fixture, broker) = setup(&[], &["network:127.0.0.1", "auth:demo"]);
        ask(
            &fixture,
            &broker,
            "auth_set_key",
            json!({ "provider": "demo", "key": "sekrit" }),
        )
        .await;
        let reply = ask(
            &fixture,
            &broker,
            "fetch",
            json!({ "url": format!("http://127.0.0.1:{port}/ping"), "auth": "demo" }),
        )
        .await;
        assert_eq!(reply["status"], 200, "{reply}");
        assert_eq!(reply["body"], "hi");
        assert!(seen
            .lock()
            .await
            .to_ascii_lowercase()
            .contains("authorization: bearer sekrit"));
    }

    #[tokio::test]
    async fn sign_in_requests_need_the_provider_scope_and_a_declared_provider() {
        let (fixture, broker) = setup(&[], &[]);
        let denied = ask(
            &fixture,
            &broker,
            "auth_status",
            json!({ "provider": "demo" }),
        )
        .await;
        assert!(
            denied["error"].as_str().unwrap().contains("auth:demo"),
            "{denied}"
        );

        let (fixture, broker) = setup(&[], &["auth:demo", "auth:ghost"]);
        let status = ask(
            &fixture,
            &broker,
            "auth_status",
            json!({ "provider": "demo" }),
        )
        .await;
        assert_eq!(status["connected"], false, "{status}");
        let ghost = ask(
            &fixture,
            &broker,
            "auth_status",
            json!({ "provider": "ghost" }),
        )
        .await;
        assert!(
            ghost["error"]
                .as_str()
                .unwrap()
                .contains("declares no provider"),
            "{ghost}"
        );

        let stored = ask(
            &fixture,
            &broker,
            "auth_set_key",
            json!({ "provider": "demo", "key": "k" }),
        )
        .await;
        assert_eq!(stored["connected"], true);
        let out = ask(
            &fixture,
            &broker,
            "auth_sign_out",
            json!({ "provider": "demo" }),
        )
        .await;
        assert_eq!(out["connected"], false);

        let key_only = ask(
            &fixture,
            &broker,
            "auth_sign_in",
            json!({ "provider": "demo" }),
        )
        .await;
        assert!(
            key_only["error"].as_str().unwrap().contains("API key"),
            "{key_only}"
        );
    }

    #[tokio::test]
    async fn links_are_made_and_found_from_both_ends_with_the_right_capability() {
        let (fixture, broker) = setup(&["harness_read"], &[]);
        let denied = ask(
            &fixture,
            &broker,
            "harness_links_link",
            json!({ "sessionId": "s1", "entity": { "kind": "issue", "key": "k" } }),
        )
        .await;
        assert!(
            denied["error"]
                .as_str()
                .unwrap()
                .contains("harness_control"),
            "{denied}"
        );

        let (fixture, broker) = setup(&["harness_read", "harness_control"], &[]);
        let linked = ask(
            &fixture,
            &broker,
            "harness_links_link",
            json!({ "sessionId": "s1", "entity": {
                "kind": "issue", "key": "github:acme/app#42", "displayKey": "#42",
                "title": "Fix", "projectRoot": "/work/app" } }),
        )
        .await;
        assert_eq!(linked["link"]["displayKey"], "#42", "{linked}");

        let of_session = ask(
            &fixture,
            &broker,
            "harness_links_for_session",
            json!({ "sessionId": "s1" }),
        )
        .await;
        assert_eq!(of_session["links"][0]["key"], "github:acme/app#42");
        let of_entity = ask(
            &fixture,
            &broker,
            "harness_links_for_entity",
            json!({ "kind": "issue", "key": "github:acme/app#42" }),
        )
        .await;
        assert_eq!(of_entity["links"][0]["sessionId"], "s1");
        let by_kind = ask(
            &fixture,
            &broker,
            "harness_links_list_by_kind",
            json!({ "kind": "issue", "projectRoot": "/work/app" }),
        )
        .await;
        assert_eq!(by_kind["links"].as_array().unwrap().len(), 1);

        let removed = ask(
            &fixture,
            &broker,
            "harness_links_unlink",
            json!({ "sessionId": "s1", "kind": "issue", "key": "github:acme/app#42" }),
        )
        .await;
        assert_eq!(removed["removed"], true);
    }

    #[tokio::test]
    async fn harness_calls_are_sorted_into_reading_and_acting() {
        let (fixture, broker) = setup(&["harness_read"], &[]);
        let read = ask(
            &fixture,
            &broker,
            "harness_call",
            json!({ "method": "projects.get_scope" }),
        )
        .await;
        assert_eq!(read["value"], json!([]), "{read}");
        let acting = ask(
            &fixture,
            &broker,
            "harness_call",
            json!({ "method": "threads.create", "args": {} }),
        )
        .await;
        assert!(
            acting["error"]
                .as_str()
                .unwrap()
                .contains("harness_control"),
            "{acting}"
        );
        let unknown = ask(
            &fixture,
            &broker,
            "harness_call",
            json!({ "method": "threads.teleport" }),
        )
        .await;
        assert!(
            unknown["error"]
                .as_str()
                .unwrap()
                .contains("no harness method"),
            "{unknown}"
        );
    }

    #[tokio::test]
    async fn settings_read_their_defaults_and_validate_what_is_set() {
        let (fixture, broker) = setup(&[], &[]);
        let got = ask(
            &fixture,
            &broker,
            "settings_get",
            json!({ "key": "filter" }),
        )
        .await;
        assert_eq!(got["value"], "open");
        let set = ask(
            &fixture,
            &broker,
            "settings_set",
            json!({ "key": "filter", "value": "closed" }),
        )
        .await;
        assert_eq!(set["value"], "closed");
        let again = ask(
            &fixture,
            &broker,
            "settings_get",
            json!({ "key": "filter" }),
        )
        .await;
        assert_eq!(again["value"], "closed");

        let bad = ask(
            &fixture,
            &broker,
            "settings_set",
            json!({ "key": "filter", "value": "nope" }),
        )
        .await;
        assert!(bad["error"].is_string());
        let wrong_type = ask(
            &fixture,
            &broker,
            "settings_set",
            json!({ "key": "auto", "value": "yes" }),
        )
        .await;
        assert!(wrong_type["error"].is_string());
        let unknown = ask(&fixture, &broker, "settings_get", json!({ "key": "ghost" })).await;
        assert!(unknown["error"].is_string());

        let listed = ask(&fixture, &broker, "settings_list", json!({})).await;
        assert_eq!(listed["settings"].as_array().unwrap().len(), 2);
        assert_eq!(listed["settings"][0]["value"], "closed");
        assert_eq!(listed["settings"][1]["value"], true);
    }
}
