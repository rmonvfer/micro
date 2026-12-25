//! The active thread’s workspace, repository, related work, and resource details.
mod blocks;
mod controls;
mod data;
mod lineage;
mod menus;
pub(crate) mod quota;
pub(crate) use quota::init_usage_limits;
mod sorting;

use controls::{caption, DetailRow};

use crate::{
    automations::{Automation, Automations},
    settings::{Settings, SettingsStore},
    store::TerminalDock,
    text_input::TextInput,
    theme::ActiveThemeExt,
    thread::Thread,
    workspace::{SurfaceTab, Workspace},
};
use data::{Checkout, LocalServer, MachineLoad, ProjectScript};
use gpui::{
    div, prelude::*, Anchor, AnyElement, App, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, MouseButton, MouseDownEvent, Pixels, Point, ScrollHandle, Size,
    Subscription, Window,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

pub(crate) struct DetailItem {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) default_visible: bool,
}

macro_rules! items {
    ($(($id:literal,$label:literal,$default:expr)),* $(,)?) => {
        &[$(DetailItem {id:$id,label:$label,default_visible:$default}),*]
    };
}
pub(crate) const DETAIL_ITEMS: &[DetailItem] = items![
    ("environment", "Environment and worktree", true),
    ("openIn", "Open in editor", true),
    ("scripts", "Project scripts", true),
    ("branch", "Branch and pull request", true),
    ("gitActions", "Git actions", true),
    ("repositories", "Repositories", true),
    ("changes", "Changes", true),
    ("servers", "Servers", true),
    ("automations", "Automations", true),
    ("lineage", "Lineage", true),
    ("sideChats", "Side chats", true),
    ("tasks", "Agent tasks", false),
    ("usage", "Usage limits", false),
    ("context", "Context window", true),
    ("machineLoad", "Machine load", false),
];

impl DetailItem {
    pub(crate) fn enabled(&self, settings: &Settings) -> bool {
        settings
            .thread_details_items
            .get(self.id)
            .copied()
            .unwrap_or(self.default_visible)
    }
    pub(crate) fn toggle(&self, settings: &mut Settings) {
        let enabled = !self.enabled(settings);
        if enabled == self.default_visible {
            settings.thread_details_items.remove(self.id);
        } else {
            settings
                .thread_details_items
                .insert(self.id.to_owned(), enabled);
        }
    }
}

pub(crate) fn reset_items(settings: &mut Settings) {
    settings.thread_details_items.clear();
    settings.thread_details_order.clear();
}

pub(crate) fn customized_items(settings: &Settings) -> bool {
    DETAIL_ITEMS
        .iter()
        .any(|item| item.enabled(settings) != item.default_visible)
        || sorting::customized(settings)
}

