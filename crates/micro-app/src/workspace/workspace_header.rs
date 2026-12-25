use std::{cell::Cell, rc::Rc};

use super::*;
use crate::{
    components::{tooltip, IconButton, TruncateText, UI_LABEL_LINE_HEIGHT},
    theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize},
    transcript::Entry,
};

const CHAT_DETAILS_INSET: Pixels = px(12.);
const WINDOW_CONTROLS_INSET: Pixels = px(13.);
const THREAD_TITLE_WEIGHT: gpui::FontWeight = gpui::FontWeight::MEDIUM;

#[derive(Default)]
pub(super) struct ThreadNavigationHistory {
    swipe: Option<(f32, f32)>,
    tabs: Vec<TabId>,
    selected: usize,
}

impl ThreadNavigationHistory {
    fn swipe_direction(&mut self, event: &gpui::ScrollEvent) -> Option<bool> {
        if event.modifiers.modified() || !matches!(event.delta, gpui::ScrollDelta::Pixels(_)) {
            self.swipe = None;
            return None;
        }
        let gpui::ScrollDelta::Pixels(delta) = event.delta else {
            return None;
        };
        match event.touch_phase {
            gpui::TouchPhase::Started => self.swipe = Some((0., 0.)),
            gpui::TouchPhase::Cancelled => self.swipe = None,
            gpui::TouchPhase::Moved | gpui::TouchPhase::Ended => {}
        }
        let (x, y) = self.swipe.as_mut()?;
        *x += f32::from(delta.x);
        *y += f32::from(delta.y).abs();
        if event.touch_phase != gpui::TouchPhase::Ended {
            return None;
        }
        // Commit on lift so a short swipe can be reversed and momentum is ignored.
        let (x, y) = self.swipe.take()?;
        (x.abs() >= 64. && x.abs() > y * 2.).then_some(x < 0.)
    }

    pub(super) fn visit(&mut self, tab: TabId) {
        if self.tabs.get(self.selected) == Some(&tab) {
            return;
        }
        self.tabs.truncate(self.selected.saturating_add(1));
        self.tabs.push(tab);
        self.selected = self.tabs.len() - 1;
    }

    fn destination(&self, forward: bool, exists: impl Fn(TabId) -> bool) -> Option<(usize, TabId)> {
        if forward {
            self.tabs
                .iter()
                .copied()
                .enumerate()
                .skip(self.selected.saturating_add(1))
                .find(|(_, id)| exists(*id))
        } else {
            self.tabs
                .iter()
                .copied()
                .enumerate()
                .take(self.selected)
                .rev()
                .find(|(_, id)| exists(*id))
        }
    }
}

pub(super) struct WorkspacePageHeader<'a> {
    pub(super) backdrop: Option<AnyElement>,
    pub(super) workspace: &'a Workspace,
    pub(super) sidebar_width: Option<Pixels>,
    pub(super) viewport_width: Pixels,
    pub(super) inline_panel: bool,
    pub(super) details_open: bool,
    pub(super) chat_visible: bool,
}

pub(super) fn titlebar_region(
    id: &'static str,
    draggable: bool,
    cx: &Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div().id(id).when(draggable, |region| {
        region
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.titlebar_dragging = true),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.titlebar_dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.titlebar_dragging = false),
            )
            .on_mouse_move(cx.listener(|this, _, window, _| {
                if this.titlebar_dragging {
                    this.titlebar_dragging = false;
                    window.start_window_move();
                }
            }))
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
    })
}

impl WorkspacePageHeader<'_> {
    pub(super) fn render(
        self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> AnyElement {
        if self.workspace.focus_mode {
            return titlebar_region("titlebar", true, cx)
                .w_full()
                .h(theme::title_bar_height(window))
                .flex_none()
                .bg(theme.editor_background)
                .into_any_element();
        }
        let compact = self.viewport_width < px(640.);
        let gutter = if compact {
            DynamicSpacing::Base08
        } else {
            DynamicSpacing::Base12
        }
        .px(cx);
        let button_pitch =
            ButtonSize::Default.rems().to_pixels(window.rem_size()) + DynamicSpacing::Base04.px(cx);
        let chrome = SidebarTitlebar {
            workspace: self.workspace,
            width: self.sidebar_width,
        };
        titlebar_region("titlebar", true, cx)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(theme::title_bar_height(window))
            .w_full()
            .bg(theme
                .title_bar
                .opacity(f32::from(theme.glass_opacity) / 100.))
            .children(self.backdrop)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(theme.border),
            )
            .child(chrome.render(theme, cx))
            .when(self.chat_visible, |bar| {
                bar.child(
                    div()
                        .relative()
                        .debug_selector(|| "chat-header".into())
                        .min_w_0()
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.rems(cx))
                        .pl(gutter)
                        .pr(if self.workspace.active.is_none() {
                            gutter
                        } else if self.inline_panel {
                            gutter + button_pitch
                        } else {
                            gutter + button_pitch * self.workspace.header_control_count(cx)
                        })
                        .child(
                            ChatHeader {
                                workspace: self.workspace,
                                compact,
                            }
                            .render(theme, window, cx),
                        )
                        .when(
                            self.inline_panel && self.workspace.active.is_some(),
                            |header| {
                                header.child(
                                    div()
                                        .absolute()
                                        .right(CHAT_DETAILS_INSET)
                                        .top_0()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .child(self.workspace.header_toggle(
                                            HeaderAction::Details,
                                            self.details_open,
                                            theme,
                                            cx,
                                        )),
                                )
                            },
                        ),
                )
            })
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
pub(super) enum HeaderControlsPlacement {
    Closed,
    Dock {
        progress: f32,
    },
    ClosingDock {
        painted_width: Pixels,
        remaining: f32,
    },
}

