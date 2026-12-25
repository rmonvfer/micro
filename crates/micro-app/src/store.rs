//! What harness remembers between launches: the projects threads were
//! started in, the sidebar's arrangement of threads and groups, and the
//! window layout. Conversations themselves live in micro's session logs; a
//! thread only points at its session.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result};
use micro_types::ThinkingLevel;
use serde::{Deserialize, Deserializer, Serialize};

use crate::{
    git::Worktree,
    settings::SettingsStore,
    tabs::{TabColor, TabStyle},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    /// Folders threads can be started in, most recently used first.
    pub recent_projects: Vec<PathBuf>,
    /// The sidebar, top to bottom.
    pub entries: Vec<EntryState>,
    /// The thread that was open, by key.
    pub active_thread: Option<String>,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub sidebar_project_scope: Vec<PathBuf>,
    pub collapsed_projects: BTreeSet<PathBuf>,
    pub pinned_projects: BTreeSet<PathBuf>,
    pub settled_expanded: bool,
    pub diff_open: bool,
    pub diff_width: f32,
    pub terminal_open: bool,
    pub terminal_height: f32,
    pub terminal_width: f32,
    pub terminal_dock: TerminalDock,
    pub panel_display: PanelDisplay,
    #[serde(deserialize_with = "known_surfaces")]
    pub panel_tabs: Vec<SavedSurface>,
    #[serde(deserialize_with = "known_surface")]
    pub selected_surface: Option<SavedSurface>,
    pub panel_maximized: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub thread_panels: BTreeMap<String, ThreadPanelState>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub project_conversations: BTreeMap<PathBuf, ProjectConversations>,
}

impl AppState {
    /// Replace the open session independently of sidebar preferences and saved panel dimensions.
    pub(super) fn use_session(&mut self, session: AppState) {
        self.entries = session.entries;
        self.active_thread = session.active_thread;
        self.terminal_open = session.terminal_open;
        self.terminal_dock = session.terminal_dock;
        self.diff_open = session.diff_open;
        self.panel_display = session.panel_display;
        self.selected_surface = session.selected_surface;
        self.panel_tabs = session.panel_tabs;
        self.panel_maximized = session.panel_maximized;
        self.thread_panels = session.thread_panels;
        self.project_conversations = session.project_conversations;
    }

