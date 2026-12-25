use std::{
    collections::BTreeMap,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{bail, Context as _, Result};
use gpui::{App, Global, KeyBinding, KeyBindingContextPredicate, KeyContext, OperatingSystem};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeymapConfig {
    #[serde(default)]
    bindings: BTreeMap<String, Vec<ShortcutBinding>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShortcutBinding {
    pub keys: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

impl ShortcutBinding {
    fn from_native(binding: &KeyBinding, os: OperatingSystem) -> Self {
        Self {
            keys: binding
                .keystrokes()
                .iter()
                .map(|key| key.unparse(os))
                .collect::<Vec<_>>()
                .join(" "),
            when: binding.predicate().map(|predicate| predicate.to_string()),
        }
    }

    fn to_native(&self, template: &KeyBinding, cx: &App) -> Result<KeyBinding> {
        if self.keys.split_whitespace().next().is_none() {
            bail!("Record or enter a shortcut.");
        }
        let predicate = self
            .when
            .as_deref()
            .map(KeyBindingContextPredicate::parse)
            .transpose()?;
        Ok(KeyBinding::load(
            &self.keys,
            template.action().boxed_clone(),
            predicate.map(Rc::new),
            false,
            template.action_input(),
            cx,
        )?)
    }
}

#[derive(Default)]
pub(super) struct KeymapStore {
    config: KeymapConfig,
    path: Option<PathBuf>,
    /// Why the file could not be loaded. Shortcuts cannot be saved until it is fixed.
    error: Option<String>,
    /// Commands the file names that have no shortcut to customize.
    unknown_commands: Vec<String>,
}

impl Global for KeymapStore {}

impl KeymapStore {
    pub(super) fn install(cx: &mut App) {
        let path = Some(super::SettingsStore::path(cx).with_file_name("keybindings.json"));
        let defaults = super::default_key_bindings();
        let mut store = Self {
            path,
            ..Self::default()
        };
        let loaded = store
            .path
            .as_deref()
            .map(read)
            .transpose()
            .and_then(|config| {
                let config = config.unwrap_or_default();
                Ok((apply(&defaults, &config, cx)?, config))
            });
        match loaded {
            Ok((bindings, config)) => {
                cx.bind_keys(bindings);
                store.unknown_commands = unknown_commands(&defaults, &config);
                store.config = config;
            }
            Err(error) => {
                cx.bind_keys(defaults);
                store.error = Some(format!("Could not load keybindings.json. {error:#}"));
            }
        }
        cx.set_global(store);
    }

    pub(super) fn get(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }

    pub(super) fn active(cx: &App, command: &str) -> Vec<ShortcutBinding> {
        Self::get(cx)
            .and_then(|store| store.config.bindings.get(command))
            .cloned()
            .unwrap_or_else(|| Self::defaults(command, cx.platform_info().os))
    }

    pub(super) fn defaults(command: &str, os: OperatingSystem) -> Vec<ShortcutBinding> {
        super::default_key_bindings()
            .iter()
            .filter(|binding| binding.action().name() == command)
            .map(|binding| ShortcutBinding::from_native(binding, os))
            .collect()
    }

    pub(super) fn customized(cx: &App, command: &str) -> bool {
        Self::get(cx).is_some_and(|store| store.config.bindings.contains_key(command))
    }

    pub(super) fn error(cx: &App) -> Option<&str> {
        Self::get(cx).and_then(|store| store.error.as_deref())
    }

    /// Names the commands in the file that are skipped, while everything else works.
    pub(super) fn notice(cx: &App) -> Option<String> {
        let unknown = &Self::get(cx)?.unknown_commands;
        let noun = match unknown.len() {
            0 => return None,
            1 => "command",
            _ => "commands",
        };
        Some(format!("Unknown shortcut {noun}: {}", unknown.join(", ")))
    }

    pub(super) fn save(
        cx: &mut App,
        command: &str,
        bindings: Option<Vec<ShortcutBinding>>,
    ) -> Result<()> {
        let store = Self::get(cx).context("Keybinding settings are unavailable")?;
        if let Some(error) = &store.error {
            bail!("{error}");
        }
        let path = store
            .path
            .clone()
            .context("The configuration directory is unavailable")?;
        let mut config = read(&path)?;
        if let Some(bindings) = bindings {
            config.bindings.insert(command.to_string(), bindings);
        } else {
            config.bindings.remove(command);
        }
        commit(cx, path, config)
    }

    pub(super) fn open(cx: &App) -> Result<()> {
        let store = Self::get(cx).context("Keybinding settings are unavailable")?;
        let path = store
            .path
            .as_deref()
            .context("The configuration directory is unavailable")?;
        if !path.try_exists()? {
            write(path, &KeymapConfig::default())?;
        }
        cx.open_with_system(path);
        Ok(())
    }

    pub(super) fn reload(cx: &mut App) -> Result<()> {
        let path = Self::get(cx)
            .and_then(|store| store.path.clone())
            .context("The configuration directory is unavailable")?;
        let config = read(&path)?;
        let defaults = super::default_key_bindings();
        let bindings = apply(&defaults, &config, cx)?;
        install_bindings(cx, path, &defaults, config, bindings);
        Ok(())
    }

    pub(super) fn conflicts(
        cx: &App,
        command: &str,
        candidate: &ShortcutBinding,
    ) -> Result<Vec<String>> {
        let defaults = super::default_key_bindings();
        let template = template(&defaults, command).context("This command is unavailable")?;
        let candidate = candidate.to_native(template, cx)?;
        let config = Self::get(cx)
            .map(|store| store.config.clone())
            .unwrap_or_default();
        let mut conflicts = Vec::new();
        for binding in apply(&defaults, &config, cx)? {
            if binding.action().name() != command && overlaps(&candidate, &binding) {
                conflicts.push(binding.action().name().to_owned());
            }
        }
        conflicts.sort_unstable();
        conflicts.dedup();
        Ok(conflicts)
    }
}

fn read(path: &Path) -> Result<KeymapConfig> {
    match fs::read(path) {
        Ok(contents) => {
            serde_json::from_slice(&contents).with_context(|| format!("Reading {}", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(KeymapConfig::default()),
        Err(error) => Err(error.into()),
    }
}

fn write(path: &Path, config: &KeymapConfig) -> Result<()> {
    let directory = path
        .parent()
        .context("The configuration directory is unavailable")?;
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(&mut temporary, config)?;
    writeln!(temporary)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

fn template<'a>(defaults: &'a [KeyBinding], command: &str) -> Option<&'a KeyBinding> {
    defaults
        .iter()
        .find(|binding| binding.action().name() == command)
}

fn unknown_commands(defaults: &[KeyBinding], config: &KeymapConfig) -> Vec<String> {
    config
        .bindings
        .keys()
        .filter(|command| template(defaults, command).is_none())
        .cloned()
        .collect()
}

/// The default bindings with the customized ones in place. Commands without a default are skipped.
fn apply(defaults: &[KeyBinding], config: &KeymapConfig, cx: &App) -> Result<Vec<KeyBinding>> {
    let mut bindings = Vec::new();
    for default in defaults {
        if !config.bindings.contains_key(default.action().name()) {
            bindings.push(default.clone());
        }
    }
    for (command, customized) in &config.bindings {
        let Some(template) = template(defaults, command) else {
            continue;
        };
        for binding in customized {
            let native = binding
                .to_native(template, cx)
                .with_context(|| format!("Invalid shortcut for {command}"))?;
            bindings.push(native);
        }
    }
    Ok(bindings)
}

fn commit(cx: &mut App, path: PathBuf, config: KeymapConfig) -> Result<()> {
    let defaults = super::default_key_bindings();
    let bindings = apply(&defaults, &config, cx)?;
    write(&path, &config)?;
    install_bindings(cx, path, &defaults, config, bindings);
    Ok(())
}

fn install_bindings(
    cx: &mut App,
    path: PathBuf,
    defaults: &[KeyBinding],
    config: KeymapConfig,
    bindings: Vec<KeyBinding>,
) {
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    cx.set_global(KeymapStore {
        path: Some(path),
        unknown_commands: unknown_commands(defaults, &config),
        config,
        error: None,
    });
}

fn overlaps(first: &KeyBinding, second: &KeyBinding) -> bool {
    let shared_keys = first
        .keystrokes()
        .iter()
        .zip(second.keystrokes())
        .all(|(first, second)| first == second);
    if !shared_keys {
        return false;
    }
    let (Some(first), Some(second)) = (first.predicate(), second.predicate()) else {
        return true;
    };
    if first.is_superset(&second) || second.is_superset(&first) {
        return true;
    }
    // A broader workspace action can compete with a more specific action in the focused pane.
    const FOCUS_PATHS: &[&[&str]] = &[
        &["Workspace", "Chat ThreadTranscript", "Composer"],
        &[
            "Workspace",
            "Chat ThreadTranscript",
            "ThreadFind",
            "TextInput",
        ],
        &["Workspace", "SettingsPage", "TextInput"],
        &[
            "Workspace",
            "SurfacePanel",
            "Panes",
            "Terminal",
            "TerminalSearch",
            "TextInput",
        ],
        &["Workspace", "Panes", "Terminal"],
        &["Workspace", "Chat ThreadTranscript", "Picker", "TextInput"],
    ];
    FOCUS_PATHS.iter().any(|path| {
        let contexts: Vec<_> = path
            .iter()
            .filter_map(|source| KeyContext::parse(source).ok())
            .collect();
        first.depth_of(&contexts).is_some() && second.depth_of(&contexts).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Keystroke;

    #[test]
    fn conflicts_follow_native_focus_contexts_and_compare_chord_prefixes() {
        let root = KeyBinding::new(
            "cmd-k",
            super::super::workspace::NewThread,
            Some("Workspace"),
        );
        let terminal = KeyBinding::new(
            "cmd-k cmd-j",
            super::super::workspace::ToggleTerminal,
            Some("Terminal"),
        );
        let chat = KeyBinding::new(
            "cmd-k",
            super::super::workspace::ToggleDiff,
            Some("Chat && !Terminal"),
        );
        assert!(overlaps(&root, &terminal));
        assert!(overlaps(&root, &chat));
        assert!(!overlaps(&terminal, &chat));
    }

    #[gpui::test]
    fn disk_overrides_replace_and_unassign_native_bindings(cx: &mut gpui::TestAppContext) {
        let defaults = super::super::default_key_bindings();
        let mut config = KeymapConfig::default();
        config.bindings.insert(
            "workspace::NewThread".into(),
            vec![ShortcutBinding {
                keys: "cmd-alt-n".into(),
                when: Some("Workspace && !SettingsPage".into()),
            }],
        );
        config
            .bindings
            .insert("workspace::ToggleSidebar".into(), vec![]);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("keybindings.json");
        write(&path, &config).unwrap();
        let loaded = read(&path).unwrap();
        let bindings = cx.update(|cx| apply(&defaults, &loaded, cx)).unwrap();
        let new_thread = bindings
            .iter()
            .find(|binding| binding.action().name() == "workspace::NewThread")
            .unwrap();
        assert_eq!(
            new_thread.match_keystrokes(&[Keystroke::parse("cmd-alt-n").unwrap()]),
            Some(false)
        );
        assert_eq!(
            new_thread.match_keystrokes(&[Keystroke::parse("cmd-n").unwrap()]),
            None
        );
        let contexts = [
            KeyContext::parse("Workspace").unwrap(),
            KeyContext::parse("SettingsPage").unwrap(),
        ];
        let scope = new_thread.predicate().unwrap();
        assert!(scope.depth_of(&contexts[..1]).is_some());
        assert!(scope.depth_of(&contexts).is_none());
        assert!(!bindings
            .iter()
            .any(|binding| binding.action().name() == "workspace::ToggleSidebar"));
        let mut reset = loaded;
        reset.bindings.remove("workspace::NewThread");
        let bindings = cx.update(|cx| apply(&defaults, &reset, cx)).unwrap();
        assert!(bindings
            .iter()
            .any(|binding| binding.action().name() == "workspace::NewThread"
                && binding.match_keystrokes(&[Keystroke::parse("cmd-n").unwrap()]) == Some(false)));
    }

    #[gpui::test]
    fn a_keymap_naming_an_unknown_action_keeps_its_other_bindings(cx: &mut gpui::TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join("keybindings.json"),
            r#"{ "bindings": {
                "chat::ChoosePermissions": [{ "keys": "cmd-shift-a", "when": "Chat" }],
                "workspace::NewThread": [{ "keys": "cmd-alt-n", "when": "Workspace" }]
            } }"#,
        )
        .unwrap();
        cx.update(|cx| {
            super::super::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            KeymapStore::install(cx);
            assert_eq!(KeymapStore::error(cx), None);
            assert_eq!(
                KeymapStore::active(cx, "workspace::NewThread")[0].keys,
                "cmd-alt-n"
            );
            let bound = |keys: &'static str, cx: &App| {
                let typed = [Keystroke::parse(keys).unwrap()];
                cx.key_bindings()
                    .borrow()
                    .bindings()
                    .filter(|binding| binding.match_keystrokes(&typed) == Some(false))
                    .map(|binding| binding.action().name())
                    .collect::<Vec<_>>()
            };
            assert_eq!(bound("cmd-alt-n", cx), ["workspace::NewThread"]);
            assert!(bound("cmd-n", cx).is_empty());
            assert_eq!(bound("cmd-shift-a", cx), ["terminal::AddSelectionToChat"]);

            let path = directory.path().join("keybindings.json");
            let unknown = "Unknown shortcut command: chat::ChoosePermissions";
            assert_eq!(KeymapStore::notice(cx).as_deref(), Some(unknown));
            KeymapStore::reload(cx).unwrap();
            assert_eq!(KeymapStore::error(cx), None);
            assert_eq!(KeymapStore::notice(cx).as_deref(), Some(unknown));

            let binding = ShortcutBinding {
                keys: "cmd-alt-s".into(),
                when: Some("Workspace".into()),
            };
            KeymapStore::save(cx, "workspace::ToggleSidebar", Some(vec![binding])).unwrap();
            assert_eq!(bound("cmd-alt-s", cx), ["workspace::ToggleSidebar"]);
            assert_eq!(KeymapStore::notice(cx).as_deref(), Some(unknown));
            let mut saved = read(&path).unwrap();
            assert_eq!(
                saved.bindings["chat::ChoosePermissions"][0].keys,
                "cmd-shift-a"
            );

            saved.bindings.insert("chat::Mistyped".into(), Vec::new());
            write(&path, &saved).unwrap();
            KeymapStore::reload(cx).unwrap();
            assert_eq!(
                KeymapStore::notice(cx).as_deref(),
                Some("Unknown shortcut commands: chat::ChoosePermissions, chat::Mistyped")
            );

            saved
                .bindings
                .retain(|command, _| command.starts_with("workspace::"));
            write(&path, &saved).unwrap();
            KeymapStore::reload(cx).unwrap();
            assert_eq!(KeymapStore::notice(cx), None);
        });
    }
}