#[derive(Clone, Copy)]
enum HeaderAction {
    Details,
    Terminal,
    Panel,
    Maximize,
    ConversationSplit,
    FocusMode,
}

impl Workspace {
    fn header_control_count(&self, cx: &App) -> f32 {
        if self.active_project(cx).is_some() {
            4.
        } else {
            3.
        }
    }

    pub(super) fn surface_tabbar_controls_inset(&self, cx: &App) -> Pixels {
        let button_pitch = ButtonSize::Default
            .rems()
            .to_pixels(SettingsStore::ui_rem_size(cx))
            + DynamicSpacing::Base04.px(cx);
        WINDOW_CONTROLS_INSET + button_pitch * self.header_control_count(cx)
    }

    pub(crate) fn swipe_history(
        &mut self,
        event: &gpui::ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(forward) = self.navigation_history.swipe_direction(event)
            && let Some((index, id)) = self
                .navigation_history
                .destination(forward, |tab| self.threads.contains_key(&tab))
            && let Some(thread) = self.threads.get(&id).cloned()
        {
            self.navigation_history.selected = index;
            self.activate(thread, window, cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn open_project_settings(
        &mut self,
        project: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_context_menu(cx);
        self.open_settings(&OpenSettings, window, cx);
        if let Some((page, _)) = &self.settings_page {
            page.update(cx, |page, cx| page.open_project(project, cx));
        }
    }

    pub(super) fn render_header_controls(
        &self,
        placement: HeaderControlsPlacement,
        details_open: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.focus_mode {
            let mut buttons = vec![self.header_toggle(HeaderAction::FocusMode, false, theme, cx)];
            if let Some(thread) = &self.active {
                buttons.extend(self.transcript_toggle(thread, theme, cx));
            }
            return WorkspaceTitlebarControls { buttons }.into_any_element();
        }
        let panel_open = !self.focus_mode && self.panel_visible(cx);
        let mut buttons = Vec::with_capacity(4);
        if self.active_project(cx).is_some() {
            buttons.push(self.header_toggle(
                HeaderAction::ConversationSplit,
                self.conversation_layout(cx).is_some(),
                theme,
                cx,
            ));
        }
        if let HeaderControlsPlacement::Dock { progress } = placement {
            let maximize = self.header_toggle(
                HeaderAction::Maximize,
                self.surface_tools.maximized,
                theme,
                cx,
            );
            buttons.push(maximize.opacity(progress));
        } else {
            let details = self.header_toggle(HeaderAction::Details, details_open, theme, cx);
            buttons.push(match placement {
                HeaderControlsPlacement::ClosingDock {
                    painted_width,
                    remaining,
                } => {
                    let closed_inset = WINDOW_CONTROLS_INSET
                        + (ButtonSize::Default
                            .rems()
                            .to_pixels(SettingsStore::ui_rem_size(cx))
                            + DynamicSpacing::Base04.px(cx))
                            * 2.;
                    let inset_difference = closed_inset - CHAT_DETAILS_INSET;
                    details
                        .relative()
                        .left(inset_difference * remaining - painted_width)
                }
                _ => details,
            });
        }
        buttons.push(self.header_toggle(
            HeaderAction::Terminal,
            !self.focus_mode && self.terminal_open,
            theme,
            cx,
        ));
        buttons.push(self.header_toggle(HeaderAction::Panel, panel_open, theme, cx));
        WorkspaceTitlebarControls { buttons }.into_any_element()
    }

    fn transcript_toggle(
        &self,
        thread: &Entity<Thread>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let state = thread.read(cx);
        if state.transcript.entries.is_empty() {
            return None;
        }
        let id = thread.entity_id();
        Some(crate::thread_view::transcript_selector(
            state.transcript_visibility(cx),
            theme,
            |mode| {
                cx.listener(move |workspace, _, _, cx| {
                    if let Some((view, _)) = workspace.views.get(&id) {
                        view.update(cx, |view, cx| view.set_transcript_mode(mode, cx));
                    }
                    cx.stop_propagation();
                    cx.notify();
                })
            },
        ))
    }

    fn header_toggle(
        &self,
        action: HeaderAction,
        pressed: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (id, glyph, label, tip) = match action {
            HeaderAction::Details => (
                "toggle-thread-details",
                "square-menu",
                "Toggle thread details panel",
                "Toggle thread details (⇧⌘B)",
            ),
            HeaderAction::Terminal => (
                "toggle-terminal",
                "panel-bottom",
                "Toggle terminal drawer",
                "Toggle terminal drawer (⌘J)",
            ),
            HeaderAction::Panel => (
                "toggle-panel",
                "panel-right",
                "Toggle right panel",
                "Toggle right panel (⌥⌘B)",
            ),
            HeaderAction::Maximize if pressed => (
                "surface-maximize",
                "minimize-2",
                "Restore panel size",
                "Restore panel size (⌥⌘E)",
            ),
            HeaderAction::Maximize => (
                "surface-maximize",
                "maximize-2",
                "Maximize panel",
                "Maximize panel (⌥⌘E)",
            ),
            HeaderAction::ConversationSplit if pressed => (
                "toggle-conversation-split",
                "panels-top-left",
                "Show one conversation",
                "Show one conversation",
            ),
            HeaderAction::ConversationSplit => (
                "toggle-conversation-split",
                "panels-top-left",
                "Split conversations",
                "Split conversations",
            ),
            HeaderAction::FocusMode => (
                "exit-focus-mode",
                "minimize-2",
                "Exit focus mode",
                "Exit focus mode",
            ),
        };
        IconButton::new(id, glyph)
            .toggled(pressed)
            .render(theme)
            .when(matches!(action, HeaderAction::Details), |button| {
                button.track_focus(&self.details_trigger_focus)
            })
            .debug_selector(move || {
                if id == "surface-maximize" {
                    "maximize-surface".into()
                } else {
                    id.into()
                }
            })
            .aria_label(label)
            .tooltip(tooltip(tip))
            .on_click(cx.listener(move |workspace, _, window, cx| {
                cx.stop_propagation();
                match action {
                    HeaderAction::Details => workspace.toggle_thread_details(window, cx),
                    HeaderAction::Terminal => {
                        workspace.toggle_terminal(&ToggleTerminal, window, cx)
                    }
                    HeaderAction::Panel => workspace.toggle_surface_panel(window, cx),
                    HeaderAction::Maximize => workspace.toggle_surface_maximized(window, cx),
                    HeaderAction::ConversationSplit => {
                        workspace.toggle_conversation_split(&ToggleConversationSplit, window, cx)
                    }
                    HeaderAction::FocusMode => {
                        workspace.toggle_focus_mode(&ToggleFocusMode, window, cx)
                    }
                }
            }))
    }
}

#[derive(IntoElement)]
struct WorkspaceTitlebarControls {
    buttons: Vec<gpui::Stateful<gpui::Div>>,
}

impl RenderOnce for WorkspaceTitlebarControls {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .id("panel-controls")
            .flex()
            .flex_none()
            .items_center()
            .gap(DynamicSpacing::Base04.rems(cx))
            .h(theme::title_bar_height(window))
            .absolute()
            .right(WINDOW_CONTROLS_INSET)
            .top_0()
            .children(self.buttons)
    }
}

struct SidebarTitlebar<'a> {
    workspace: &'a Workspace,
    width: Option<Pixels>,
}

pub(super) fn sidebar_collapsed_chrome_width(cx: &App) -> Pixels {
    theme::TRAFFIC_LIGHT_PADDING
        + ButtonSize::Default
            .rems()
            .to_pixels(SettingsStore::ui_rem_size(cx))
        + DynamicSpacing::Base12.px(cx)
}

impl SidebarTitlebar<'_> {
    fn render(self, theme: &Theme, cx: &mut Context<Workspace>) -> AnyElement {
        let collapsed_width = sidebar_collapsed_chrome_width(cx);
        let expanded = self.width.is_some_and(|width| width >= collapsed_width);
        let header = div()
            .relative()
            .flex()
            .flex_none()
            .h_full()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .pl(theme::TRAFFIC_LIGHT_PADDING)
            .pr(theme.spacing(crate::theme::DynamicSpacing::Base12))
            .overflow_hidden()
            .debug_selector(|| "sidebar-titlebar".into())
            .w(self.width.unwrap_or_default().max(collapsed_width))
            .child(
                IconButton::new("toggle-sidebar", "panel-left")
                    .toggled(!self.workspace.focus_mode && self.workspace.sidebar_open)
                    .render(theme)
                    .aria_label("Toggle main sidebar")
                    .tooltip(tooltip("Toggle main sidebar (⌘B)"))
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        cx.stop_propagation();
                        workspace.toggle_sidebar(&ToggleSidebar, window, cx);
                    })),
            );
        let brand_hover = theme.ghost_hover;
        let brand_active = theme.ghost_element_active;
        let brand = div()
            .id("workspace-home")
            .role(gpui::Role::Button)
            .tab_index(0)
            .focus_visible(|s| s.underline())
            .aria_label("Micro home")
            .min_w_0()
            .max_w_full()
            .h(ButtonSize::Default.rems())
            .flex()
            .items_center()
            .px(theme.spacing(DynamicSpacing::Base04))
            .rounded(theme::sizes::RADIUS_SM)
            .text_size(LabelSize::Small.rems())
            .line_height(UI_LABEL_LINE_HEIGHT)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(move |s| s.bg(brand_hover))
            .active(move |s| s.bg(brand_active))
            .tooltip(tooltip("New chat"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|workspace, _, window, cx| {
                cx.stop_propagation();
                workspace.start_chat(window, cx);
            }))
            .child(div().min_w_0().truncate_text().child("Micro"));
        header
            .on_scroll(cx.listener(Workspace::swipe_history))
            .when(expanded, |header| {
                header.child(div().flex().flex_1().min_w_0().child(brand))
            })
            .when(expanded, |header| {
                let navigation =
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .children([false, true].map(|forward| {
                            let entry = self
                                .workspace
                                .navigation_history
                                .destination(forward, |tab| {
                                    self.workspace.threads.contains_key(&tab)
                                });
                            let (id, icon, label) = if forward {
                                ("history-forward", "arrow-right", "Go forward")
                            } else {
                                ("history-back", "arrow-left", "Go back")
                            };
                            IconButton::new(id, icon)
                                .icon_size(IconSize::Small)
                                .render(theme)
                                .debug_selector(move || id.into())
                                .flex_none()
                                .aria_label(label)
                                .tooltip(tooltip(label))
                                .when(entry.is_none(), |button| {
                                    button.opacity(0.35).cursor_default().tab_stop(false)
                                })
                                .on_click(cx.listener(move |workspace, _, window, cx| {
                                    cx.stop_propagation();
                                    if let Some((index, id)) = entry
                                        && let Some(thread) = workspace.threads.get(&id).cloned()
                                    {
                                        workspace.navigation_history.selected = index;
                                        workspace.activate(thread, window, cx);
                                    }
                                }))
                        }));
                header.child(navigation)
            })
            .into_any_element()
    }
}