fn visible(id: &str, cx: &App) -> bool {
    DETAIL_ITEMS
        .iter()
        .find(|item| item.id == id)
        .is_some_and(|item| item.enabled(SettingsStore::get(cx)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Workspace,
    Editors,
    Scripts,
    AddScript,
    Branch,
    Git,
    Customize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Density {
    Full,
    Compact,
    Essential,
}

#[derive(Clone)]
enum Action {
    Menu(Menu),
    Back,
    Copy(String),
    Reveal(PathBuf),
    Editor(String),
    OpenEditor,
    Terminal,
    FocusTerminal(TerminalDock),
    Changes,
    Merge,
    PullRequest,
    DiscardWorktree,
    Usage,
    Script(String),
    SaveScript,
    OpenServer(u16),
    Run(Automation),
    SideChat(Entity<Thread>, bool),
    Child(String, bool),
    Parent(String),
    Refresh,
    Visibility(&'static DetailItem),
    ResetVisibility,
    ToggleTasks,
    TogglePreviousAgents,
}

#[derive(Clone)]
enum WorkspaceAction {
    Terminal,
    FocusTerminal(TerminalDock),
    Changes,
    Merge,
    PullRequest,
    DiscardWorktree,
    Usage,
    Script(String),
    Run(Automation),
    SideChat(Entity<Thread>, bool),
    Child(String, bool),
    Parent(String),
}

#[derive(Clone, PartialEq, Eq)]
struct SnapshotQuery {
    cwd: PathBuf,
    checkout: bool,
    scripts: bool,
    editors: bool,
    servers: bool,
    load: bool,
}

impl SnapshotQuery {
    fn for_thread(thread: &Thread, cx: &App) -> Self {
        Self {
            cwd: thread.cwd(),
            checkout: !thread.state.chat
                && ["branch", "gitActions", "changes", "repositories"]
                    .iter()
                    .any(|id| visible(id, cx)),
            scripts: !thread.state.chat && visible("scripts", cx),
            editors: visible("openIn", cx),
            servers: visible("servers", cx) && thread.state.session_id.is_some(),
            load: visible("machineLoad", cx),
        }
    }
}

#[derive(Default)]
struct Snapshot {
    checkout: Option<Checkout>,
    scripts: Vec<ProjectScript>,
    script_error: Option<String>,
    editors: Vec<String>,
    servers: Vec<LocalServer>,
    load: MachineLoad,
}

impl Snapshot {
    fn read(query: &SnapshotQuery) -> Self {
        let path = &query.cwd;
        let scripts = if query.scripts {
            data::project_scripts(path)
        } else {
            Ok(Vec::new())
        };
        let (scripts, script_error) = match scripts {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let editors = ["Visual Studio Code", "Cursor", "Zed", "Xcode"]
            .into_iter()
            .filter(|_| query.editors)
            .filter(|name| {
                Path::new("/Applications")
                    .join(format!("{name}.app"))
                    .is_dir()
                    || crate::store::home_dir().is_some_and(|home| {
                        home.join("Applications")
                            .join(format!("{name}.app"))
                            .is_dir()
                    })
            })
            .map(str::to_owned)
            .collect();
        Self {
            checkout: query.checkout.then(|| Checkout::read(path)).flatten(),
            scripts,
            script_error,
            editors,
            servers: Vec::new(),
            load: if query.load {
                MachineLoad::read(path)
            } else {
                MachineLoad::default()
            },
        }
    }
}

#[derive(PartialEq)]
struct SideChatRow {
    thread: Entity<Thread>,
    title: String,
    running: bool,
}

pub(super) struct ThreadDetails {
    thread: Entity<Thread>,
    snapshot: Snapshot,
    query: Option<SnapshotQuery>,
    refreshed: Option<Instant>,
    pending: bool,
    menu: Option<Menu>,
    context_section: Option<usize>,
    hovered_allowance: Option<&'static str>,
    note: Option<String>,
    script_name: Entity<TextInput>,
    script_command: Entity<TextInput>,
    saving_script: bool,
    tasks_expanded: bool,
    previous_agents_expanded: bool,
    parent_title: Option<String>,
    scroll: ScrollHandle,
    sorting: sorting::BlockSorting,
    focus: FocusHandle,
    available_height: Pixels,
    popover_open: bool,
    context_at: Option<Point<Pixels>>,
    viewport: Size<Pixels>,
    side_chats: Vec<SideChatRow>,
    terminals: Vec<(TerminalDock, String, bool)>,
    _subscriptions: Vec<Subscription>,
}
impl EventEmitter<WorkspaceAction> for ThreadDetails {}

impl Workspace {
    pub(super) fn render_thread_details(
        &mut self,
        available_height: Pixels,
        popover_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(thread) = self.active.clone() else {
            return div().into_any_element();
        };
        let parent_title = thread
            .read(cx)
            .state
            .delegated_by
            .as_deref()
            .and_then(|id| self.thread_for_session(id, cx))
            .map(|parent| self.thread_title(&parent, cx));
        let parent_key = &thread.read(cx).state.key;
        let mut side_chats: Vec<_> = self
            .threads
            .values()
            .filter(|child| {
                child
                    .read(cx)
                    .state
                    .side_chat
                    .as_ref()
                    .is_some_and(|origin| &origin.parent_key == parent_key)
            })
            .map(|child| SideChatRow {
                thread: child.clone(),
                title: self.thread_title(child, cx),
                running: child.read(cx).is_running(),
            })
            .collect();
        side_chats.sort_by(|a, b| {
            let a = &a.thread.read(cx).state;
            let b = &b.thread.read(cx).state;
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.key.cmp(&b.key))
        });
        let terminals = self.details_terminals(thread.entity_id(), cx);
        if self
            .thread_details
            .as_ref()
            .is_none_or(|(view, _)| view.read(cx).thread != thread)
        {
            let view = cx.new(|cx| ThreadDetails::new(thread.clone(), window, cx));
            let subscription = cx.subscribe_in(
                &view,
                window,
                move |workspace, view, action: &WorkspaceAction, window, cx| {
                    if workspace.active.as_ref() != Some(&view.read(cx).thread) {
                        return;
                    }
                    match action {
                        WorkspaceAction::Terminal => {
                            workspace.select_surface(SurfaceTab::Terminal, window, cx)
                        }
                        WorkspaceAction::FocusTerminal(dock) => {
                            workspace.focus_details_terminal(*dock, window, cx)
                        }
                        WorkspaceAction::Changes => {
                            workspace.select_surface(SurfaceTab::Diff, window, cx)
                        }
                        WorkspaceAction::DiscardWorktree => workspace.discard_worktree(window, cx),
                        WorkspaceAction::Merge => workspace.merge_worktree(window, cx),
                        WorkspaceAction::PullRequest => workspace.open_pull_request(window, cx),
                        WorkspaceAction::Usage => workspace.open_usage(window, cx),
                        WorkspaceAction::Run(a) => workspace.run_automation(a, window, cx),
                        WorkspaceAction::SideChat(thread, alternate) => {
                            workspace.open_side_thread(thread.clone(), *alternate, window, cx)
                        }
                        WorkspaceAction::Child(id, alternate) => {
                            let parent = view.read(cx).thread.clone();
                            workspace.open_delegated_thread(
                                &parent,
                                id.clone(),
                                *alternate,
                                window,
                                cx,
                            );
                        }
                        WorkspaceAction::Parent(id) => {
                            workspace.open_parent_thread(id.clone(), window, cx)
                        }
                        WorkspaceAction::Script(command) => {
                            workspace.run_thread_script(command.clone(), window, cx)
                        }
                    }
                },
            );
            self.thread_details = Some((view, subscription));
        }
        let view = self.thread_details.as_ref().unwrap().0.clone();
        let current = view.read(cx);
        if current.side_chats != side_chats
            || current.terminals != terminals
            || current.parent_title != parent_title
            || current.available_height != available_height
            || current.popover_open != popover_open
        {
            view.update(cx, |details, cx| {
                if popover_open && !details.popover_open {
                    window.focus(&details.focus, cx);
                }
                details.popover_open = popover_open;
                details.available_height = available_height;
                details.side_chats = side_chats;
                details.terminals = terminals;
                details.parent_title = parent_title;
                cx.notify();
            });
        }
        view.into_any_element()
    }
}

impl ThreadDetails {
    pub(super) fn has_open_menu(&self) -> bool {
        self.menu.is_some() || self.sorting.active()
    }

    fn new(thread: Entity<Thread>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![
            cx.observe(&thread, |_, _, cx| cx.notify()),
            cx.observe_global::<SettingsStore>(|_, cx| cx.notify()),
            cx.observe_global::<Automations>(|_, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.refreshed = None;
                    cx.notify();
                } else if this.sorting.active() {
                    this.sorting.cancel();
                    cx.notify();
                }
            }),
        ];
        if let Some(cache) = quota::cache(cx) {
            subscriptions.push(cx.observe(&cache, |_, _, cx| cx.notify()));
        }
        Self {
            thread,
            snapshot: Snapshot::default(),
            query: None,
            refreshed: None,
            pending: false,
            menu: None,
            context_section: None,
            hovered_allowance: None,
            note: None,
            script_name: cx.new(|cx| TextInput::new("Script name", cx)),
            script_command: cx.new(|cx| TextInput::new("Command", cx)),
            saving_script: false,
            tasks_expanded: false,
            previous_agents_expanded: false,
            parent_title: None,
            scroll: ScrollHandle::new(),
            sorting: sorting::BlockSorting::new(cx),
            focus: cx.focus_handle(),
            available_height: Pixels::MAX,
            popover_open: false,
            context_at: None,
            viewport: window.viewport_size(),
            side_chats: Vec::new(),
            terminals: Vec::new(),
            _subscriptions: subscriptions,
        }
    }
    fn shows_codex_usage(&self, cx: &App) -> bool {
        visible("usage", cx)
            && self
                .thread
                .read(cx)
                .model_identity()
                .is_some_and(|(provider, _)| {
                    micro_auth::canonical_provider(provider) == micro_auth::OPENAI_CODEX
                })
    }

    fn refresh(&mut self, force_servers: bool, cx: &mut Context<Self>) {
        const REFRESH_PERIOD: Duration = Duration::from_secs(8);
        let query = SnapshotQuery::for_thread(self.thread.read(cx), cx);
        if self.query.as_ref() != Some(&query) {
            self.snapshot = Snapshot::default();
            self.query = Some(query.clone());
            self.refreshed = None;
        }
        if !(query.checkout || query.scripts || query.editors || query.servers || query.load) {
            return;
        }
        if self.pending
            || self
                .refreshed
                .is_some_and(|time| time.elapsed() < REFRESH_PERIOD)
        {
            return;
        }
        self.pending = true;
        cx.spawn(async move |this, cx| {
            let servers = query.servers.then(|| {
                let cwd = query.cwd.clone();
                crate::tokio_bridge::Tokio::spawn(cx, async move {
                    data::local_servers(&cwd, force_servers).await
                })
            });
            let (query, mut snapshot) = cx
                .background_executor()
                .spawn(async move {
                    let snapshot = Snapshot::read(&query);
                    (query, snapshot)
                })
                .await;
            if let Some(servers) = servers {
                snapshot.servers = servers.await.unwrap_or_default();
            }
            if this
                .update(cx, |this, cx| {
                    this.pending = false;
                    if this.query.as_ref() == Some(&query) {
                        this.snapshot = snapshot;
                        this.refreshed = Some(Instant::now());
                    }
                    cx.notify();
                })
                .is_ok()
            {
                cx.background_executor().timer(REFRESH_PERIOD).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }
    fn action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.note = None;
        match action {
            Action::Menu(m) => {
                self.menu = if self.menu == Some(m) { None } else { Some(m) };
                if self.menu == Some(Menu::AddScript) {
                    window.focus(&self.script_name.focus_handle(cx), cx);
                } else if self.menu.is_some() {
                    window.focus(&self.focus, cx);
                }
            }
            Action::Back => {
                self.menu = None;
                window.focus(&self.focus, cx);
            }
            Action::TogglePreviousAgents => {
                self.previous_agents_expanded = !self.previous_agents_expanded
            }
            Action::ToggleTasks => self.tasks_expanded = !self.tasks_expanded,
            Action::Refresh => {
                self.refreshed = None;
                self.menu = None;
                if self.shows_codex_usage(cx) {
                    quota::refresh(true, cx);
                }
                self.refresh(true, cx);
            }
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.menu = None;
            }
            Action::Reveal(path) => {
                cx.reveal_path(&path);
                self.menu = None;
            }
            Action::OpenEditor => {
                if let Some(editor) = self.editor(cx) {
                    self.action(Action::Editor(editor), window, cx);
                } else {
                    cx.open_with_system(&self.thread.read(cx).cwd());
                }
            }
            Action::Editor(name) => {
                let cwd = self.thread.read(cx).cwd();
                if self.snapshot.editors.contains(&name) {
                    let result = Command::new("open").args(["-a", &name]).arg(&cwd).spawn();
                    match result {
                        Ok(mut child) => {
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = child.wait();
                                })
                                .detach();
                            SettingsStore::update(cx, |s| s.thread_details_editor = Some(name));
                        }
                        Err(e) => self.note = Some(e.to_string()),
                    }
                }
                self.menu = None;
            }
            Action::SaveScript => {
                if self.saving_script {
                    return;
                }
                let cwd = self.thread.read(cx).cwd();
                let name = self.script_name.read(cx).text().to_owned();
                let command = self.script_command.read(cx).text().to_owned();
                self.saving_script = true;
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { data::add_script(&cwd, &name, &command) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.saving_script = false;
                        match result {
                            Ok(()) => {
                                if this.menu == Some(Menu::AddScript) {
                                    this.menu = Some(Menu::Scripts);
                                }
                                this.refreshed = None;
                                this.script_name
                                    .update(cx, |input, cx| input.set_text("", cx));
                                this.script_command
                                    .update(cx, |input, cx| input.set_text("", cx));
                            }
                            Err(e) => this.note = Some(e.to_string()),
                        };
                        cx.notify();
                    });
                })
                .detach();
            }
            Action::Visibility(item) => SettingsStore::update(cx, |s| item.toggle(s)),
            Action::ResetVisibility => SettingsStore::update(cx, reset_items),
            Action::OpenServer(port) => cx.open_url(&format!("http://localhost:{port}")),
            action => {
                let event = match action {
                    Action::Terminal => WorkspaceAction::Terminal,
                    Action::FocusTerminal(dock) => WorkspaceAction::FocusTerminal(dock),
                    Action::Changes => WorkspaceAction::Changes,
                    Action::DiscardWorktree => WorkspaceAction::DiscardWorktree,
                    Action::Merge => WorkspaceAction::Merge,
                    Action::PullRequest => WorkspaceAction::PullRequest,
                    Action::Usage => {
                        self.hovered_allowance = None;
                        WorkspaceAction::Usage
                    }
                    Action::Run(a) => WorkspaceAction::Run(a),
                    Action::Script(s) => WorkspaceAction::Script(s),
                    Action::SideChat(t, alternate) => WorkspaceAction::SideChat(t, alternate),
                    Action::Child(id, alternate) => WorkspaceAction::Child(id, alternate),
                    Action::Parent(id) => WorkspaceAction::Parent(id),
                    _ => unreachable!(),
                };
                self.menu = None;
                cx.emit(event);
            }
        }
        cx.notify();
    }
    fn editor(&self, cx: &App) -> Option<String> {
        SettingsStore::get(cx)
            .thread_details_editor
            .as_ref()
            .filter(|name| self.snapshot.editors.contains(name))
            .or_else(|| self.snapshot.editors.first())
            .cloned()
    }
}

