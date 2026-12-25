use super::*;
use crate::components::TruncateText;
use crate::theme::{DynamicSpacing, Elevation, IconSize, LabelSize};
use gpui::{Animation, AnimationExt};

const RESIZE_HANDLE_WIDTH: Pixels = px(6.);

impl Workspace {
    fn sidebar_layout(&self, viewport: Pixels) -> Option<Pixels> {
        let max_width = (viewport - px(640.)).max(theme::SIDEBAR_MIN_WIDTH);
        let width = match self.resizing {
            Some(Resizing::Sidebar {
                start_x,
                start_width,
                current_x,
            }) => {
                let raw = start_width + (current_x - start_x);
                let reveal_at = if self.sidebar_open {
                    theme::SIDEBAR_MIN_WIDTH * 0.25
                } else {
                    px(48.)
                };
                if raw < reveal_at {
                    return None;
                }
                raw
            }
            _ if self.sidebar_open => self.sidebar_width,
            _ => return None,
        };
        Some(width.clamp(theme::SIDEBAR_MIN_WIDTH, max_width))
    }

    /// Follows the pointer while a panel edge is dragged.
    fn on_resize(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.resizing.is_none() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.finish_resize(event.position.x, window, cx);
            return;
        }
        let viewport = window.viewport_size();
        let sidebar = self.sidebar_layout(viewport.width).unwrap_or_default();
        match self.resizing {
            Some(Resizing::Sidebar {
                ref mut current_x, ..
            }) => {
                *current_x = event.position.x;
            }
            Some(Resizing::Diff) => {
                let widest = (viewport.width - sidebar - CONTENT_MIN_SIZE).max(DIFF_MIN_WIDTH);
                self.diff_width = (viewport.width - event.position.x).clamp(DIFF_MIN_WIDTH, widest);
                self.terminal_width = self.diff_width;
            }
            Some(Resizing::Terminal) => {
                let tallest = (viewport.height - CONTENT_MIN_SIZE).max(TERMINAL_MIN_HEIGHT);
                self.terminal_height =
                    (viewport.height - event.position.y).clamp(TERMINAL_MIN_HEIGHT, tallest);
            }
            Some(Resizing::TerminalSide) => {
                let widest = (viewport.width - sidebar - CONTENT_MIN_SIZE).max(TERMINAL_MIN_WIDTH);
                self.terminal_width =
                    (viewport.width - event.position.x).clamp(TERMINAL_MIN_WIDTH, widest);
                self.diff_width = self.terminal_width.max(DIFF_MIN_WIDTH);
            }
            None => return,
        }
        cx.notify();
    }

    fn finish_resize(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        if let Some(Resizing::Sidebar {
            start_x,
            ref mut current_x,
            ..
        }) = self.resizing
        {
            *current_x = x;
            if (x - start_x).abs() <= px(2.) {
                self.sidebar_open = true;
            } else if let Some(width) = self.sidebar_layout(window.viewport_size().width) {
                self.sidebar_open = true;
                self.sidebar_width = width;
            } else {
                self.sidebar_open = false;
            }
        }
        if self.resizing.take().is_some() {
            self.state_changed(cx);
        }
    }

    pub(crate) fn start_resize(&mut self, edge: Resizing, cx: &mut Context<Self>) {
        self.resizing = Some(edge);
        cx.notify();
    }

    /// The terminal drawer with controls to move, maximize, or close it.
    fn render_terminal_panel(
        &self,
        terminal: TerminalSurface,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let maximized = self.terminal_maximized;
        let cwd = terminal.directory(cx);
        let terminal = terminal.into_view();
        let header = div()
            .id("terminal-header")
            .debug_selector(|| "terminal-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(DynamicSpacing::Base06.rems(cx))
            .h(theme::PANEL_HEADER_HEIGHT.rems(cx))
            .pl(DynamicSpacing::Base08.rems(cx))
            .pr(DynamicSpacing::Base04.rems(cx))
            .bg(theme.panel_background)
            .border_b_1()
            .border_color(theme.border)
            .child(icon("terminal", IconSize::XSmall.rems(), theme.text_muted))
            .child(
                div()
                    .flex_1()
                    .truncate_text()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child(cwd),
            )
            .child(
                icon_button("terminal-dock", "panel-right", theme)
                    .aria_label("Move terminal to right panel")
                    .tooltip(crate::components::tooltip("Move terminal to right panel"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.move_terminal(TerminalDock::Bottom, window, cx);
                    })),
            )
            .child(
                icon_button(
                    "terminal-maximize",
                    if maximized {
                        "minimize-2"
                    } else {
                        "maximize-2"
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.terminal_maximized = !this.terminal_maximized;
                    cx.notify();
                })),
            )
            .child(
                icon_button("terminal-close", "x", theme).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.close_terminal_drawer(window, cx);
                    },
                )),
            );
        let panel = div()
            .relative()
            .flex()
            .flex_col()
            .bg(theme.panel_background)
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(theme.spacing(crate::theme::DynamicSpacing::Base08))
                    .pt(theme.spacing(crate::theme::DynamicSpacing::Base04))
                    .child(terminal),
            );
        if maximized {
            panel.flex_1().min_h_0().into_any_element()
        } else {
            panel
                .flex_none()
                .h(self.terminal_height)
                .border_t_1()
                .border_color(theme.border)
                .into_any_element()
        }
    }

    fn render_resize_handle(
        &self,
        edge: Resizing,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = match edge {
            Resizing::Diff => "resize-diff",
            Resizing::TerminalSide => "resize-terminal-side",
            Resizing::Terminal => "resize-terminal",
            Resizing::Sidebar { .. } => unreachable!("sidebar rail belongs to the window"),
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .occlude()
            .absolute()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        match edge {
                            Resizing::Diff => {
                                this.diff_width = DIFF_DEFAULT_WIDTH;
                                this.terminal_width = DIFF_DEFAULT_WIDTH;
                            }
                            Resizing::TerminalSide => {
                                this.terminal_width = TERMINAL_DEFAULT_WIDTH;
                                this.diff_width = TERMINAL_DEFAULT_WIDTH;
                            }
                            Resizing::Terminal => this.terminal_height = TERMINAL_DEFAULT_HEIGHT,
                            Resizing::Sidebar { .. } => unreachable!(),
                        }
                        this.resizing = None;
                        this.state_changed(cx);
                    } else {
                        this.start_resize(edge, cx);
                    }
                }),
            )
    }

    fn render_sidebar_rail(
        &self,
        width: Option<Pixels>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let visible = width.is_some();
        let line = theme.border;
        div()
            .id("resize-sidebar")
            .debug_selector(|| "resize-sidebar".into())
            .group("sidebar-rail")
            .absolute()
            .occlude()
            .w(RESIZE_HANDLE_WIDTH)
            .cursor(CursorStyle::ResizeLeftRight)
            .when_some(width, |rail, width| {
                rail.top_0()
                    .bottom_0()
                    .left(width - RESIZE_HANDLE_WIDTH / 2.)
            })
            .when(!visible, |rail| {
                rail.left(px(8.))
                    .top(gpui::relative(0.5))
                    .mt(px(-32.))
                    .h(px(64.))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if visible && event.click_count == 2 {
                        this.sidebar_width = theme::SIDEBAR_WIDTH;
                        this.resizing = None;
                        this.state_changed(cx);
                    } else {
                        this.start_resize(
                            Resizing::Sidebar {
                                start_x: event.position.x,
                                current_x: event.position.x,
                                start_width: width.unwrap_or_default(),
                            },
                            cx,
                        );
                    }
                }),
            )
            .when(visible, |rail| {
                rail.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(RESIZE_HANDLE_WIDTH / 2. - px(1.))
                        .w(px(1.))
                        .bg(line),
                )
            })
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_id = self.active.as_ref().map(Entity::entity_id);
        let scope_changed = self.motion_scope != active_id;
        self.motion_scope = active_id;
        let duration = if cx.reduce_motion() || scope_changed || self.resizing.is_some() {
            0
        } else {
            SettingsStore::get(cx).panel_animation_duration_ms
        };
        let viewport = window.viewport_size();
        let title_bar_height = theme::title_bar_height(window);
        let sidebar_target = if self.focus_mode {
            None
        } else {
            self.sidebar_layout(viewport.width)
        };
        let sidebar_progress =
            self.sidebar_motion
                .frame(sidebar_target.is_some(), duration, window, cx);
        let full_sidebar_width = sidebar_target.unwrap_or_else(|| {
            self.sidebar_width
                .min((viewport.width - px(640.)).max(theme::SIDEBAR_MIN_WIDTH))
        });
        let sidebar_width =
            (sidebar_progress > 0.).then_some(full_sidebar_width * sidebar_progress);
        let sidebar = sidebar_width.map(|width| {
            div()
                .debug_selector(|| "sidebar-drawer".into())
                .relative()
                .h_full()
                .w(width)
                .flex_none()
                .flex()
                .justify_end()
                .overflow_hidden()
                .child(self.render_sidebar(full_sidebar_width, &theme, window, cx))
                .when(sidebar_target.is_none(), |panel| {
                    panel.child(div().absolute().inset_0().occlude())
                })
                .into_any_element()
        });
        let view = active_id
            .and_then(|id| self.views.get(&id))
            .map(|(view, _)| view.clone());
        let content: AnyElement = match view.clone() {
            Some(view) => {
                let ms = SettingsStore::get(cx).panel_animation_duration_ms.min(100);
                if ms == 0 || cx.reduce_motion() {
                    view.into_any_element()
                } else {
                    let id = ("thread-content", view.entity_id().as_u64());
                    div()
                        .size_full()
                        .child(view)
                        .with_animation(
                            id,
                            Animation::new(Duration::from_millis(ms.into())),
                            |content, t| content.opacity(1. - 0.16 * (1. - t).powi(3)),
                        )
                        .into_any_element()
                }
            }
            None => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(theme.spacing(crate::theme::DynamicSpacing::Base08))
                .child(
                    div()
                        .text_size(crate::theme::LabelSize::Large.rems())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Pick a thread to continue"),
                )
                .child(
                    div()
                        .text_size(crate::theme::LabelSize::Default.rems())
                        .text_color(theme.text_muted)
                        .child("Resume a conversation or start in a project folder."),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .child(
                            crate::components::button(
                                "empty-add",
                                Some("plus"),
                                "Add project",
                                &theme,
                            )
                            .on_click(cx.listener(
                                |w, _, window, cx| w.add_project(&AddProject, window, cx),
                            )),
                        )
                        .child(
                            crate::components::button(
                                "empty-recent",
                                None,
                                "Browse sessions",
                                &theme,
                            )
                            .on_click(cx.listener(
                                |w, _, window, cx| {
                                    w.open_session_picker(&OpenEarlierSession, window, cx)
                                },
                            )),
                        ),
                )
                .into_any_element(),
        };
        let settings_open = self.settings_open();
        let reduced_motion =
            cx.reduce_motion() || SettingsStore::get(cx).panel_animation_duration_ms == 0;
        let dialog_progress = self.route_dialog_motion.frame(
            settings_open,
            if reduced_motion { 0 } else { 150 },
            window,
            cx,
        );
        let backdrop_progress = self.route_backdrop_motion.frame(
            settings_open,
            if reduced_motion { 0 } else { 200 },
            window,
            cx,
        );
        if settings_open || (backdrop_progress == 0. && dialog_progress == 0.) {
            self.closing_settings_page = None;
        }
        let painted_settings = self
            .settings_page
            .as_ref()
            .map(|(page, _)| page.clone())
            .or_else(|| self.closing_settings_page.clone());
        let terminal = active_id.and_then(|id| self.terminal_surface(id, TerminalDock::Bottom));
        let maximized =
            !self.focus_mode && self.terminal_open && self.terminal_maximized && terminal.is_some();
        let bottom_open =
            !self.focus_mode && self.terminal_open && !maximized && terminal.is_some();
        let bottom_progress = self.terminal_motion.frame(
            bottom_open,
            if maximized { 0 } else { duration },
            window,
            cx,
        );
        let bottom_terminal = if maximized {
            terminal
                .clone()
                .map(|view| self.render_terminal_panel(view, &theme, cx))
        } else if bottom_progress > 0. {
            terminal.clone().map(|view| {
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(self.terminal_height * bottom_progress)
                    .overflow_hidden()
                    .child(self.render_terminal_panel(view, &theme, cx))
                    .when(!bottom_open, |panel| {
                        panel.child(div().absolute().inset_0().occlude())
                    })
                    .into_any_element()
            })
        } else {
            None
        };
        let panel_open = !self.focus_mode && !maximized && self.panel_visible(cx);
        if panel_open {
            self.closing_surface_display = self.panel_display;
        }
        let available_width = viewport.width - sidebar_width.unwrap_or_default();
        let panel_maximized = panel_open && self.surface_tools.maximized;
        let compact_panel = if panel_open {
            !panel_maximized && viewport.width <= px(980.)
        } else {
            self.closing_surface_compact
        };
        let panel_progress = self.surface_motion.frame_with_easing(
            panel_open,
            if maximized { 0 } else { duration },
            if compact_panel {
                Easing::InOut
            } else {
                Easing::Out
            },
            window,
            cx,
        );
        let panel_limit = if compact_panel {
            RightPanelSheet::width(viewport.width).min(
                (viewport.width - workspace_header::sidebar_collapsed_chrome_width(cx) - px(64.))
                    .max(px(0.)),
            )
        } else if self.surface_tools.maximized && (panel_open || panel_progress > 0.) {
            available_width
        } else {
            (available_width - CONTENT_MIN_SIZE).max(px(0.))
        };
        let full_width = if compact_panel || panel_maximized {
            panel_limit
        } else if self.closing_surface_display == PanelDisplay::Launcher {
            self.diff_width.min(panel_limit)
        } else {
            self.surface_panel_width(panel_limit)
        };
        let full_width = if panel_open {
            self.closing_surface_compact = compact_panel;
            self.closing_surface_width = full_width;
            full_width
        } else {
            self.closing_surface_width.min(panel_limit)
        };
        let painted_width = if compact_panel {
            full_width
        } else {
            full_width * panel_progress
        };
        let reserve_native_controls = panel_maximized && sidebar_width.is_none();
        self.sync_device_setup(panel_open, window, cx);
        let split_conversations = !self.focus_mode && self.conversation_layout(cx).is_some();
        let main_gallery_open = !maximized
            && !panel_maximized
            && view
                .as_ref()
                .is_some_and(|view| view.read(cx).image_gallery_open())
            || (!maximized
                && !panel_maximized
                && split_conversations
                && self.threads.values().any(|thread| {
                    self.conversation_shown(thread, cx)
                        && self
                            .views
                            .get(&thread.entity_id())
                            .is_some_and(|(view, _)| view.read(cx).image_gallery_open())
                }));
        let side_gallery_open = panel_open
            && self.panel_display == PanelDisplay::Tabs
            && matches!(self.surface_tab, SurfaceTab::SideChat(id)
                if self.side_chat_visible(id, cx)
                    && self.threads.get(&id)
                        .and_then(|thread| self.views.get(&thread.entity_id()))
                        .is_some_and(|(view, _)| view.read(cx).image_gallery_open()));
        let gallery_open = main_gallery_open || side_gallery_open;
        let modal_open = painted_settings.is_some()
            || self.device_setup.is_some()
            || self.session_picker.is_some()
            || gallery_open;
        self.sync_native_surface_visibility(panel_open && !modal_open, cx);
        let side_panel = if !panel_open && panel_progress == 0. {
            self.surface_tools.clear_motion_content();
            None
        } else if self.closing_surface_display == PanelDisplay::Launcher {
            Some(self.render_surface_launcher(
                panel_limit,
                compact_panel,
                reserve_native_controls,
                title_bar_height,
                &theme,
                cx,
            ))
        } else {
            self.render_surface_panel(
                self.diff
                    .clone()
                    .filter(|_| self.diff_open && self.active_project(cx).is_some()),
                active_id
                    .and_then(|id| self.terminal_surface(id, TerminalDock::Right))
                    .filter(|_| self.panel_terminal_open),
                panel_limit,
                compact_panel,
                !panel_open,
                reserve_native_controls,
                &theme,
                window,
                cx,
            )
        };
        let side_panel = side_panel.map(|child| {
            div()
                .debug_selector(|| "surface-drawer".into())
                .relative()
                .flex()
                .flex_none()
                .w(painted_width)
                .h_full()
                .overflow_hidden()
                .child(child)
                .when(!panel_open, |panel| {
                    panel.child(div().absolute().inset_0().occlude())
                })
                .into_any_element()
        });
        let (sheet, docked_panel) = if compact_panel {
            (side_panel, None)
        } else {
            (None, side_panel)
        };
        let chat_width = if panel_maximized || maximized {
            px(0.)
        } else if docked_panel.is_some() {
            available_width - painted_width
        } else {
            available_width
        };
        let viewport_height = viewport.height - title_bar_height;
        let chat_height = viewport_height
            - if bottom_terminal.is_some() {
                self.terminal_height * bottom_progress
            } else {
                px(0.)
            };
        // The details card takes a full chat column. Keep its narrowest placement until
        // both horizontal drawers settle, including when they travel in opposite directions.
        let details_width = if self.sidebar_motion.running() || self.surface_motion.running() {
            let target = viewport.width
                - sidebar_target.unwrap_or_default()
                - if panel_open && !compact_panel {
                    full_width
                } else {
                    px(0.)
                };
            let narrowest = self
                .settling_canvas_width
                .unwrap_or(chat_width)
                .min(chat_width)
                .min(target);
            self.settling_canvas_width = Some(narrowest);
            narrowest
        } else {
            self.settling_canvas_width = None;
            chat_width
        };
        let sheet_open = panel_open && compact_panel;
        let header_width = if sheet_open {
            viewport.width - painted_width
        } else {
            viewport.width
        };
        let details_card_width =
            thread_details_layout::card_width(SettingsStore::get(cx).ui_font_size);
        self.details_presentation = if split_conversations {
            DetailsPresentation::Popover
        } else {
            DetailsPresentation::for_canvas(details_width, chat_height, details_card_width)
        };
        let details_inline = self.details_presentation == DetailsPresentation::Inline;
        if details_inline || panel_maximized || maximized || settings_open {
            self.details_popover_open = false;
        }
        let details_open = !self.focus_mode
            && !settings_open
            && !maximized
            && !panel_maximized
            && self.active.as_ref().is_some_and(|thread| {
                if details_inline {
                    !thread.read(cx).state.details_hidden
                } else {
                    self.details_popover_open
                }
            });
        let animate_details = !reduced_motion
            && !scope_changed
            && !settings_open
            && !details_inline
            && !panel_maximized
            && !maximized;
        let popover_progress = self.details_motion.frame(
            details_open && !details_inline,
            if animate_details { 150 } else { 0 },
            window,
            cx,
        );
        let (inline_details, popover_details) = if details_open || popover_progress > 0. {
            let card = self.details_card(
                chat_height,
                details_card_width,
                if sheet_open { header_width } else { chat_width },
                if docked_panel.is_some() || sheet_open {
                    painted_width
                } else {
                    px(0.)
                },
                if details_inline { 1. } else { popover_progress },
                &theme,
                window,
                cx,
            );
            if details_inline {
                (Some(card), None)
            } else {
                (None, Some(card))
            }
        } else {
            self.thread_details = None;
            (None, None)
        };

        let content = if split_conversations && chat_width > px(0.) {
            self.render_conversation_panels(chat_width, &theme, window, cx)
                .unwrap_or(content)
        } else {
            content
        };
        if !split_conversations
            && chat_width > px(0.)
            && let Some(view) = view.as_ref()
        {
            let mut lane = ChatLane::for_width(chat_width);
            if inline_details.is_some() {
                lane = lane.with_details(thread_details_layout::inline_details_space(
                    details_card_width,
                ));
            }
            view.update(cx, |view, cx| view.set_chat_lane(lane, false, cx));
        }

        let backdrop = view
            .filter(|_| chat_width > px(0.) && !split_conversations)
            .and_then(|view| view.read(cx).titlebar_layer(&theme));
        let header = WorkspacePageHeader {
            backdrop,
            workspace: self,
            sidebar_width: sidebar_width
                .filter(|width| !sheet_open || header_width - *width >= px(180.)),
            viewport_width: header_width,
            inline_panel: panel_open,
            details_open,
            chat_visible: !panel_maximized,
        }
        .render(&theme, window, cx);
        let header = if sheet_open {
            div()
                .w(header_width)
                .flex_none()
                .child(header)
                .into_any_element()
        } else {
            header
        };
        let (column_header, native_chrome) = if reserve_native_controls {
            // A maximized panel reaches the left edge when the sidebar is collapsed.
            (
                None,
                Some(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(workspace_header::sidebar_collapsed_chrome_width(cx))
                        .child(header),
                ),
            )
        } else {
            (Some(header), None)
        };

        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.editor_background)
            .text_color(theme.text)
            .font_family(theme::UI_FONT_FAMILY)
            .on_action(cx.listener(Self::quit))
            .when(!modal_open, |workspace| {
                workspace
                    .on_action(
                        cx.listener(|this, _: &surface_panel::ReopenSurface, window, cx| {
                            this.reopen_surface(window, cx);
                        }),
                    )
                    .on_action(cx.listener(Self::toggle_terminal))
                    .on_action(cx.listener(|this, action: &OpenBrowserLink, window, cx| {
                        this.open_browser_link(&action.0, window, cx);
                    }))
                    .on_action(cx.listener(Self::new_thread))
                    .on_action(cx.listener(Self::new_worktree_thread))
                    .on_action(cx.listener(Self::add_project))
                    .on_action(cx.listener(Self::toggle_sidebar))
                    .on_action(cx.listener(Self::toggle_focus_mode))
                    .on_action(cx.listener(Self::toggle_conversation_split))
                    .on_action(cx.listener(Self::open_palette))
                    .on_action(cx.listener(Self::focus_sidebar_filter))
                    .on_action(cx.listener(Self::toggle_diff))
                    .on_action(cx.listener(|this, _: &ToggleRightPanel, window, cx| {
                        this.toggle_surface_panel(window, cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &ToggleRightPanelMaximized, window, cx| {
                            this.toggle_surface_maximized(window, cx)
                        }),
                    )
                    .on_action(cx.listener(|this, _: &ToggleThreadDetails, window, cx| {
                        this.toggle_thread_details(window, cx)
                    }))
                    .on_action(cx.listener(Self::next_thread))
                    .on_action(cx.listener(Self::previous_thread))
                    .on_action(cx.listener(Self::open_session_picker))
            })
            .when(!gallery_open, |workspace| {
                workspace
                    .on_action(cx.listener(|this, _: &OpenProviders, window, cx| {
                        this.open_settings(&OpenSettings, window, cx);
                        if let Some((page, _)) = &this.settings_page {
                            page.update(cx, |page, cx| page.open_providers(cx));
                        }
                    }))
                    .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                        match this.settings_page.is_some() {
                            true => this.close_settings(window, cx),
                            false => this.open_settings(&OpenSettings, window, cx),
                        }
                    }))
            })
            .when_some(self.resizing, |root, edge| {
                root.cursor(match edge {
                    Resizing::Terminal => CursorStyle::ResizeUpDown,
                    Resizing::Sidebar { .. } | Resizing::Diff | Resizing::TerminalSide => {
                        CursorStyle::ResizeLeftRight
                    }
                })
            })
            .on_mouse_move(cx.listener(Self::on_resize))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, window, cx| {
                    this.finish_resize(event.position.x, window, cx)
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, window, cx| {
                    this.finish_resize(event.position.x, window, cx)
                }),
            )
            .child(
                div()
                    .size_full()
                    .flex()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .h_full()
                            .children(column_header)
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .children(sidebar)
                                    .when(!panel_maximized, |body| {
                                        body.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .min_w_0()
                                                .h_full()
                                                .when(!maximized, |column| {
                                                    column.child(
                                                        div()
                                                            .relative()
                                                            .flex()
                                                            .flex_1()
                                                            .min_h_0()
                                                            .items_start()
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .h_full()
                                                                    .child(content),
                                                            )
                                                            .children(inline_details),
                                                    )
                                                })
                                                .children(bottom_terminal),
                                        )
                                    }),
                            ),
                    )
                    .children(docked_panel),
            )
            .when(!self.focus_mode, |root| {
                root.child(self.render_sidebar_rail(sidebar_width, &theme, cx))
            })
            .when(panel_open && !compact_panel && !panel_maximized, |root| {
                let edge = if self.closing_surface_display != PanelDisplay::Launcher
                    && self.surface_tab == SurfaceTab::Terminal
                {
                    Resizing::TerminalSide
                } else {
                    Resizing::Diff
                };
                root.child(
                    self.render_resize_handle(edge, cx)
                        .top_0()
                        .bottom_0()
                        .right(painted_width - RESIZE_HANDLE_WIDTH / 2.)
                        .w(RESIZE_HANDLE_WIDTH)
                        .cursor(CursorStyle::ResizeLeftRight),
                )
            })
            .when(bottom_open, |root| {
                root.child(
                    self.render_resize_handle(Resizing::Terminal, cx)
                        .left(sidebar_width.unwrap_or_default())
                        .right(if compact_panel { px(0.) } else { painted_width })
                        .bottom(self.terminal_height * bottom_progress - RESIZE_HANDLE_WIDTH / 2.)
                        .h(RESIZE_HANDLE_WIDTH)
                        .cursor(CursorStyle::ResizeUpDown),
                )
            })
            .children(native_chrome)
            .when_some(sheet, |root, panel| {
                root.child(
                    RightPanelSheet {
                        panel,
                        progress: panel_progress,
                    }
                    .render(&theme, title_bar_height, cx),
                )
            })
            .when(self.active.is_some(), |root| {
                let placement = if panel_open {
                    HeaderControlsPlacement::Dock {
                        progress: panel_progress,
                    }
                } else if !compact_panel && !self.surface_tools.maximized && panel_progress > 0. {
                    HeaderControlsPlacement::ClosingDock {
                        painted_width,
                        remaining: self.surface_motion.remaining_close_fraction(panel_progress),
                    }
                } else {
                    HeaderControlsPlacement::Closed
                };
                root.child(self.render_header_controls(placement, details_open, &theme, cx))
            })
            .children(popover_details)
            .when(self.context_menu.is_some(), |workspace| {
                workspace.capture_key_down(cx.listener(
                    |workspace, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" && !event.is_held {
                            workspace.dismiss_context_menu(window, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    },
                ))
            })
            .when(self.details_popover_open, |workspace| {
                workspace.on_key_down(cx.listener(
                    |this, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            if !event.is_held {
                                this.close_details_popover(window, cx);
                            }
                            cx.stop_propagation();
                        }
                    },
                ))
            })
            .when(
                compact_panel && panel_open && !self.details_popover_open && !modal_open,
                |workspace| {
                    workspace.on_key_down(cx.listener(
                        |workspace, event: &gpui::KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" && !event.is_held {
                                workspace.toggle_surface_panel(window, cx);
                                cx.stop_propagation();
                            }
                        },
                    ))
                },
            )
            .children(painted_settings.map(|page| {
                let viewport = window.viewport_size();
                let radius = theme::sizes::RADIUS_LG.to_pixels(window.rem_size());
                let inner_radius = radius - px(1.);
                let inset = if viewport.width >= px(1024.) {
                    px(40.)
                } else {
                    px(24.)
                };
                let vertical_inset = inset.max(title_bar_height + px(4.));
                deferred(
                    div()
                        .id("settings-overlay")
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .occlude()
                        .bg(theme.surface.opacity(
                            backdrop_progress
                                * match theme.appearance {
                                    theme::Appearance::Light => 0.60,
                                    theme::Appearance::Dark => 0.64,
                                },
                        ))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_settings(window, cx)
                        }))
                        .child(
                            div()
                                .id("settings-dialog")
                                .role(gpui::Role::Dialog)
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .debug_selector(|| "settings-dialog".into())
                                .opacity(dialog_progress)
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .w((viewport.width - inset * 2.).min(
                                    if page.read(cx).provider_add_only {
                                        px(768.)
                                    } else {
                                        px(1280.)
                                    },
                                ) * (0.985 + 0.015 * dialog_progress))
                                .h((viewport.height - vertical_inset * 2.).min(
                                    if page.read(cx).provider_add_only {
                                        px(520.)
                                    } else {
                                        px(960.)
                                    },
                                ) * (0.985 + 0.015 * dialog_progress))
                                .rounded(radius)
                                .border_1()
                                .border_color(theme.hairline())
                                .bg(theme.surface)
                                .shadow(Elevation::ModalSurface.shadow(&theme))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        // GPUI clips descendant overflow to rectangular bounds. The
                                        // dialog paints each outer surface with its own corner radii.
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(page.read(cx).navigation_width(
                                                    viewport.width,
                                                    window.rem_size(),
                                                ))
                                                .rounded_tl(inner_radius)
                                                .rounded_bl(inner_radius)
                                                .when(
                                                    !page.read(cx).usage_only
                                                        && !page.read(cx).provider_add_only,
                                                    |rail| rail.bg(theme.panel_background),
                                                ),
                                        )
                                        .child(page.clone()),
                                ),
                        )
                        .when(!settings_open, |overlay| {
                            overlay.child(div().absolute().inset_0().occlude())
                        }),
                )
                .with_priority(crate::components::MODAL_LAYER)
            }))
            .children(self.device_setup.as_ref().map(|setup| {
                deferred(setup.wizard.clone()).with_priority(crate::components::MODAL_LAYER)
            }))
            .children(crate::toast::viewport(window, &theme, cx))
            .children(self.render_context_menu(viewport_height, &theme, cx))
            .children(self.session_picker.as_ref().map(|(picker, _)| {
                deferred(
                    div()
                        .id("session-picker-overlay")
                        .bg(theme.text.opacity(0.06))
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .absolute()
                        .inset_0()
                        .pt(theme::sizes::PICKER_TOP_INSET)
                        .occlude()
                        .flex()
                        .items_start()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.session_picker = None;
                            this.focus_active(window, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .id("session-picker-dialog")
                                .occlude()
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(crate::components::reveal(
                                    "picker-appearance",
                                    crate::picker::surface(&theme, window)
                                        .max_h(
                                            (viewport.height
                                                - (theme::sizes::PICKER_TOP_INSET
                                                    + theme.spacing(DynamicSpacing::Base08))
                                                .to_pixels(window.rem_size()))
                                            .max(px(0.))
                                            .min(
                                                theme::sizes::PICKER_MAX_HEIGHT
                                                    .to_pixels(window.rem_size()),
                                            ),
                                        )
                                        .child(picker.clone()),
                                    cx,
                                )),
                        ),
                )
                .with_priority(crate::components::MODAL_LAYER)
            }))
    }
}
