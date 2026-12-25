mod delegated_threads;
mod plugins;
mod workspace_header;
mod workspace_terminal;
use workspace_header::{HeaderControlsPlacement, ThreadNavigationHistory, WorkspacePageHeader};
use workspace_terminal::{TerminalSurface, ThreadTerminal};

mod surface_panel;
pub(super) use surface_panel::{attachment_preview_text, CloseSurface};
mod thread_details_layout;
use thread_details_layout::DetailsPresentation;

use crate::panel_motion::{Easing, PanelMotion};
pub(super) use surface_panel::panel_key_bindings;
pub(crate) use surface_panel::SurfaceTab;
use surface_panel::{DeviceSetupOverlay, RightPanelSheet, SurfaceTools};

mod render;
mod worktrees;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};
use worktrees::inform;

use gpui::{
    actions, deferred, div, prelude::*, px, AnyElement, AnyWindowHandle, App, AsyncApp, ClickEvent,
    Context, CursorStyle, Entity, EntityId, FocusHandle, Focusable, MouseButton, MouseMoveEvent,
    PathPromptOptions, Pixels, Point, PromptLevel, Subscription, Task, WeakEntity, Window,
};

use anyhow::Context as _;

use crate::{
    compare_view::{
        self, attempt_letter, attempt_title, run_members, run_title, worktree_label, CompareEvent,
        CompareView,
    },
    components::{icon, icon_button, toolbar_button, ChatLane},
    diff_view::{DiffView, DiffViewEvent},
    engine::Prompt,
    git::{self, Worktree, WorktreeOptions},
    notifications,
    process_info::shorten_home,
    session_picker::{SavedSession, SessionPicker, SessionPickerEvent},
    settings::SettingsStore,
    settings_page::{SettingsPage, SettingsPageEvent},
    sidebar::SidebarDrop,
    store::{
        self, AppState, Attempt, EntryState, GroupState, PanelDisplay, SavedThread, TerminalDock,
        ThreadPanelState, ThreadState,
    },
    tabs::{Entry, GroupId, Row, TabDestination, TabId, TabLayout, TabStyle},
    terminal_view::Attention,
    text_input::{TextInput, TextInputEvent},
    theme::{self, ActiveThemeExt, Theme},
    thread::{Thread, ThreadEvent, UNTITLED},
    thread_view::{ThreadView, ThreadViewEvent},
};

actions!(
    workspace,
    [
        NewThread,
        NewWorktreeThread,
        AddProject,
        ToggleSidebar,
        ToggleDiff,
        ToggleThreadDetails,
        ToggleTerminal,
        ToggleRightPanel,
        ToggleRightPanelMaximized,
        OpenSettings,
        OpenProviders,
        OpenEarlierSession,
        NextThread,
        PreviousThread,
        Quit
    ]
);

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub(crate) struct OpenBrowserLink(pub String);

const STATE_SAVE_DELAY: Duration = Duration::from_millis(500);
/// Terminal commands running at least this long notify when they finish.
const LONG_COMMAND: Duration = Duration::from_secs(10);
const DIFF_MIN_WIDTH: Pixels = px(320.);
const DIFF_DEFAULT_WIDTH: Pixels = px(520.);
const TERMINAL_MIN_HEIGHT: Pixels = px(120.);
const TERMINAL_DEFAULT_HEIGHT: Pixels = px(260.);
const TERMINAL_MIN_WIDTH: Pixels = px(280.);
const TERMINAL_DEFAULT_WIDTH: Pixels = px(480.);
const TERMINAL_HEADER_HEIGHT: Pixels = px(30.);
/// Room the thread view keeps when panels are dragged wide.
const CONTENT_MIN_SIZE: Pixels = px(360.);

/// Which edge is being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resizing {
    Sidebar {
        start_x: Pixels,
        start_width: Pixels,
        current_x: Pixels,
    },
    Diff,
    /// The top edge of the terminal docked at the bottom.
    Terminal,
    /// The left edge of the terminal docked at the right.
    TerminalSide,
}