struct ChatHeader<'a> {
    workspace: &'a Workspace,
    compact: bool,
}

impl ChatHeader<'_> {
    fn render(self, theme: &Theme, window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
        let breadcrumb = WorkspaceBreadcrumb {
            compact: self.compact,
        }
        .frame(theme);
        let Some(active) = self.workspace.active.as_ref() else {
            return ParentBreadcrumbFit::wrap(None, breadcrumb);
        };
        let tab = tab_id(active);
        let thread = active.read(cx);
        let title = self.workspace.thread_title(active, cx);
        let rename = self
            .workspace
            .renaming
            .as_ref()
            .filter(|rename| rename.in_titlebar && rename.target == Target::Thread(tab));
        let project_name = (!thread.state.chat).then(|| store::project_name(&thread.project));
        // The engine allocates a session ID when the view opens, before the first prompt.
        let has_conversation = thread.state.delegated_by.is_some()
            || thread
                .transcript
                .entries
                .iter()
                .any(|entry| matches!(entry, Entry::User { .. } | Entry::Assistant { .. }));
        let header_menu = if !has_conversation && !thread.state.chat {
            MenuKind::ProjectSettings(thread.project.clone())
        } else {
            MenuKind::ThreadTitle(tab)
        };
        let breadcrumb = breadcrumb.when_some(project_name, |breadcrumb, name| {
            let path = thread.project.clone();
            let label = format!("New thread in {name}");
            let color = theme.text;
            breadcrumb
                .child(
                    div()
                        .id("header-project")
                        .debug_selector(|| "header-project".into())
                        .role(gpui::Role::Button)
                        .tab_index(0)
                        .focus_visible(|s| s.underline())
                        .aria_label(label.clone())
                        .tooltip(tooltip(label))
                        .min_w_0()
                        .max_w(if self.compact { px(112.) } else { px(212.) })
                        .flex_shrink(1.)
                        .flex()
                        .items_center()
                        .gap(theme.spacing(crate::theme::DynamicSpacing::Base06))
                        .cursor_pointer()
                        .text_color(theme.text_muted)
                        .hover(move |row| row.text_color(color))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            cx.stop_propagation();
                            workspace.start_default_thread(Some(path.clone()), window, cx);
                        }))
                        .child(
                            crate::sidebar::project_monogram(&name, theme)
                                .size(IconSize::Small.rems()),
                        )
                        .child(div().min_w_0().truncate_text().child(name)),
                )
                .child(div().flex_none().text_color(theme.controls.ink).child("/"))
        });
        let delegated_by = thread.state.delegated_by.clone();
        let parent = delegated_by
            .as_ref()
            .and_then(|id| self.workspace.thread_for_session(id, cx))
            .or_else(|| {
                thread.state.side_chat.as_ref().and_then(|origin| {
                    self.workspace
                        .threads
                        .values()
                        .find(|candidate| candidate.read(cx).state.key == origin.parent_key)
                        .cloned()
                })
            });
        let parent_name = (parent.is_some() || delegated_by.is_some()).then(|| {
            parent
                .as_ref()
                .map(|thread| self.workspace.thread_title(thread, cx))
                .unwrap_or_else(|| "Parent thread".to_string())
        });
        let fit = parent_name.as_ref().map(|name| {
            let editing_title = rename.map(|editing| editing.input.read(cx).text().to_owned());
            ParentBreadcrumbFit::new(
                name,
                editing_title.as_deref().unwrap_or(&title),
                rename.is_some(),
                window,
                cx,
            )
        });
        let collapsed = fit.as_ref().is_some_and(|fit| *fit.collapsed.read(cx));
        let breadcrumb = breadcrumb.when_some(parent_name, |crumb, name| {
            let parent_tooltip = parent
                .as_ref()
                .map(|thread| self.workspace.thread_title_tooltip(thread, cx));
            let fallback_tooltip = tooltip(name.clone());
            crumb
                .child(
                    div()
                        .id("header-parent-thread")
                        .debug_selector(|| "header-parent-thread".into())
                        .role(gpui::Role::Button)
                        .tab_index(0)
                        .aria_label(format!("Open parent thread {name}"))
                        .tooltip(move |window, cx| match parent_tooltip.as_ref() {
                            Some(tooltip) => tooltip(window, cx),
                            None => fallback_tooltip(window, cx),
                        })
                        .min_w_0()
                        .max_w_full()
                        .truncate_text()
                        .cursor_pointer()
                        .text_color(theme.text_muted)
                        .hover(|s| s.text_color(theme.text))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(id) = &delegated_by {
                                workspace.open_parent_thread(id.clone(), window, cx);
                            } else if let Some(parent) = &parent {
                                workspace.activate(parent.clone(), window, cx);
                            }
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .truncate_text()
                                .debug_selector(move || {
                                    if collapsed {
                                        "parent-breadcrumb-ellipsis".into()
                                    } else {
                                        "parent-breadcrumb-name".into()
                                    }
                                })
                                .child(if collapsed { "...".into() } else { name }),
                        ),
                )
                .child(div().flex_none().text_color(theme.controls.ink).child("/"))
        });
        if let Some(rename) = rename {
            return ParentBreadcrumbFit::wrap(
                fit,
                breadcrumb.child(
                    div()
                        .id("header-rename")
                        .min_w_0()
                        .max_w(px(400.))
                        .flex_1()
                        .rounded(theme::sizes::RADIUS_SM)
                        .border_1()
                        .border_color(theme.text_accent)
                        .px(theme.spacing(DynamicSpacing::Base04))
                        .child(rename.input.clone()),
                ),
            );
        }
        let label = format!("Thread actions for {title}");
        let title_bounds = Rc::new(Cell::new(None::<gpui::Bounds<Pixels>>));
        let measured = title_bounds.clone();
        let chevron_width = IconSize::Small.rems().to_pixels(window.rem_size());
        let button = div()
            .id("header-thread-title")
            .debug_selector(|| "header-thread-title".into())
            .group("header-title")
            .role(gpui::Role::Button)
            .tab_index(0)
            .focus_visible(|s| s.underline())
            .aria_label(label)
            .tooltip(self.workspace.thread_title_tooltip(active, cx))
            .min_w(px(28.))
            .max_w_full()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .min_h(ButtonSize::Default.rems())
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(
                cx.listener(move |workspace, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let on_chevron = title_bounds
                        .get()
                        .is_some_and(|bounds| event.position().x >= bounds.right() - chevron_width);
                    if event.click_count() == 2
                        && !on_chevron
                        && event.modifiers() == gpui::Modifiers::default()
                    {
                        workspace.start_rename(Target::Thread(tab), window, cx);
                        if let Some(rename) = workspace.renaming.as_mut() {
                            rename.in_titlebar = true;
                        }
                    } else {
                        let anchor = title_bounds.get().map_or_else(
                            || event.position(),
                            |bounds| bounds.bottom_left() + gpui::point(px(0.), px(4.)),
                        );
                        workspace.open_context_menu(MenuKind::ThreadTitle(tab), anchor, cx);
                    }
                }),
            )
            .child(
                div()
                    .debug_selector(|| "header-thread-title-text".into())
                    .truncate_text()
                    .text_size(LabelSize::Default.rems())
                    .font_weight(THREAD_TITLE_WEIGHT)
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .invisible()
                    .group_hover("header-title", |icon| icon.visible())
                    .child(icon(
                        "chevron-down",
                        crate::theme::IconSize::Small.rems(),
                        theme.text_muted,
                    )),
            );
        let breadcrumb = breadcrumb
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |workspace, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    workspace.open_context_menu(header_menu.clone(), event.position, cx);
                }),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .on_children_prepainted(move |children, _, _| {
                        measured.set(children.first().copied())
                    })
                    .child(button),
            )
            .children(self.workspace.transcript_toggle(active, theme, cx));
        ParentBreadcrumbFit::wrap(fit, breadcrumb)
    }
}

