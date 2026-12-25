//! The thread's right dock, surface tabs, and launcher.

mod files;
mod render;
mod sheet;
mod side_chat;
mod tabs_ui;
use crate::tabs::TabId;
pub(super) use sheet::RightPanelSheet;
use side_chat::SideChats;
use tabs_ui::{RightPanelTabs, SurfaceLauncherAction};

pub(crate) use files::attachment_preview_text;
use files::{FileComment, FilePreview, FilesSurface, OpenFile};

gpui::actions!(
    surface_panel,
    [
        NextSurface,
        PreviousSurface,
        CloseSurface,
        AddSurface,
        ReopenSurface
    ]
);

pub(crate) fn panel_key_bindings() -> Vec<gpui::KeyBinding> {
    let panel = Some("SurfacePanel");
    vec![
        gpui::KeyBinding::new("ctrl-tab", NextSurface, panel),
        gpui::KeyBinding::new("ctrl-shift-tab", PreviousSurface, panel),
        gpui::KeyBinding::new("cmd-w", CloseSurface, panel),
        gpui::KeyBinding::new("cmd-t", AddSurface, panel),
        gpui::KeyBinding::new("cmd-shift-t", ReopenSurface, Some("Workspace")),
    ]
}

pub(super) struct DraggedSurface {
    pub(super) tab: SurfaceTab,
    title: gpui::SharedString,
    icon: RowIcon,
}
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui::{
    div, prelude::*, px, AnyElement, ClickEvent, Context, Entity, Focusable, Pixels, Subscription,
    Window,
};

use super::{workspace_header::titlebar_region, Workspace};
use crate::{
    browser_panel::{BrowserEvent, BrowserExecution, BrowserPanel},
    components::{icon, icon_button, tooltip, RowIcon},
    device_panel::{DevicePanel, DeviceStateChanged},
    device_setup::{DeviceSetup, SetupEvent},
    diff_view::DiffView,
    settings::SettingsStore,
    store::{PanelDisplay, SavedDevice, SavedSurface, TerminalDock, ThreadPanelState},
    text_input::{TextInput, TextInputEvent},
    theme::{self, elevated, ActiveThemeExt as _, DynamicSpacing, Elevation, LabelSize, Theme},
    thread::Thread,
};

pub(super) struct DeviceSetupOverlay {
    pub(super) wizard: Entity<DeviceSetup>,
    existing_tab: Option<SurfaceTab>,
    _subscription: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SurfaceTab {
    Diff,
    Terminal,
    Files,
    Browser(u64),
    Device(u64),
    File(u64),
    NewSideChat,
    SideChat(TabId),
}

impl SurfaceTab {
    const ORDER: [Self; 6] = [
        Self::Terminal,
        Self::Files,
        Self::Diff,
        Self::Browser(0),
        Self::Device(0),
        Self::NewSideChat,
    ];

    fn key(self) -> usize {
        match self {
            Self::Diff => 0,
            Self::Terminal => 1,
            Self::Files => 2,
            Self::NewSideChat => 3,
            Self::Device(id) => id as usize * 4 + 4,
            Self::Browser(id) => id as usize * 4 + 5,
            Self::SideChat(id) => id.element_id() * 4 + 6,
            Self::File(id) => id as usize * 4 + 7,
        }
    }

    fn hover_group(self) -> gpui::SharedString {
        match self {
            Self::File(id) => format!("preview-tab-{id}").into(),
            Self::Device(id) => format!("device-tab-{id}").into(),
            Self::Browser(id) => format!("browser-tab-{id}").into(),
            Self::SideChat(id) => format!("side-chat-tab-{}", id.element_id()).into(),
            _ => self.label().into(),
        }
    }

    fn launcher_options(has_project: bool, side_chat: bool) -> impl Iterator<Item = Self> {
        Self::ORDER.into_iter().filter(move |tab| match tab {
            Self::NewSideChat => side_chat,
            Self::Terminal | Self::Browser(_) | Self::Device(_) => true,
            _ => has_project,
        })
    }

    fn next_launcher(
        current: Option<Self>,
        backwards: bool,
        has_project: bool,
        side_chat: bool,
    ) -> Self {
        let options: Vec<_> = Self::launcher_options(has_project, side_chat).collect();
        let ix = current.and_then(|selected| options.iter().position(|tab| *tab == selected));
        let next = match (ix, backwards) {
            (Some(ix), true) => (ix + options.len() - 1) % options.len(),
            (Some(ix), false) => (ix + 1) % options.len(),
            (None, true) => options.len() - 1,
            (None, false) => 0,
        };
        options[next]
    }

    fn shortcut(self) -> &'static str {
        match self {
            Self::Terminal => "T",
            Self::Diff => "D",
            Self::Files => "F",
            Self::Browser(_) => "B",
            Self::Device(_) => "M",
            Self::NewSideChat | Self::SideChat(_) => "S",
            Self::File(_) => "",
        }
    }

    fn from_shortcut(key: &str, has_project: bool, side_chat: bool) -> Option<Self> {
        Self::launcher_options(has_project, side_chat)
            .find(|tab| key.eq_ignore_ascii_case(tab.shortcut()))
    }

    fn label(self) -> &'static str {
        match self {
            Self::Diff => "Diff",
            Self::Files => "Files",
            Self::Browser(_) => "Browser",
            Self::Device(_) => "Device",
            Self::File(_) => "File",
            Self::NewSideChat | Self::SideChat(_) => "Side chat",
            Self::Terminal => "Terminal",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Diff => "file-diff",
            Self::Files => "files",
            Self::Browser(_) => "globe",
            Self::Device(_) => "smartphone",
            Self::File(_) => "file-text",
            Self::NewSideChat | Self::SideChat(_) => "messages-square",
            Self::Terminal => "square-terminal",
        }
    }
}

#[derive(Clone, Copy)]
enum SurfaceMenu {
    Add,
    Tab(SurfaceTab),
}

type BrowserTabs = HashMap<u64, (Entity<BrowserPanel>, gpui::Subscription)>;

struct DeviceTabRename {
    id: u64,
    input: Entity<TextInput>,
    _subscriptions: Vec<gpui::Subscription>,
}

struct DeviceTabTooltip {
    title: String,
    metadata: String,
}

impl gpui::Render for DeviceTabTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = cx.theme();
        elevated(Elevation::ElevatedSurface, theme)
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base02))
            .max_w(gpui::rems(18.))
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base04))
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text)
            .child(self.title.clone())
            .child(
                div()
                    .text_color(theme.text_muted)
                    .child(self.metadata.clone()),
            )
    }
}

#[derive(Default)]
pub(super) struct SurfaceTools {
    files_open: bool,
    motion_content: Option<(RightPanelTabs, Option<gpui::AnyView>)>,
    side_chats: SideChats,
    files: Option<(Entity<FilesSurface>, gpui::Subscription)>,
    browsers: BrowserTabs,
    inactive_browsers: HashMap<String, BrowserTabs>,
    next_browser: u64,
    devices: HashMap<u64, (Entity<DevicePanel>, gpui::Subscription)>,
    next_device: u64,
    device_state: Option<SavedDevice>,
    device_rename: Option<DeviceTabRename>,
    previews: HashMap<u64, Entity<FilePreview>>,
    preview: Option<SurfaceTab>,
    order: Vec<SurfaceTab>,
    closed: HashMap<String, Vec<SavedSurface>>,
    root: Option<PathBuf>,
    pub(super) maximized: bool,
    menu: Option<(SurfaceMenu, gpui::Point<Pixels>)>,
    tab_scroll: gpui::ScrollHandle,
}

impl SurfaceTools {
    pub(super) fn clear_motion_content(&mut self) {
        self.motion_content = None;
    }

    fn append(&mut self, tab: SurfaceTab) {
        if !self.order.contains(&tab) {
            self.order.push(tab);
        }
    }
}

impl Workspace {
    pub(super) fn panel_visible(&self, cx: &gpui::App) -> bool {
        if self.terminal_maximized && self.terminal_open {
            return false;
        }
        match self.panel_display {
            PanelDisplay::Hidden => false,
            PanelDisplay::Launcher => self.active.is_some(),
            PanelDisplay::Tabs => self.has_surface_tab(cx),
        }
    }

    fn has_surface_tab(&self, cx: &gpui::App) -> bool {
        !self.open_surfaces(cx).is_empty()
    }

    fn open_surfaces(&self, cx: &gpui::App) -> Vec<SurfaceTab> {
        let project = self.active_project(cx).is_some();
        let open = |tab: &SurfaceTab| match tab {
            SurfaceTab::Terminal => self.panel_terminal_open,
            SurfaceTab::Diff => project && self.diff_open,
            SurfaceTab::Files => project && self.surface_tools.files_open,
            SurfaceTab::Browser(id) => self.surface_tools.browsers.contains_key(id),
            SurfaceTab::Device(id) => self.surface_tools.devices.contains_key(id),
            SurfaceTab::File(id) => self
                .surface_tools
                .previews
                .get(id)
                .is_some_and(|view| project || view.read(cx).is_attachment()),
            SurfaceTab::NewSideChat => false,
            SurfaceTab::SideChat(id) => self.threads.contains_key(id),
        };
        let mut tabs: Vec<_> = self
            .surface_tools
            .order
            .iter()
            .copied()
            .filter(open)
            .collect();
        for tab in SurfaceTab::ORDER {
            if open(&tab) && !tabs.contains(&tab) {
                tabs.push(tab);
            }
        }
        tabs
    }

