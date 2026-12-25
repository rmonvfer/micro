//! What a plugin package says about itself in `package.json`, under `micro`.

use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use std::path::PathBuf;

/// How far above an entry file to look for its `package.json`.
const MANIFEST_SEARCH_DEPTH: usize = 3;

/// A package's plugin manifest.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginManifest {
    /// The package name, or the file stem of a loose file.
    pub name: String,
    pub version: String,
    /// The directory the manifest lives in.
    pub root: PathBuf,
    /// The capability names the package declares, scoped ones (`network:host`) included.
    pub capabilities: Vec<String>,
    pub settings: Vec<SettingDefinition>,
    pub auth_providers: Vec<ProviderDescriptor>,
    pub contributes: Contributes,
}

impl PluginManifest {
    /// The manifest of the package that holds `entry`, found by walking up from the file.
    pub fn for_entry(entry: &Path) -> Option<PluginManifest> {
        let mut directory = entry.parent()?;
        for _ in 0..MANIFEST_SEARCH_DEPTH {
            if let Some(manifest) = PluginManifest::read(directory) {
                return Some(manifest);
            }
            directory = directory.parent()?;
        }
        None
    }

    /// The manifest in one directory, when its `package.json` has a `micro` section.
    pub fn read(directory: &Path) -> Option<PluginManifest> {
        let package = read_package_json(directory)?;
        PluginManifest::from_package(directory, &package)
    }

    /// The manifest a parsed `package.json` describes.
    pub fn from_package(directory: &Path, package: &Value) -> Option<PluginManifest> {
        let section = package.get("micro").filter(|section| section.is_object())?;
        let name = package
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())?
            .to_string();
        let version = package
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.0.0")
            .to_string();

        let capabilities = strings(section.get("capabilities"));
        let settings = section
            .get("settings")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(SettingDefinition::parse).collect())
            .unwrap_or_default();
        let auth_providers = section
            .get("authProviders")
            .and_then(Value::as_object)
            .map(|providers| {
                providers
                    .iter()
                    .filter_map(|(id, value)| ProviderDescriptor::parse(&name, id, value))
                    .collect()
            })
            .unwrap_or_default();
        let contributes = section
            .get("contributes")
            .map(Contributes::parse)
            .unwrap_or_default();

        Some(PluginManifest {
            name,
            version,
            root: directory.to_path_buf(),
            capabilities,
            settings,
            auth_providers,
            contributes,
        })
    }

    pub fn provider(&self, id: &str) -> Option<&ProviderDescriptor> {
        self.auth_providers
            .iter()
            .find(|provider| provider.id == id)
    }

    /// The names after `prefix:` in the declared capabilities, such as every `network:` host.
    pub fn scopes(&self, prefix: &str) -> Vec<String> {
        scopes_of(&self.capabilities, prefix)
    }
}