struct ParentBreadcrumbFit {
    required: Pixels,
    collapsed: Entity<bool>,
}

impl ParentBreadcrumbFit {
    fn new(parent: &str, title: &str, renaming: bool, window: &mut Window, cx: &mut App) -> Self {
        let text_width = |label: &str, weight: gpui::FontWeight| {
            let style = gpui::TextStyle {
                font_family: theme::UI_FONT_FAMILY.into(),
                font_weight: weight,
                ..Default::default()
            };
            window
                .text_system()
                .layout_line(
                    label,
                    LabelSize::Default.rems().to_pixels(window.rem_size()),
                    &[style.to_run(label.len())],
                    None,
                )
                .width
        };
        let gap = DynamicSpacing::Base04.rems(cx).to_pixels(window.rem_size());
        let title_width = if renaming {
            let input_width = text_width(title, gpui::FontWeight::NORMAL);
            (input_width + gap * 2. + px(2.)).min(px(400.))
        } else {
            text_width(title, THREAD_TITLE_WEIGHT)
                + gap
                + IconSize::Small.rems().to_pixels(window.rem_size())
        };
        Self {
            required: text_width(parent, gpui::FontWeight::NORMAL) + title_width.max(px(40.)),
            collapsed: window.use_keyed_state("parent-breadcrumb-fit", cx, |_, _| false),
        }
    }