    pub(super) fn surface_panel_width(&self, limit: Pixels) -> Pixels {
        if self.diff_open
            || self.surface_tools.files_open
            || !self.surface_tools.previews.is_empty()
            || matches!(
                self.surface_tab,
                SurfaceTab::Browser(_) | SurfaceTab::Device(_)
            )
            || matches!(self.surface_tab, SurfaceTab::SideChat(_))
            || self.panel_display == PanelDisplay::Launcher
        {
            self.diff_width.min(limit)
        } else {
            self.terminal_width.min(limit)
        }
    }

    fn start_device_tab_rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_device_tab_rename(true, cx);
        let Some((device, _)) = self.surface_tools.devices.get(&id) else {
            return;
        };
        let title = device.read(cx).tab_title().to_owned();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Device tab name", cx);
            input.set_text(title, cx);
            input
        });
        let focus = input.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &input,
                window,
                |workspace, input, event: &TextInputEvent, window, cx| {
                    if input.read(cx).is_composing() {
                        return;
                    }
                    let apply = match event {
                        TextInputEvent::Confirmed => true,
                        TextInputEvent::Cancelled => false,
                        TextInputEvent::Changed => return,
                    };
                    workspace.finish_device_tab_rename(apply, cx);
                    workspace.focus_surface(workspace.surface_tab, window, cx);
                },
            ),
            cx.on_blur(&focus, window, |workspace, _, cx| {
                workspace.finish_device_tab_rename(true, cx);
            }),
        ];
        self.surface_tools.menu = None;
        self.surface_tools.device_rename = Some(DeviceTabRename {
            id,
            input,
            _subscriptions: subscriptions,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn finish_device_tab_rename(&mut self, apply: bool, cx: &mut Context<Self>) {
        let Some(rename) = self.surface_tools.device_rename.take() else {
            return;
        };
        if apply && let Some((device, _)) = self.surface_tools.devices.get(&rename.id) {
            let title = rename.input.read(cx).text().to_owned();
            device.update(cx, |device, cx| device.set_tab_title(&title, cx));
        }
        cx.notify();
    }

    fn surface_title(&self, tab: SurfaceTab, cx: &gpui::App) -> String {
        if let SurfaceTab::SideChat(id) = tab
            && let Some(thread) = self.threads.get(&id)
        {
            return self.thread_title(thread, cx);
        }
        if let SurfaceTab::File(id) = tab
            && let Some(view) = self.surface_tools.previews.get(&id)
        {
            return view.read(cx).name();
        }
        if let SurfaceTab::Device(id) = tab
            && let Some((view, _)) = self.surface_tools.devices.get(&id)
        {
            return view.read(cx).tab_title().into();
        }
        if let SurfaceTab::Browser(id) = tab
            && let Some((view, _)) = self.surface_tools.browsers.get(&id)
        {
            return view.read(cx).label();
        }
        tab.label().into()
    }

    pub(super) fn handle_browser_request(
        &mut self,
        thread: &Entity<Thread>,
        request: micro_runtime::browser_tool::BrowserRequest,
        cx: &mut Context<Self>,
    ) {
        let micro_runtime::browser_tool::BrowserRequest { action, response } = request;
        if response.is_closed() {
            return;
        }
        let project = thread.read(cx).project.clone();
        if !SettingsStore::browser_access(cx, &project) {
            let _ = response.send(Err("Agent browser access is disabled in Settings.".into()));
            return;
        }
        let Some((id, browser)) = self.agent_browser_tab(thread) else {
            let _ = response.send(Err(
                "Open and select a browser tab in this thread first.".into()
            ));
            return;
        };
        let revision = SettingsStore::browser_access_revision(cx);
        let execution = browser.update(cx, |browser, cx| browser.execute_agent_action(action, cx));
        match execution {
            BrowserExecution::Immediate(result) => {
                let _ = response.send(result);
            }
            BrowserExecution::Page(result) => {
                let thread = thread.clone();
                cx.spawn(async move |workspace, cx| {
                    let result = result
                        .await
                        .unwrap_or_else(|_| Err("The browser operation was closed.".into()));
                    let allowed = workspace
                        .update(cx, |workspace, cx| {
                            SettingsStore::browser_access(cx, &project)
                                && SettingsStore::browser_access_revision(cx) == revision
                                && workspace
                                    .agent_browser_tab(&thread)
                                    .is_some_and(|(current, _)| current == id)
                        })
                        .unwrap_or(false);
                    let result = if allowed {
                        result
                    } else {
                        Err("Browser access changed before the operation returned.".into())
                    };
                    let _ = response.send(result);
                })
                .detach();
            }
        }
    }

    fn agent_browser_tab(&self, thread: &Entity<Thread>) -> Option<(u64, Entity<BrowserPanel>)> {
        if self.active.as_ref() != Some(thread) || self.panel_display != PanelDisplay::Tabs {
            return None;
        }
        let SurfaceTab::Browser(id) = self.surface_tab else {
            return None;
        };
        let (browser, _) = self.surface_tools.browsers.get(&id)?;
        Some((id, browser.clone()))
    }

    pub(super) fn open_browser_link(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active.is_some() && self.active_project(cx).is_some() {
            let id = self.surface_tools.next_browser + 1;
            let tab = self.install_browser(id, Some(url.to_owned()), cx);
            self.select_surface(tab, window, cx);
        } else {
            cx.open_url(url);
        }
    }

    #[cfg(feature = "dev-control")]
    pub(crate) fn debug_browser_agent(
        &mut self,
        action: micro_runtime::browser_tool::BrowserAction,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<tokio::sync::oneshot::Receiver<Result<String, String>>> {
        let thread = self
            .active
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No thread is active"))?;
        let (response, receive) = tokio::sync::oneshot::channel();
        self.handle_browser_request(
            &thread,
            micro_runtime::browser_tool::BrowserRequest { action, response },
            cx,
        );
        Ok(receive)
    }

    fn install_browser(
        &mut self,
        id: u64,
        url: Option<String>,
        cx: &mut Context<Self>,
    ) -> SurfaceTab {
        if self.surface_tools.browsers.contains_key(&id) {
            return SurfaceTab::Browser(id);
        }
        self.surface_tools.next_browser = self.surface_tools.next_browser.max(id);
        let root = self
            .surface_tools
            .root
            .clone()
            .unwrap_or_else(std::env::temp_dir);
        let browser = cx.new(|cx| BrowserPanel::new(url, root, cx));
        let owner = self
            .active
            .as_ref()
            .map(|thread| thread.read(cx).state.key.clone());
        let subscription = cx.subscribe(&browser, move |workspace, browser, event, cx| {
            let Some(owner) = owner.as_deref() else {
                return;
            };
            match event {
                BrowserEvent::Changed => {
                    let is_active = workspace
                        .active
                        .as_ref()
                        .is_some_and(|thread| thread.read(cx).state.key == owner);
                    if !is_active
                        && let Some(panel) = workspace.inactive_thread_panels.get_mut(owner)
                    {
                        let url = browser.read(cx).url();
                        for tab in panel.tabs.iter_mut().chain(panel.selected.as_mut()) {
                            if let SavedSurface::Browser {
                                id: tab_id,
                                url: location,
                            } = tab
                                && *tab_id == id
                            {
                                *location = url.clone();
                            }
                        }
                    }
                    workspace.state_changed(cx);
                }
                BrowserEvent::BringBack => {
                    let Some(thread) = workspace
                        .threads
                        .values()
                        .find(|thread| thread.read(cx).state.key == owner)
                        .cloned()
                    else {
                        return;
                    };
                    let home = workspace.window;
                    let browser_id = browser.entity_id();
                    cx.spawn(async move |workspace, cx| {
                        let _ = home.update(cx, |_, window, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.activate(thread, window, cx);
                                let same_tab =
                                    workspace.surface_tools.browsers.get(&id).is_some_and(
                                        |(browser, _)| browser.entity_id() == browser_id,
                                    );
                                if same_tab {
                                    workspace.select_surface(SurfaceTab::Browser(id), window, cx);
                                    window.activate_window();
                                }
                            });
                        });
                    })
                    .detach();
                }
                BrowserEvent::AddToChat { text, screenshot } => {
                    let Some(thread) = workspace
                        .threads
                        .values()
                        .find(|thread| thread.read(cx).state.key == owner)
                        .cloned()
                    else {
                        return;
                    };
                    let active = workspace.active.as_ref() == Some(&thread);
                    let tabs = if active {
                        Some(&workspace.surface_tools.browsers)
                    } else {
                        workspace.surface_tools.inactive_browsers.get(owner)
                    };
                    if !tabs
                        .and_then(|tabs| tabs.get(&id))
                        .is_some_and(|(current, _)| *current == browser)
                    {
                        return;
                    }
                    let draft = thread.read(cx).state.draft.text.clone();
                    let draft = if draft.is_empty() {
                        text.clone()
                    } else {
                        format!("{draft}\n\n{text}")
                    };
                    thread.update(cx, |thread, cx| {
                        thread.state.draft.text = draft.clone();
                        cx.emit(crate::thread::ThreadEvent::Draft(draft));
                        cx.emit(crate::thread::ThreadEvent::StateChanged);
                    });
                    if let Some(screenshot) = screenshot
                        && let Some((view, _)) = workspace.views.get(&thread.entity_id())
                    {
                        view.update(cx, |view, cx| {
                            view.add_image(screenshot.clone(), "image/png", cx)
                        });
                    }
                }
            }
        });
        self.surface_tools
            .browsers
            .insert(id, (browser, subscription));
        SurfaceTab::Browser(id)
    }

    pub(super) fn retain_thread_browsers(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.surface_tools.browsers.is_empty() {
            return;
        }
        let tabs = std::mem::take(&mut self.surface_tools.browsers);
        for (browser, _) in tabs.values() {
            browser.update(cx, |browser, cx| browser.set_visible(false, cx));
        }
        self.surface_tools
            .inactive_browsers
            .insert(key.to_owned(), tabs);
    }

    pub(super) fn has_thread_browsers(&self, key: &str) -> bool {
        self.surface_tools
            .inactive_browsers
            .get(key)
            .is_some_and(|tabs| !tabs.is_empty())
    }

    pub(super) fn close_thread_browsers(
        &mut self,
        thread: &Entity<Thread>,
        cx: &mut Context<Self>,
    ) {
        let key = thread.read(cx).state.key.clone();
        let tabs = if self.active.as_ref() == Some(thread) {
            Some(std::mem::take(&mut self.surface_tools.browsers))
        } else {
            self.surface_tools.inactive_browsers.remove(&key)
        };
        if let Some(tabs) = tabs {
            for (browser, _) in tabs.into_values() {
                browser.update(cx, |browser, cx| {
                    browser.discard_floating(cx);
                    browser.set_visible(false, cx);
                });
            }
        }
    }

    pub(super) fn sync_native_surface_visibility(
        &mut self,
        panel_open: bool,
        cx: &mut Context<Self>,
    ) {
        let visible = panel_open
            && self.panel_display == PanelDisplay::Tabs
            && !self.settings_open()
            && self.device_setup.is_none()
            && self.surface_tools.menu.is_none()
            && self.context_menu.is_none();
        let selection = self.surface_tab;
        for (&id, (view, _)) in &self.surface_tools.browsers {
            view.update(cx, |view, cx| {
                view.set_visible(visible && selection == SurfaceTab::Browser(id), cx)
            });
        }
        for (&id, (view, _)) in &self.surface_tools.devices {
            view.update(cx, |view, cx| {
                view.set_visible(visible && selection == SurfaceTab::Device(id), cx)
            });
        }
    }

    #[cfg(feature = "dev-control")]
    pub(crate) fn debug_browser(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        if command == "new thread" {
            self.start_default_thread(self.active_project(cx), window, cx);
            return Ok(String::new());
        }
        if let Some(key) = command.strip_prefix("thread ") {
            let thread = self
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == key)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("No thread with that key is open"))?;
            self.activate(thread, window, cx);
            return Ok(String::new());
        }
        if let Some(address) = command.strip_prefix("open ") {
            let id = self.surface_tools.next_browser + 1;
            let tab = self.install_browser(id, Some(address.to_owned()), cx);
            self.select_surface(tab, window, cx);
            return Ok(id.to_string());
        }
        let SurfaceTab::Browser(id) = self.surface_tab else {
            anyhow::bail!("No browser tab is active");
        };
        let (view, _) = self
            .surface_tools
            .browsers
            .get(&id)
            .ok_or_else(|| anyhow::anyhow!("No browser tab is open"))?;
        view.update(cx, |view, cx| {
            if command == "float" || command == "dock" {
                view.toggle_detached(window, cx);
                return Ok(String::new());
            }
            if command == "close floating" {
                view.debug_close_floating(cx)?;
                return Ok(String::new());
            }
            view.debug_navigation(command, cx)
        })
    }

    pub(super) fn sync_device_setup(
        &mut self,
        panel_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = (panel_open
            && self.panel_display == PanelDisplay::Tabs
            && matches!(self.surface_tab, SurfaceTab::Device(_)))
        .then_some(self.surface_tab);
        if self.settings_open() {
            self.device_setup = None;
            return;
        }
        if self
            .device_setup
            .as_ref()
            .and_then(|setup| setup.existing_tab)
            .is_some_and(|tab| selected != Some(tab))
        {
            self.device_setup = None;
        }
        if let Some(tab) = selected
            && self.device_setup.is_none()
            && Self::needs_device_setup(cx)
        {
            self.open_device_setup(Some(tab), window, cx);
        }
    }

    fn needs_device_setup(cx: &gpui::App) -> bool {
        let settings = SettingsStore::get(cx);
        !settings.device_support || !settings.device_onboarding_completed
    }

    fn open_device_setup(
        &mut self,
        existing_tab: Option<SurfaceTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.device_setup.is_some() {
            return;
        }
        self.surface_tools.menu = None;
        let wizard = cx.new(DeviceSetup::new);
        let subscription =
            cx.subscribe_in(&wizard, window, move |workspace, _, event, window, cx| {
                workspace.device_setup = None;
                match (event, existing_tab) {
                    (SetupEvent::Cancelled, Some(tab)) => workspace.close_surface(tab, window, cx),
                    (SetupEvent::Cancelled, None) => match workspace.panel_display {
                        PanelDisplay::Launcher if workspace.panel_visible(cx) => {
                            window.focus(&workspace.launcher_focus, cx);
                        }
                        PanelDisplay::Tabs if workspace.panel_visible(cx) => {
                            workspace.focus_surface(workspace.surface_tab, window, cx);
                        }
                        _ => workspace.focus_active(window, cx),
                    },
                    (SetupEvent::Completed, Some(tab)) => workspace.focus_surface(tab, window, cx),
                    (SetupEvent::Completed, None) => {
                        workspace.select_surface(SurfaceTab::Device(0), window, cx)
                    }
                }
                cx.notify();
            });
        window.focus(&wizard.focus_handle(cx), cx);
        self.device_setup = Some(DeviceSetupOverlay {
            wizard,
            existing_tab,
            _subscription: subscription,
        });
        cx.notify();
    }

    #[cfg(feature = "dev-control")]
    pub(crate) fn debug_device(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        if command == "setup open" {
            let existing_tab = (matches!(self.surface_tab, SurfaceTab::Device(_))
                && self.panel_visible(cx))
            .then_some(self.surface_tab);
            self.open_device_setup(existing_tab, window, cx);
            return Ok(String::new());
        }
        if let Some(action) = command.strip_prefix("setup ") {
            let setup = self
                .device_setup
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Open device setup first"))?;
            return setup.wizard.update(cx, |setup, cx| setup.debug(action, cx));
        }
        if command == "open" {
            self.select_surface(SurfaceTab::Device(0), window, cx);
            return Ok(String::new());
        }
        let id = match self.surface_tab {
            SurfaceTab::Device(id) => id,
            _ => self.surface_tools.next_device,
        };
        let (panel, _) = self
            .surface_tools
            .devices
            .get(&id)
            .ok_or_else(|| anyhow::anyhow!("No devices panel is open"))?;
        panel.update(cx, |panel, cx| {
            if command == "float" || command == "dock" {
                panel.open_mini_player(window, cx);
                return Ok(String::new());
            }
            if command == "close floating" {
                panel.debug_close_floating(cx)?;
                return Ok(String::new());
            }
            panel.debug_command(command, cx)
        })
    }

    fn install_device(
        &mut self,
        id: u64,
        state: Option<SavedDevice>,
        cx: &mut Context<Self>,
    ) -> SurfaceTab {
        self.surface_tools.next_device = self.surface_tools.next_device.max(id);
        self.surface_tools.devices.entry(id).or_insert_with(|| {
            let view = cx.new(DevicePanel::new);
            view.update(cx, |view, cx| {
                view.set_visible(false, cx);
                if let Some(state) = state {
                    view.restore_state(state, cx);
                }
            });
            let subscription = cx.subscribe(&view, |workspace, _, _: &DeviceStateChanged, cx| {
                workspace.state_changed(cx);
            });
            (view, subscription)
        });
        SurfaceTab::Device(id)
    }

    pub(super) fn snapshot_thread_panel(&self, cx: &gpui::App) -> ThreadPanelState {
        let tabs = self.open_surfaces(cx);
        ThreadPanelState {
            display: self.panel_display,
            selected: RightPanelTabs::new(tabs.clone(), self.surface_tab)
                .and_then(|tabs| self.saved_surface(tabs.active, cx)),
            maximized: self.surface_tools.maximized,
            bottom_terminal_open: self.terminal_open,
            tabs: tabs
                .into_iter()
                .filter_map(|tab| self.saved_surface(tab, cx))
                .collect(),
            preview: self
                .surface_tools
                .preview
                .and_then(|tab| self.saved_surface(tab, cx))
                .and_then(|tab| match tab {
                    SavedSurface::File(path) => Some(path),
                    _ => None,
                }),
            device: match self.surface_tab {
                SurfaceTab::Device(id) => self
                    .surface_tools
                    .devices
                    .get(&id)
                    .map(|(view, _)| view.read(cx).saved_state()),
                _ => None,
            }
            .or_else(|| self.surface_tools.device_state.clone()),
        }
    }

    pub(super) fn restore_thread_panel(&mut self, panel: ThreadPanelState, cx: &mut Context<Self>) {
        for (view, _) in self.surface_tools.devices.values() {
            view.update(cx, |view, cx| view.set_visible(false, cx));
        }
        let Some(active) = &self.active else {
            return;
        };
        let thread = active.read(cx);
        let key = thread.state.key.clone();
        let project = !thread.state.chat;
        let root = thread.cwd();
        let closed = std::mem::take(&mut self.surface_tools.closed);
        let mut inactive_browsers = std::mem::take(&mut self.surface_tools.inactive_browsers);
        let browsers = inactive_browsers.remove(&key).unwrap_or_default();
        let next_browser = browsers.keys().copied().max().unwrap_or_default();
        let mut side_chats = std::mem::take(&mut self.surface_tools.side_chats);
        side_chats.parents.clear();
        self.surface_tools = SurfaceTools {
            root: Some(root),
            side_chats,
            browsers,
            inactive_browsers,
            next_browser,
            closed,
            maximized: panel.maximized,
            device_state: panel.device.clone(),
            ..Default::default()
        };
        self.launcher_highlight = None;
        self.panel_display = panel.display;
        self.diff_open = false;
        self.panel_terminal_open = false;
        self.terminal_open = panel.bottom_terminal_open;
        self.terminal_maximized = false;
        let mut selected = None;
        for saved in panel.tabs {
            let tab = match &saved {
                SavedSurface::Terminal => {
                    self.panel_terminal_open = true;
                    SurfaceTab::Terminal
                }
                SavedSurface::Diff if project => {
                    self.diff_open = true;
                    SurfaceTab::Diff
                }
                SavedSurface::Browser { id, url } if *id > 0 => {
                    self.install_browser(*id, url.clone(), cx)
                }
                SavedSurface::Device { id, state } if *id > 0 => {
                    self.install_device(*id, Some(state.clone()), cx)
                }
                SavedSurface::Devices => self.install_device(1, panel.device.clone(), cx),
                SavedSurface::Files if project => {
                    self.surface_tools.files_open = true;
                    SurfaceTab::Files
                }
                SavedSurface::SideChat { parent, thread } if parent == &key && thread != &key => {
                    let Some((&id, _)) = self
                        .threads
                        .iter()
                        .find(|(_, item)| item.read(cx).state.key == *thread)
                    else {
                        continue;
                    };
                    self.surface_tools
                        .side_chats
                        .parents
                        .insert(id, key.clone());
                    SurfaceTab::SideChat(id)
                }
                SavedSurface::File(path) if project => {
                    let Some(tab) = self.install_preview(path.clone(), cx) else {
                        continue;
                    };
                    if panel.preview.as_ref() == Some(path) {
                        self.surface_tools.preview = Some(tab);
                    }
                    tab
                }
                _ => continue,
            };
            self.surface_tools.append(tab);
            if panel.selected.as_ref() == Some(&saved) {
                selected = Some(tab);
            }
        }
        self.surface_tab = selected
            .or_else(|| self.surface_tools.order.first().copied())
            .unwrap_or(SurfaceTab::Diff);
        if self.panel_display == PanelDisplay::Tabs && self.surface_tools.order.is_empty() {
            self.panel_display = PanelDisplay::Hidden;
            self.surface_tools.maximized = false;
        }
    }

    pub(super) fn focus_restored_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_mode && self.surface_tools.maximized && self.panel_visible(cx) {
            match self.panel_display {
                PanelDisplay::Launcher => window.focus(&self.launcher_focus, cx),
                PanelDisplay::Tabs => self.focus_surface(self.surface_tab, window, cx),
                PanelDisplay::Hidden => {}
            }
        }
    }

    pub(super) fn saved_surface(&self, tab: SurfaceTab, cx: &gpui::App) -> Option<SavedSurface> {
        Some(match tab {
            SurfaceTab::Terminal => SavedSurface::Terminal,
            SurfaceTab::Diff => SavedSurface::Diff,
            SurfaceTab::Files => SavedSurface::Files,
            SurfaceTab::Browser(id) => {
                let (browser, _) = self.surface_tools.browsers.get(&id)?;
                SavedSurface::Browser {
                    id,
                    url: browser.read(cx).url(),
                }
            }
            SurfaceTab::Device(id) => SavedSurface::Device {
                id,
                state: self
                    .surface_tools
                    .devices
                    .get(&id)?
                    .0
                    .read(cx)
                    .saved_state(),
            },
            SurfaceTab::NewSideChat => return None,
            SurfaceTab::SideChat(id) => SavedSurface::SideChat {
                parent: self.surface_tools.side_chats.parents.get(&id)?.clone(),
                thread: self.threads.get(&id)?.read(cx).state.key.clone(),
            },
            SurfaceTab::File(id) => {
                let preview = self.surface_tools.previews.get(&id)?.read(cx);
                if preview.is_attachment() {
                    return None;
                }
                SavedSurface::File(preview.path.clone())
            }
        })
    }

    pub(super) fn open_attachment_preview(
        &mut self,
        attachment: &micro_types::FileAttachment,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let match_id = self.surface_tools.previews.iter().find_map(|(&id, view)| {
            (view.read(cx).path == attachment.path && view.read(cx).is_attachment()).then_some(id)
        });
        let id = match_id.unwrap_or_else(|| {
            let view = cx.new(|cx| {
                FilePreview::for_attachment(
                    attachment.path.clone(),
                    attachment.name.clone(),
                    text,
                    cx,
                )
            });
            let id = view.entity_id().as_u64();
            self.surface_tools.previews.insert(id, view);
            id
        });
        self.select_surface(SurfaceTab::File(id), window, cx);
    }

    pub(super) fn install_preview(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Option<SurfaceTab> {
        let root = self.surface_tools.root.clone()?;
        if !path.starts_with(&root) {
            return None;
        }
        if let Some((id, _)) = self
            .surface_tools
            .previews
            .iter()
            .find(|(_, view)| view.read(cx).path == path)
        {
            return Some(SurfaceTab::File(*id));
        }
        let view = cx.new(|cx| FilePreview::new(root, path, cx));
        let review = cx.subscribe(&view, |workspace, _, comment: &FileComment, cx| {
            if let Some(thread) = workspace.active.clone() {
                thread.update(cx, |thread, cx| thread.send(comment.0.clone(), cx));
            }
        });
        view.update(cx, |preview, _| preview.review_subscription = Some(review));
        let id = view.entity_id().as_u64();
        self.surface_tools.previews.insert(id, view);
        Some(SurfaceTab::File(id))
    }

    pub(super) fn retarget_files(
        &mut self,
        cwd: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.surface_tools.root.as_deref() != Some(cwd) {
            self.surface_tools.files = None;
            self.surface_tools.previews.clear();
            self.surface_tools.preview = None;
            self.surface_tools
                .order
                .retain(|tab| !matches!(tab, SurfaceTab::File(_)));
            if matches!(self.surface_tab, SurfaceTab::File(_)) {
                self.surface_tab = SurfaceTab::Files;
            }
            self.surface_tools.root = Some(cwd.into());
        }
        if self.surface_tools.files_open
            && self.surface_tools.files.is_none()
            && self.active_project(cx).is_some()
        {
            let files = cx.new(|cx| FilesSurface::new(cwd.into(), cx));
            let subscription =
                cx.subscribe_in(&files, window, |this, _, event: &OpenFile, window, cx| {
                    if let Some(tab) = this.install_preview(event.0.clone(), cx) {
                        if !this.surface_tools.order.contains(&tab) {
                            if let Some(previous) = this.surface_tools.preview.take() {
                                this.remove_surface(previous, cx);
                            }
                            this.surface_tools.preview = Some(tab);
                        }
                        this.select_surface(tab, window, cx);
                    }
                });
            self.surface_tools.files = Some((files, subscription));
        }
    }

    fn show_surface_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_display = PanelDisplay::Launcher;
        self.launcher_highlight = None;
        self.terminal_maximized = false;
        window.focus(&self.launcher_focus, cx);
        self.state_changed(cx);
    }

    pub(super) fn toggle_surface_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            return;
        }
        if !std::mem::take(&mut self.focus_mode) && self.panel_visible(cx) {
            self.panel_display = PanelDisplay::Hidden;
            self.surface_tools.menu = None;
            self.focus_active(window, cx);
            self.state_changed(cx);
        } else if let Some(tabs) = RightPanelTabs::new(self.open_surfaces(cx), self.surface_tab) {
            self.select_surface(tabs.active, window, cx);
        } else {
            self.show_surface_launcher(window, cx);
        }
    }

    pub(super) fn toggle_surface_maximized(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            return;
        }
        self.focus_mode = false;
        if !self.panel_visible(cx) {
            self.surface_tools.maximized = true;
            self.toggle_surface_panel(window, cx);
            return;
        }
        self.surface_tools.maximized = !self.surface_tools.maximized;
        if self.surface_tools.maximized {
            if self.panel_display == PanelDisplay::Launcher {
                window.focus(&self.launcher_focus, cx);
            } else {
                self.focus_surface(self.surface_tab, window, cx);
            }
        }
        self.state_changed(cx);
    }

    pub(crate) fn select_surface(
        &mut self,
        tab: SurfaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_mode = false;
        if tab == SurfaceTab::NewSideChat {
            self.start_side_chat(window, cx);
            return;
        }
        if tab == SurfaceTab::Device(0) && Self::needs_device_setup(cx) {
            self.open_device_setup(None, window, cx);
            return;
        }
        let tab = if tab == SurfaceTab::Browser(0) {
            self.install_browser(self.surface_tools.next_browser + 1, None, cx)
        } else if tab == SurfaceTab::Device(0) {
            let state = if self.surface_tools.devices.is_empty() {
                self.surface_tools.device_state.clone().map(|mut state| {
                    state.title = None;
                    state
                })
            } else {
                None
            };
            self.install_device(self.surface_tools.next_device + 1, state, cx)
        } else {
            tab
        };
        self.panel_display = PanelDisplay::Tabs;
        self.surface_tab = tab;
        self.surface_tools.menu = None;
        self.surface_tools.append(tab);
        self.terminal_maximized = false;
        match tab {
            SurfaceTab::Diff => self.diff_open = true,
            SurfaceTab::Files => self.surface_tools.files_open = true,
            SurfaceTab::Device(_)
            | SurfaceTab::Browser(_)
            | SurfaceTab::File(_)
            | SurfaceTab::NewSideChat
            | SurfaceTab::SideChat(_) => {}
            SurfaceTab::Terminal => self.panel_terminal_open = true,
        }
        self.retarget_panels(window, cx);
        if let Some(ix) = self.open_surfaces(cx).iter().position(|open| *open == tab) {
            self.surface_tools.tab_scroll.scroll_to_item(ix);
        }
        self.focus_surface(tab, window, cx);
        self.state_changed(cx);
    }

    fn focus_surface(&mut self, tab: SurfaceTab, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match tab {
            SurfaceTab::NewSideChat => None,
            SurfaceTab::SideChat(id) => self
                .threads
                .get(&id)
                .cloned()
                .map(|thread| self.thread_view(&thread, window, cx).focus_handle(cx)),
            SurfaceTab::Diff => self.diff.as_ref().map(|view| view.focus_handle(cx)),
            SurfaceTab::Browser(id) => self
                .surface_tools
                .browsers
                .get(&id)
                .map(|(view, _)| view.focus_handle(cx)),
            SurfaceTab::Device(id) => self
                .surface_tools
                .devices
                .get(&id)
                .map(|(view, _)| view.focus_handle(cx)),
            SurfaceTab::Files => self
                .surface_tools
                .files
                .as_ref()
                .map(|(view, _)| view.focus_handle(cx)),
            SurfaceTab::File(id) => self
                .surface_tools
                .previews
                .get(&id)
                .map(|view| view.focus_handle(cx)),
            SurfaceTab::Terminal => self
                .active
                .as_ref()
                .and_then(|thread| self.terminal_surface(thread.entity_id(), TerminalDock::Right))
                .map(|terminal| terminal.focus_handle(cx)),
        };
        if let Some(handle) = handle {
            window.focus(&handle, cx);
        }
    }

    fn remove_surface(&mut self, tab: SurfaceTab, cx: &mut Context<Self>) {
        self.surface_tools.menu = None;
        self.surface_tools.order.retain(|open| *open != tab);
        if self.surface_tools.preview == Some(tab) {
            self.surface_tools.preview = None;
        }
        match tab {
            SurfaceTab::Terminal => {
                self.clear_terminal_failure(TerminalDock::Right);
                self.panel_terminal_open = false;
            }
            SurfaceTab::Diff => self.diff_open = false,
            SurfaceTab::Files => self.surface_tools.files_open = false,
            SurfaceTab::NewSideChat => {}
            SurfaceTab::Browser(id) => {
                if let Some((view, _)) = self.surface_tools.browsers.remove(&id) {
                    view.update(cx, |view, cx| {
                        view.discard_floating(cx);
                        view.set_visible(false, cx);
                    });
                }
            }
            SurfaceTab::Device(id) => {
                if let Some((view, _)) = self.surface_tools.devices.remove(&id) {
                    self.surface_tools.device_state = Some(view.read(cx).saved_state());
                    view.update(cx, |view, cx| view.set_visible(false, cx));
                }
            }
            SurfaceTab::SideChat(id) => {
                self.surface_tools.side_chats.parents.remove(&id);
            }
            SurfaceTab::File(id) => {
                self.surface_tools.previews.remove(&id);
            }
        }
    }

    fn cycle_surface(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_surfaces(cx);
        if let Some(ix) = open.iter().position(|tab| *tab == self.surface_tab) {
            self.select_surface(
                open[(ix as isize + direction).rem_euclid(open.len() as isize) as usize],
                window,
                cx,
            );
        }
    }

    fn remember_closed_surface(&mut self, tab: SurfaceTab, cx: &gpui::App) {
        let Some(key) = self
            .active
            .as_ref()
            .map(|thread| thread.read(cx).state.key.clone())
        else {
            return;
        };
        let Some(saved) = self.saved_surface(tab, cx) else {
            return;
        };
        let history = self.surface_tools.closed.entry(key).or_default();
        history.retain(|entry| entry != &saved);
        history.push(saved);
        if history.len() > 32 {
            history.remove(0);
        }
    }

    pub(super) fn reopen_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self
            .active
            .as_ref()
            .map(|thread| thread.read(cx).state.key.clone())
        else {
            return;
        };
        loop {
            let saved = self.surface_tools.closed.get_mut(&key).and_then(Vec::pop);
            let Some(saved) = saved else { return };
            let tab = match saved {
                SavedSurface::Terminal => Some(SurfaceTab::Terminal),
                SavedSurface::Diff => Some(SurfaceTab::Diff),
                SavedSurface::Files => Some(SurfaceTab::Files),
                SavedSurface::File(path) => self.install_preview(path, cx),
                SavedSurface::Browser { id, url } => Some(self.install_browser(id, url, cx)),
                SavedSurface::Devices => Some(SurfaceTab::Device(0)),
                SavedSurface::Device { id, state } => {
                    let id = if self.surface_tools.devices.contains_key(&id) {
                        self.surface_tools.next_device + 1
                    } else {
                        id
                    };
                    Some(self.install_device(id, Some(state), cx))
                }
                SavedSurface::SideChat { parent, thread } if parent == key => {
                    let id = self
                        .threads
                        .iter()
                        .find(|(_, item)| item.read(cx).state.key == thread)
                        .map(|(id, _)| *id);
                    if let Some(id) = id {
                        self.surface_tools
                            .side_chats
                            .parents
                            .insert(id, key.clone());
                    }
                    id.map(SurfaceTab::SideChat)
                }
                SavedSurface::SideChat { .. } => None,
            };
            if let Some(tab) = tab {
                self.select_surface(tab, window, cx);
                return;
            }
        }
    }

    pub(super) fn close_surface(
        &mut self,
        closed: SurfaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .surface_tools
            .device_rename
            .as_ref()
            .is_some_and(|rename| closed == SurfaceTab::Device(rename.id))
        {
            self.finish_device_tab_rename(true, cx);
        }
        let tabs = self.open_surfaces(cx);
        let ix = tabs
            .iter()
            .position(|tab| *tab == closed)
            .unwrap_or_default();
        let was_visible = self.panel_visible(cx);
        self.remember_closed_surface(closed, cx);
        self.remove_surface(closed, cx);
        let remaining = self.open_surfaces(cx);
        if was_visible && !remaining.is_empty() {
            let selected = if remaining.contains(&self.surface_tab) {
                self.surface_tab
            } else {
                remaining[ix.min(remaining.len() - 1)]
            };
            self.select_surface(selected, window, cx);
        } else {
            if remaining.is_empty() {
                self.surface_tools.maximized = false;
                self.panel_display = PanelDisplay::Tabs;
            }
            self.focus_active(window, cx);
            self.state_changed(cx);
        }
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::tabs_ui::PanelTabCloseButton;
    use super::*;
    use crate::{
        automations, engine,
        settings::SettingsStore,
        store::{self, AppState, EntryState, SavedThread, ThreadState},
        thread::ThreadEvent,
        transcript::{decode_image, Entry},
        workspace::tab_id,
    };
    use gpui::{Modifiers, Render, TestAppContext};

    #[test]
    fn image_gallery_suspends_selected_native_panel_until_dismissed() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| {
                settings.device_support = true;
                settings.device_onboarding_completed = true;
            });
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
            cx.set_reduce_motion(true);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        cx.simulate_resize(gpui::size(px(1400.), px(780.)));
        let image = decode_image(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==",
            "image/png",
        )
        .unwrap();
        let (browser, device) = owner.update_in(cx, |workspace, window, cx| {
            workspace.push_thread(
                directory.path().to_owned(),
                ThreadState::new("Attachments", None),
                window,
                cx,
            );
            workspace.active.as_ref().unwrap().update(cx, |thread, cx| {
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: String::new(),
                    images: vec![image],
                    files: Vec::new(),
                });
                cx.emit(ThreadEvent::Updated);
            });
            let browser = workspace.install_browser(1, None, cx);
            workspace.install_browser(2, None, cx);
            let device = workspace.install_device(1, None, cx);
            (browser, device)
        });
        let native_visibility = |cx: &gpui::VisualTestContext| {
            owner.read_with(cx, |workspace, cx| {
                (
                    workspace.surface_tools.browsers[&1].0.read(cx).is_visible(),
                    workspace.surface_tools.browsers[&2].0.read(cx).is_visible(),
                    workspace.surface_tools.devices[&1].0.read(cx).is_visible(),
                )
            })
        };

        for (tab, expected) in [
            (browser, (true, false, false)),
            (device, (false, false, true)),
        ] {
            owner.update_in(cx, |workspace, window, cx| {
                workspace.select_surface(tab, window, cx)
            });
            cx.run_until_parked();
            assert_eq!(native_visibility(cx), expected);

            let image = cx.debug_bounds("user-image-0-0").unwrap();
            cx.simulate_click(image.center(), Modifiers::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("image-gallery").is_some());
            assert_eq!(native_visibility(cx), (false, false, false));
            cx.simulate_keystrokes("cmd-alt-b");
            let toggle = cx.debug_bounds("toggle-panel").unwrap();
            cx.simulate_click(toggle.center(), Modifiers::default());
            assert!(owner.read_with(cx, |workspace, _| {
                workspace.panel_display == PanelDisplay::Tabs && workspace.surface_tab == tab
            }));

            cx.simulate_keystrokes("escape");
            assert!(cx.debug_bounds("image-gallery").is_none());
            assert_eq!(native_visibility(cx), expected);
        }
    }

    #[test]
    fn surface_headers_share_the_workspace_baseline_and_leave_file_rows_visible() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("a.txt"), "first").unwrap();
        for index in 0..30 {
            std::fs::write(project.join(format!("file-{index}.txt")), "body").unwrap();
        }
        std::fs::write(project.join("z.txt"), "last").unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.simulate_resize(gpui::size(px(1320.), px(720.)));
        owner.update_in(cx, |workspace, window, cx| {
            workspace.push_thread(project.clone(), ThreadState::new("Files", None), window, cx);
            workspace.toggle_surface_panel(window, cx);
        });
        let title = cx.debug_bounds("chat-header").unwrap();
        let launcher = cx.debug_bounds("surface-launcher-header").unwrap();
        assert_eq!(title.bottom(), launcher.bottom());

        owner.update_in(cx, |workspace, window, cx| {
            workspace.select_surface(SurfaceTab::Files, window, cx);
        });
        cx.run_until_parked();
        let header = cx.debug_bounds("surface-tabbar").unwrap();
        let tab = cx.debug_bounds("active-surface-tab").unwrap();
        assert_eq!(header.size.height, px(34.));
        assert_eq!(title.bottom(), header.bottom());
        assert_eq!(tab.top(), header.top());
        assert_eq!(tab.left(), header.left());
        assert_eq!(tab.bottom(), header.bottom());

        let search = cx.debug_bounds("files-search-toolbar").unwrap();
        let sidebar = cx.debug_bounds("sidebar-header").unwrap();
        assert_eq!(search.size.height, px(34.));
        assert_eq!(search.top(), sidebar.top());
        assert_eq!(search.bottom(), sidebar.bottom());
        let first = cx.debug_bounds("files-first-row").unwrap();
        let search_field = cx.debug_bounds("files-search-field").unwrap();
        let refresh = cx.debug_bounds("files-refresh-button").unwrap();
        assert_eq!(search_field.size.height, px(28.));
        assert_eq!(refresh.top(), search_field.top());
        assert_eq!(refresh.bottom(), search_field.bottom());
        assert!(refresh.top() >= search.top() && refresh.bottom() <= search.bottom());
        assert_eq!(first.left(), search_field.left());
        assert_eq!(first.left() - search.left(), px(6.));
        assert_eq!(first.size.height, px(32.));
        assert!(first.top() >= search.bottom());
        assert!(cx.debug_bounds("files-last-row").is_none());
        cx.simulate_event(gpui::ScrollEvent {
            position: first.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2000.))),
            modifiers: Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        let last = cx.debug_bounds("files-last-row").unwrap();
        assert_eq!(last.size.height, first.size.height);
        assert!(last.bottom() <= px(720.));

        owner.update_in(cx, |workspace, window, cx| {
            workspace.select_surface(SurfaceTab::Diff, window, cx);
        });
        let diff = cx.debug_bounds("diff-toolbar").unwrap();
        assert_eq!(diff.top(), search.top());
        assert_eq!(diff.bottom(), search.bottom());
        owner.update_in(cx, |workspace, window, cx| {
            workspace.select_surface(SurfaceTab::Files, window, cx);
        });

        for (size, density, toolbar_height) in [
            (14., crate::settings::UiDensity::Compact, 32.),
            (14., crate::settings::UiDensity::Comfortable, 36.),
            (12., crate::settings::UiDensity::Compact, 32.),
            (18., crate::settings::UiDensity::Comfortable, 36.),
        ] {
            cx.update(|_, cx| {
                SettingsStore::update(cx, |settings| {
                    settings.ui_font_size = size;
                    settings.density = density;
                });
            });
            cx.run_until_parked();
            let title = cx.debug_bounds("chat-header").unwrap();
            let header = cx.debug_bounds("surface-tabbar").unwrap();
            let tab = cx.debug_bounds("active-surface-tab").unwrap();
            assert_eq!(title.bottom(), header.bottom());
            assert_eq!(tab.bottom(), header.bottom());

            let search = cx.debug_bounds("files-search-toolbar").unwrap();
            let sidebar = cx.debug_bounds("sidebar-header").unwrap();
            let control = cx.debug_bounds("files-search-field").unwrap();
            let refresh = cx.debug_bounds("files-refresh-button").unwrap();
            let rem = cx.update(|window, _| window.rem_size());
            assert!((search.size.height - rem * (toolbar_height / 16.)).abs() <= px(0.5));
            assert!((control.size.height - rem * (28. / 16.)).abs() <= px(0.5));
            assert_eq!(search.top(), sidebar.top());
            assert_eq!(search.bottom(), sidebar.bottom());
            assert_eq!(control.top(), refresh.top());
            assert_eq!(control.bottom(), refresh.bottom());
            assert!(refresh.top() >= search.top() && refresh.bottom() <= search.bottom());
        }

        owner.update_in(cx, |workspace, window, cx| {
            workspace.toggle_sidebar(&crate::workspace::ToggleSidebar, window, cx);
        });
        let title = cx.debug_bounds("chat-header").unwrap();
        assert_eq!(
            cx.debug_bounds("sidebar-titlebar").unwrap().bottom(),
            title.bottom()
        );
        assert_eq!(
            cx.debug_bounds("surface-tabbar").unwrap().bottom(),
            title.bottom()
        );

        for width in [981., 980., 900., 760., 640., 620.] {
            cx.simulate_resize(gpui::size(px(width), px(720.)));
            let title = cx.debug_bounds("chat-header").unwrap();
            let header = cx.debug_bounds("surface-tabbar").unwrap();
            assert_eq!(title.top(), header.top());
            let drawer = cx.debug_bounds("surface-drawer").unwrap();
            assert_eq!(title.right(), drawer.left());
            assert_eq!(header.left(), drawer.left() + px(1.));
            let details = cx.debug_bounds("toggle-thread-details").unwrap();
            assert_eq!(details.right(), drawer.left() - px(12.));
            assert_eq!(
                details.top(),
                cx.debug_bounds("toggle-panel").unwrap().top()
            );
            assert_eq!(header.size.height, title.size.height);
            assert_eq!(
                cx.debug_bounds("active-surface-tab").unwrap().bottom(),
                header.bottom()
            );
        }
        owner.update_in(cx, |workspace, window, cx| {
            workspace.toggle_surface_maximized(window, cx);
        });
        assert!(cx.debug_bounds("chat-header").is_none());
        let native_chrome = cx.debug_bounds("sidebar-titlebar").unwrap();
        let header = cx.debug_bounds("surface-tabbar").unwrap();
        assert_eq!(header.bottom(), native_chrome.bottom());
        assert_eq!(
            cx.debug_bounds("active-surface-tab").unwrap().bottom(),
            header.bottom()
        );
    }

    #[test]
    fn first_device_tab_opens_only_after_setup_completes() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        let previous_panel =
            workspace.read_with(cx, |workspace, cx| workspace.snapshot_thread_panel(cx));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_surface(SurfaceTab::Device(0), window, cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-setup-dialog").is_some());
        assert!(cx.debug_bounds("settings-dialog").is_none());
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace.snapshot_thread_panel(cx)),
            previous_panel
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-setup-dialog").is_none());
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace.snapshot_thread_panel(cx)),
            previous_panel
        );
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_surface(SurfaceTab::Device(0), window, cx);
            workspace.debug_device("setup enable", window, cx).unwrap();
        });
        cx.run_until_parked();
        workspace.update_in(cx, |workspace, window, cx| {
            for _ in 0..3 {
                workspace.debug_device("setup next", window, cx).unwrap();
            }
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-setup-dialog").is_none());
        workspace.read_with(cx, |workspace, cx| {
            assert!(SettingsStore::get(cx).device_onboarding_completed);
            assert_eq!(workspace.surface_tools.devices.len(), 1);
            assert_eq!(workspace.surface_tab, SurfaceTab::Device(1));
            assert!(workspace.panel_visible(cx));
        });
    }

    #[test]
    fn device_tab_rename_commits_cancels_and_survives_restore() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        let sessions = micro_session::SessionStore::new(project.join("sessions"));
        let thread = ThreadState::new("Devices", None);
        let mut state = AppState {
            active_thread: Some(thread.key.clone()),
            ..Default::default()
        };
        state.entries.push(EntryState::Thread(SavedThread {
            state: thread,
            project: project.into(),
            style: Default::default(),
        }));
        store::save(&sessions, &state).unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.join("settings.json"), cx);
            SettingsStore::update(cx, |settings| {
                settings.device_support = true;
                settings.device_onboarding_completed = true;
            });
            theme::init(cx);
            automations::init(cx);
            engine::init(sessions, cx);
            crate::bind_keys(cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        let tab = workspace.update_in(cx, |workspace, window, cx| {
            let device = SavedDevice {
                routing_id: Some("emulator-5554".into()),
                target: Some(store::SavedDeviceTarget {
                    name: "Pixel 8".into(),
                    platform: store::SavedDevicePlatform::Android,
                }),
                ..Default::default()
            };
            let tab = workspace.install_device(1, Some(device), cx);
            workspace.select_surface(tab, window, cx);
            tab
        });
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        crate::panel_motion::settle_panels(cx);
        let click_twice = |cx: &mut gpui::VisualTestContext, modifiers| {
            let position = cx.debug_bounds("device-tab-title").unwrap().center();
            cx.simulate_event(gpui::MouseDownEvent {
                position,
                modifiers,
                click_count: 2,
                button: gpui::MouseButton::Left,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                position,
                modifiers,
                click_count: 2,
                button: gpui::MouseButton::Left,
            });
        };
        click_twice(
            cx,
            Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert!(cx.debug_bounds("device-tab-name").is_none());
        click_twice(cx, Modifiers::default());
        assert!(cx.debug_bounds("device-tab-name").is_some());
        cx.simulate_keystrokes("l a b enter");
        assert!(cx.debug_bounds("device-tab-name").is_none());
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace.surface_title(tab, cx)),
            "lab"
        );

        click_twice(cx, Modifiers::default());
        cx.simulate_keystrokes("x escape");
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace.surface_title(tab, cx)),
            "lab"
        );

        let position = cx.debug_bounds("device-tab-title").unwrap().center();
        cx.simulate_mouse_down(position, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(position, gpui::MouseButton::Right, Modifiers::default());
        let rename = cx.debug_bounds("rename-device-tab").unwrap().center();
        cx.simulate_click(rename, Modifiers::default());
        assert!(
            cx.debug_bounds("device-tab-name").is_some(),
            "context menu must start editing"
        );
        cx.simulate_keystrokes("p i x e l");
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        workspace.update_in(cx, |workspace, window, cx| {
            let rename = workspace.surface_tools.device_rename.as_ref().unwrap();
            assert_eq!(rename.input.read(cx).text(), "pixel");
            assert!(rename.input.focus_handle(cx).is_focused(window));
            workspace.focus_surface(tab, window, cx);
        });
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace.surface_title(tab, cx)),
            "pixel"
        );

        workspace.update_in(cx, |workspace, window, cx| {
            let json = serde_json::to_string(&workspace.snapshot_thread_panel(cx)).unwrap();
            let saved = serde_json::from_str(&json).unwrap();
            workspace.restore_thread_panel(saved, cx);
            assert_eq!(workspace.surface_title(tab, cx), "pixel");
            assert_eq!(
                workspace.surface_tools.devices[&1]
                    .0
                    .read(cx)
                    .tab_metadata()
                    .as_deref(),
                Some("Local · Android")
            );
            workspace.close_surface(tab, window, cx);
            workspace.reopen_surface(window, cx);
            assert_eq!(workspace.surface_title(tab, cx), "pixel");
            workspace.close_surface(tab, window, cx);
            workspace.select_surface(SurfaceTab::Device(0), window, cx);
            assert_ne!(workspace.surface_tab, tab);
            assert_eq!(
                workspace.surface_title(workspace.surface_tab, cx),
                "Pixel 8"
            );
        });
        click_twice(cx, Modifiers::default());
        cx.simulate_keystrokes("backspace enter");
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace
                .surface_title(workspace.surface_tab, cx)),
            "Pixel 8"
        );
    }

    #[test]
    fn devices_restore_independently_per_thread_and_after_tab_close() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        let sessions = micro_session::SessionStore::new(project.join("sessions"));
        let first = ThreadState::new("First", None);
        let second = ThreadState::new("Second", None);
        let device = |id: &str, show_3d| SavedDevice {
            source_id: None,
            routing_id: Some(id.into()),
            show_3d,
            ..Default::default()
        };
        let panel = |saved| ThreadPanelState {
            display: PanelDisplay::Tabs,
            tabs: vec![SavedSurface::Devices],
            selected: Some(SavedSurface::Devices),
            device: Some(saved),
            ..Default::default()
        };
        let mut saved = AppState {
            active_thread: Some(first.key.clone()),
            ..Default::default()
        };
        for state in [&first, &second] {
            saved.entries.push(EntryState::Thread(SavedThread {
                state: state.clone(),
                project: project.into(),
                style: Default::default(),
            }));
        }
        saved
            .thread_panels
            .insert(first.key.clone(), panel(device("one", true)));
        saved
            .thread_panels
            .insert(second.key.clone(), panel(device("two", false)));
        store::save(&sessions, &saved).unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.join("settings.json"), cx);
            SettingsStore::update(cx, |settings| {
                settings.device_support = true;
                settings.device_onboarding_completed = true;
            });
            theme::init(cx);
            automations::init(cx);
            engine::init(sessions, cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        workspace.update_in(cx, |workspace, window, cx| {
            let restore = workspace.snapshot_thread_panel(cx);
            assert!(matches!(workspace.surface_tab, SurfaceTab::Device(_)));
            SettingsStore::update(cx, |settings| settings.device_support = false);
            workspace.select_surface(SurfaceTab::Device(0), window, cx);
            assert_eq!(workspace.snapshot_thread_panel(cx), restore);
            workspace.debug_device("setup cancel", window, cx).unwrap();
        });
        workspace.update_in(cx, |workspace, _, cx| {
            assert_eq!(workspace.surface_tools.devices.len(), 1);
            assert!(matches!(workspace.surface_tab, SurfaceTab::Device(_)));
            SettingsStore::update(cx, |settings| settings.device_support = true);
        });
        workspace.update_in(cx, |workspace, window, cx| {
            let first_thread = workspace.active.clone().unwrap();
            let second_thread = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == second.key)
                .unwrap()
                .clone();
            assert_eq!(
                workspace.snapshot_thread_panel(cx).device,
                Some(device("one", true))
            );
            workspace.close_surface(workspace.surface_tab, window, cx);
            assert_eq!(
                workspace.snapshot_thread_panel(cx).device,
                Some(device("one", true))
            );
            workspace.select_surface(SurfaceTab::Device(0), window, cx);
            assert_eq!(
                workspace.snapshot_thread_panel(cx).device,
                Some(device("one", true))
            );
            let first_tab = workspace.surface_tab;
            workspace.select_surface(SurfaceTab::Device(0), window, cx);
            let SurfaceTab::Device(second_id) = workspace.surface_tab else {
                panic!("device tab")
            };
            assert_ne!(workspace.surface_tab, first_tab);
            workspace.surface_tools.devices[&second_id]
                .0
                .update(cx, |panel, cx| {
                    panel.restore_state(device("three", false), cx);
                });
            let snapshot = workspace.snapshot_thread_panel(cx);
            assert_eq!(snapshot.tabs.len(), 2);
            workspace.restore_thread_panel(snapshot, cx);
            assert_eq!(workspace.surface_tab, SurfaceTab::Device(second_id));
            assert_eq!(
                workspace.snapshot_thread_panel(cx).device,
                Some(device("three", false))
            );
            workspace.close_surface(SurfaceTab::Device(second_id), window, cx);
            assert_eq!(workspace.surface_tab, first_tab);
            assert_eq!(
                workspace.snapshot_thread_panel(cx).device,
                Some(device("one", true))
            );
            workspace.activate(second_thread, window, cx);
            assert_eq!(
                workspace.snapshot_thread_panel(cx).device,
                Some(device("two", false))
            );
            workspace.activate(first_thread, window, cx);
            assert_eq!(
                workspace.snapshot_thread_panel(cx).device,
                Some(device("one", true))
            );
        });
    }

    #[test]
    fn right_dock_is_restored_by_thread_across_switches_and_relaunch() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        let file = project.join("notes.txt");
        std::fs::write(&file, "notes").unwrap();
        let sessions = micro_session::SessionStore::new(project.join("sessions"));
        let first = ThreadState::new("First thread", None);
        let second = ThreadState::new("Second thread", None);
        let child = ThreadState::new("Side conversation", None);
        let side = SavedSurface::SideChat {
            parent: first.key.clone(),
            thread: child.key.clone(),
        };
        let mut saved = AppState {
            active_thread: Some(first.key.clone()),
            panel_tabs: vec![
                SavedSurface::Files,
                SavedSurface::File(file.clone()),
                side.clone(),
            ],
            selected_surface: Some(side.clone()),
            panel_maximized: true,
            ..Default::default()
        };
        for state in [&first, &second, &child] {
            saved.entries.push(EntryState::Thread(SavedThread {
                state: state.clone(),
                project: project.into(),
                style: Default::default(),
            }));
        }
        store::save(&sessions, &saved).unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(sessions, cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        let assert_first = |workspace: &Workspace, cx: &gpui::App| {
            assert_eq!(
                workspace.active.as_ref().unwrap().read(cx).state.key,
                first.key
            );
            let panel = workspace.snapshot_thread_panel(cx);
            assert_eq!(panel.display, PanelDisplay::Tabs);
            assert_eq!(panel.tabs, saved.panel_tabs);
            assert_eq!(panel.selected, Some(side.clone()));
            assert!(panel.maximized);
        };
        workspace.update_in(cx, |workspace, window, cx| {
            assert_first(workspace, cx);
            let original = workspace.active.clone().unwrap();
            let other = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == second.key)
                .unwrap()
                .clone();
            workspace.activate(other.clone(), window, cx);
            assert!(workspace.open_surfaces(cx).is_empty());
            assert!(!workspace.surface_tools.maximized);
            workspace.select_surface(SurfaceTab::Diff, window, cx);
            workspace.toggle_surface_panel(window, cx);
            workspace.activate(original, window, cx);
            assert_first(workspace, cx);
            workspace.activate(other, window, cx);
            assert_eq!(workspace.surface_tab, SurfaceTab::Diff);
            assert_eq!(workspace.panel_display, PanelDisplay::Hidden);
            let second_thread = workspace.active.clone().unwrap();
            workspace.start_thread(Some(project.into()), false, window, cx);
            let blank = workspace.active.clone().unwrap();
            let blank_key = blank.read(cx).state.key.clone();
            assert!(workspace.open_surfaces(cx).is_empty());
            workspace.select_surface(SurfaceTab::Files, window, cx);
            workspace.activate(second_thread, window, cx);
            assert!(!workspace.threads.contains_key(&tab_id(&blank)));
            assert!(!workspace.inactive_thread_panels.contains_key(&blank_key));
            assert_eq!(workspace.open_surfaces(cx), [SurfaceTab::Diff]);
            assert_eq!(workspace.panel_display, PanelDisplay::Hidden);
            workspace.save_state(cx);
        });

        let (reopened, cx) = app.add_window_view(Workspace::new);
        reopened.update_in(cx, |workspace, window, cx| {
            assert_eq!(
                workspace.active.as_ref().unwrap().read(cx).state.key,
                second.key
            );
            assert_eq!(workspace.open_surfaces(cx), [SurfaceTab::Diff]);
            assert_eq!(workspace.panel_display, PanelDisplay::Hidden);
            let thread = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == first.key)
                .unwrap()
                .clone();
            workspace.activate(thread, window, cx);
            assert_first(workspace, cx);
            let child = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == child.key)
                .unwrap();
            assert_eq!(workspace.surface_tab, SurfaceTab::SideChat(tab_id(child)));
        });
    }

    #[test]
    fn closed_surfaces_reopen_in_order_for_their_own_thread() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        let sessions = micro_session::SessionStore::new(project.join("sessions"));
        let first = ThreadState::new("First", None);
        let second = ThreadState::new("Second", None);
        let mut saved = AppState {
            active_thread: Some(first.key.clone()),
            ..Default::default()
        };
        for state in [&first, &second] {
            saved.entries.push(EntryState::Thread(SavedThread {
                state: state.clone(),
                project: project.into(),
                style: Default::default(),
            }));
        }
        store::save(&sessions, &saved).unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(sessions, cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        workspace.update_in(cx, |workspace, window, cx| {
            let first_thread = workspace.active.clone().unwrap();
            let second_thread = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == second.key)
                .unwrap()
                .clone();
            workspace.select_surface(SurfaceTab::Files, window, cx);
            workspace.select_surface(SurfaceTab::Diff, window, cx);
            workspace.close_surface(SurfaceTab::Diff, window, cx);
            workspace.close_surface(SurfaceTab::Files, window, cx);
            workspace.activate(second_thread, window, cx);
            workspace.reopen_surface(window, cx);
            assert!(workspace.open_surfaces(cx).is_empty());
            workspace.activate(first_thread, window, cx);
            workspace.reopen_surface(window, cx);
            assert_eq!(workspace.surface_tab, SurfaceTab::Files);
            workspace.reopen_surface(window, cx);
            assert_eq!(workspace.surface_tab, SurfaceTab::Diff);
        });
    }

    const TABS: [(SurfaceTab, &str); 5] = [
        (SurfaceTab::Terminal, "probe-terminal"),
        (SurfaceTab::Files, "probe-files"),
        (SurfaceTab::Diff, "probe-diff"),
        (SurfaceTab::File(71), "probe-file"),
        (SurfaceTab::SideChat(TabId::new(73)), "probe-side-chat"),
    ];

    #[derive(Default)]
    struct TabProbe {
        closed: Vec<SurfaceTab>,
        activations: usize,
    }

    impl Render for TabProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = cx.theme().clone();
            div()
                .flex()
                .w_full()
                .children(
                    TABS.into_iter()
                        .enumerate()
                        .map(|(index, (tab, selector))| {
                            let close = PanelTabCloseButton {
                                tab,
                                title: tab.label().into(),
                            }
                            .render(
                                &theme,
                                cx.listener(|this, tab: &SurfaceTab, _, _| this.closed.push(*tab)),
                            )
                            .debug_selector(move || tab.label().into());
                            crate::components::Tab::new(tab.label(), index, 0)
                                .group(tab.hover_group())
                                .end_slot(close)
                                .render(&theme)
                                .debug_selector(move || selector.into())
                                .w(px(100.))
                                .child(tab.label())
                                .on_click(cx.listener(|this, _, _, _| this.activations += 1))
                        }),
                )
        }
    }

    #[test]
    fn hovering_and_clicking_each_close_button_dispatches_only_its_tab() {
        let mut app = TestAppContext::single();
        app.update(theme::install_test_theme);
        let (probe, cx) = app.add_window_view(|_, _| TabProbe::default());
        for (tab, selector) in TABS {
            let center = cx.debug_bounds(selector).unwrap().center();
            cx.simulate_mouse_move(center, None, Modifiers::default());
            cx.update(|window, app| window.simulate_next_frame(app));
            cx.run_until_parked();
            let close = cx
                .debug_bounds(tab.label())
                .unwrap_or_else(|| panic!("missing close button for {}", tab.label()));
            assert_eq!(close.size, gpui::size(px(16.), px(16.)));
            cx.simulate_click(close.center(), Modifiers::default());
        }
        probe.read_with(cx, |probe, _| {
            assert_eq!(probe.closed, TABS.map(|(tab, _)| tab));
            assert_eq!(probe.activations, 0);
        });
    }

    #[test]
    fn launcher_keys_only_select_available_tabs() {
        assert_eq!(
            SurfaceTab::from_shortcut("t", false, true),
            Some(SurfaceTab::Terminal)
        );
        assert_eq!(SurfaceTab::from_shortcut("d", false, true), None);
        assert_eq!(
            SurfaceTab::from_shortcut("d", true, true),
            Some(SurfaceTab::Diff)
        );
        assert_eq!(SurfaceTab::from_shortcut("tab", true, true), None);
        assert_eq!(
            SurfaceTab::from_shortcut("s", false, true),
            Some(SurfaceTab::NewSideChat)
        );
        assert_eq!(SurfaceTab::from_shortcut("s", true, false), None);
        assert!(RightPanelTabs::new(vec![], SurfaceTab::Diff).is_none());
        assert_eq!(
            RightPanelTabs::new(vec![SurfaceTab::Terminal], SurfaceTab::Diff)
                .unwrap()
                .active,
            SurfaceTab::Terminal
        );
    }
}