impl Render for ThreadDetails {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.shows_codex_usage(cx) {
            self.hovered_allowance = None;
        } else if window.is_window_active() {
            quota::refresh(false, cx);
        }
        // Window activation invalidates the snapshot. Avoid polling Git and server
        // state while the panel is in the background.
        if window.is_window_active() || self.query.is_none() {
            self.refresh(false, cx);
        }
        self.viewport = window.viewport_size();
        let theme = cx.theme().clone();
        let (density, sections) = self.fitting_sections(&theme, window, cx);
        self.context_section = sections
            .iter()
            .position(|section| section.ids().any(|id| id == sorting::BlockId::Context));
        let context_expanded = self.context_section.is_some()
            && SettingsStore::get(cx).thread_details_context_expanded;
        let anchor_visible = match self.menu {
            Some(Menu::Workspace) => density == Density::Full && visible("environment", cx),
            Some(Menu::Editors) => density != Density::Essential && visible("openIn", cx),
            Some(Menu::Git) => density == Density::Full && visible("gitActions", cx),
            Some(Menu::Branch) => visible("branch", cx),
            Some(Menu::AddScript | Menu::Scripts) => visible("scripts", cx),
            _ => true,
        };
        if !anchor_visible {
            self.menu = None;
        }
        let empty = sections.is_empty();
        self.sorting.set_visible(&sections, cx);
        self.scroll_while_dragging(window, cx);
        div()
            .id("thread-details-content")
            .track_focus(&self.focus)
            .max_h(self.available_height)
            .min_w_0()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.context_at = Some(event.position);
                    this.menu = Some(Menu::Customize);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .when(self.menu.is_some() || context_expanded, |card| {
                card.on_key_down(
                    cx.listener(|details, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key != "escape" || details.sorting.active() {
                            return;
                        }
                        if details.menu.is_some() {
                            details.action(Action::Back, window, cx);
                        } else {
                            SettingsStore::update(cx, |settings| {
                                settings.thread_details_context_expanded = false;
                            });
                            window.focus(&details.focus, cx);
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }),
                )
            })
            .child(
                div()
                    .id("thread-details-scroll")
                    .debug_selector(|| "thread-details-scroll".into())
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(
                        sections
                            .into_iter()
                            .enumerate()
                            .map(|(i, section)| section.render(i > 0, density, self, &theme, cx)),
                    )
                    .children(self.note.as_ref().map(|s| caption(s, &theme)))
                    .when(empty, |card| {
                        let button = DetailRow::new(
                            "thread-details-select",
                            "settings-2",
                            "Choose what to show",
                            Action::Menu(Menu::Customize),
                        )
                        .render(&theme, cx);
                        card.child(
                            div()
                                .p(theme.spacing(crate::theme::DynamicSpacing::Base08))
                                .child(button),
                        )
                    }),
            )
            .children(self.sorting_overlay(&theme, cx))
            .when(self.menu.is_some(), |card| {
                card.child(self.menu_backdrop(cx))
            })
            .when(self.menu == Some(Menu::Customize), |card| {
                card.when_some(self.context_at, |card, point| {
                    card.child(self.menu_popup(
                        Some(point),
                        Anchor::TopLeft,
                        self.customize_rows(&theme, cx),
                        &theme,
                        cx,
                    ))
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dev-control")]
    use crate::{
        automations,
        engine::{self, Command, CommandSource, SessionInfo, SlashCommand},
        settings::UiDensity,
        store::ThreadState,
        theme::{self, ButtonSize, DynamicSpacing, IconSize},
        thread::{ThreadEvent, ThreadStatus},
        transcript::Entry,
    };
    #[cfg(feature = "dev-control")]
    use gpui::{point, px, size, Modifiers, TestAppContext};
    #[cfg(feature = "dev-control")]
    use micro_types::{ThinkingLevel, Usage};

    #[cfg(feature = "dev-control")]
    #[test]
    fn details_context_meter_expands_inline_and_dispatches_compaction() {
        let project = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (details, cx) = app.add_window_view(|window, cx| {
            let thread =
                cx.new(|_| Thread::new(project.path().into(), ThreadState::new("Details", None)));
            ThreadDetails::new(thread, window, cx)
        });
        cx.simulate_resize(size(px(280.), px(480.)));
        let mut commands = cx.update(|_, cx| {
            let thread = details.read(cx).thread.clone();
            let commands = thread.update(cx, Thread::test_start_follow_up_turn);
            thread.update(cx, |thread, cx| {
                thread.status = ThreadStatus::Idle;
                thread.info = Some(SessionInfo {
                    id: "session".into(),
                    provider: "test".into(),
                    model_id: "test-model".into(),
                    model_name: "Test model".into(),
                    context_window: 128_000,
                    auto_compact_at: Some(110_000),
                    thinking: ThinkingLevel::Off,
                    thinking_levels: vec![ThinkingLevel::Off],
                    commands: vec![SlashCommand {
                        name: "compact".into(),
                        argument: None,
                        description: "Compact the conversation".into(),
                        source: CommandSource::Micro,
                    }],
                });
                thread.transcript.last_usage = Usage {
                    input: 12_000,
                    cache_read: 72_000,
                    cache_write: 20_000,
                    output: 4_000,
                };
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: "Previous prompt".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                });
                cx.emit(ThreadEvent::Updated);
            });
            commands
        });
        cx.run_until_parked();

        let meter = cx.debug_bounds("details-context-meter").unwrap();
        let label = cx.debug_bounds("details-context-label").unwrap();
        let grip = cx.debug_bounds("details-grip-context").unwrap();
        assert!(label.left() >= grip.right());
        let modifiers = Modifiers::default();
        cx.simulate_click(meter.center(), modifiers);
        let breakdown = cx.debug_bounds("details-context-breakdown").unwrap();
        assert!(breakdown.top() >= meter.bottom());
        assert!(breakdown.left() >= meter.left() && breakdown.right() <= meter.right());
        assert!(cx.debug_bounds("context-popover").is_none());
        assert_eq!(cx.debug_bounds("details-context-meter"), Some(meter));
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("details-context-breakdown").is_none());

        cx.simulate_click(meter.center(), modifiers);
        assert!(cx.debug_bounds("details-context-breakdown").is_some());
        cx.simulate_click(point(px(2.), px(400.)), modifiers);
        assert!(cx.debug_bounds("details-context-breakdown").is_some());
        cx.simulate_click(meter.center(), modifiers);
        assert!(cx.debug_bounds("details-context-breakdown").is_none());
        assert!(commands.try_recv().is_err());

        cx.simulate_click(meter.center(), modifiers);
        let button = cx.debug_bounds("context-compact-session").unwrap();
        cx.simulate_click(button.center(), modifiers);
        assert!(matches!(commands.try_recv().unwrap(), Command::Slash(line) if line == "/compact"));
        assert!(commands.try_recv().is_err());
        assert!(cx.debug_bounds("details-context-breakdown").is_none());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn workspace_disclosure_is_persisted_and_empty_sections_are_hidden() {
        let project = tempfile::tempdir().unwrap();
        let settings_path = project.path().join("settings.json");
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(settings_path.clone(), cx);
            theme::init(cx);
            automations::init(cx);
        });
        let (details, cx) = app.add_window_view(|window, cx| {
            let thread =
                cx.new(|_| Thread::new(project.path().into(), ThreadState::new("Details", None)));
            ThreadDetails::new(thread, window, cx)
        });
        cx.simulate_resize(size(px(280.), px(680.)));
        cx.run_until_parked();
        let workspace = cx
            .debug_bounds("details-section-workspace")
            .unwrap()
            .center();
        assert!(cx.debug_bounds("thread-workspace").is_some());
        assert!(cx.debug_bounds("details-section-changes").is_none());
        assert!(cx.debug_bounds("details-section-activity").is_none());
        cx.simulate_click(workspace, Modifiers::default());
        let header = cx.debug_bounds("details-header-workspace").unwrap();
        let button = cx.debug_bounds("details-section-workspace").unwrap();
        let inset = button.left() - header.left();
        assert!(inset > px(0.));
        for side in [
            button.top() - header.top(),
            header.bottom() - button.bottom(),
            header.right() - button.right(),
        ] {
            assert!((side - inset).abs() <= px(1.));
        }
        assert!(cx.debug_bounds("thread-workspace").is_none());

        details.update(cx, |details, cx| {
            details.terminals = vec![(TerminalDock::Right, "Shell".into(), true)];
            cx.notify();
        });
        let activity = cx
            .debug_bounds("details-section-activity")
            .unwrap()
            .center();
        assert!(cx.debug_bounds("thread-terminal-Panel").is_some());
        cx.simulate_click(activity, Modifiers::default());
        assert!(cx.debug_bounds("thread-terminal-Panel").is_none());

        let saved: Settings =
            serde_json::from_slice(&std::fs::read(&settings_path).unwrap()).unwrap();
        assert!(saved
            .thread_details_collapsed_sections
            .contains("workspace"));
        assert!(saved.thread_details_collapsed_sections.contains("activity"));
        let mut reopened = TestAppContext::single();
        reopened.update(|cx| {
            SettingsStore::init_at(settings_path, cx);
            theme::init(cx);
            automations::init(cx);
        });
        let (_, cx) = reopened.add_window_view(|window, cx| {
            let thread =
                cx.new(|_| Thread::new(project.path().into(), ThreadState::new("Details", None)));
            ThreadDetails::new(thread, window, cx)
        });
        cx.run_until_parked();
        let workspace = cx
            .debug_bounds("details-section-workspace")
            .unwrap()
            .center();
        assert!(cx.debug_bounds("thread-workspace").is_none());
        cx.simulate_click(workspace, Modifiers::default());
        assert!(cx.debug_bounds("thread-workspace").is_some());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn activity_title_and_status_align_with_the_header_at_each_density() {
        for density in [
            UiDensity::Compact,
            UiDensity::Default,
            UiDensity::Comfortable,
        ] {
            let project = tempfile::tempdir().unwrap();
            let mut app = TestAppContext::single();
            let (inset, gap, padding, icon, line) = app.update(|cx| {
                SettingsStore::init_at(project.path().join("settings.json"), cx);
                SettingsStore::update(cx, |settings| settings.density = density);
                theme::init(cx);
                automations::init(cx);
                let theme = cx.theme();
                let spacing = |size| theme.spacing(size).to_pixels(theme.ui_rem_size);
                (
                    spacing(DynamicSpacing::Base08),
                    spacing(DynamicSpacing::Base06),
                    spacing(DynamicSpacing::Base04),
                    IconSize::XSmall.px(theme),
                    ButtonSize::Compact.rems().to_pixels(theme.ui_rem_size),
                )
            });
            let (_, cx) = app.add_window_view(|window, cx| {
                SettingsStore::apply_ui_rem_size(window, cx);
                let thread = cx.new(|_| {
                    let mut thread =
                        Thread::new(project.path().into(), ThreadState::new("Details", None));
                    thread.status = ThreadStatus::Running;
                    thread.transcript.entries.push(Entry::User {
                        timestamp: 0,
                        text: "Verify the activity rail at narrow widths ".repeat(4),
                        images: Vec::new(),
                        files: Vec::new(),
                    });
                    thread
                });
                let mut details = ThreadDetails::new(thread, window, cx);
                details.terminals = vec![(TerminalDock::Right, "Shell".into(), true)];
                details
            });
            cx.simulate_resize(size(px(240.), px(680.)));
            cx.run_until_parked();

            let mut bounds = |name| cx.debug_bounds(name).expect(name);
            let header = bounds("details-header-activity");
            let label = bounds("details-header-label-activity");
            let row = bounds("details-active-agent");
            let grip = bounds("details-grip-agent");
            let title = bounds("activity-title");
            let status = bounds("activity-status");
            let terminals = bounds("details-block-terminals");

            assert_eq!(row.top(), header.bottom());
            assert_eq!(row.left() - header.left(), inset);
            assert_eq!(grip.left(), row.left());
            assert_eq!(grip.size.width, icon);
            assert_eq!(grip.center().y, title.center().y);
            assert_eq!(title.left(), label.left());
            assert_eq!(title.left() - grip.right(), gap);
            assert_eq!(title.left(), status.left());
            assert_eq!(title.right(), status.right());
            assert_eq!(row.right() - status.right(), padding);
            assert_eq!(title.bottom(), status.top());
            assert_eq!(title.size.height, line);
            assert_eq!(status.size.height, line);
            assert_eq!(row.bottom() - status.bottom(), inset);
            assert_eq!(terminals.top(), row.bottom());
        }
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn card_menus_keep_the_rows_in_place_and_density_uses_the_available_height() {
        let project = tempfile::tempdir().unwrap();
        git2::Repository::init(project.path()).unwrap();
        std::fs::write(project.path().join("notes"), "a change").unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
        });
        let (details, cx) = app.add_window_view(|window, cx| {
            let thread =
                cx.new(|_| Thread::new(project.path().into(), ThreadState::new("Details", None)));
            ThreadDetails::new(thread, window, cx)
        });
        cx.simulate_resize(gpui::size(px(280.), px(680.)));
        cx.run_until_parked();
        let environment = cx.debug_bounds("thread-workspace").unwrap();
        let editor = cx.debug_bounds("thread-open-editor").unwrap();
        let scripts = cx.debug_bounds("thread-project-scripts").unwrap();
        cx.simulate_click(environment.center(), Modifiers::default());
        assert!(cx.debug_bounds("thread-details-menu").is_some());
        assert!(cx.debug_bounds("thread-copy-cwd").is_some());
        assert_eq!(cx.debug_bounds("thread-open-editor"), Some(editor));
        assert_eq!(cx.debug_bounds("thread-project-scripts"), Some(scripts));
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("thread-details-menu").is_none());
        cx.simulate_mouse_down(editor.center(), MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(editor.center(), MouseButton::Right, Modifiers::default());
        let toggle = cx.debug_bounds("thread-visible-environment").unwrap();
        cx.simulate_click(toggle.center(), Modifiers::default());
        assert!(cx.debug_bounds("thread-workspace").is_none());
        assert!(cx.debug_bounds("thread-details-menu").is_some());
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("thread-details-menu").is_none());
        cx.update(|_, cx| {
            SettingsStore::update(cx, |settings| settings.thread_details_items.clear())
        });