    fn wrap(fit: Option<Self>, row: gpui::Div) -> AnyElement {
        row.when_some(fit, |row, fit| {
            row.on_children_prepainted(move |children, window, cx| {
                // The row places the parent, slash, and current title last. Flex layout has
                // already reserved the actual space for the project, separators, and gaps.
                let [.., parent, _, title] = children.as_slice() else {
                    return;
                };
                let should_collapse = fit.required > parent.size.width + title.size.width;
                if should_collapse != *fit.collapsed.read(cx) {
                    let state = fit.collapsed.clone();
                    window.on_next_frame(move |_, cx| {
                        state.update(cx, |collapsed, cx| {
                            if *collapsed != should_collapse {
                                *collapsed = should_collapse;
                                cx.notify();
                            }
                        })
                    });
                }
            })
        })
        .id("thread-breadcrumb")
        .role(gpui::Role::Navigation)
        .aria_label("Thread breadcrumb")
        .into_any_element()
    }
}

struct WorkspaceBreadcrumb {
    compact: bool,
}

impl WorkspaceBreadcrumb {
    fn frame(self, theme: &Theme) -> gpui::Div {
        div()
            .min_w_0()
            .flex_1()
            .flex()
            .items_center()
            .overflow_hidden()
            .gap(theme.spacing(if self.compact {
                DynamicSpacing::Base06
            } else {
                DynamicSpacing::Base08
            }))
            .text_size(LabelSize::Default.rems())
            .line_height(UI_LABEL_LINE_HEIGHT)
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(theme.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::Tooltip;
    #[cfg(feature = "dev-control")]
    use crate::store::SideChatOrigin;

    #[cfg(feature = "dev-control")]
    #[test]
    fn projectless_transcript_toggle_lives_in_the_chat_header() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        let thread = owner.update_in(cx, |workspace, window, cx| {
            let mut state = ThreadState::new("Projectless transcript", None);
            state.chat = true;
            let thread = workspace.add_thread_entity(directory.path().to_path_buf(), state, cx);
            workspace
                .layout
                .add_tab(tab_id(&thread), TabStyle::default(), None);
            thread.update(cx, |thread, _| {
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: "Show my activity".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                });
            });
            workspace.activate(thread.clone(), window, cx);
            thread
        });
        cx.run_until_parked();
        let header = cx.debug_bounds("chat-header").expect("chat header");
        let toggle = cx
            .debug_bounds("transcript-zen")
            .expect("transcript switch");
        assert!(toggle.top() >= header.top() && toggle.bottom() <= header.bottom());
        cx.simulate_click(toggle.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                thread.read(cx).state.transcript_mode,
                Some(crate::settings::ToolCallVisibility::Zen)
            )
        });
    }

    #[test]
    fn thread_title_tooltip_expands_prompt_titles_and_preserves_renames() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        owner.update_in(cx, |workspace, window, cx| {
            let full =
                "Compare the worktree behavior in each project and report the results by folder";
            let short = format!("{}…", full.chars().take(60).collect::<String>());
            let thread = workspace.add_thread_entity(
                directory.path().to_path_buf(),
                ThreadState::new(short.clone(), None),
                cx,
            );
            let id = tab_id(&thread);
            workspace.layout.add_tab(id, TabStyle::default(), None);
            thread.update(cx, |thread, _| {
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: format!("{full}\nAdditional prompt details"),
                    images: Vec::new(),
                    files: Vec::new(),
                });
            });
            let read_tooltip = |workspace: &Workspace, window: &mut Window, cx: &mut App| {
                let tooltip = workspace.thread_title_tooltip(&thread, cx)(window, cx)
                    .downcast::<Tooltip>()
                    .unwrap();
                tooltip.read(cx).title().to_owned()
            };
            assert_eq!(workspace.thread_title(&thread, cx), short);
            assert_eq!(read_tooltip(workspace, window, cx), full);
            workspace
                .layout
                .update_style(id, |style| style.name = Some("Custom title…".into()));
            assert_eq!(read_tooltip(workspace, window, cx), "Custom title…");
        });
    }

    #[test]
    fn thread_title_uses_default_label_size_at_each_ui_scale() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        owner.update_in(cx, |workspace, window, cx| {
            workspace.push_thread(
                directory.path().to_path_buf(),
                ThreadState::new("Scaled chat title", None),
                window,
                cx,
            );
        });
        for size in [12., 14., 18.] {
            cx.update(|_, cx| {
                SettingsStore::update(cx, |settings| settings.ui_font_size = size);
            });
            cx.run_until_parked();
            let rem = cx.update(|window, _| window.rem_size());
            let expected = UI_LABEL_LINE_HEIGHT.to_pixels(LabelSize::Default.rems().into(), rem);
            let title = cx.debug_bounds("header-thread-title-text").unwrap();
            assert!(
                (title.size.height - expected).abs() <= px(0.5),
                "{size}pt: {title:?}"
            );
            let header = cx.debug_bounds("chat-header").unwrap();
            assert!(header.top() <= title.top() && title.bottom() <= header.bottom());
        }
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn parent_fits_the_chat_column_and_project_context_opens_the_selected_folder() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("Sources");
        std::fs::create_dir(&project).unwrap();
        let store = micro_session::SessionStore::new(temp.path().join("sessions"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let message = micro_types::Message::user("Review the project layout");
        let saved_id = rt.block_on(async {
            let mut session = store.create(&project, "test/model").await.unwrap();
            session.append(&message).await.unwrap();
            session.save().await.unwrap();
            session.id().to_owned()
        });
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(temp.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(store, cx);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        cx.simulate_resize(gpui::size(px(1920.), px(900.)));
        owner.update_in(cx, |workspace, window, cx| {
            let parent = ThreadState::new(
                "Workspace header measurements in nested threads across wide and narrow windows",
                None,
            );
            let mut child = ThreadState::new(
                "Review breadcrumbs and project context menus at each supported window width",
                None,
            );
            child.side_chat = Some(SideChatOrigin {
                parent_key: parent.key.clone(),
                cwd: project.clone(),
                started: true,
            });
            workspace.push_thread(project.clone(), parent, window, cx);
            workspace.push_thread(project.clone(), child, window, cx);
            workspace.sidebar_open = true;
            workspace.sidebar_width = px(208.);
        });
        cx.run_until_parked();
        cx.update(|window, app| window.simulate_next_frame(app));
        cx.run_until_parked();
        assert!(cx.debug_bounds("parent-breadcrumb-name").is_some());
        owner.update_in(cx, |workspace, _, cx| {
            workspace.sidebar_width = px(1260.);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, app| window.simulate_next_frame(app));
        cx.run_until_parked();
        assert!(cx.debug_bounds("parent-breadcrumb-ellipsis").is_some());
        assert!(cx.debug_bounds("parent-breadcrumb-name").is_none());
        owner.update_in(cx, |workspace, _, cx| {
            workspace.sidebar_width = px(208.);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, app| window.simulate_next_frame(app));
        cx.run_until_parked();
        assert!(cx.debug_bounds("parent-breadcrumb-name").is_some());
        let open_project_menu = |cx: &mut gpui::VisualTestContext| {
            let project_button = cx.debug_bounds("header-project").unwrap().center();
            cx.simulate_mouse_down(
                project_button,
                MouseButton::Right,
                gpui::Modifiers::default(),
            );
            cx.simulate_mouse_up(
                project_button,
                MouseButton::Right,
                gpui::Modifiers::default(),
            );
            cx.run_until_parked();
        };
        open_project_menu(cx);
        let menu = owner.read_with(cx, |workspace, _| {
            workspace
                .context_menu
                .as_ref()
                .map(|menu| menu.kind.clone())
        });
        assert_eq!(
            menu,
            Some(MenuKind::ProjectSettings(project.clone())),
            "draft project breadcrumb"
        );
        let settings = cx.debug_bounds("project-settings").unwrap().center();
        cx.simulate_click(settings, gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("selected-settings-project").is_some());
        assert!(owner.read_with(cx, |workspace, cx| workspace
            .settings_page
            .as_ref()
            .is_some_and(
                |(page, _)| page.read(cx).workspace_project.as_ref() == Some(&project)
            )));
        owner.update_in(cx, |workspace, window, cx| {
            workspace.close_settings(window, cx);
            workspace.active.as_ref().unwrap().update(cx, |thread, cx| {
                thread.state.session_id = Some(saved_id);
                thread.transcript =
                    crate::transcript::Transcript::from_history(std::slice::from_ref(&message));
                cx.notify();
            });
            cx.notify();
        });
        cx.run_until_parked();
        let clock = cx.update(|_, cx| cx.background_executor().clone());
        clock.advance_clock(std::time::Duration::from_millis(250));
        cx.update(|window, app| window.simulate_next_frame(app));
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-dialog").is_none());
        open_project_menu(cx);
        assert!(owner.read_with(cx, |workspace, _| matches!(
            workspace.context_menu.as_ref().map(|menu| &menu.kind),
            Some(MenuKind::ThreadTitle(_))
        )));
        assert!(cx.debug_bounds("project-settings").is_some());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn surface_add_button_clears_the_conversation_split_control() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.simulate_resize(gpui::size(px(1320.), px(720.)));
        owner.update_in(cx, |workspace, window, cx| {
            workspace.push_thread(project, ThreadState::new("Files", None), window, cx);
            workspace.toggle_surface_panel(window, cx);
            workspace.select_surface(SurfaceTab::Files, window, cx);
        });
        cx.run_until_parked();

        let add = cx.debug_bounds("add-surface").unwrap();
        let split = cx.debug_bounds("toggle-conversation-split").unwrap();
        assert!(add.right() <= split.left(), "{add:?} overlaps {split:?}");
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn history_buttons_stay_at_the_right_edge_of_the_resized_sidebar() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(temp.path().join("settings.json"), cx);
            crate::theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        for width in [208., 256., 352.] {
            workspace.update_in(cx, |workspace, _, cx| {
                workspace.sidebar_open = true;
                workspace.sidebar_width = px(width);
                cx.notify();
            });
            cx.run_until_parked();
            let header = cx.debug_bounds("sidebar-titlebar").unwrap();
            let back = cx.debug_bounds("history-back").unwrap();
            let forward = cx.debug_bounds("history-forward").unwrap();
            assert_eq!(header.size.width, px(width));
            let inset = cx.update(|window, _| window.rem_size() * (12. / 16.));
            assert!((header.right() - forward.right() - inset).abs() <= px(0.5));
            assert_eq!(back.right(), forward.left());
        }
    }

    #[test]
    fn history_swipe_requires_a_deliberate_horizontal_gesture() {
        let mut history = ThreadNavigationHistory::default();
        let mut step = |phase, x, y| {
            history.swipe_direction(&gpui::ScrollEvent {
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(x), px(y))),
                touch_phase: phase,
                ..Default::default()
            })
        };
        for (x, y, expected) in [
            (70., 0., Some(false)),
            (-88., 12., Some(true)),
            (30., 0., None),
            (100., 90., None),
        ] {
            assert_eq!(step(gpui::TouchPhase::Started, x, y), None);
            assert_eq!(step(gpui::TouchPhase::Ended, 0., 0.), expected);
            assert_eq!(step(gpui::TouchPhase::Moved, 100., 0.), None);
            assert_eq!(step(gpui::TouchPhase::Ended, 0., 0.), None);
        }
        step(gpui::TouchPhase::Started, 120., 0.);
        step(gpui::TouchPhase::Cancelled, 0., 0.);
        assert_eq!(step(gpui::TouchPhase::Ended, 0., 0.), None);
    }

    #[test]
    fn history_skips_closed_threads_and_forks_on_a_fresh_visit() {
        let mut history = ThreadNavigationHistory::default();
        for n in [1, 2, 3, 3] {
            history.visit(TabId::new(n));
        }
        assert_eq!(history.tabs.len(), 3);
        assert_eq!(
            history.destination(false, |id| id != TabId::new(2)),
            Some((0, TabId::new(1)))
        );
        history.selected = 0;
        history.visit(TabId::new(4));
        assert_eq!(history.tabs, [TabId::new(1), TabId::new(4)]);
        assert_eq!(history.destination(true, |_| true), None);
    }
}