/// Read and parse `directory/package.json` when present and valid JSON.
pub(crate) fn read_package_json(directory: &Path) -> Option<Value> {
    let raw = std::fs::read_to_string(directory.join("package.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Capabilities declared in the nearest enclosing `package.json` (`micro` or legacy `pi` section).
pub(crate) fn declared_capabilities(entry: &Path) -> Option<Vec<String>> {
    let mut directory = entry.parent()?;
    for _ in 0..MANIFEST_SEARCH_DEPTH {
        if let Some(package) = read_package_json(directory) {
            for section in ["micro", "pi"] {
                let Some(listed) = package
                    .get(section)
                    .and_then(|section| section.get("capabilities"))
                    .and_then(Value::as_array)
                else {
                    continue;
                };
                return Some(
                    listed
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                );
            }
        }
        directory = directory.parent()?;
    }
    None
}

/// The values of every `prefix:value` name in a capability list.
pub fn scopes_of(names: &[String], prefix: &str) -> Vec<String> {
    let lead = format!("{prefix}:");
    names
        .iter()
        .filter_map(|name| name.trim().strip_prefix(&lead))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// A setting a plugin offers in Settings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingDefinition {
    pub key: String,
    /// `boolean`, `string`, `number` or `select`.
    pub kind: String,
    pub label: String,
    pub default: Option<Value>,
    pub options: Vec<SettingOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingOption {
    pub value: String,
    pub label: String,
}

impl SettingDefinition {
    fn parse(value: &Value) -> Option<SettingDefinition> {
        let key = text(value, "key")?;
        let kind = text(value, "type").unwrap_or_else(|| "string".to_string());
        if !matches!(kind.as_str(), "boolean" | "string" | "number" | "select") {
            return None;
        }
        let options = value
            .get("options")
            .and_then(Value::as_array)
            .map(|options| {
                options
                    .iter()
                    .filter_map(|option| {
                        let value = text(option, "value")?;
                        let label = text(option, "label").unwrap_or_else(|| value.clone());
                        Some(SettingOption { value, label })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(SettingDefinition {
            label: text(value, "label").unwrap_or_else(|| key.clone()),
            key,
            kind,
            default: value.get("default").cloned(),
            options,
        })
    }
}

/// One service a plugin signs in to, and the ways of doing it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderDescriptor {
    /// The package that declared it.
    pub plugin: String,
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub methods: Vec<MethodDescriptor>,
}

/// One way of signing in.
#[derive(Debug, Clone, PartialEq)]
pub enum MethodDescriptor {
    ApiKey {
        label: String,
        env: Vec<String>,
    },
    OAuthDevice {
        client_id: String,
        device_authorization_url: String,
        token_url: String,
        scopes: Vec<String>,
    },
    OAuthPkce {
        client_id: String,
        authorization_url: String,
        token_url: String,
        scopes: Vec<String>,
    },
}

impl MethodDescriptor {
    /// The id a login option is chosen by.
    pub fn id(&self) -> &'static str {
        match self {
            MethodDescriptor::ApiKey { .. } => "api_key",
            MethodDescriptor::OAuthDevice { .. } => "oauth_device",
            MethodDescriptor::OAuthPkce { .. } => "oauth_pkce",
        }
    }

    pub fn label(&self) -> String {
        match self {
            MethodDescriptor::ApiKey { label, .. } => label.clone(),
            MethodDescriptor::OAuthDevice { .. } => "Sign in with a device code".to_string(),
            MethodDescriptor::OAuthPkce { .. } => "Sign in with your browser".to_string(),
        }
    }

    /// The URL a token is asked of, for the sign-ins that have one.
    pub fn token_url(&self) -> Option<&str> {
        match self {
            MethodDescriptor::ApiKey { .. } => None,
            MethodDescriptor::OAuthDevice { token_url, .. }
            | MethodDescriptor::OAuthPkce { token_url, .. } => Some(token_url),
        }
    }

    pub fn client_id(&self) -> Option<&str> {
        match self {
            MethodDescriptor::ApiKey { .. } => None,
            MethodDescriptor::OAuthDevice { client_id, .. }
            | MethodDescriptor::OAuthPkce { client_id, .. } => Some(client_id),
        }
    }
}

impl ProviderDescriptor {
    fn parse(plugin: &str, id: &str, value: &Value) -> Option<ProviderDescriptor> {
        if id.is_empty() || id.contains(':') {
            return None;
        }
        let methods: Vec<MethodDescriptor> = value
            .get("methods")
            .and_then(Value::as_array)?
            .iter()
            .filter_map(|method| {
                let kind = text(method, "type")?;
                match kind.as_str() {
                    "api_key" => Some(MethodDescriptor::ApiKey {
                        label: text(method, "label").unwrap_or_else(|| "API key".to_string()),
                        env: strings(method.get("env")),
                    }),
                    "oauth_device" => Some(MethodDescriptor::OAuthDevice {
                        client_id: text(method, "clientId")?,
                        device_authorization_url: https_only(text(
                            method,
                            "deviceAuthorizationUrl",
                        )?)?,
                        token_url: https_only(text(method, "tokenUrl")?)?,
                        scopes: strings(method.get("scopes")),
                    }),
                    "oauth_pkce" => Some(MethodDescriptor::OAuthPkce {
                        client_id: text(method, "clientId")?,
                        authorization_url: https_only(text(method, "authorizationUrl")?)?,
                        token_url: https_only(text(method, "tokenUrl")?)?,
                        scopes: strings(method.get("scopes")),
                    }),
                    _ => None,
                }
            })
            .collect();
        if methods.is_empty() {
            return None;
        }
        Some(ProviderDescriptor {
            plugin: plugin.to_string(),
            id: id.to_string(),
            name: text(value, "name").unwrap_or_else(|| id.to_string()),
            icon: text(value, "icon"),
            methods,
        })
    }

    /// The key a credential for this provider is stored under.
    pub fn credential_key(&self) -> String {
        format!("plugin:{}:{}", self.plugin, self.id)
    }

    /// Every environment variable an API key may come from.
    pub fn env_names(&self) -> Vec<String> {
        self.methods
            .iter()
            .flat_map(|method| match method {
                MethodDescriptor::ApiKey { env, .. } => env.clone(),
                _ => Vec::new(),
            })
            .collect()
    }
}

/// An endpoint a plugin names must be reached over https, so a manifest cannot send a login
/// somewhere in the clear.
fn https_only(url: String) -> Option<String> {
    let parsed = url::Url::parse(&url).ok()?;
    (parsed.scheme() == "https").then_some(url)
}

/// What a plugin adds to the desktop app, declared so it can appear before any plugin code runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contributes {
    pub pages: Vec<PageContribution>,
    pub surfaces: Vec<SurfaceContribution>,
    pub thread_details: Vec<ThreadDetailsContribution>,
    pub mentions: Vec<MentionContribution>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageContribution {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub shortcut: Option<String>,
    /// Whether the page gets an icon button in the sidebar footer.
    pub footer: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceContribution {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// Whether the surface is offered by the panel's launcher.
    pub launcher: bool,
    pub shortcut: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadDetailsContribution {
    pub id: String,
    pub label: String,
    pub default_visible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MentionContribution {
    pub id: String,
    pub trigger: String,
    pub description: String,
}

impl Contributes {
    fn parse(value: &Value) -> Contributes {
        let list = |key: &str| -> Vec<&Value> {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|items| items.iter().collect())
                .unwrap_or_default()
        };
        let flag = |item: &Value, key: &str, default: bool| {
            item.get(key).and_then(Value::as_bool).unwrap_or(default)
        };
        Contributes {
            pages: list("pages")
                .into_iter()
                .filter_map(|item| {
                    let id = text(item, "id")?;
                    Some(PageContribution {
                        title: text(item, "title").unwrap_or_else(|| id.clone()),
                        icon: text(item, "icon").unwrap_or_else(|| "puzzle".to_string()),
                        shortcut: text(item, "shortcut"),
                        footer: flag(item, "footer", false),
                        id,
                    })
                })
                .collect(),
            surfaces: list("surfaces")
                .into_iter()
                .filter_map(|item| {
                    let id = text(item, "id")?;
                    Some(SurfaceContribution {
                        title: text(item, "title").unwrap_or_else(|| id.clone()),
                        icon: text(item, "icon").unwrap_or_else(|| "puzzle".to_string()),
                        launcher: flag(item, "launcher", false),
                        shortcut: text(item, "shortcut"),
                        id,
                    })
                })
                .collect(),
            thread_details: list("threadDetails")
                .into_iter()
                .filter_map(|item| {
                    let id = text(item, "id")?;
                    Some(ThreadDetailsContribution {
                        label: text(item, "label").unwrap_or_else(|| id.clone()),
                        default_visible: flag(item, "defaultVisible", true),
                        id,
                    })
                })
                .collect(),
            mentions: list("mentions")
                .into_iter()
                .filter_map(|item| {
                    let id = text(item, "id")?;
                    Some(MentionContribution {
                        trigger: text(item, "trigger")?,
                        description: text(item, "description").unwrap_or_default(),
                        id,
                    })
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest() -> PluginManifest {
        PluginManifest::from_package(
            Path::new("/plugins/issues"),
            &json!({
                "name": "@micro/github-issues",
                "version": "0.1.0",
                "micro": {
                    "capabilities": ["tools", "network:api.github.com", "auth:github"],
                    "authProviders": {
                        "github": {
                            "name": "GitHub",
                            "icon": "github",
                            "methods": [
                                {
                                    "type": "oauth_device",
                                    "clientId": "Iv1.example",
                                    "deviceAuthorizationUrl": "https://github.com/login/device/code",
                                    "tokenUrl": "https://github.com/login/oauth/access_token",
                                    "scopes": ["repo"]
                                },
                                { "type": "api_key", "label": "Personal Access Token",
                                  "env": ["GITHUB_TOKEN", "GH_TOKEN"] },
                                { "type": "oauth_device", "clientId": "x",
                                  "deviceAuthorizationUrl": "http://insecure.example/device",
                                  "tokenUrl": "https://ok.example/token" }
                            ]
                        }
                    },
                    "settings": [
                        { "key": "defaultFilter", "type": "select", "label": "Default",
                          "default": "assigned",
                          "options": [{ "value": "assigned", "label": "Assigned" }] },
                        { "key": "bad", "type": "telepathy" }
                    ],
                    "contributes": {
                        "pages": [{ "id": "issues", "title": "Issues", "icon": "circle-dot",
                                    "shortcut": "cmd-shift-i", "footer": true }],
                        "surfaces": [{ "id": "issue-detail", "launcher": true }],
                        "threadDetails": [{ "id": "linked-issues", "label": "Linked issues" }],
                        "mentions": [{ "id": "issue", "trigger": "#" }]
                    }
                }
            }),
        )
        .expect("a manifest")
    }

    #[test]
    fn a_package_without_a_micro_section_is_not_a_plugin_manifest() {
        assert!(PluginManifest::from_package(
            Path::new("/x"),
            &json!({ "name": "plain", "version": "1.0.0" })
        )
        .is_none());
    }

    #[test]
    fn scoped_capabilities_are_listed_by_their_prefix() {
        let manifest = manifest();
        assert_eq!(manifest.scopes("network"), ["api.github.com"]);
        assert_eq!(manifest.scopes("auth"), ["github"]);
    }

    #[test]
    fn providers_keep_secure_methods_and_drop_insecure_ones() {
        let manifest = manifest();
        let github = manifest.provider("github").expect("a provider");
        assert_eq!(github.methods.len(), 2, "{:?}", github.methods);
        assert_eq!(
            github.credential_key(),
            "plugin:@micro/github-issues:github"
        );
        assert_eq!(github.env_names(), ["GITHUB_TOKEN", "GH_TOKEN"]);
        assert_eq!(github.methods[0].id(), "oauth_device");
    }

    #[test]
    fn settings_and_contributions_are_read_with_defaults() {
        let manifest = manifest();
        assert_eq!(manifest.settings.len(), 1);
        assert_eq!(manifest.settings[0].options[0].value, "assigned");
        let page = &manifest.contributes.pages[0];
        assert!(page.footer);
        assert_eq!(page.shortcut.as_deref(), Some("cmd-shift-i"));
        let surface = &manifest.contributes.surfaces[0];
        assert_eq!(surface.icon, "puzzle");
        assert!(surface.launcher);
        assert!(manifest.contributes.thread_details[0].default_visible);
        assert_eq!(manifest.contributes.mentions[0].trigger, "#");
    }
}
