use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result};
use gpui::{px, App, AsyncApp, Global, Pixels, Window};
use serde::{Deserialize, Serialize};

pub(crate) const PANEL_ANIMATION_MS: u16 = 125;
const RELOAD_INTERVAL: Duration = Duration::from_secs(1);

/// User-adjustable settings, persisted as JSON. Missing fields fall back to
/// their defaults so a partial file is valid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Name of the active theme.
    pub theme: String,
    pub theme_preferences: Option<ThemePreferences>,
    pub appearance_contrast: u16,
    pub glass_opacity: u8,
    pub panel_animation_duration_ms: u16,
    pub thread_details_items: std::collections::BTreeMap<String, bool>,
    pub thread_details_order: Vec<String>,
    pub thread_details_collapsed_sections: std::collections::BTreeSet<String>,
    pub thread_details_context_expanded: bool,
    pub thread_details_editor: Option<String>,
    pub provider_names: std::collections::BTreeMap<String, String>,
    pub disabled_providers: std::collections::BTreeSet<String>,
    pub hidden_models: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    pub provider_health_interval_secs: u64,
    pub background_activity: BackgroundActivity,
    pub keep_awake_while_working: bool,
    /// Terminal text size in points.
    pub font_size: f32,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    /// Space between the terminal grid and the edges of its area, in points.
    pub terminal_padding: f32,
    /// Inject prompt marks into zsh and bash for prompt navigation and
    /// command status. Applies to newly opened terminals.
    pub shell_integration: bool,
    /// Desktop notifications while the window is inactive: a thread
    /// finishing or waiting for an answer.
    pub notifications: bool,
    pub device_support: bool,
    pub device_agent_access: bool,
    pub device_onboarding_completed: bool,
    pub ssh_device_hosts: Vec<micro_device::device_hosts::SshDeviceHost>,
    pub browser_agent_access: bool,
    pub project_browser_agent_access: std::collections::BTreeMap<PathBuf, bool>,
    pub browser_link_target: BrowserLinkTarget,
    pub browser_default_profile: BrowserProfile,
    pub browser_search_engine: BrowserSearchEngine,
    pub browser_default_zoom: u16,
    pub browser_default_appearance: ColorScheme,
    pub browser_default_viewport: BrowserViewport,
    /// Ask before closing a pane, tab, or window with a running program.
    pub confirm_close: bool,
    /// Reopen the projects and threads of the previous session on launch.
    pub restore_session: bool,
    /// Where a thread started with ⌘N runs: in the project checkout or in
    /// a fresh git worktree.
    pub new_thread_mode: NewThreadMode,
    /// Prefix for the branch of each worktree thread, e.g. `harness/`.
    pub worktree_prefix: String,
    /// Folder that holds worktree checkouts. `None` puts each one next to
    /// its repository.
    pub worktree_location: Option<String>,
    /// Interface text size in points.
    pub ui_font_size: f32,
    /// Font family for code in the transcript, diffs, and the composer.
    pub code_font_family: String,
    /// Wrap long lines to the available width of the diff pane.
    pub diff_word_wrap: bool,
    pub diff_files_collapsed: bool,
    pub send_shortcut: SendShortcut,
    pub queue_followups: bool,
    pub side_thread_open_target: SideThreadOpenTarget,
    pub sidebar_usage: bool,
    pub sidebar_project_folders: bool,
    pub sidebar_multiline_folder_rows: bool,
    pub project_order: ProjectOrder,
    pub usage_window_days: usize,
    pub usage_show_tokens: bool,
    /// Widest the conversation column grows.
    pub chat_width: ChatWidth,
    /// Spacing of transcript rows and interface chrome.
    pub density: UiDensity,
    /// Show tool calls with their input and output expanded.
    pub expand_tools: bool,
    pub tool_call_visibility: ToolCallVisibility,
    /// Show the model's thinking expanded instead of collapsed.
    pub expand_thinking: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallVisibility {
    ShowAll,
    Verbose,
    #[default]
    Auto,
    HideSuccessful,
    HideAll,
    Zen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideThreadOpenTarget {
    #[default]
    Panel,
    Main,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectOrder {
    #[default]
    Recent,
    Alphabetical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundActivity {
    #[default]
    Balanced,
    Performance,
    BatterySaver,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendShortcut {
    #[default]
    Enter,
    ModEnterMultiline,
    ModEnter,
}

impl SendShortcut {
    pub fn requires_modifier(self, text: &str) -> bool {
        self == Self::ModEnter || (self == Self::ModEnterMultiline && text.contains(['\n', '\r']))
    }
}

/// Where a new thread's agent works.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewThreadMode {
    /// In the project's own checkout.
    #[default]
    Local,
    /// In a new git worktree on its own branch.
    Worktree,
}

/// How wide the conversation column may grow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatWidth {
    Narrow,
    #[default]
    Comfortable,
    Wide,
    Full,
}

impl ChatWidth {
    /// The column's maximum width in pixels.
    pub fn px(self) -> f32 {
        match self {
            ChatWidth::Narrow => 680.,
            ChatWidth::Comfortable => 736.,
            ChatWidth::Wide => 1152.,
            ChatWidth::Full => 100_000.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorScheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserLinkTarget {
    #[default]
    SystemBrowser,
    Preview,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserProfile {
    #[default]
    Temporary,
    Persistent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserSearchEngine {
    #[default]
    DuckDuckGo,
    Google,
    Bing,
    Brave,
    Kagi,
    Ecosia,
}

impl BrowserSearchEngine {
    pub const OPTIONS: [(Self, &'static str); 6] = [
        (Self::DuckDuckGo, "DuckDuckGo"),
        (Self::Google, "Google"),
        (Self::Bing, "Bing"),
        (Self::Brave, "Brave Search"),
        (Self::Kagi, "Kagi"),
        (Self::Ecosia, "Ecosia"),
    ];

    pub fn endpoint(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "https://duckduckgo.com/",
            Self::Google => "https://www.google.com/search",
            Self::Bing => "https://www.bing.com/search",
            Self::Brave => "https://search.brave.com/search",
            Self::Kagi => "https://kagi.com/search",
            Self::Ecosia => "https://www.ecosia.org/search",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserViewport {
    #[default]
    Fit,
    Phone,
    Tablet,
}

impl BrowserViewport {
    pub const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Fit, "Fit panel"),
        (Self::Phone, "Phone"),
        (Self::Tablet, "Tablet"),
    ];

    pub fn size(self) -> Option<(f32, f32)> {
        match self {
            Self::Fit => None,
            Self::Phone => Some((390., 844.)),
            Self::Tablet => Some((768., 1024.)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePreferences {
    pub mode: ColorScheme,
    pub light: String,
    pub dark: String,
}

/// How tightly rows and chrome are packed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiDensity {
    Compact,
    #[default]
    Default,
    Comfortable,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: crate::theme::DEFAULT_THEME.to_string(),
            theme_preferences: None,
            appearance_contrast: 100,
            glass_opacity: 80,
            panel_animation_duration_ms: PANEL_ANIMATION_MS,
            thread_details_items: Default::default(),
            thread_details_order: Vec::new(),
            thread_details_collapsed_sections: Default::default(),
            thread_details_context_expanded: false,
            thread_details_editor: None,
            provider_names: Default::default(),
            disabled_providers: Default::default(),
            hidden_models: Default::default(),
            provider_health_interval_secs: 300,
            background_activity: BackgroundActivity::Balanced,
            keep_awake_while_working: true,
            font_size: 13.5,
            line_height: 1.35,
            terminal_padding: 0.,
            shell_integration: true,
            notifications: true,
            device_support: false,
            device_agent_access: false,
            device_onboarding_completed: false,
            ssh_device_hosts: Vec::new(),
            browser_agent_access: false,
            project_browser_agent_access: Default::default(),
            browser_link_target: BrowserLinkTarget::SystemBrowser,
            browser_default_profile: BrowserProfile::Temporary,
            browser_search_engine: BrowserSearchEngine::default(),
            browser_default_zoom: 100,
            browser_default_appearance: ColorScheme::System,
            browser_default_viewport: BrowserViewport::Fit,
            confirm_close: true,
            restore_session: true,
            new_thread_mode: NewThreadMode::default(),
            worktree_prefix: DEFAULT_WORKTREE_PREFIX.to_string(),
            worktree_location: None,
            ui_font_size: 14.,
            code_font_family: crate::theme::FONT_FAMILY.to_string(),
            diff_word_wrap: true,
            diff_files_collapsed: false,
            send_shortcut: SendShortcut::default(),
            queue_followups: false,
            side_thread_open_target: SideThreadOpenTarget::default(),
            sidebar_usage: true,
            sidebar_project_folders: true,
            sidebar_multiline_folder_rows: false,
            project_order: ProjectOrder::default(),
            usage_window_days: 30,
            usage_show_tokens: false,
            chat_width: ChatWidth::default(),
            density: UiDensity::default(),
            expand_tools: false,
            tool_call_visibility: ToolCallVisibility::default(),
            expand_thinking: false,
        }
    }
}

pub const DEFAULT_WORKTREE_PREFIX: &str = "harness/";
pub const FONT_SIZE_RANGE: (f32, f32) = (8., 32.);
pub const UI_FONT_SIZE_RANGE: (f32, f32) = (12., 18.);
pub const LINE_HEIGHT_RANGE: (f32, f32) = (1., 2.);
pub const TERMINAL_PADDING_RANGE: (f32, f32) = (0., 48.);

impl Settings {
    /// Scale one rem so a default UI label is the configured point size.
    pub fn ui_rem_size(&self) -> Pixels {
        px(self.ui_font_size / crate::theme::LabelSize::Default.rems().0)
    }

    /// The conversation column's maximum width in pixels.
    pub fn chat_width_px(&self) -> f32 {
        self.chat_width.px()
    }

    /// Keep every value inside the range the renderer supports.
    fn clamped(mut self) -> Self {
        self.browser_default_zoom = self.browser_default_zoom.clamp(50, 200);
        self.appearance_contrast = self.appearance_contrast.clamp(50, 200);
        self.glass_opacity = self.glass_opacity.clamp(40, 100);
        self.panel_animation_duration_ms = self.panel_animation_duration_ms.min(400);
        if !matches!(self.usage_window_days, 1 | 7 | 30 | 90) {
            self.usage_window_days = 30;
        }
        self.ui_font_size = self
            .ui_font_size
            .clamp(UI_FONT_SIZE_RANGE.0, UI_FONT_SIZE_RANGE.1);
        self.font_size = self.font_size.clamp(FONT_SIZE_RANGE.0, FONT_SIZE_RANGE.1);
        self.line_height = self
            .line_height
            .clamp(LINE_HEIGHT_RANGE.0, LINE_HEIGHT_RANGE.1);
        self.terminal_padding = self
            .terminal_padding
            .clamp(TERMINAL_PADDING_RANGE.0, TERMINAL_PADDING_RANGE.1);
        self
    }
}

/// The live settings for the app, kept in sync with the settings file.
pub struct SettingsStore {
    settings: Settings,
    path: PathBuf,
    modified: Option<SystemTime>,
    browser_access_revision: u64,
    device_access: micro_device::device::DeviceAccess,
    save_generation: u64,
}

impl Global for SettingsStore {}

impl Drop for SettingsStore {
    fn drop(&mut self) {
        self.device_access
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Settings {
    fn effective_device_access(&self) -> bool {
        self.device_support && self.device_agent_access
    }
}

impl SettingsStore {
    /// Load the settings file (creating it with defaults if absent) and
    /// start watching it for edits.
    pub fn init(cx: &mut App) {
        Self::init_at(settings_path(), cx);
    }

    pub(super) fn init_at(path: PathBuf, cx: &mut App) {
        let settings = match read_settings(&path) {
            Ok(Some(settings)) => {
                // Write back keys the file is missing, so every setting
                // (such as agent profiles) is there to edit.
                let complete = serde_json::to_string_pretty(&settings).ok();
                let current = fs::read_to_string(&path).ok();
                if complete.as_deref().map(str::trim) != current.as_deref().map(str::trim)
                    && let Err(error) = write_settings(&path, &settings)
                {
                    log::warn!("failed to update {}: {error:#}", path.display());
                }
                settings
            }
            Ok(None) => {
                let settings = Settings::default();
                if let Err(error) = write_settings(&path, &settings) {
                    log::warn!("failed to create {}: {error:#}", path.display());
                }
                settings
            }
            Err(error) => {
                log::warn!("ignoring invalid {}: {error:#}", path.display());
                Settings::default()
            }
        };
        let modified = modified_time(&path);
        let device_access = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            settings.effective_device_access(),
        ));
        cx.set_global(Self {
            settings,
            path,
            modified,
            browser_access_revision: 0,
            device_access,
            save_generation: 0,
        });

        let mut scale = (Self::ui_rem_size(cx), Self::get(cx).density);
        cx.observe_global::<Self>(move |cx| {
            let next_scale = (Self::ui_rem_size(cx), Self::get(cx).density);
            if next_scale != scale {
                scale = next_scale;
                for handle in cx.windows() {
                    let _ = handle.update(cx, |_, window, _| {
                        window.set_rem_size(scale.0);
                        window.refresh();
                    });
                }
            }
        })
        .detach();

        cx.spawn(async move |cx: &mut AsyncApp| loop {
            cx.background_executor().timer(RELOAD_INTERVAL).await;
            let (path, last_modified, current) = cx.update(|cx| {
                let store = cx.global::<Self>();
                (store.path.clone(), store.modified, store.settings.clone())
            });
            let bg_path = path.clone();
            let polled = cx
                .background_executor()
                .spawn(async move {
                    let modified = modified_time(&bg_path);
                    if modified == last_modified {
                        return None;
                    }
                    Some((modified, read_settings(&bg_path)))
                })
                .await;
            if let Some((modified, result)) = polled {
                cx.update(|cx| {
                    Self::apply_reloaded(cx, &path, &current, modified, result);
                });
            }
        })
        .detach();
    }

    /// The app's configuration directory, e.g. `~/.config/harness`.
    pub fn config_dir() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("harness")
    }

    pub fn get(cx: &App) -> &Settings {
        &cx.global::<Self>().settings
    }

    pub fn ui_rem_size(cx: &App) -> Pixels {
        cx.try_global::<Self>()
            .map_or(px(16.), |store| store.settings.ui_rem_size())
    }

    pub fn apply_ui_rem_size(window: &mut Window, cx: &App) {
        window.set_rem_size(Self::ui_rem_size(cx));
    }

    pub fn ui_density(cx: &App) -> UiDensity {
        cx.try_global::<Self>()
            .map_or(UiDensity::default(), |store| store.settings.density)
    }

    pub fn browser_access(cx: &App, project: &Path) -> bool {
        let settings = Self::get(cx);
        settings
            .project_browser_agent_access
            .get(project)
            .copied()
            .unwrap_or(settings.browser_agent_access)
    }

    pub fn browser_access_revision(cx: &App) -> u64 {
        cx.global::<Self>().browser_access_revision
    }

    pub fn device_access(cx: &App) -> micro_device::device::DeviceAccess {
        cx.global::<Self>().device_access.clone()
    }

    pub fn path(cx: &App) -> PathBuf {
        cx.global::<Self>().path.clone()
    }

    /// Apply a change, clamp it, and save it to the settings file.
    pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let store = cx.global::<Self>();
        let mut settings = store.settings.clone();
        change(&mut settings);
        let settings = settings.clamped();
        if settings == store.settings {
            return;
        }

        let path = store.path.clone();
        let store = cx.global_mut::<Self>();
        store.device_access.store(
            settings.effective_device_access(),
            std::sync::atomic::Ordering::SeqCst,
        );
        if settings.browser_agent_access != store.settings.browser_agent_access
            || settings.project_browser_agent_access != store.settings.project_browser_agent_access
        {
            store.browser_access_revision += 1;
        }
        store.settings = settings.clone();
        store.save_generation = store.save_generation.wrapping_add(1);
        let generation = store.save_generation;

        cx.spawn(async move |cx: &mut AsyncApp| {
            let bg_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    write_settings(&bg_path, &settings)?;
                    Ok::<Option<SystemTime>, anyhow::Error>(modified_time(&bg_path))
                })
                .await;
            cx.update(|cx| match result {
                Ok(modified) => {
                    let store = cx.global_mut::<Self>();
                    if store.save_generation == generation {
                        store.modified = modified;
                    }
                }
                Err(error) => {
                    log::warn!("failed to save {}: {error:#}", path.display());
                    crate::toast::error("Setting not saved", error.to_string(), cx);
                }
            });
        })
        .detach();
    }

    fn apply_reloaded(
        cx: &mut App,
        path: &Path,
        current: &Settings,
        modified: Option<SystemTime>,
        result: Result<Option<Settings>>,
    ) {
        match result {
            Ok(settings) => {
                let settings = settings.unwrap_or_default();
                let store = cx.global_mut::<Self>();
                store.modified = modified;
                if &settings != current {
                    store.device_access.store(
                        settings.effective_device_access(),
                        std::sync::atomic::Ordering::SeqCst,
                    );
                    if settings.browser_agent_access != store.settings.browser_agent_access
                        || settings.project_browser_agent_access
                            != store.settings.project_browser_agent_access
                    {
                        store.browser_access_revision += 1;
                    }
                    store.settings = settings;
                }
            }
            Err(error) => {
                log::warn!("ignoring invalid {}: {error:#}", path.display());
                // Remember this version so the warning is not repeated
                // every interval until the file changes again.
                cx.global_mut::<Self>().modified = modified;
            }
        }
    }
}

fn settings_path() -> PathBuf {
    SettingsStore::config_dir().join("settings.json")
}

fn modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// `Ok(None)` when the file does not exist yet.
fn read_settings(path: &Path) -> Result<Option<Settings>> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("failed to read settings"),
    };
    let raw: serde_json::Value =
        serde_json::from_str(&contents).context("failed to parse settings")?;
    let device_support_was_saved = raw.get("device_support").is_some();
    let mut settings: Settings = serde_json::from_value(raw).context("failed to parse settings")?;
    if !device_support_was_saved {
        settings.device_support = true;
    }
    Ok(Some(settings.clamped()))
}

fn write_settings(path: &Path, settings: &Settings) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).context("failed to create settings directory")?;
    let json = serde_json::to_string_pretty(settings)? + "\n";
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .context("failed to create temporary settings file")?;
    temp.write_all(json.as_bytes())
        .context("failed to write temporary settings file")?;
    temp.as_file()
        .sync_all()
        .context("failed to sync temporary settings file")?;
    temp.persist(path)
        .map_err(|error| anyhow::Error::new(error.error))
        .context("failed to atomically persist settings")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{self, ActiveThemeExt, Appearance};

    #[test]
    fn device_support_preserves_existing_profiles_and_respects_an_explicit_off() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        assert!(!Settings::default().device_support);
        fs::write(&path, r#"{"device_agent_access":true}"#).unwrap();
        let legacy = read_settings(&path).unwrap().unwrap();
        assert!(legacy.effective_device_access());
        fs::write(
            &path,
            r#"{"device_support":false,"device_agent_access":true}"#,
        )
        .unwrap();
        let disabled = read_settings(&path).unwrap().unwrap();
        assert!(disabled.device_agent_access);
        assert!(!disabled.effective_device_access());
    }

    #[test]
    fn appearance_changes_apply_each_palette_and_restore_the_system_variant() {
        let directory = tempfile::tempdir().unwrap();
        let app = gpui::TestAppContext::single();
        app.update(|cx| {
            cx.set_global(SettingsStore {
                settings: Settings::default(),
                path: directory.path().join("settings.json"),
                modified: None,
                browser_access_revision: 0,
                device_access: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                save_generation: 0,
            });
            theme::init(cx);
        });
        for (scheme, name, appearance) in [
            (ColorScheme::Dark, "Grove Dark", Appearance::Dark),
            (ColorScheme::Light, "Ocean Light", Appearance::Light),
            (ColorScheme::System, "Ocean Light", Appearance::Light),
        ] {
            app.update(|cx| {
                theme::choose(cx, |prefs| {
                    prefs.dark = "Grove Dark".into();
                    prefs.light = "Ocean Light".into();
                    prefs.mode = scheme;
                })
            });
            app.read(|cx| {
                assert_eq!(cx.theme().name.as_ref(), name);
                assert_eq!(cx.theme().appearance, appearance);
            });
        }
    }

    #[test]
    fn partial_file_uses_defaults_for_missing_fields() {
        let settings: Settings = serde_json::from_str(r#"{ "font_size": 16 }"#).unwrap();
        assert_eq!(settings.font_size, 16.);
        assert_eq!(settings.line_height, Settings::default().line_height);
        assert_eq!(settings.terminal_padding, 0.);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let settings = Settings {
            theme: "One Dark".into(),
            font_size: 100.,
            line_height: 0.2,
            terminal_padding: -4.,
            ..Default::default()
        }
        .clamped();
        assert_eq!(settings.font_size, FONT_SIZE_RANGE.1);
        assert_eq!(settings.line_height, LINE_HEIGHT_RANGE.0);
        assert_eq!(settings.terminal_padding, TERMINAL_PADDING_RANGE.0);
    }

    #[test]
    fn file_without_interface_fields_gets_their_defaults() {
        let settings: Settings =
            serde_json::from_str(r#"{ "theme": "One Light", "confirm_close": false }"#).unwrap();
        let defaults = Settings::default();
        assert!(!settings.confirm_close);
        assert!(settings.restore_session);
        assert_eq!(settings.new_thread_mode, NewThreadMode::Local);
        assert_eq!(settings.worktree_prefix, DEFAULT_WORKTREE_PREFIX);
        assert_eq!(settings.worktree_location, None);
        assert_eq!(settings.ui_font_size, defaults.ui_font_size);
        assert_eq!(settings.code_font_family, defaults.code_font_family);
        assert!(settings.diff_word_wrap);
        assert_eq!(settings.chat_width, ChatWidth::Comfortable);
        assert_eq!(settings.density, UiDensity::Default);
        assert!(!settings.expand_tools);
        assert_eq!(settings.tool_call_visibility, ToolCallVisibility::Auto);
        assert!(!settings.expand_thinking);
    }

    #[test]
    fn enums_are_written_in_snake_case() {
        let settings = Settings {
            new_thread_mode: NewThreadMode::Worktree,
            chat_width: ChatWidth::Wide,
            density: UiDensity::Compact,
            tool_call_visibility: ToolCallVisibility::ShowAll,
            worktree_location: Some("/tmp/trees".into()),
            ..Default::default()
        };
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["new_thread_mode"], "worktree");
        assert_eq!(json["chat_width"], "wide");
        assert_eq!(json["density"], "compact");
        assert_eq!(json["tool_call_visibility"], "show_all");
        let back: Settings = serde_json::from_value(json).unwrap();
        assert_eq!(back, settings);
    }

    #[test]
    fn chat_width_maps_to_pixels() {
        let mut settings = Settings::default();
        assert_eq!(settings.chat_width_px(), 736.);
        settings.chat_width = ChatWidth::Narrow;
        assert_eq!(settings.chat_width_px(), 680.);
        settings.chat_width = ChatWidth::Wide;
        assert_eq!(settings.chat_width_px(), 1152.);
    }

    #[test]
    fn ui_font_size_is_clamped() {
        let small = Settings {
            ui_font_size: 4.,
            ..Default::default()
        }
        .clamped();
        let large = Settings {
            ui_font_size: 40.,
            ..Default::default()
        }
        .clamped();
        assert_eq!(small.ui_font_size, UI_FONT_SIZE_RANGE.0);
        assert_eq!(large.ui_font_size, UI_FONT_SIZE_RANGE.1);
    }

    #[test]
    fn chat_send_shortcut_checks_explicit_line_breaks_in_the_prompt() {
        for (shortcut, single, multiline) in [
            (SendShortcut::Enter, false, false),
            (SendShortcut::ModEnterMultiline, false, true),
            (SendShortcut::ModEnter, true, true),
        ] {
            assert_eq!(shortcut.requires_modifier("one line"), single);
            assert_eq!(shortcut.requires_modifier("one\ntwo"), multiline);
            assert_eq!(shortcut.requires_modifier("one\r\ntwo"), multiline);
        }
    }

    #[test]
    fn settings_round_trip_through_file() {
        let path = std::env::temp_dir()
            .join(format!("settings-test-{}", std::process::id()))
            .join("settings.json");
        let settings = Settings {
            theme: "Gruvbox Dark".into(),
            font_size: 15.,
            line_height: 1.5,
            terminal_padding: 8.,
            diff_word_wrap: false,
            diff_files_collapsed: true,
            send_shortcut: SendShortcut::ModEnter,
            queue_followups: true,
            sidebar_usage: false,
            sidebar_project_folders: true,
            sidebar_multiline_folder_rows: true,
            project_order: ProjectOrder::Alphabetical,
            ..Default::default()
        };
        write_settings(&path, &settings).unwrap();
        assert_eq!(read_settings(&path).unwrap(), Some(settings));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