/// A sidebar item that can be renamed and colored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Thread(TabId),
    Group(GroupId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuKind {
    /// Where to start a thread.
    NewThread,
    ProjectScope,
    ProjectFolder(PathBuf),
    ProjectSettings(PathBuf),
    ThreadTitle(TabId),
    Thread(TabId),
    ChildSession(TabId, String),
    Group(GroupId),
}

pub(crate) struct ContextMenu {
    pub kind: MenuKind,
    pub position: Point<Pixels>,
    return_focus: Option<FocusHandle>,
}

/// A sidebar item whose name is being edited in place.
pub(crate) struct Renaming {
    pub target: Target,
    pub in_titlebar: bool,
    pub input: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

/// The layout id of a thread.
pub(crate) fn tab_id(thread: &Entity<Thread>) -> TabId {
    TabId::new(thread.entity_id().as_u64())
}

/// The window: a sidebar of threads the user arranges into groups, the open
/// thread, and the diff and terminal panels for it. The arrangement is saved
/// as it changes and restored on the next launch.
pub struct Workspace {
    pub(crate) layout: TabLayout,
    pub(crate) threads: HashMap<TabId, Entity<Thread>>,
    /// Folders threads can be started in, most recently used first.
    pub(crate) recent_projects: Vec<PathBuf>,
    pub(crate) sidebar_project_identities: crate::sidebar::ProjectIdentities,
    pub(crate) active: Option<Entity<Thread>>,
    navigation_history: ThreadNavigationHistory,
    views: HashMap<EntityId, (Entity<ThreadView>, Subscription)>,
    terminals: HashMap<(EntityId, TerminalDock), ThreadTerminal>,
    diff: Option<Entity<DiffView>>,
    details_popover_open: bool,
    details_trigger_focus: FocusHandle,
    details_presentation: DetailsPresentation,
    pub(super) thread_details: Option<(Entity<crate::thread_details::ThreadDetails>, Subscription)>,
    /// The settings page, while it is open in place of the thread.
    settings_page: Option<(Entity<SettingsPage>, Subscription)>,
    /// Active plugin page, while open in place of the thread.
    pub(crate) plugin_page: Option<(String, Entity<crate::plugin::PluginView>, Subscription)>,
    device_setup: Option<DeviceSetupOverlay>,
    /// The attempts of a run side by side, while open in place of the thread.
    compare: Option<(Entity<CompareView>, Subscription)>,
    /// The list of micro's saved sessions, while it is open.
    session_picker: Option<(Entity<SessionPicker>, Subscription)>,
    /// Threads that finished or asked something while out of view.
    pub(crate) unread: HashSet<EntityId>,
    pub(crate) sidebar_open: bool,
    pub(crate) sidebar_width: Pixels,
    pub(crate) sidebar_project_scope: Vec<PathBuf>,
    pub(crate) collapsed_projects: BTreeSet<PathBuf>,
    pub(crate) pinned_projects: BTreeSet<PathBuf>,
    pub(crate) show_all_projects: HashSet<PathBuf>,
    pub(crate) settled_expanded: bool,
    pub(crate) sidebar_scroll: gpui::ScrollHandle,
    diff_open: bool,
    diff_width: Pixels,
    surface_tab: SurfaceTab,
    motion_scope: Option<EntityId>,
    sidebar_motion: PanelMotion,
    surface_motion: PanelMotion,
    terminal_motion: PanelMotion,
    closing_surface_display: PanelDisplay,
    closing_surface_width: Pixels,
    closing_surface_compact: bool,
    route_dialog_motion: PanelMotion,
    details_motion: PanelMotion,
    settling_canvas_width: Option<Pixels>,
    route_backdrop_motion: PanelMotion,
    closing_settings_page: Option<Entity<SettingsPage>>,
    surface_tools: SurfaceTools,
    inactive_thread_panels: BTreeMap<String, ThreadPanelState>,
    panel_display: PanelDisplay,
    launcher_focus: FocusHandle,
    launcher_highlight: Option<SurfaceTab>,
    terminal_open: bool,
    terminal_height: Pixels,
    terminal_width: Pixels,
    panel_terminal_open: bool,
    /// The terminal fills the space the thread normally takes.
    terminal_maximized: bool,
    pub(crate) resizing: Option<Resizing>,
    titlebar_dragging: bool,
    pub(crate) context_menu: Option<ContextMenu>,
    pub(crate) renaming: Option<Renaming>,
    /// Where a drag over the sidebar would land.
    pub(crate) sidebar_drop: Option<SidebarDrop>,
    pub(crate) thread_search: Entity<TextInput>,
    pub(crate) project_search: Entity<TextInput>,
    /// The project a worktree is being made in for a new thread.
    pub(crate) creating_worktree: Option<PathBuf>,
    window: AnyWindowHandle,
    focus_handle: FocusHandle,
    save_task: Option<Task<()>>,
    thread_subscriptions: HashMap<EntityId, Subscription>,
    awake_while_working: crate::settings_page::maintenance::AwakeWhileWorking,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        super::toast::set_active(window.is_window_active(), cx);
        let thread_search = cx.new(TextInput::sidebar_search);
        let project_search = cx.new(|cx| TextInput::new("Search projects…", cx));
        let mut subscriptions = vec![
            cx.observe_global::<super::toast::Toasts>(|_, cx| cx.notify()),
            cx.observe_global::<theme::ActiveTheme>(|_, cx| cx.notify()),
            cx.observe_global::<SettingsStore>(|workspace, cx| {
                workspace.update_sleep_assertion(cx);
                cx.notify();
            }),
            cx.subscribe_in(
                &project_search,
                window,
                |this, input, event, window, cx| match event {
                    TextInputEvent::Changed => cx.notify(),
                    TextInputEvent::Confirmed => {
                        if input.read(cx).text().trim().is_empty() {
                            this.sidebar_project_scope.clear();
                        } else if let Some(first) = this.matching_projects(cx).into_iter().next() {
                            this.sidebar_project_scope = vec![first];
                        } else {
                            return;
                        }
                        this.sidebar_scroll.set_offset(gpui::point(px(0.), px(0.)));
                        this.state_changed(cx);
                        this.close_context_menu(cx);
                        this.focus_active(window, cx);
                    }
                    TextInputEvent::Cancelled => {
                        this.close_context_menu(cx);
                        this.focus_active(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &thread_search,
                window,
                |this, input, event, window, cx| match event {
                    TextInputEvent::Changed => cx.notify(),
                    // Enter opens the first match; Escape clears the search.
                    TextInputEvent::Confirmed => {
                        let first = this.visible_rows(cx).into_iter().find_map(|row| match row {
                            Row::Tab { id, .. } => this.threads.get(&id).cloned(),
                            Row::Group(_) => None,
                        });
                        if let Some(thread) = first {
                            input.update(cx, |input, cx| input.set_text("", cx));
                            this.reveal_search_result(tab_id(&thread));
                            this.activate(thread, window, cx);
                        }
                    }
                    TextInputEvent::Cancelled => {
                        input.update(cx, |input, cx| input.set_text("", cx));
                        this.focus_active(window, cx);
                    }
                },
            ),
            cx.observe_window_activation(window, |workspace, window, cx| {
                super::toast::set_active(window.is_window_active(), cx);
                if window.is_window_active() {
                    crate::panel_motion::sync_system_motion(cx);
                }
                if !window.is_window_active()
                    && matches!(workspace.resizing, Some(Resizing::Sidebar { .. }))
                {
                    workspace.resizing = None;
                    cx.notify();
                }
            }),
            cx.on_app_quit(|workspace, cx| {
                micro_device::device::stop_all_captures();
                let sessions = crate::engine::session_store(cx).clone();
                let state = workspace.snapshot(cx);
                let restore_session = SettingsStore::get(cx).restore_session;
                let mut closing = Vec::new();
                for thread in workspace.threads.values() {
                    if let Some(handle) = thread.update(cx, |thread, _| {
                        thread.shut_down();
                        thread.take_closing_session()
                    }) {
                        closing.push(handle);
                    }
                }
                let handle = crate::engine::handle(cx);
                async move {
                    let save_handle = handle.clone();
                    let _ = save_handle
                        .spawn_blocking(move || {
                            persist_state(&sessions, state, restore_session);
                        })
                        .await;
                    crate::engine::shutdown_all(handle, closing).await;
                }
            }),
        ];
        if let Some(hub) = crate::plugin::PluginHub::get(cx) {
            subscriptions.push(cx.subscribe_in(
                &hub,
                window,
                |this, _, event: &crate::plugin::HubEvent, window, cx| match event {
                    crate::plugin::HubEvent::RegistryChanged => {
                        this.push_plugin_context(cx);
                        cx.notify();
                    }
                    crate::plugin::HubEvent::Harness(req) => {
                        this.handle_plugin_harness(req.clone(), window, cx);
                    }
                    crate::plugin::HubEvent::Notice { title, detail } => {
                        crate::plugin::show_notice(title.clone(), detail.clone(), cx);
                    }
                },
            ));
        }
        let mut workspace = Self {
            layout: TabLayout::default(),
            threads: HashMap::new(),
            recent_projects: Vec::new(),
            sidebar_project_identities: Default::default(),
            active: None,
            navigation_history: ThreadNavigationHistory::default(),
            views: HashMap::new(),
            terminals: HashMap::new(),
            diff: None,
            details_popover_open: false,
            details_trigger_focus: cx.focus_handle().tab_stop(true),
            details_presentation: DetailsPresentation::Popover,
            thread_details: None,
            settings_page: None,
            plugin_page: None,
            device_setup: None,
            compare: None,
            session_picker: None,
            unread: HashSet::new(),
            sidebar_open: true,
            sidebar_width: theme::SIDEBAR_WIDTH,
            sidebar_project_scope: Vec::new(),
            collapsed_projects: BTreeSet::new(),
            pinned_projects: BTreeSet::new(),
            show_all_projects: HashSet::new(),
            settled_expanded: false,
            sidebar_scroll: gpui::ScrollHandle::new(),
            diff_open: false,
            diff_width: DIFF_DEFAULT_WIDTH,
            surface_tab: SurfaceTab::Diff,
            motion_scope: None,
            sidebar_motion: PanelMotion::default(),
            surface_motion: PanelMotion::default(),
            terminal_motion: PanelMotion::default(),
            closing_surface_display: PanelDisplay::Hidden,
            closing_surface_width: px(0.),
            closing_surface_compact: false,
            route_dialog_motion: PanelMotion::default(),
            details_motion: PanelMotion::ease_in_out(),
            settling_canvas_width: None,
            route_backdrop_motion: PanelMotion::ease_in_out(),
            closing_settings_page: None,
            surface_tools: SurfaceTools::default(),
            inactive_thread_panels: BTreeMap::new(),
            panel_display: PanelDisplay::Tabs,
            launcher_focus: cx.focus_handle(),
            launcher_highlight: None,
            terminal_open: false,
            terminal_height: TERMINAL_DEFAULT_HEIGHT,
            terminal_width: TERMINAL_DEFAULT_WIDTH,
            panel_terminal_open: false,
            terminal_maximized: false,
            resizing: None,
            titlebar_dragging: false,
            context_menu: None,
            renaming: None,
            sidebar_drop: None,
            thread_search,
            project_search,
            creating_worktree: None,
            window: window.window_handle(),
            focus_handle: cx.focus_handle(),
            save_task: None,
            thread_subscriptions: HashMap::new(),
            awake_while_working: Default::default(),
            _subscriptions: subscriptions,
        };
        if let Some(mut state) = store::load(crate::engine::session_store(cx)) {
            if !SettingsStore::get(cx).restore_session {
                state.use_session(AppState::default());
            }
            workspace.restore(state, window, cx);
        }
        if workspace.active.is_none() {
            let first = workspace
                .layout
                .ordered_tabs()
                .into_iter()
                .find_map(|id| workspace.threads.get(&id).cloned());
            match first {
                Some(thread) => workspace.activate(thread, window, cx),
                None => workspace.start_thread(None, false, window, cx),
            }
        }
        workspace
    }

    fn restore(&mut self, mut state: AppState, window: &mut Window, cx: &mut Context<Self>) {
        self.inactive_thread_panels = state.take_thread_panels();
        self.sidebar_open = state.sidebar_open;
        self.sidebar_project_scope = state.sidebar_project_scope;
        self.collapsed_projects = state.collapsed_projects;
        self.pinned_projects = state.pinned_projects;
        self.settled_expanded = state.settled_expanded;
        if state.sidebar_width > 0. {
            self.sidebar_width = px(state.sidebar_width).max(theme::SIDEBAR_MIN_WIDTH);
        }
        if state.diff_width > 0. {
            self.diff_width = px(state.diff_width).max(DIFF_MIN_WIDTH);
        }
        self.terminal_open = state.terminal_open && state.terminal_dock == TerminalDock::Bottom;
        if state.terminal_width > 0. {
            self.terminal_width = px(state.terminal_width).max(TERMINAL_MIN_WIDTH);
        }
        if state.terminal_height > 0. {
            self.terminal_height = px(state.terminal_height).max(TERMINAL_MIN_HEIGHT);
        }
        self.recent_projects = state.recent_projects;
        let mut restored = Vec::new();
        // A thread nobody wrote to is not worth keeping, unless it is the
        // one that was open.
        let worth_keeping = |saved: &SavedThread| {
            saved.state.title != UNTITLED
                || !saved.state.draft.is_empty()
                || state.active_thread.as_deref() == Some(saved.state.key.as_str())
        };
        for entry in state.entries {
            match entry {
                EntryState::Thread(saved) if !worth_keeping(&saved) => {}
                EntryState::Thread(saved) => restored.push(self.restore_thread(saved, None, cx)),
                EntryState::Group(group) => {
                    if group.threads.is_empty() {
                        continue;
                    }
                    let id = self.layout.add_group(group.name);
                    if let Some(restoring) = self.layout.group_mut(id) {
                        restoring.color = group.color;
                        restoring.collapsed = group.collapsed;
                    }
                    for saved in group.threads.into_iter().filter(worth_keeping) {
                        restored.push(self.restore_thread(saved, Some(id), cx));
                    }
                }
            }
        }
        let restored_keys: HashSet<_> = restored
            .iter()
            .map(|thread| thread.read(cx).state.key.as_str())
            .collect();
        self.inactive_thread_panels
            .retain(|key, _| restored_keys.contains(key.as_str()));
        let active = restored.into_iter().find(|thread| {
            state.active_thread.as_deref() == Some(thread.read(cx).state.key.as_str())
        });
        if let Some(thread) = active {
            self.activate(thread, window, cx);
        }
    }

    fn restore_thread(
        &mut self,
        saved: SavedThread,
        group: Option<GroupId>,
        cx: &mut Context<Self>,
    ) -> Entity<Thread> {
        if !saved.state.chat && !self.recent_projects.contains(&saved.project) {
            self.recent_projects.push(saved.project.clone());
        }
        let thread = self.add_thread_entity(saved.project, saved.state, cx);
        self.layout.add_tab(tab_id(&thread), saved.style, group);
        thread
    }

    fn add_thread_entity(
        &mut self,
        project: PathBuf,
        state: ThreadState,
        cx: &mut Context<Self>,
    ) -> Entity<Thread> {
        let unread = state.unread;
        let thread = cx.new(|_| Thread::new(project, state));
        if unread {
            self.unread.insert(thread.entity_id());
        }
        let subscription = cx.subscribe(&thread, |this, thread, event, cx| {
            this.handle_thread_event(thread, event, cx)
        });
        self.thread_subscriptions
            .insert(thread.entity_id(), subscription);
        self.threads.insert(tab_id(&thread), thread.clone());
        thread
    }

    /// The name a thread goes by: the user's name for it, or its title.
    pub(crate) fn thread_title(&self, thread: &Entity<Thread>, cx: &App) -> String {
        self.layout
            .style(tab_id(thread))
            .name
            .or_else(|| thread.read(cx).drawings.title.clone())
            .unwrap_or_else(|| thread.read(cx).state.title.clone())
    }

    pub(crate) fn show_in_sidebar(&self, id: TabId, cx: &App) -> bool {
        self.threads.get(&id).is_some_and(|thread| {
            let state = thread.read(cx);
            if state.state.delegated_by.is_some() {
                return false;
            }
            !state.state.chat
                || !is_blank(state)
                || self
                    .terminals
                    .keys()
                    .any(|(id, _)| *id == thread.entity_id())
                || self.layout.style(id) != TabStyle::default()
                || self.layout.group_of(id).is_some()
        })
    }

    pub(crate) fn sidebar_selection(&self, cx: &App) -> Option<TabId> {
        let mut thread = self.active.clone()?;
        for _ in 0..self.threads.len() {
            let Some(parent) = thread.read(cx).state.delegated_by.as_deref() else {
                return Some(tab_id(&thread));
            };
            thread = self.thread_for_session(parent, cx)?;
        }
        None
    }

    pub(crate) fn reveal_search_result(&mut self, id: TabId) {
        if self.layout.style(id).settled {
            self.settled_expanded = true;
        }
        if let Some(group) = self
            .layout
            .group_of(id)
            .and_then(|id| self.layout.group_mut(id))
        {
            group.collapsed = false;
        }
    }

    fn update_sleep_assertion(&mut self, cx: &App) {
        let needed = SettingsStore::get(cx).keep_awake_while_working
            && self
                .threads
                .values()
                .any(|thread| thread.read(cx).is_running());
        self.awake_while_working.set(needed);
    }

    fn handle_thread_event(
        &mut self,
        thread: Entity<Thread>,
        event: &ThreadEvent,
        cx: &mut Context<Self>,
    ) {
        self.update_sleep_assertion(cx);
        match event {
            ThreadEvent::Updated => {
                if self.active.as_ref() == Some(&thread)
                    && let Some(diff) = &self.diff
                {
                    let latest = thread.read(cx).turn_history.latest_checkpoint.clone();
                    diff.update(cx, |diff, cx| diff.set_latest_checkpoint(latest, cx));
                }
                cx.notify();
            }
            ThreadEvent::Draft(_) | ThreadEvent::SendFailed => {}
            ThreadEvent::BrowserRequest(request) => {
                if let Some(request) = request.borrow_mut().take() {
                    self.handle_browser_request(&thread, request, cx);
                }
            }
            ThreadEvent::EditDraft(_) => {
                if self.active.as_ref() == Some(&thread)
                    && let Some(diff) = &self.diff
                {
                    diff.update(cx, |diff, cx| diff.clear_checkpoint(cx));
                }
            }
            ThreadEvent::StateChanged => self.schedule_save(cx),
            ThreadEvent::Finished => {
                if self.active.as_ref() == Some(&thread)
                    && let Some(diff) = &self.diff
                {
                    diff.update(cx, |diff, cx| diff.refresh(cx));
                }
                if thread.read(cx).turn_outcome == crate::thread::TurnOutcome::Failed {
                    self.attend(thread, "encountered an error", cx);
                } else if thread.read(cx).turn_outcome == crate::thread::TurnOutcome::Complete {
                    self.attend(thread, "is done", cx);
                }
            }
            ThreadEvent::NeedsAnswer => self.attend(thread, "needs your answer", cx),
        }
    }

    /// Mark a thread as having news, and notify when the user is elsewhere.
    fn attend(&mut self, thread: Entity<Thread>, what: &str, cx: &mut Context<Self>) {
        let id = thread.entity_id();
        let window_active = cx.active_window() == Some(self.window);
        let side_chat = self.panel_display == PanelDisplay::Tabs
            && self.surface_tab == SurfaceTab::SideChat(tab_id(&thread))
            && self.side_chat_visible(tab_id(&thread), cx);
        let visible = (self.active.as_ref() == Some(&thread) || side_chat) && window_active;
        if visible {
            return;
        }
        if self.active.as_ref() != Some(&thread) {
            self.unread.insert(id);
            thread.update(cx, |thread, _| thread.state.unread = true);
            self.schedule_save(cx);
        }
        cx.notify();
        if crate::settings::SettingsStore::get(cx).notifications && !window_active {
            let title = self.thread_title(&thread, cx);
            notifications::show(id, title, format!("micro {what}"), cx);
        }
    }

    fn thread_view(
        &mut self,
        thread: &Entity<Thread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ThreadView> {
        let id = thread.entity_id();
        match self.views.get(&id) {
            Some((view, _)) => view.clone(),
            None => {
                let view = cx.new(|cx| ThreadView::new(thread.clone(), window, cx));
                let subscription = cx.subscribe_in(&view, window, {
                    let thread = thread.clone();
                    move |this, _, event: &ThreadViewEvent, window, cx| match event {
                        ThreadViewEvent::OpenTurnDiff(checkpoint) => {
                            if this.active.as_ref() == Some(&thread) {
                                this.select_surface(SurfaceTab::Diff, window, cx);
                                if let Some(diff) = &this.diff {
                                    diff.update(cx, |diff, cx| {
                                        diff.set_checkpoint(checkpoint.clone(), cx)
                                    });
                                }
                            }
                        }
                        ThreadViewEvent::OpenAttachment { attachment, text } => {
                            let side_chat = this.panel_display == PanelDisplay::Tabs
                                && this.surface_tab == SurfaceTab::SideChat(tab_id(&thread))
                                && this.side_chat_visible(tab_id(&thread), cx);
                            if this.active.as_ref() == Some(&thread) || side_chat {
                                this.open_attachment_preview(attachment, text, window, cx);
                            }
                        }
                        ThreadViewEvent::OpenChildSession {
                            session_id,
                            alternate,
                        } => this.open_delegated_thread(
                            &thread,
                            session_id.clone(),
                            *alternate,
                            window,
                            cx,
                        ),
                        ThreadViewEvent::ChildSessionMenu {
                            session_id,
                            position,
                        } => {
                            this.open_child_session_menu(
                                tab_id(&thread),
                                session_id.clone(),
                                *position,
                                window,
                                cx,
                            );
                        }
                        ThreadViewEvent::OpenParentSession(parent) => {
                            this.open_parent_thread(parent.clone(), window, cx)
                        }
                        ThreadViewEvent::StartChat => this.start_chat(window, cx),
                        ThreadViewEvent::SideQuestion {
                            text,
                            images,
                            files,
                        } => this.start_side_question(
                            &thread,
                            text.clone(),
                            images.clone(),
                            files.clone(),
                            window,
                            cx,
                        ),
                        ThreadViewEvent::ChooseProject(position) => {
                            this.open_context_menu(MenuKind::NewThread, *position, cx);
                        }
                        ThreadViewEvent::RunAttempts { prompt, models } => {
                            this.run_attempts(&thread, prompt.clone(), models.clone(), window, cx)
                        }
                    }
                });
                self.views.insert(id, (view.clone(), subscription));
                view
            }
        }
    }

    pub(crate) fn activate(
        &mut self,
        thread: Entity<Thread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = thread.entity_id();
        let view = self.thread_view(&thread, window, cx);
        if self.unread.remove(&id) {
            thread.update(cx, |thread, _| thread.state.unread = false);
            self.schedule_save(cx);
        }
        self.settings_page = None;
        self.plugin_page = None;
        self.compare = None;
        let switching = self.active.as_ref() != Some(&thread);
        if switching {
            self.device_setup = None;
            if let Some(diff) = &self.diff {
                diff.update(cx, |diff, cx| diff.clear_checkpoint(cx));
            }
            self.details_popover_open = false;
            if let Some(active) = &self.active {
                let key = active.read(cx).state.key.clone();
                let panel = self.snapshot_thread_panel(cx);
                self.retain_thread_browsers(&key, cx);
                self.inactive_thread_panels.insert(key, panel);
            }
        }
        self.navigation_history.visit(tab_id(&thread));
        let previous = self.active.replace(thread.clone());
        self.context_menu = None;
        window.focus(&view.focus_handle(cx), cx);
        if switching {
            let panel = self
                .inactive_thread_panels
                .remove(&thread.read(cx).state.key)
                .unwrap_or_default();
            self.restore_thread_panel(panel, cx);
        }
        self.retarget_panels(window, cx);
        if switching {
            self.focus_restored_panel(window, cx);
        }
        // Leaving a thread nobody wrote to drops it, the way a new chat that
        // was never sent disappears.
        if let Some(previous) = previous
            && previous != thread
            && is_blank(previous.read(cx))
            && !self.has_thread_browsers(&previous.read(cx).state.key)
        {
            self.forget_thread(&previous, window, cx);
        }
        self.state_changed(cx);
    }

    pub(crate) fn activate_by_entity_id(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(thread) = self.threads.get(&TabId::new(id)).cloned() {
            self.activate(thread, window, cx);
        }
    }

    /// Point the diff and terminal panels at the active thread.
    fn retarget_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.active.clone() else {
            return;
        };
        let cwd = thread.read(cx).cwd();
        self.retarget_files(&cwd, window, cx);
        if self.diff_open {
            let latest = thread.read(cx).turn_history.latest_checkpoint.clone();
            match &self.diff {
                Some(diff) => diff.update(cx, |diff, cx| {
                    diff.set_target(cwd.clone(), None, cx);
                    diff.set_latest_checkpoint(latest, cx);
                }),
                None => {
                    let diff = cx.new(|cx| {
                        let mut diff = DiffView::new(cwd.clone(), None, cx);
                        diff.set_latest_checkpoint(latest, cx);
                        diff
                    });
                    self._subscriptions.push(cx.subscribe(
                        &diff,
                        |this, _, event: &DiffViewEvent, cx| {
                            if let DiffViewEvent::SendPrompt(prompt) = event
                                && let Some(thread) = this.active.clone()
                            {
                                let prompt = prompt.clone();
                                thread.update(cx, |thread, cx| thread.send(prompt, cx));
                            }
                            cx.notify();
                        },
                    ));
                    self.diff = Some(diff);
                }
            }
        }
        if self.terminal_open {
            self.ensure_terminal(&thread, TerminalDock::Bottom, window, cx);
        }
        if self.panel_terminal_open {
            self.ensure_terminal(&thread, TerminalDock::Right, window, cx);
        }
    }

    pub(super) fn run_thread_script(
        &mut self,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.active.clone() else {
            return;
        };
        let cwd = thread.read(cx).cwd();
        let dock = if self.panel_terminal_open && !self.terminal_open {
            TerminalDock::Right
        } else {
            TerminalDock::Bottom
        };
        let result = if let Some(TerminalSurface::Ready(panes)) =
            self.terminal_surface(thread.entity_id(), dock)
        {
            panes.update(cx, |panes, cx| {
                panes.split_terminal(
                    crate::pane_tree::Axis::Horizontal,
                    Some(&cwd),
                    Some(&command),
                    window,
                    cx,
                )
            })
        } else {
            self.open_thread_terminal(&thread, dock, Some(&command), window, cx)
        };
        if let Err(error) = result {
            thread.update(cx, |thread, cx| thread.show_error(format!("{error:#}"), cx));
            return;
        }
        if dock == TerminalDock::Bottom {
            self.terminal_open = true;
            if let Some(panes) = self.terminal_surface(thread.entity_id(), dock) {
                window.focus(&panes.focus_handle(cx), cx);
            }
            self.state_changed(cx);
        } else {
            self.select_surface(SurfaceTab::Terminal, window, cx);
        }
    }

    /// Tell the user when a thread's terminal finished a long command or a
    /// program in it asked for attention, unless they are looking at it.
    fn terminal_attention(
        &mut self,
        thread: EntityId,
        dock: TerminalDock,
        attention: &Attention,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible = window.is_window_active()
            && match dock {
                TerminalDock::Bottom => self.terminal_open && !self.surface_tools.maximized,
                TerminalDock::Right => {
                    self.panel_visible(cx) && self.surface_tab == SurfaceTab::Terminal
                }
            }
            && self.active.as_ref().map(Entity::entity_id) == Some(thread);
        if visible || !crate::settings::SettingsStore::get(cx).notifications {
            return;
        }
        let body = match attention {
            Attention::Bell => return,
            Attention::Notification { title, body } => match title {
                Some(title) => format!("“{title}”: {body}"),
                None => body.clone(),
            },
            Attention::CommandFinished(outcome) if outcome.duration >= LONG_COMMAND => {
                match outcome.failed() {
                    true => format!("A command failed after {}s", outcome.duration.as_secs()),
                    false => format!("A command finished after {}s", outcome.duration.as_secs()),
                }
            }
            Attention::CommandFinished(_) => return,
            Attention::AgentWaiting { agent, needs_input } => match needs_input {
                true => format!("{} needs your input", agent.name()),
                false => format!("{} is done", agent.name()),
            },
        };
        let title = self
            .threads
            .get(&TabId::new(thread.as_u64()))
            .map(|candidate| format!("{} · Terminal", self.thread_title(candidate, cx)))
            .unwrap_or_else(|| "Terminal".to_string());
        notifications::show(thread, title, body, cx);
    }

    pub(crate) fn open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((page, _)) = &self.settings_page {
            window.focus(&page.focus_handle(cx), cx);
            return;
        }
        if let Some((view, _)) = self
            .active
            .as_ref()
            .and_then(|thread| self.views.get(&thread.entity_id()))
        {
            view.update(cx, |view, cx| view.close_menu(window, cx));
        }
        self.session_picker = None;
        let project = self.active_project(cx);
        let page = cx.new(|cx| {
            let mut page = SettingsPage::new(window, cx);
            page.workspace_project = project;
            page
        });
        let subscription =
            cx.subscribe_in(&page, window, |this, _, event, window, cx| match event {
                SettingsPageEvent::OpenProjects => {
                    this.close_settings(window, cx);
                    this.add_project(&AddProject, window, cx);
                }
                SettingsPageEvent::ResumeSession(saved) => {
                    this.close_settings(window, cx);
                    this.open_saved_session(saved.clone(), window, cx);
                }
                SettingsPageEvent::OpenArchive => {
                    this.close_settings(window, cx);
                    this.open_session_picker(&OpenEarlierSession, window, cx);
                }
                SettingsPageEvent::OpenChanges => {
                    this.close_settings(window, cx);
                    if this.active_project(cx).is_some() && this.compare.is_none() {
                        this.select_surface(SurfaceTab::Diff, window, cx);
                    }
                }
                SettingsPageEvent::RunAutomation(automation) => {
                    this.run_automation(automation, window, cx)
                }
            });
        window.focus(&page.focus_handle(cx), cx);
        self.plugin_page = None;
        self.settings_page = Some((page, subscription));
        self.context_menu = None;
        cx.notify();
    }

    pub(crate) fn open_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(&OpenSettings, window, cx);
        if let Some((page, _)) = &self.settings_page {
            page.update(cx, |page, cx| page.open_usage(cx));
        }
    }

    pub(crate) fn open_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(&OpenSettings, window, cx);
        if let Some((page, _)) = &self.settings_page {
            page.update(cx, |page, cx| page.open_plugins(cx));
        }
    }

    pub(crate) fn open_session_picker(
        &mut self,
        _: &OpenEarlierSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let open = self
            .threads
            .values()
            .filter_map(|thread| thread.read(cx).state.session_id.clone())
            .collect();
        let picker = cx.new(|cx| SessionPicker::new(open, window, cx));
        let subscription = cx.subscribe_in(&picker, window, |this, _, event, window, cx| {
            if let SessionPickerEvent::Open(saved) = event {
                this.open_saved_session(saved.clone(), window, cx);
            }
            this.session_picker = None;
            if this.active.is_none() {
                window.focus(&this.focus_handle, cx);
            }
            cx.notify();
        });
        window.focus(&picker.focus_handle(cx), cx);
        self.session_picker = Some((picker, subscription));
        cx.notify();
    }

    /// Bring a saved micro session back as a thread.
    fn open_saved_session(
        &mut self,
        saved: SavedSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if saved.parent.is_some() {
            self.resolve_saved_thread(saved, window, cx);
        } else {
            self.show_saved_thread(saved, None, window, cx);
        }
    }

    fn show_saved_thread(
        &mut self,
        saved: SavedSession,
        delegated_by: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(thread) = self.thread_for_session(&saved.id, cx) {
            self.activate(thread, window, cx);
            return;
        }
        let chat = std::env::var_os("HOME")
            .map(PathBuf::from)
            .is_some_and(|home| {
                saved
                    .workspace
                    .starts_with(home.join(".harness").join("chats"))
            });
        let mut state = ThreadState::new(saved.title, None);
        state.session_id = Some(saved.id);
        state.delegated_by = delegated_by;
        state.model = saved.model;
        state.chat = chat;
        if !chat && !self.recent_projects.contains(&saved.workspace) {
            self.recent_projects.insert(0, saved.workspace.clone());
        }
        self.push_thread(saved.workspace, state, window, cx);
    }

    pub(crate) fn settings_open(&self) -> bool {
        self.settings_page.is_some()
    }

    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((page, _)) = self.settings_page.take() {
            page.update(cx, |page, cx| page.cancel_provider_login(cx));
            self.closing_settings_page = Some(page);
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// How many threads have an agent working.
    pub(crate) fn running_count(&self, cx: &App) -> usize {
        self.threads
            .values()
            .filter(|thread| thread.read(cx).is_running())
            .count()
    }

    pub(crate) fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((page, _)) = &self.settings_page {
            window.focus(&page.focus_handle(cx), cx);
            return;
        }
        let view = self
            .active
            .as_ref()
            .and_then(|thread| self.views.get(&thread.entity_id()));
        match view {
            Some((view, _)) => window.focus(&view.focus_handle(cx), cx),
            None => window.focus(&self.focus_handle, cx),
        }
    }

    /// The project of the active thread, unless it is a projectless chat.
    pub(crate) fn active_project(&self, cx: &App) -> Option<PathBuf> {
        let thread = self.active.as_ref()?.read(cx);
        (!thread.state.chat).then(|| thread.project.clone())
    }

    /// Put `project` at the top of the recent projects.
    fn remember_project(&mut self, project: PathBuf) {
        self.recent_projects.retain(|known| *known != project);
        self.recent_projects.insert(0, project);
    }

    pub(crate) fn start_default_thread(
        &mut self,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_worktree =
            git::default_uses_worktree(SettingsStore::get(cx).new_thread_mode, project.as_deref());
        self.start_thread(project, in_worktree, window, cx);
    }

    /// Open a fresh thread in `project`, in its own worktree when asked, or
    /// a projectless chat when there is no project.
    pub(crate) fn start_thread(
        &mut self,
        project: Option<PathBuf>,
        in_worktree: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let Some(project) = project else {
            self.sidebar_project_scope.clear();
            self.start_chat(window, cx);
            return;
        };
        if !self.sidebar_project_scope.is_empty() && !self.sidebar_project_scope.contains(&project)
        {
            self.sidebar_project_scope = vec![project.clone()];
        }
        self.remember_project(project.clone());
        if !in_worktree {
            self.push_thread(project, ThreadState::new(UNTITLED, None), window, cx);
            return;
        }
        let worktree_options = WorktreeOptions::from(SettingsStore::get(cx));
        self.creating_worktree = Some(project.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let repository = project.clone();
            let created = cx
                .background_executor()
                .spawn(
                    async move { git::create_worktree(&repository, "thread", &worktree_options) },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.creating_worktree = None;
                match created {
                    Ok(worktree) => {
                        this.push_thread(
                            project,
                            ThreadState::new(UNTITLED, Some(worktree)),
                            window,
                            cx,
                        );
                    }
                    Err(error) => inform(window, cx, "Couldn't create a worktree", &error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open a thread that belongs to no project, working in a directory of
    /// its own under the harness home.
    fn start_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut state = ThreadState::new(UNTITLED, None);
        state.chat = true;
        let created = store::home_dir()
            .context("the home directory is unknown")
            .and_then(|home| store::create_chat_dir(&home, &state.key));
        match created {
            Ok(dir) => self.push_thread(dir, state, window, cx),
            Err(error) => inform(window, cx, "Couldn't start a chat", &error),
        }
    }

    fn push_thread(
        &mut self,
        project: PathBuf,
        state: ThreadState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = self.add_thread_entity(project, state, cx);
        let id = tab_id(&thread);
        self.layout.add_tab(id, TabStyle::default(), None);
        self.layout.move_tab(id, TabDestination::Start);
        self.activate(thread, window, cx);
    }

    pub(crate) fn new_thread(
        &mut self,
        _: &NewThread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = match self.sidebar_project_scope.as_slice() {
            [] => self.active_project(cx),
            [project] => Some(project.clone()),
            _ => {
                self.open_context_menu(
                    MenuKind::NewThread,
                    gpui::point(px(8.), theme::TITLEBAR_HEIGHT + px(42.)),
                    cx,
                );
                return;
            }
        };
        self.start_default_thread(project, window, cx);
    }

    fn new_worktree_thread(
        &mut self,
        _: &NewWorktreeThread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = self.active_project(cx) {
            self.start_thread(Some(project), true, window, cx);
        }
    }

    pub(crate) fn add_project(
        &mut self,
        _: &AddProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add Project".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.start_default_thread(Some(path), window, cx);
            });
        })
        .detach();
    }

    /// Take threads off the sidebar, asking first when that stops a working
    /// agent or leaves a worktree behind. Their micro sessions stay on disk.
    pub(crate) fn archive_threads(
        &mut self,
        threads: Vec<Entity<Thread>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let running = threads.iter().any(|thread| thread.read(cx).is_running());
        let has_worktree = threads
            .iter()
            .any(|thread| thread.read(cx).state.worktree.is_some());
        if !running && !has_worktree {
            for thread in &threads {
                self.forget_thread(thread, window, cx);
            }
            return;
        }
        let single = threads.len() == 1;
        let title = match single {
            true => "Archive this thread?".to_string(),
            false => format!("Archive {} threads?", threads.len()),
        };
        let detail = match (has_worktree, single) {
            (true, true) => {
                "The agent stops if it is working. Its worktree and branch are kept on disk."
            }
            (true, false) => {
                "Agents that are working stop. Worktrees and branches are kept on disk."
            }
            (false, true) => "The agent is still working and will be stopped.",
            (false, false) => "Agents that are still working will be stopped.",
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(detail),
            &["Archive", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    for thread in &threads {
                        this.forget_thread(thread, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// Archive every thread in a group, which removes the group.
    pub(crate) fn archive_group(
        &mut self,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let threads = self
            .layout
            .group(group)
            .map(|group| {
                group
                    .tabs()
                    .iter()
                    .filter_map(|id| self.threads.get(id).cloned())
                    .collect()
            })
            .unwrap_or_default();
        self.archive_threads(threads, window, cx);
    }

    fn forget_thread(
        &mut self,
        thread: &Entity<Thread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = thread.entity_id();
        let draft = &thread.read(cx).state.draft;
        let store = crate::engine::session_store(cx);
        for image in &draft.images {
            image.remove(store);
        }
        for file in &draft.files {
            crate::thread_view::remove_draft_file(store.root(), file);
        }
        thread.update(cx, |thread, _| thread.shut_down());
        self.views.remove(&id);
        self.terminals.retain(|(owner, _), _| *owner != id);
        self.thread_subscriptions.remove(&id);
        self.unread.remove(&id);
        if let Some((compare, _)) = &self.compare {
            compare.update(cx, |compare, cx| compare.remove(id, cx));
            if compare.read(cx).is_empty() {
                self.compare = None;
            }
        }
        self.close_thread_browsers(thread, cx);
        self.drop_thread_surfaces(thread, cx);
        self.threads.remove(&tab_id(thread));
        self.update_sleep_assertion(cx);
        self.layout.remove_tab(tab_id(thread));
        if self.active.as_ref() == Some(thread) {
            self.active = None;
            let next = self
                .layout
                .ordered_tabs()
                .into_iter()
                .find_map(|id| self.threads.get(&id).cloned());
            match next {
                Some(next) => self.activate(next, window, cx),
                // There is always a thread to type into.
                None => self.start_thread(None, false, window, cx),
            }
        }
        // A chat's own folder goes with it while nothing was written there.
        let state = &thread.read(cx).state;
        if state.chat
            && state.side_chat.is_none()
            && !self
                .threads
                .values()
                .any(|other| other.read(cx).cwd() == thread.read(cx).project)
        {
            let _ = std::fs::remove_dir(&thread.read(cx).project);
        }
        self.state_changed(cx);
    }

    pub(crate) fn update_style(
        &mut self,
        id: TabId,
        change: impl FnOnce(&mut TabStyle),
        cx: &mut Context<Self>,
    ) {
        self.layout.update_style(id, change);
        self.state_changed(cx);
    }

    /// Wrap a thread in a new group and start naming it.
    pub(crate) fn new_group_with(
        &mut self,
        thread: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.layout.group_tab(thread, self.next_group_name());
        self.state_changed(cx);
        self.start_rename(Target::Group(group), window, cx);
    }

    pub(crate) fn next_group_name(&self) -> String {
        format!("Group {}", self.layout.groups().len() + 1)
    }

    pub(crate) fn start_rename(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match target {
            Target::Thread(id) => self
                .threads
                .get(&id)
                .map(|thread| self.thread_title(thread, cx)),
            Target::Group(id) => self.layout.group(id).map(|group| group.name.clone()),
        };
        let Some(current) = current else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Name", cx);
            input.set_text(current, cx);
            input
        });
        let input_focus = input.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &TextInputEvent, window, cx| match event {
                    TextInputEvent::Confirmed => this.finish_rename(true, window, cx),
                    TextInputEvent::Cancelled => this.finish_rename(false, window, cx),
                    TextInputEvent::Changed => {}
                },
            ),
            cx.on_blur(&input_focus, window, |this, window, cx| {
                this.finish_rename(true, window, cx);
            }),
        ];
        window.focus(&input_focus, cx);
        let in_titlebar = matches!(
            self.context_menu.as_ref().map(|menu| &menu.kind),
            Some(MenuKind::ThreadTitle(_))
        );
        self.renaming = Some(Renaming {
            target,
            in_titlebar,
            input,
            _subscriptions: subscriptions,
        });
        self.context_menu = None;
        cx.notify();
    }

    fn finish_rename(&mut self, apply: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        if apply {
            let name = renaming.input.read(cx).text().trim().to_string();
            match renaming.target {
                Target::Thread(id) => {
                    // A name equal to the title, or none, keeps the title.
                    let title = self
                        .threads
                        .get(&id)
                        .map(|thread| thread.read(cx).state.title.clone());
                    let name = (!name.is_empty() && Some(&name) != title.as_ref()).then_some(name);
                    self.layout.update_style(id, |style| style.name = name);
                }
                Target::Group(id) => {
                    if !name.is_empty()
                        && let Some(group) = self.layout.group_mut(id)
                    {
                        group.name = name;
                    }
                }
            }
        }
        self.focus_active(window, cx);
        self.state_changed(cx);
    }

    pub(crate) fn toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_open = !self.sidebar_open;
        self.focus_active(window, cx);
        self.state_changed(cx);
    }

    fn toggle_diff(&mut self, _: &ToggleDiff, window: &mut Window, cx: &mut Context<Self>) {
        if self.compare.is_some() || self.active_project(cx).is_none() {
            return;
        }
        if self.diff_open
            && !self.terminal_maximized
            && self.surface_tab == SurfaceTab::Diff
            && self.panel_display == PanelDisplay::Tabs
        {
            self.close_surface(SurfaceTab::Diff, window, cx);
        } else {
            self.select_surface(SurfaceTab::Diff, window, cx);
        }
    }

    fn toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open() {
            return;
        }
        if self.terminal_open {
            self.close_terminal_drawer(window, cx);
        } else if let Some(thread) = self.active.clone() {
            self.terminal_open = true;
            self.surface_tools.maximized = false;
            self.ensure_terminal(&thread, TerminalDock::Bottom, window, cx);
            if let Some(terminal) = self.terminal_surface(thread.entity_id(), TerminalDock::Bottom)
            {
                window.focus(&terminal.focus_handle(cx), cx);
            }
            self.state_changed(cx);
        }
    }

    fn step_thread(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ordered: Vec<Entity<Thread>> = self
            .layout
            .ordered_tabs()
            .into_iter()
            .filter_map(|id| self.threads.get(&id).cloned())
            .collect();
        if ordered.is_empty() {
            return;
        }
        let current = self
            .active
            .as_ref()
            .and_then(|active| ordered.iter().position(|thread| thread == active))
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(ordered.len() as isize) as usize;
        self.activate(ordered[next].clone(), window, cx);
    }

    fn next_thread(&mut self, _: &NextThread, window: &mut Window, cx: &mut Context<Self>) {
        self.step_thread(1, window, cx);
    }

    fn previous_thread(&mut self, _: &PreviousThread, window: &mut Window, cx: &mut Context<Self>) {
        self.step_thread(-1, window, cx);
    }

    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.running_count(cx);
        if running == 0 {
            cx.quit();
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Quit?",
            Some(&match running {
                1 => "An agent is still working and will be stopped.".to_string(),
                count => format!("{count} agents are still working and will be stopped."),
            }),
            &["Quit", "Cancel"],
            cx,
        );
        cx.spawn(async move |_, cx: &mut AsyncApp| {
            if answer.await == Ok(0) {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }

    pub(crate) fn open_context_menu(
        &mut self,
        kind: MenuKind,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenu {
            kind,
            position,
            return_focus: None,
        });
        cx.notify();
    }

    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn state_changed(&mut self, cx: &mut Context<Self>) {
        self.schedule_save(cx);
        cx.notify();
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_task = Some(
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                cx.background_executor().timer(STATE_SAVE_DELAY).await;
                let payload = this
                    .read_with(cx, |workspace, cx| {
                        (
                            crate::engine::session_store(cx).clone(),
                            workspace.snapshot(cx),
                            SettingsStore::get(cx).restore_session,
                        )
                    })
                    .ok();
                if let Some((sessions, state, restore_session)) = payload {
                    cx.background_executor()
                        .spawn(async move {
                            persist_state(&sessions, state, restore_session);
                        })
                        .await;
                }
            }),
        );
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(super) fn save_state(&self, cx: &App) {
        let sessions = crate::engine::session_store(cx);
        let state = self.snapshot(cx);
        let restore_session = SettingsStore::get(cx).restore_session;
        persist_state(sessions, state, restore_session);
    }

    fn snapshot(&self, cx: &App) -> AppState {
        let saved = |id: &TabId| {
            self.threads.get(id).map(|thread| {
                let thread = thread.read(cx);
                SavedThread {
                    project: thread.project.clone(),
                    state: thread.state.clone(),
                    style: self.layout.style(*id),
                }
            })
        };
        let entries = self
            .layout
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                Entry::Tab(id) => saved(id).map(EntryState::Thread),
                Entry::Group(id) => self.layout.group(*id).map(|group| {
                    EntryState::Group(GroupState {
                        name: group.name.clone(),
                        color: group.color,
                        collapsed: group.collapsed,
                        threads: group.tabs().iter().filter_map(saved).collect(),
                    })
                }),
            })
            .collect();
        let mut thread_panels = self.inactive_thread_panels.clone();
        if let Some(active) = &self.active {
            thread_panels.insert(
                active.read(cx).state.key.clone(),
                self.snapshot_thread_panel(cx),
            );
        }
        AppState {
            recent_projects: self.recent_projects.clone(),
            entries,
            active_thread: self
                .active
                .as_ref()
                .map(|thread| thread.read(cx).state.key.clone()),
            sidebar_open: self.sidebar_open,
            sidebar_width: f32::from(self.sidebar_width),
            sidebar_project_scope: self.sidebar_project_scope.clone(),
            collapsed_projects: self.collapsed_projects.clone(),
            pinned_projects: self.pinned_projects.clone(),
            settled_expanded: self.settled_expanded,
            diff_width: f32::from(self.diff_width),
            terminal_open: self.terminal_open,
            terminal_height: f32::from(self.terminal_height),
            terminal_width: f32::from(self.terminal_width),
            thread_panels,
            ..Default::default()
        }
    }

    /// The visible width follows the viewport and the pending drag. Only release saves it.
    pub(crate) fn run_automation(
        &mut self,
        automation: &crate::automations::Automation,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut state = automation.thread_state(crate::automations::local_now());
        crate::automations::Automations::record_run(&automation.id, &state.key, cx);
        let id = automation.id.clone();
        let name = automation.name.clone();
        let project = automation.project.clone();
        let prompt = automation.prompt.clone();
        let in_worktree = automation.worktree;
        if !is_present(&project) {
            let error = format!("{} no longer exists", shorten_home(&project));
            crate::automations::Automations::record_failure(&id, error, cx);
            return;
        }
        let worktree_options = WorktreeOptions::from(SettingsStore::get(cx));
        cx.spawn(async move |this, cx| {
            if in_worktree {
                let repository = project.clone();
                let created = cx
                    .background_executor()
                    .spawn(
                        async move { git::create_worktree(&repository, &name, &worktree_options) },
                    )
                    .await;
                match created {
                    Ok(worktree) => state.worktree = Some(worktree),
                    Err(error) => {
                        let error = format!("Couldn't create a worktree: {error:#}");
                        cx.update(|cx| {
                            crate::automations::Automations::record_failure(&id, error, cx)
                        });
                        return;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                let thread = this.add_thread_entity(project, state, cx);
                let tab = tab_id(&thread);
                this.layout.add_tab(tab, TabStyle::default(), None);
                this.layout.move_tab(tab, TabDestination::Start);
                thread.update(cx, |thread, cx| thread.send(prompt, cx));
                this.state_changed(cx);
            });
        })
        .detach();
    }
}

