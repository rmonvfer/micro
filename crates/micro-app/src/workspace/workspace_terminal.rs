use std::path::PathBuf;

use gpui::{
    div, prelude::*, AnyView, App, Context, Entity, EntityId, FocusHandle, Focusable, Render,
    Subscription, Window,
};

use super::{SurfaceTab, Workspace};
use crate::{
    pane_group::{PaneGroup, PaneGroupEvent},
    store::{SavedSurface, TerminalDock},
    tabs::TabId,
    theme::{self, ActiveThemeExt},
    thread::Thread,
};

pub(super) struct ThreadTerminal {
    view: TerminalSurface,
    _subscription: Option<Subscription>,
}

impl Workspace {
    pub(super) fn terminal_surface(
        &self,
        id: EntityId,
        dock: TerminalDock,
    ) -> Option<TerminalSurface> {
        self.terminals
            .get(&(id, dock))
            .map(|terminal| terminal.view.clone())
    }

    pub(crate) fn details_terminals(
        &self,
        id: EntityId,
        cx: &App,
    ) -> Vec<(TerminalDock, String, bool)> {
        [TerminalDock::Bottom, TerminalDock::Right]
            .into_iter()
            .filter_map(|dock| {
                let TerminalSurface::Ready(panes) = self.terminal_surface(id, dock)? else {
                    return None;
                };
                let metadata = panes.read(cx).active_metadata(cx);
                Some((dock, metadata.title.to_string(), metadata.running))
            })
            .collect()
    }

    pub(crate) fn focus_details_terminal(
        &mut self,
        dock: TerminalDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if dock == TerminalDock::Right {
            self.select_surface(SurfaceTab::Terminal, window, cx);
        } else if let Some(thread) = self.active.as_ref()
            && let Some(surface) = self.terminal_surface(thread.entity_id(), dock)
        {
            self.focus_mode = false;
            self.terminal_open = true;
            self.surface_tools.maximized = false;
            window.focus(&surface.focus_handle(cx), cx);
            self.state_changed(cx);
        }
    }

    pub(super) fn ensure_terminal(
        &mut self,
        thread: &Entity<Thread>,
        dock: TerminalDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.terminals.contains_key(&(thread.entity_id(), dock))
            && let Err(error) = self.open_thread_terminal(thread, dock, None, window, cx)
        {
            self.terminal_failed(thread, dock, &error, cx);
        }
    }

    fn terminal_failed(
        &mut self,
        thread: &Entity<Thread>,
        dock: TerminalDock,
        error: &anyhow::Error,
        cx: &mut Context<Self>,
    ) {
        let cwd = thread.read(cx).cwd();
        let failure = cx.new(|cx| TerminalFailure::new(cwd, format!("{error:#}"), cx));
        self.terminals.insert(
            (thread.entity_id(), dock),
            ThreadTerminal {
                view: TerminalSurface::Failed(failure),
                _subscription: None,
            },
        );
        cx.notify();
    }

    pub(super) fn clear_terminal_failure(&mut self, dock: TerminalDock) {
        if let Some(thread) = &self.active {
            let key = (thread.entity_id(), dock);
            if self
                .terminals
                .get(&key)
                .is_some_and(|slot| matches!(slot.view, TerminalSurface::Failed(_)))
            {
                self.terminals.remove(&key);
            }
        }
    }

