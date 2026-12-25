//! The part of micro's own `config.json` that the settings page edits.
//!
//! Values are read through micro-config's resolver, so a missing key shows
//! micro's default, and changes go back through its `Config` type, which
//! keeps every key this page does not know about. The process environment
//! is ignored on purpose: the page shows and edits what the file says.

use std::path::{Path, PathBuf};

use micro_config::{CacheWarming, Config, Overrides, ProjectTrust, Thinking};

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
    use serde_json::Value;

    use super::*;

    #[test]
    fn changes_round_trip_through_the_file_and_keep_other_keys() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.json");
        std::fs::write(&path, r#"{ "theme": "dark", "budget": 3 }"#).unwrap();

        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.budget, 3.);
        assert!(loaded.auto_compact);

        apply_at(&path, MicroChange::AutoCompact(false)).unwrap();
        apply_at(
            &path,
            MicroChange::Model(Some(("anthropic".into(), "claude-opus-4".into()))),
        )
        .unwrap();
        let saved = apply_at(&path, MicroChange::Thinking(Thinking::High)).unwrap();

        assert!(!saved.auto_compact);
        assert_eq!(saved.provider.as_deref(), Some("anthropic"));
        assert_eq!(saved.model.as_deref(), Some("anthropic/claude-opus-4"));
        assert_eq!(saved.thinking, Thinking::High);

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
