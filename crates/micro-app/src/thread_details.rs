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
    text_input::TextInput,
    theme::ActiveThemeExt,
    thread::Thread,
    workspace::{SurfaceTab, Workspace},
};
use data::{Checkout, LocalServer, MachineLoad, ProjectScript};
use gpui::{
    div, prelude::*, px, Anchor, AnyElement, App, ClipboardItem, Context, Entity, EventEmitter,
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
    ("context", "Context window", false),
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
    Changes,
    Merge,
    PullRequest,
    DiscardWorktree,
    Usage,
    Script(String),
    SaveScript,
    OpenServer(u16),
    Run(Automation),
    Related(Entity<Thread>),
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
    Changes,
    Merge,
    PullRequest,
    DiscardWorktree,
    Usage,
    Script(String),
    Run(Automation),
    Related(Entity<Thread>),
    SideChat(Entity<Thread>, bool),
    Child(String, bool),
    Parent(String),
}

#[derive(Clone, PartialEq, Eq)]
struct SnapshotQuery {
    cwd: PathBuf,
    project: bool,
    servers: bool,
    load: bool,
}

impl SnapshotQuery {
    fn for_thread(thread: &Thread, cx: &App) -> Self {
        Self {
            cwd: thread.cwd(),
            project: !thread.state.chat,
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
    fn read(path: &Path, project: bool, servers: bool, load: bool) -> Self {
        let scripts = if project {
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
            checkout: project.then(|| Checkout::read(path)).flatten(),
            scripts,
            script_error,
            editors,
            servers: if servers {
                data::local_servers(path)
            } else {
                Vec::new()
            },
            load: if load {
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
    related: Vec<Entity<Thread>>,
    side_chats: Vec<SideChatRow>,
    plugin_blocks: std::collections::HashMap<String, Entity<crate::plugin::PluginView>>,
    plugin_block_props: std::collections::HashMap<String, serde_json::Value>,
    plugin_blocks_pending: std::collections::HashSet<String>,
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
        let related = thread
            .read(cx)
            .state
            .attempt
            .as_ref()
            .map(|a| self.run_threads(&a.run, cx))
            .unwrap_or_default();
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
                        WorkspaceAction::Changes => {
                            workspace.select_surface(SurfaceTab::Diff, window, cx)
                        }
                        WorkspaceAction::DiscardWorktree => workspace.discard_worktree(window, cx),
                        WorkspaceAction::Merge => workspace.merge_worktree(window, cx),
                        WorkspaceAction::PullRequest => workspace.open_pull_request(window, cx),
                        WorkspaceAction::Usage => workspace.open_usage(window, cx),
                        WorkspaceAction::Run(a) => workspace.run_automation(a, window, cx),
                        WorkspaceAction::Related(thread) => {
                            workspace.activate(thread.clone(), window, cx)
                        }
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
        if current.related != related
            || current.side_chats != side_chats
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
                details.related = related;
                details.side_chats = side_chats;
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
            related: Vec::new(),
            side_chats: Vec::new(),
            plugin_blocks: std::collections::HashMap::new(),
            plugin_block_props: std::collections::HashMap::new(),
            plugin_blocks_pending: std::collections::HashSet::new(),
            _subscriptions: subscriptions,
        }
    }
    fn render_plugin_blocks(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(hub) = crate::plugin::PluginHub::get(cx) else {
            return Vec::new();
        };
        let entries = hub.read(cx).registry().details.clone();
        if entries.is_empty() {
            return Vec::new();
        }
        let thread = self.thread.read(cx);
        let props = serde_json::json!({
            "sessionId": thread.state.session_id,
            "threadId": thread.state.key,
            "project": thread.project.display().to_string(),
        });
        let mut out = Vec::new();
        for entry in entries {
            let key = entry.view.key();
            if let Some(view) = self.plugin_blocks.get(&key).cloned() {
                if self.plugin_block_props.get(&key) != Some(&props) {
                    self.plugin_block_props.insert(key, props.clone());
                    let hub = hub.clone();
                    let view_for_update = view.clone();
                    let props_for_update = props.clone();
                    cx.defer(move |cx| {
                        hub.update(cx, |hub, cx| {
                            hub.update_props(&view_for_update, props_for_update, cx);
                        });
                    });
                }
                out.push(view.into_any_element());
            } else if self.plugin_blocks_pending.insert(key.clone()) {
                let hub = hub.clone();
                let view_entry = entry.view.clone();
                let props_for_mount = props.clone();
                let weak = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.plugin_blocks_pending.remove(&key);
                        if let Some(view) = hub.update(cx, |hub, cx| {
                            hub.mount("thread_details", &view_entry, props_for_mount.clone(), cx)
                        }) {
                            this.plugin_blocks.insert(key.clone(), view);
                            this.plugin_block_props.insert(key, props_for_mount);
                            cx.notify();
                        }
                    });
                });
            }
        }
        out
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

    fn refresh(&mut self, cx: &mut Context<Self>) {
        const REFRESH_PERIOD: Duration = Duration::from_secs(8);
        let query = SnapshotQuery::for_thread(self.thread.read(cx), cx);
        if self.query.as_ref() != Some(&query) {
            self.snapshot = Snapshot::default();
            self.query = Some(query.clone());
            self.refreshed = None;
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
            let (query, snapshot) = cx
                .background_executor()
                .spawn(async move {
                    let snapshot =
                        Snapshot::read(&query.cwd, query.project, query.servers, query.load);
                    (query, snapshot)
                })
                .await;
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
                self.refresh(cx);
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
                    Action::Related(t) => WorkspaceAction::Related(t),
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
        if self.shows_codex_usage(cx) {
            quota::refresh(false, cx);
        } else {
            self.hovered_allowance = None;
        }
        self.refresh(cx);
        self.viewport = window.viewport_size();
        let theme = cx.theme().clone();
        let (density, sections) = self.fitting_sections(&theme, window, cx);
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
        self.sorting.set_visible(&sections);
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
            .when(self.menu.is_some(), |card| {
                card.on_key_down(
                    cx.listener(|details, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            details.action(Action::Back, window, cx);
                            cx.stop_propagation();
                        }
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
                    .children(self.render_plugin_blocks(cx))
                    .children(self.note.as_ref().map(|s| caption(s, &theme)))
                    .when(empty, |card| {
                        let button = DetailRow::new(
                            "thread-details-select",
                            "settings-2",
                            "Choose what to show",
                            Action::Menu(Menu::Customize),
                        )
                        .render(&theme, cx);
                        card.child(div().p(px(8.)).child(button))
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
    use crate::{automations, store::ThreadState, theme};
    #[cfg(feature = "dev-control")]
    use gpui::{Modifiers, TestAppContext};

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
            details.available_height = px(180.);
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
            11
        );
        for item in DETAIL_ITEMS {
            item.toggle(&mut settings);
            assert_eq!(item.enabled(&settings), !item.default_visible);
            item.toggle(&mut settings);
        }
        assert!(settings.thread_details_items.is_empty());
    }
}