    pub(super) fn take_thread_panels(&mut self) -> BTreeMap<String, ThreadPanelState> {
        let mut panels = std::mem::take(&mut self.thread_panels);
        let Some(active) = self.active_thread.as_ref() else {
            return panels;
        };
        if !panels.is_empty() {
            return panels;
        }
        let mut tabs = std::mem::take(&mut self.panel_tabs);
        for tab in tabs.extract_if(
            ..,
            |tab| matches!(tab, SavedSurface::SideChat { parent, .. } if parent != active),
        ) {
            if let SavedSurface::SideChat { parent, .. } = &tab {
                let panel = panels.entry(parent.clone()).or_default();
                panel.display = self.panel_display;
                if self.selected_surface.as_ref() == Some(&tab) {
                    panel.selected = Some(tab.clone());
                }
                panel.tabs.push(tab);
            }
        }
        if self.diff_open && !tabs.contains(&SavedSurface::Diff) {
            tabs.push(SavedSurface::Diff);
        }
        if self.terminal_open
            && self.terminal_dock == TerminalDock::Right
            && !tabs.contains(&SavedSurface::Terminal)
        {
            tabs.push(SavedSurface::Terminal);
        }
        panels.insert(
            active.clone(),
            ThreadPanelState {
                display: self.panel_display,
                tabs,
                selected: self.selected_surface.take(),
                maximized: self.panel_maximized,
                preview: None,
                device: None,
                bottom_terminal_open: self.terminal_open
                    && self.terminal_dock == TerminalDock::Bottom,
            },
        );
        panels
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectConversations {
    pub split: bool,
    pub focused: usize,
    pub panels: [ConversationPanel; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationPanel {
    pub tabs: Vec<String>,
    pub selected: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadPanelState {
    pub display: PanelDisplay,
    #[serde(deserialize_with = "known_surfaces")]
    pub tabs: Vec<SavedSurface>,
    #[serde(deserialize_with = "known_surface")]
    pub selected: Option<SavedSurface>,
    pub maximized: bool,
    pub bottom_terminal_open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<SavedDevice>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedDevice {
    pub source_id: Option<String>,
    pub routing_id: Option<String>,
    pub show_3d: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<SavedDeviceTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedDeviceTarget {
    pub name: String,
    pub platform: SavedDevicePlatform,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedDevicePlatform {
    Ios,
    Android,
}

impl Default for ThreadPanelState {
    fn default() -> Self {
        Self {
            display: PanelDisplay::Hidden,
            tabs: Vec::new(),
            selected: None,
            maximized: false,
            preview: None,
            device: None,
            bottom_terminal_open: false,
        }
    }
}

impl ThreadPanelState {
    pub(super) fn remove_tabs(&mut self, remove: impl Fn(&SavedSurface) -> bool) {
        self.tabs.retain(|tab| !remove(tab));
        if self.selected.as_ref().is_some_and(remove) {
            self.selected = self.tabs.first().cloned();
        }
        if self.tabs.is_empty() && self.display == PanelDisplay::Tabs {
            self.display = PanelDisplay::Hidden;
            self.maximized = false;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedSurface {
    Terminal,
    Files,
    Browser { id: u64, url: Option<String> },
    Device { id: u64, state: SavedDevice },
    Devices,
    Diff,
    File(PathBuf),
    SideChat { parent: String, thread: String },
}

/// The saved tabs this build can open. One of a kind it does not know is left out, so it does not
/// take the rest of the saved state with it.
fn known_surfaces<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SavedSurface>, D::Error> {
    let saved = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(saved
        .into_iter()
        .filter_map(|surface| serde_json::from_value(surface).ok())
        .collect())
}

/// The saved selection, or none when it is of a kind this build does not know.
fn known_surface<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SavedSurface>, D::Error> {
    let saved = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(saved).ok())
}

/// Which view the right dock presents independently of its open tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelDisplay {
    #[default]
    Tabs,
    Launcher,
    Hidden,
}

/// A terminal drawer or right-panel tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalDock {
    #[default]
    Bottom,
    Right,
}

/// One top-level item of the sidebar.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EntryState {
    Thread(SavedThread),
    Group(GroupState),
}

/// A thread together with how its sidebar row is customized.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedThread {
    /// The folder the thread works in: its project, or its chat directory.
    pub project: PathBuf,
    pub state: ThreadState,
    #[serde(default)]
    pub style: TabStyle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupState {
    pub name: String,
    #[serde(default)]
    pub color: Option<TabColor>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub threads: Vec<SavedThread>,
}

pub fn project_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadState {
    /// Identifies the thread inside harness, before and after micro assigns
    /// it a session.
    pub key: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    #[serde(default, skip_serializing_if = "super::draft::ComposerDraft::is_empty")]
    pub(super) draft: super::draft::ComposerDraft,
    /// micro's session id, once the session has started.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_by: Option<String>,
    #[serde(default)]
    pub worktree: Option<Worktree>,
    /// Checkout shared by a fork without taking ownership of its worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fork_checkout: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) turn_reviews: BTreeMap<String, TurnReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat: Option<SideChatOrigin>,
    /// A chat without a project, working in its own directory under the
    /// harness home.
    #[serde(default)]
    pub chat: bool,
    /// An explicit display choice overrides the global tool visibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) transcript_mode: Option<crate::settings::ToolCallVisibility>,
    /// Whether the inline details card was collapsed for this thread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub details_hidden: bool,
    /// The provider and model the thread was last using.
    #[serde(default)]
    pub model: Option<(String, String)>,
    /// What that model is called, for showing before its session is up.
    #[serde(default)]
    pub model_name: Option<String>,
    /// Reasoning effort chosen for this thread. An unset choice follows micro settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingLevel>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SideChatOrigin {
    pub parent_key: String,
    /// The checkout shared with the parent without owning its worktree.
    pub cwd: PathBuf,
    pub started: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum TurnReview {
    Accepted,
    Rejected,
}

impl ThreadState {
    pub fn new(title: impl Into<String>, worktree: Option<Worktree>) -> Self {
        static CREATED: AtomicU64 = AtomicU64::new(0);
        let now = now_ms();
        let count = CREATED.fetch_add(1, Ordering::Relaxed);
        Self {
            key: format!("t{now:x}-{count:x}"),
            title: title.into(),
            unread: false,
            draft: Default::default(),
            session_id: None,
            delegated_by: None,
            model_name: None,
            thinking: None,
            worktree,
            fork_checkout: None,
            turn_reviews: BTreeMap::new(),
            side_chat: None,
            chat: false,
            transcript_mode: None,
            details_hidden: false,
            model: None,
            created_at: now,
            updated_at: now,
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

/// The user's home directory.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Create the working directory of the projectless chat `key`:
/// `<home>/.harness/chats/<key>`.
pub fn create_chat_dir(home: &Path, key: &str) -> Result<PathBuf> {
    let dir = home.join(".harness").join("chats").join(key);
    fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    Ok(dir)
}

fn state_path(store: &micro_session::SessionStore) -> Option<PathBuf> {
    if store.is_in_memory() {
        return None;
    }
    if micro_session::default_root().is_ok_and(|root| root == store.root()) {
        Some(SettingsStore::config_dir().join("state.json"))
    } else {
        Some(store.root().join("harness-state.json"))
    }
}

pub fn load(store: &micro_session::SessionStore) -> Option<AppState> {
    let path = state_path(store)?;
    let text = fs::read_to_string(&path).ok()?;
    match serde_json::from_str(&text) {
        Ok(state) => Some(state),
        Err(error) => {
            log::warn!("ignoring invalid {}: {error}", path.display());
            None
        }
    }
}

pub fn save(store: &micro_session::SessionStore, state: &AppState) -> Result<()> {
    let Some(path) = state_path(store) else {
        return Ok(());
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(state)?;
    // Write then rename, so a crash never leaves a half-written file.
    let partial = path.with_extension("json.partial");
    fs::write(&partial, text).with_context(|| format!("failed to write {}", partial.display()))?;
    fs::rename(&partial, &path).with_context(|| format!("failed to replace {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::TabIcon;

    #[test]
    fn skipping_session_restore_keeps_window_preferences_and_the_saved_conversation() {
        let saved = AppState {
            sidebar_width: 264.,
            active_thread: Some("example".into()),
            panel_tabs: vec![SavedSurface::Files],
            selected_surface: Some(SavedSurface::Files),
            diff_open: true,
            ..AppState::default()
        };
        let mut launch = saved.clone();
        launch.use_session(AppState::default());
        assert_eq!(launch.sidebar_width, 264.);
        assert!(
            launch.active_thread.is_none() && launch.panel_tabs.is_empty() && !launch.diff_open
        );
        launch.sidebar_width = 300.;
        launch.use_session(saved);
        assert_eq!(launch.sidebar_width, 300.);
        assert_eq!(launch.active_thread.as_deref(), Some("example"));
        assert_eq!(launch.panel_tabs, [SavedSurface::Files]);
    }

    fn saved(project: &str, title: &str, style: TabStyle) -> SavedThread {
        SavedThread {
            project: project.into(),
            state: ThreadState::new(title, None),
            style,
        }
    }

    #[test]
    fn a_saved_tab_of_an_unknown_kind_is_skipped_and_the_rest_load() {
        for unknown in [
            serde_json::json!({ "no_such_surface": { "id": 7 } }),
            serde_json::json!({ "plugin": { "id": "board:kanban" } }),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let store = micro_session::SessionStore::new(directory.path());
            let saved = serde_json::json!({
                "active_thread": "example",
                "sidebar_width": 264.0,
                "panel_tabs": ["terminal", unknown, { "file": "/tmp/repo/mod.rs" }],
                "selected_surface": unknown,
                "thread_panels": {
                    "example": { "tabs": [unknown, "files"], "selected": unknown, "maximized": true },
                    "other": { "tabs": ["files"], "selected": "files" },
                },
            });
            fs::write(state_path(&store).unwrap(), saved.to_string()).unwrap();

            let state = load(&store).expect("the state loads");
            assert_eq!(state.active_thread.as_deref(), Some("example"));
            assert_eq!(state.sidebar_width, 264.);
            assert_eq!(
                state.panel_tabs,
                [
                    SavedSurface::Terminal,
                    SavedSurface::File("/tmp/repo/mod.rs".into())
                ]
            );
            assert_eq!(state.selected_surface, None);
            let panel = &state.thread_panels["example"];
            assert_eq!(panel.tabs, [SavedSurface::Files]);
            assert_eq!(panel.selected, None);
            assert!(panel.maximized);
            assert_eq!(
                state.thread_panels["other"].selected,
                Some(SavedSurface::Files)
            );
        }
    }

    #[test]
    fn round_trips_through_json() {
        let mut chat = saved(
            "/home/me/.harness/chats/t1",
            "Question",
            TabStyle::default(),
        );
        chat.state.chat = true;
        let mut worktree = saved("/tmp/repo", "Refactor", TabStyle::default());
        worktree.state.worktree = Some(Worktree {
            path: "/tmp/repo-worktrees/refactor".into(),
            branch: "harness/refactor".into(),
            base: "main".into(),
            repository: "/tmp/repo".into(),
        });
        worktree.state.model = Some(("anthropic".into(), "claude".into()));
        let state = AppState {
            recent_projects: vec!["/tmp/repo".into(), "/tmp/other".into()],
            entries: vec![
                EntryState::Thread(saved(
                    "/tmp/repo",
                    "Fix tests",
                    TabStyle {
                        name: Some("Tests".into()),
                        color: Some(TabColor::Green),
                        icon: Some(TabIcon::Flask),
                        pinned: true,
                        settled: false,
                    },
                )),
                EntryState::Group(GroupState {
                    name: "Research".into(),
                    color: Some(TabColor::Blue),
                    collapsed: true,
                    threads: vec![chat, worktree],
                }),
            ],
            active_thread: Some("t1".into()),
            sidebar_open: true,
            sidebar_width: 260.,
            sidebar_project_scope: vec!["/tmp/repo".into()],
            collapsed_projects: [PathBuf::from("/tmp/repo")].into(),
            pinned_projects: [PathBuf::from("/tmp/repo")].into(),
            settled_expanded: true,
            diff_open: false,
            diff_width: 480.,
            terminal_open: false,
            terminal_height: 240.,
            terminal_width: 480.,
            terminal_dock: TerminalDock::Right,
            panel_display: PanelDisplay::Hidden,
            panel_tabs: vec![
                SavedSurface::Files,
                SavedSurface::File("/tmp/repo/mod.rs".into()),
            ],
            selected_surface: Some(SavedSurface::Files),
            panel_maximized: false,
            thread_panels: BTreeMap::new(),
            project_conversations: BTreeMap::from([(
                PathBuf::from("/tmp/repo"),
                ProjectConversations {
                    split: true,
                    focused: 1,
                    panels: [
                        ConversationPanel {
                            tabs: vec!["t1".into()],
                            selected: Some("t1".into()),
                        },
                        ConversationPanel {
                            tabs: vec!["t2".into()],
                            selected: Some("t2".into()),
                        },
                    ],
                },
            )]),
        };
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<AppState>(&text).unwrap(), state);
    }

    #[test]
    fn fills_missing_fields_and_ignores_unknown_ones() {
        let partial: AppState =
            serde_json::from_str(r#"{"projects": [{"path": "/a"}], "sidebar_open": true}"#)
                .unwrap();
        assert!(partial.entries.is_empty());
        assert!(partial.recent_projects.is_empty());
        assert!(partial.sidebar_open);
        assert_eq!(project_name(Path::new("/a/b/repo")), "repo");
    }

    #[test]
    fn a_thread_saved_as_an_attempt_loads_as_a_worktree_thread() {
        let mut thread = saved("/tmp/repo", "Refactor", TabStyle::default()).state;
        thread.worktree = Some(Worktree {
            path: "/tmp/repo-worktrees/refactor".into(),
            branch: "harness/refactor".into(),
            base: "main".into(),
            repository: "/tmp/repo".into(),
        });
        let mut json = serde_json::to_value(&thread).unwrap();
        json["attempt"] = serde_json::json!({ "run": "r1", "letter": "A" });
        let thread: ThreadState = serde_json::from_value(json).unwrap();
        assert!(thread.worktree.is_some());
    }

    #[test]
    fn a_thread_saved_with_an_access_level_loads() {
        let saved = serde_json::json!({
            "key": "t1-0",
            "title": "Refactor",
            "unread": true,
            "session_id": "s1",
            "model": ["anthropic", "claude"],
            "thinking": "high",
            "access": "read_only",
            "created_at": 1,
            "updated_at": 2,
        });
        let thread: ThreadState = serde_json::from_value(saved).unwrap();
        assert_eq!(thread.title, "Refactor");
        assert!(thread.unread);
        assert_eq!(thread.session_id.as_deref(), Some("s1"));
        assert_eq!(thread.model, Some(("anthropic".into(), "claude".into())));
        assert_eq!(thread.thinking, Some(ThinkingLevel::High));
        assert_eq!((thread.created_at, thread.updated_at), (1, 2));
        let resaved = serde_json::to_value(&thread).unwrap();
        assert_eq!(resaved.get("access"), None);
    }

    #[test]
    fn chat_directories_live_under_the_harness_home() {
        let home = tempfile::tempdir().unwrap();
        let dir = create_chat_dir(home.path(), "t1-0").unwrap();
        assert_eq!(dir, home.path().join(".harness/chats/t1-0"));
        assert!(dir.is_dir());
        assert_eq!(create_chat_dir(home.path(), "t1-0").unwrap(), dir);
    }
}