/// A thread with nothing in it: never prompted, nothing running or asked.
fn is_blank(thread: &Thread) -> bool {
    thread.state.title == UNTITLED
        && thread.state.draft.is_empty()
        && thread.transcript.entries.is_empty()
        && !thread.is_running()
        && thread.questions.is_empty()
        && thread.state.worktree.is_none()
}

/// Whether `path` still exists as a directory.
pub(crate) fn is_present(path: &Path) -> bool {
    path.is_dir()
}

/// What a thread works on, as the sidebar and titlebar name it.
pub(crate) fn place_name(thread: &Thread) -> String {
    match thread.state.chat {
        true => "Chat".to_string(),
        false => store::project_name(&thread.project),
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn persist_state(
    sessions: &micro_session::SessionStore,
    mut state: AppState,
    restore_session: bool,
) {
    if !restore_session {
        state.use_session(store::load(sessions).unwrap_or_default());
    }
    if let Err(error) = store::save(sessions, &state) {
        log::warn!("failed to save state: {error:#}");
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod modal_tests {
    use super::*;
    use crate::{automations, bind_keys, engine};

    #[test]
    fn terminal_and_panel_commands_stay_in_the_workspace_while_settings_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(dir.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            bind_keys(cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.start_thread(Some(dir.path().into()), false, window, cx);
            workspace.open_settings(&OpenSettings, window, cx);
        });
        cx.simulate_keystrokes("cmd-j ctrl-` cmd-alt-b cmd-alt-e cmd-shift-d");
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            assert!(workspace.settings_open());
            assert!(workspace.terminals.is_empty());
            assert!(!workspace.terminal_open && !workspace.diff_open);
        });
        assert!(cx.debug_bounds("settings-dialog").is_some());
        cx.dispatch_action(OpenSettings);
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| assert!(!workspace.settings_open()));
    }
}
