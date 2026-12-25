//! The part of micro's own `config.json` that the settings page edits.
//!
//! Values are read through micro-config's resolver, so a missing key shows
//! micro's default, and changes go back through its `Config` type, which
//! keeps every key this page does not know about. The process environment
//! is ignored on purpose: the page shows and edits what the file says.

use std::path::{Path, PathBuf};

use micro_config::{CacheWarming, Config, Overrides, ProjectTrust, Thinking};
use micro_sandbox::SandboxPolicy;
use serde_json::Value;

/// What commands an agent runs may touch, backed by `micro_sandbox::SandboxPolicy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SandboxMode {
    ReadOnly,
    #[default]
    WorkspaceWrite,
    Full,
}

impl SandboxMode {
    pub fn from_policy(policy: &SandboxPolicy) -> Self {
        match policy {
            SandboxPolicy::ReadOnly => SandboxMode::ReadOnly,
            SandboxPolicy::WorkspaceWrite { .. } => SandboxMode::WorkspaceWrite,
            SandboxPolicy::Full => SandboxMode::Full,
        }
    }

    pub fn to_policy(self, writable_roots: Vec<PathBuf>, allow_network: bool) -> SandboxPolicy {
        match self {
            SandboxMode::ReadOnly => SandboxPolicy::ReadOnly,
            SandboxMode::WorkspaceWrite => SandboxPolicy::WorkspaceWrite {
                writable_roots,
                allow_network,
            },
            SandboxMode::Full => SandboxPolicy::Full,
        }
    }
}

/// The sandbox policy, reduced to the parts the page controls. Writable
/// roots stay in the file untouched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sandbox {
    pub mode: SandboxMode,
    /// Whether commands may reach the network under `workspace-write`.
    pub allow_network: bool,
}

impl Sandbox {
    /// Read the `sandbox` key through `micro_sandbox::SandboxPolicy`.
    fn from_value(value: Option<&Value>) -> Self {
        let policy = value
            .and_then(|v| serde_json::from_value::<SandboxPolicy>(v.clone()).ok())
            .unwrap_or_default();
        Sandbox {
            mode: SandboxMode::from_policy(&policy),
            allow_network: matches!(
                policy,
                SandboxPolicy::WorkspaceWrite {
                    allow_network: true,
                    ..
                }
            ),
        }
    }

    /// The value to store, keeping `existing`'s writable roots and using the
    /// bare policy name whenever nothing else needs saying.
    fn to_value(self, existing: Option<&Value>) -> Value {
        let existing_roots: Vec<PathBuf> = existing
            .and_then(|v| serde_json::from_value::<SandboxPolicy>(v.clone()).ok())
            .map(|policy| policy.granted_roots().to_vec())
            .unwrap_or_default();
        let policy = self
            .mode
            .to_policy(existing_roots.clone(), self.allow_network);
        let grants_network = self.mode == SandboxMode::WorkspaceWrite && self.allow_network;
        if existing_roots.is_empty() && !grants_network {
            return Value::String(policy.name().to_string());
        }
        let mut table = existing
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        table.insert("mode".into(), Value::String(policy.name().to_string()));
        table.insert("allow_network".into(), Value::Bool(self.allow_network));
        Value::Object(table)
    }
}

/// micro's settings as the page shows them.
#[derive(Clone, Debug, PartialEq)]
pub struct MicroSettings {
    /// The config file these values come from.
    pub path: PathBuf,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub thinking: Thinking,
    pub live_models: bool,
    pub auto_compact: bool,
    pub skill_commands: bool,
    /// Spending limit per session in US dollars; zero means none.
    pub budget: f64,
    pub cache_warming: CacheWarming,
    pub default_project_trust: ProjectTrust,
    pub sandbox: Sandbox,
    /// Seconds a request may go without output before it fails.
    pub http_idle_timeout: u64,
}

impl MicroSettings {
    fn from_config(config: &Config, path: PathBuf) -> Result<Self, String> {
        let resolved = config
            .resolve(&Overrides::default(), |_| None)
            .map_err(|error| error.to_string())?;
        Ok(MicroSettings {
            path,
            provider: resolved.provider,
            model: resolved.model,
            thinking: resolved.thinking,
            live_models: resolved.live_models,
            auto_compact: resolved.auto_compact,
            skill_commands: resolved.skill_commands,
            budget: resolved.budget,
            cache_warming: resolved.cache_warming,
            default_project_trust: resolved.default_project_trust,
            sandbox: Sandbox::from_value(resolved.sandbox.as_ref()),
            http_idle_timeout: resolved.http_idle_timeout,
        })
    }
}

/// One edit to micro's config file.
#[derive(Clone, Debug, PartialEq)]
pub enum MicroChange {
    /// The default `(provider, model)`, or `None` to reset model and effort to automatic.
    Model(Option<(String, String)>),
    Thinking(Thinking),
    LiveModels(bool),
    AutoCompact(bool),
    SkillCommands(bool),
    Budget(f64),
    CacheWarming(CacheWarming),
    ProjectTrust(ProjectTrust),
    SandboxMode(SandboxMode),
    AllowNetwork(bool),
}