    pub(super) fn open_thread_terminal(
        &mut self,
        thread: &Entity<Thread>,
        dock: TerminalDock,
        command: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let id = thread.entity_id();
        let panes = PaneGroup::build(Some(&thread.read(cx).cwd()), command, window, cx)?;
        let subscription = cx.subscribe_in(&panes, window, move |workspace, panes, event, window, cx| {
            // Docking moves the group and its active shell together.
            let dock = [TerminalDock::Bottom, TerminalDock::Right].into_iter().find(|&dock| {
                matches!(workspace.terminal_surface(id, dock), Some(TerminalSurface::Ready(owner)) if &owner == panes)
            });
            let Some(dock) = dock else { return };
            match event {
                PaneGroupEvent::Exited | PaneGroupEvent::CloseRequested => {
                    workspace.terminals.remove(&(id, dock));
                    if workspace.active.as_ref().map(Entity::entity_id) != Some(id) {
                        if let Some(thread) = workspace.threads.get(&TabId::new(id.as_u64()))
                            && let Some(panel) = workspace.inactive_thread_panels.get_mut(&thread.read(cx).state.key)
                        {
                            match dock {
                                TerminalDock::Bottom => panel.bottom_terminal_open = false,
                                TerminalDock::Right => panel.remove_tabs(|tab| *tab == SavedSurface::Terminal),
                            }
                            workspace.state_changed(cx);
                        }
                        cx.notify();
                        return;
                    }
                    match dock {
                        TerminalDock::Bottom if workspace.terminal_open => {
                            workspace.close_terminal_drawer(window, cx);
                        }
                        TerminalDock::Right if workspace.panel_terminal_open => {
                            if workspace.panel_visible(cx) && workspace.surface_tab == SurfaceTab::Terminal {
                                workspace.close_surface(SurfaceTab::Terminal, window, cx);
                            } else {
                                workspace.panel_terminal_open = false;
                                workspace.state_changed(cx);
                            }
                        }
                        _ => cx.notify(),
                    }
                }
                PaneGroupEvent::Attention(attention) => workspace.terminal_attention(id, dock, attention, window, cx),
                PaneGroupEvent::MetadataChanged => {
                    if workspace.thread_details.is_some()
                        && workspace.active.as_ref().map(Entity::entity_id) == Some(id)
                    {
                        cx.notify();
                    }
                }
                PaneGroupEvent::AddSelectionToChat(text) => {
                    if let Some(thread) = workspace.active.clone().filter(|thread| thread.entity_id() == id) {
                        let view = workspace.thread_view(&thread, window, cx);
                        view.update(cx, |view, cx| view.add_terminal_selection(text, window, cx));
                    }
                }
            }
        });
        self.terminals.insert(
            (id, dock),
            ThreadTerminal {
                view: TerminalSurface::Ready(panes),
                _subscription: Some(subscription),
            },
        );
        Ok(())
    }

    pub(super) fn close_terminal_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_terminal_failure(TerminalDock::Bottom);
        self.terminal_open = false;
        self.terminal_maximized = false;
        self.focus_active(window, cx);
        self.state_changed(cx);
    }

    pub(super) fn move_terminal(
        &mut self,
        from: TerminalDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active.as_ref().map(Entity::entity_id) else {
            return;
        };
        let (to, destination_open) = match from {
            TerminalDock::Bottom => (TerminalDock::Right, self.panel_terminal_open),
            TerminalDock::Right => (TerminalDock::Bottom, self.terminal_open),
        };
        let Some(terminal) = self.terminals.remove(&(id, from)) else {
            return;
        };
        let replacement = self.terminals.insert((id, to), terminal);
        let source_open = destination_open && replacement.is_some();
        if let Some(replacement) = replacement {
            self.terminals.insert((id, from), replacement);
        }
        self.terminal_maximized = false;
        self.surface_tools.maximized = false;
        match to {
            TerminalDock::Right => {
                self.terminal_open = source_open;
                self.select_surface(SurfaceTab::Terminal, window, cx);
            }
            TerminalDock::Bottom => {
                self.terminal_open = true;
                if !source_open {
                    self.close_surface(SurfaceTab::Terminal, window, cx);
                }
                if let Some(terminal) = self.terminal_surface(id, to) {
                    window.focus(&terminal.focus_handle(cx), cx);
                }
                self.state_changed(cx);
            }
        }
    }
}

#[derive(Clone)]
pub(super) enum TerminalSurface {
    Ready(Entity<PaneGroup>),
    Failed(Entity<TerminalFailure>),
}

impl TerminalSurface {
    pub(super) fn into_view(self) -> AnyView {
        match self {
            Self::Ready(view) => view.into(),
            Self::Failed(view) => view.into(),
        }
    }