        details.update(cx, |details, cx| {
            details.available_height = px(210.);
            cx.notify();
        });
        assert!(cx.debug_bounds("thread-workspace").is_none());
        assert!(cx.debug_bounds("thread-open-editor").is_some());
        assert!(cx.debug_bounds("thread-changes").is_some());
        details.update(cx, |details, cx| {
            details.available_height = px(90.);
            cx.notify();
        });
        assert!(cx.debug_bounds("thread-open-editor").is_none());
        assert!(cx.debug_bounds("thread-project-scripts").is_some());
        assert!(
            cx.debug_bounds("thread-details-scroll")
                .unwrap()
                .size
                .height
                <= px(90.)
        );
        details.update(cx, |details, cx| {
            details.available_height = px(600.);
            cx.notify();
        });
        assert!(cx.debug_bounds("thread-workspace").is_some());
        cx.update(|_, cx| {
            SettingsStore::update(cx, |settings| {
                settings
                    .thread_details_items
                    .insert("machineLoad".into(), true);
            })
        });
        cx.run_until_parked();
        details.update(cx, |details, cx| {
            details.snapshot.load = MachineLoad {
                cpu: Some(12.),
                memory: Some(data::Capacity {
                    used: 4 << 30,
                    total: 16 << 30,
                }),
                disk: Some(data::Capacity {
                    used: 540 << 30,
                    total: 1 << 40,
                }),
            };
            cx.notify();
        });
        let tracks = [
            "thread-meter-track-CPU",
            "thread-meter-track-Memory",
            "thread-meter-track-Disk",
        ]
        .map(|name| cx.debug_bounds(name).expect("rendered resource meter"));
        assert!(tracks[0].size.width > px(48.));
        assert!(tracks
            .iter()
            .all(|track| track.left() == tracks[0].left() && track.right() == tracks[0].right()));
    }

    #[test]
    fn settings_and_card_use_the_same_defaults_and_store_only_overrides() {
        let mut settings = Settings::default();
        assert_eq!(DETAIL_ITEMS.len(), 15);
        assert_eq!(
            DETAIL_ITEMS
                .iter()
                .filter(|item| item.enabled(&settings))
                .count(),
            12
        );
        for item in DETAIL_ITEMS {
            item.toggle(&mut settings);
            assert_eq!(item.enabled(&settings), !item.default_visible);
            item.toggle(&mut settings);
        }
        assert!(settings.thread_details_items.is_empty());
    }
}