impl MicroChange {
    fn apply(self, config: &mut Config) {
        match self {
            MicroChange::Model(Some((provider, model))) => {
                config.model = Some(format!("{provider}/{model}"));
                config.provider = Some(provider);
            }
            MicroChange::Model(None) => {
                config.provider = None;
                config.model = None;
                config.thinking = None;
            }
            MicroChange::Thinking(level) => config.thinking = Some(level),
            MicroChange::LiveModels(on) => config.live_models = Some(on),
            MicroChange::AutoCompact(on) => config.auto_compact = Some(on),
            MicroChange::SkillCommands(on) => config.skill_commands = Some(on),
            MicroChange::Budget(dollars) => config.budget = Some(dollars.max(0.)),
            MicroChange::CacheWarming(warming) => config.cache_warming = Some(warming),
            MicroChange::ProjectTrust(trust) => config.default_project_trust = Some(trust),
            MicroChange::SandboxMode(mode) => {
                let current = Sandbox::from_value(config.sandbox.as_ref());
                let next = Sandbox { mode, ..current };
                config.sandbox = Some(next.to_value(config.sandbox.as_ref()));
            }
            MicroChange::AllowNetwork(allow_network) => {
                let current = Sandbox::from_value(config.sandbox.as_ref());
                let next = Sandbox {
                    allow_network,
                    ..current
                };
                config.sandbox = Some(next.to_value(config.sandbox.as_ref()));
            }
        }
    }
}

/// Where micro keeps its config file.
pub fn config_path() -> Result<PathBuf, String> {
    micro_config::default_path().map_err(|error| error.to_string())
}

/// Read micro's settings. Touches the disk, so call it off the UI thread.
pub fn load() -> Result<MicroSettings, String> {
    load_from(&config_path()?)
}

pub(super) fn load_from(path: &Path) -> Result<MicroSettings, String> {
    let config = Config::load_from(path).map_err(|error| error.to_string())?;
    MicroSettings::from_config(&config, path.to_path_buf())
}

/// Apply `change` to micro's config file and return the settings it now
/// holds. Touches the disk, so call it off the UI thread.
pub(super) fn apply_at(path: &Path, change: MicroChange) -> Result<MicroSettings, String> {
    let mut config = Config::load_from(path).map_err(|error| error.to_string())?;
    change.apply(&mut config);
    config.save_to(path).map_err(|error| error.to_string())?;
    load_from(path)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn sandbox_reads_both_shapes() {
        assert_eq!(Sandbox::from_value(None), Sandbox::default());
        assert_eq!(
            Sandbox::from_value(Some(&json!("full"))).mode,
            SandboxMode::Full
        );
        let table = json!({ "mode": "workspace-write", "allow_network": true });
        assert_eq!(
            Sandbox::from_value(Some(&table)),
            Sandbox {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: true
            }
        );
        assert_eq!(
            Sandbox::from_value(Some(&json!("nonsense"))),
            Sandbox::default()
        );
    }

    #[test]
    fn sandbox_writes_the_bare_name_when_nothing_else_is_needed() {
        let plain = Sandbox {
            mode: SandboxMode::ReadOnly,
            allow_network: true,
        };
        assert_eq!(plain.to_value(None), json!("read-only"));

        let networked = Sandbox {
            mode: SandboxMode::WorkspaceWrite,
            allow_network: true,
        };
        assert_eq!(
            networked.to_value(None),
            json!({ "mode": "workspace-write", "allow_network": true })
        );
    }

    #[test]
    fn sandbox_keeps_writable_roots() {
        let existing = json!({ "mode": "workspace-write", "writable_roots": ["/srv/cache"] });
        let full = Sandbox {
            mode: SandboxMode::Full,
            allow_network: false,
        };
        assert_eq!(
            full.to_value(Some(&existing)),
            json!({ "mode": "full", "writable_roots": ["/srv/cache"], "allow_network": false })
        );
    }

    #[test]
    fn changes_round_trip_through_the_file_and_keep_other_keys() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.json");
        std::fs::write(&path, r#"{ "theme": "dark", "budget": 3 }"#).unwrap();

        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.budget, 3.);
        assert!(loaded.auto_compact);
        assert_eq!(loaded.sandbox, Sandbox::default());

        apply_at(&path, MicroChange::AutoCompact(false)).unwrap();
        apply_at(
            &path,
            MicroChange::Model(Some(("anthropic".into(), "claude-opus-4".into()))),
        )
        .unwrap();
        apply_at(&path, MicroChange::AllowNetwork(true)).unwrap();
        let saved = apply_at(&path, MicroChange::Thinking(Thinking::High)).unwrap();

        assert!(!saved.auto_compact);
        assert_eq!(saved.provider.as_deref(), Some("anthropic"));
        assert_eq!(saved.model.as_deref(), Some("anthropic/claude-opus-4"));
        assert_eq!(saved.thinking, Thinking::High);
        assert!(saved.sandbox.allow_network);

        let written: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["theme"], "dark");
        assert_eq!(written["auto_compact"], false);

        let cleared = apply_at(&path, MicroChange::Model(None)).unwrap();
        assert_eq!(cleared.model, None);
        assert_eq!(cleared.provider, None);
        assert_eq!(cleared.thinking, Thinking::default());
    }

    #[test]
    fn a_missing_file_shows_micro_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let loaded = load_from(&directory.path().join("config.json")).unwrap();
        assert_eq!(
            loaded.http_idle_timeout,
            micro_config::DEFAULT_HTTP_IDLE_TIMEOUT
        );
        assert_eq!(loaded.default_project_trust, ProjectTrust::Ask);
        assert_eq!(loaded.budget, 0.);
    }
}