    pub(super) fn directory(&self, cx: &App) -> gpui::SharedString {
        match self {
            Self::Ready(panes) => panes
                .read(cx)
                .active_metadata(cx)
                .directory
                .clone()
                .unwrap_or_default(),
            Self::Failed(failure) => failure.read(cx).directory.display().to_string().into(),
        }
    }

    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Ready(panes) => panes.focus_handle(cx),
            Self::Failed(failure) => failure.read(cx).focus.clone(),
        }
    }
}

pub(super) struct TerminalFailure {
    directory: PathBuf,
    reason: String,
    focus: FocusHandle,
}

impl TerminalFailure {
    pub(super) fn new(directory: PathBuf, reason: String, cx: &mut Context<Self>) -> Self {
        Self {
            directory,
            reason,
            focus: cx.focus_handle(),
        }
    }
}

impl Render for TerminalFailure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("terminal-start-error")
            .debug_selector(|| "terminal-start-error".into())
            .role(gpui::Role::Alert)
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .font_family(theme::FONT_FAMILY)
            .text_size(crate::theme::LabelSize::Small.rems())
            .text_color(theme.text)
            .child(format!(
                "{}. Close and reopen the terminal to retry.",
                self.reason.trim_end_matches('.')
            ))
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{
        automations, bind_keys, engine,
        pty::{Pty, PtyDimensions},
        settings::SettingsStore,
        store::PanelDisplay,
    };
    use gpui::{px, Modifiers, TestAppContext};
    use portable_pty::CommandBuilder;

    fn terminal_id(workspace: &Workspace, dock: TerminalDock) -> EntityId {
        let id = workspace.active.as_ref().unwrap().entity_id();
        let Some(TerminalSurface::Ready(panes)) = workspace.terminal_surface(id, dock) else {
            panic!("expected a live {dock:?} terminal");
        };
        panes.entity_id()
    }

    #[test]
    fn drawer_shortcut_and_header_preserve_both_live_terminals_through_docking() {
        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| {
                settings.shell_integration = false;
                settings.panel_animation_duration_ms = 0;
            });
            theme::init(cx);
            automations::init(cx);
            engine::init(store, cx);
            bind_keys(cx);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        cx.update(|window, cx| {
            owner.update(cx, |workspace, cx| {
                workspace.select_surface(SurfaceTab::Terminal, window, cx);
                assert!(workspace.panel_terminal_open);
                assert!(!workspace.terminal_open);
            })
        });
        for width in [1320., 981., 980., 900., 760., 640., 1320.] {
            cx.simulate_resize(gpui::size(px(width), px(840.)));
            let tab = cx.debug_bounds("active-surface-tab").unwrap();
            let header = cx.debug_bounds("chat-header").unwrap();
            let details = cx.debug_bounds("toggle-thread-details").unwrap();
            let drawer = cx.debug_bounds("surface-drawer").unwrap();
            let maximize = cx.debug_bounds("maximize-surface").unwrap();
            assert_eq!(drawer.top(), px(0.));
            assert_eq!(header.bottom(), tab.bottom());
            assert!(header.size.height >= theme::TITLE_BAR_MIN_HEIGHT);
            assert_eq!(details.right(), drawer.left() - px(12.));
            assert_eq!(details.top(), maximize.top());
            assert!(tab.left() > details.right() && tab.right() <= maximize.left());
        }
        let right = owner.read_with(cx, |workspace, _| {
            terminal_id(workspace, TerminalDock::Right)
        });
        cx.simulate_keystrokes("cmd-j");
        let bottom = owner.read_with(cx, |workspace, cx| {
            assert!(workspace.terminal_open && workspace.panel_terminal_open);
            let state = workspace.snapshot(cx);
            assert!(state.terminal_open && state.terminal_dock == TerminalDock::Bottom);
            let key = state.active_thread.as_ref().unwrap();
            assert!(state.thread_panels[key]
                .tabs
                .contains(&SavedSurface::Terminal));
            terminal_id(workspace, TerminalDock::Bottom)
        });
        assert_ne!(right, bottom);
        let header = cx.debug_bounds("terminal-header").unwrap();
        let grip = cx.debug_bounds("resize-terminal").unwrap();
        let rem = cx.update(|window, _| window.rem_size());
        assert_eq!(header.size.height, rem * 2.);
        assert_eq!(grip.size.height, px(6.));
        assert_eq!(grip.center().y + px(1.), header.top());
        let modifiers = Modifiers::default();
        let button = gpui::MouseButton::Left;
        let start = grip.center() + gpui::point(px(0.), px(-2.));
        let end = start + gpui::point(px(0.), px(-64.));
        cx.simulate_mouse_down(start, button, modifiers);
        cx.simulate_mouse_move(end, button, modifiers);
        cx.simulate_mouse_up(end, button, modifiers);
        assert!(cx.debug_bounds("terminal-header").unwrap().top() < header.top());
        let position = cx.debug_bounds("resize-terminal").unwrap().center();
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            modifiers,
            button,
            click_count: 2,
            first_mouse: false,
        });
        assert_eq!(cx.debug_bounds("terminal-header").unwrap(), header);

        let drawer_toggle = cx.debug_bounds("toggle-terminal").unwrap().center();
        cx.simulate_click(drawer_toggle, Modifiers::default());
        cx.run_until_parked();
        owner.read_with(cx, |workspace, _| {
            assert!(!workspace.terminal_open && workspace.panel_terminal_open);
            assert_eq!(terminal_id(workspace, TerminalDock::Right), right);
        });
        cx.simulate_keystrokes("cmd-j");
        cx.update(|window, cx| {
            owner.update(cx, |workspace, cx| {
                assert_eq!(terminal_id(workspace, TerminalDock::Bottom), bottom);
                workspace.move_terminal(TerminalDock::Bottom, window, cx);
                assert_eq!(terminal_id(workspace, TerminalDock::Right), bottom);
                assert_eq!(terminal_id(workspace, TerminalDock::Bottom), right);
                workspace.close_terminal_drawer(window, cx);
                workspace.move_terminal(TerminalDock::Right, window, cx);
                assert!(workspace.terminal_open && !workspace.panel_terminal_open);
                assert_eq!(terminal_id(workspace, TerminalDock::Bottom), bottom);
                workspace.select_surface(SurfaceTab::Terminal, window, cx);
                assert_eq!(terminal_id(workspace, TerminalDock::Right), right);
                assert_eq!(workspace.terminals.len(), 2);
            })
        });
    }

    #[test]
    fn a_shell_start_failure_keeps_the_terminal_tab_visible_and_close_clears_the_error() {
        let directory = tempfile::tempdir().unwrap();
        let cause = Pty::spawn(
            CommandBuilder::new(directory.path().join("missing-shell")),
            PtyDimensions {
                cols: 80,
                rows: 24,
                cell_width: 8,
                cell_height: 16,
            },
            Some(directory.path()),
        )
        .err()
        .expect("spawning a missing executable must fail");
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(store, cx);
            bind_keys(cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                let thread = workspace.active.clone().unwrap();
                workspace.panel_display = PanelDisplay::Tabs;
                workspace.panel_terminal_open = true;
                workspace.surface_tab = SurfaceTab::Terminal;
                workspace.terminal_failed(&thread, TerminalDock::Right, &cause, cx);
                workspace.select_surface(SurfaceTab::Terminal, window, cx);
                assert!(matches!(
                    workspace.terminal_surface(thread.entity_id(), TerminalDock::Right),
                    Some(TerminalSurface::Failed(_))
                ));
            });
        });
        assert!(cx.debug_bounds("terminal-start-error").is_some());
        cx.simulate_keystrokes("cmd-w");
        assert!(
            workspace.read_with(cx, |workspace, _| !workspace.panel_terminal_open
                && workspace.terminals.is_empty())
        );
        crate::panel_motion::settle_panels(cx);
        assert!(cx.debug_bounds("terminal-start-error").is_none());
    }
}
