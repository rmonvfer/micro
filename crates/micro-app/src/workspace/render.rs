use super::*;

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
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(TERMINAL_HEADER_HEIGHT)
            .pl(px(10.))
            .pr(px(4.))
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.hairline())
            .when(!maximized, |header| {
                header.cursor(CursorStyle::ResizeUpDown).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.start_resize(Resizing::Terminal, cx)),
                )
            })
            .child(icon("terminal", theme::ICON_XSMALL, theme.text_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::TEXT_SMALL)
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
            .bg(theme.terminal_background())
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(8.))
                    .pt(px(4.))
                    .child(terminal),
            );
        if maximized {
            panel.flex_1().min_h_0().into_any_element()
        } else {
            panel
                .flex_none()
                .h(self.terminal_height)
                .border_t_1()
                .border_color(theme.hairline())
                .child(self.render_resize_handle(Resizing::Terminal, theme, cx))
                .into_any_element()
        }
    }

    pub(crate) fn render_resize_handle(
        &self,
        edge: Resizing,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vertical = edge != Resizing::Terminal;
        let active = self.resizing == Some(edge);
        let color = theme.text_accent.opacity(0.6);
        let group = "panel-resize";
        div()
            .id(match edge {
                Resizing::Diff => "resize-diff",
                Resizing::TerminalSide => "resize-terminal-side",
                Resizing::Terminal => "resize-terminal",
                Resizing::Sidebar { .. } => unreachable!("sidebar rail belongs to the window"),
            })
            .group(group)
            .absolute()
            .when(vertical, |h| {
                h.top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(4.))
                    .cursor(CursorStyle::ResizeLeftRight)
            })
            .when(!vertical, |h| {
                h.left_0()
                    .right_0()
                    .top_0()
                    .h(px(4.))
                    .cursor(CursorStyle::ResizeUpDown)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.start_resize(edge, cx);
                }),
            )
            .child(
                div()
                    .when(vertical, |line| line.w(px(1.)).h_full())
                    .when(!vertical, |line| line.h(px(1.)).w_full())
                    .when(active, |line| line.bg(color))
                    .group_hover(group, move |line| line.bg(color)),
            )
    }

    fn render_sidebar_rail(
        &self,
        width: Option<Pixels>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let visible = width.is_some();
        let resizing = matches!(self.resizing, Some(Resizing::Sidebar { .. }));
        let line = theme.hairline();
        let hover = theme.control_border();
        div()
            .id("resize-sidebar")
            .group("sidebar-rail")
            .absolute()
            .occlude()
            .w(px(16.))
            .cursor(CursorStyle::ResizeLeftRight)
            .when_some(width, |rail, width| {
                rail.top_0().bottom_0().left(width - px(8.))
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
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .when(visible, |line_view| {
                        line_view.left(px(7.)).w(px(1.)).bg(line)
                    })
                    .when(!visible, |line_view| {
                        line_view.left_0().w(px(8.)).rounded(theme::RADIUS_SM)
                    })
                    .when(resizing, |line_view| {
                        line_view
                            .bg(hover)
                            .when(visible, |line_view| line_view.w(px(2.)))
                    })
                    .group_hover("sidebar-rail", move |line_view| {
                        line_view.bg(hover).w(if visible { px(2.) } else { px(8.) })
                    }),
            )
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
        let sidebar_target = self.sidebar_layout(viewport.width);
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
        let compare = self.compare.as_ref().map(|(compare, _)| compare.clone());
        let plugin_page = self.plugin_page.as_ref().map(|(_, view, _)| view.clone());
        let content: AnyElement = match (plugin_page, compare, view.clone()) {
            (Some(plugin_view), _, _) => plugin_view.into_any_element(),
            (None, Some(compare), _) => compare.into_any_element(),
            (None, None, Some(view)) => view.into_any_element(),
            (None, None, None) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Pick a thread to continue"),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(theme.text_muted)
                        .child("Select an existing thread or create a new one."),
                )
                .into_any_element(),
        };
        let settings_open = self.settings_open();
        let reduced_motion = cx.reduce_motion();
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
        let maximized = self.terminal_open && self.terminal_maximized && terminal.is_some();
        let bottom_open = self.terminal_open && !maximized && terminal.is_some();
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
        let panel_open = !maximized && self.panel_visible(cx);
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
            RightPanelSheet::width(viewport.width)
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
        self.sync_native_surface_visibility(panel_open, cx);
        let side_panel = if !panel_open && panel_progress == 0. {
            self.surface_tools.clear_motion_content();
            None
        } else if self.closing_surface_display == PanelDisplay::Launcher {
            Some(self.render_surface_launcher(
                panel_limit,
                compact_panel,
                reserve_native_controls,
                &theme,
                cx,
            ))
        } else {
            self.render_surface_panel(
                self.diff.clone().filter(|_| {
                    self.diff_open && self.compare.is_none() && self.active_project(cx).is_some()
                }),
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
        let viewport_height = window.viewport_size().height - theme::TITLEBAR_HEIGHT;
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
        let details_card_width =
            thread_details_layout::card_width(SettingsStore::get(cx).ui_font_size);
        self.details_presentation =
            DetailsPresentation::for_canvas(details_width, chat_height, details_card_width);
        let details_inline = self.details_presentation == DetailsPresentation::Inline;
        if details_inline || panel_maximized || maximized || settings_open || self.compare.is_some()
        {
            self.details_popover_open = false;
        }
        let details_open = !settings_open
            && !maximized
            && !panel_maximized
            && self.compare.is_none()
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
            && !maximized
            && self.compare.is_none();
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
                chat_width,
                if docked_panel.is_some() {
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

        if chat_width > px(0.)
            && let Some(view) = view
        {
            let mut lane = ChatLane::for_width(chat_width);
            if inline_details.is_some() {
                lane = lane.with_details(thread_details_layout::inline_details_space(
                    details_card_width,
                ));
            }
            view.update(cx, |view, cx| view.set_chat_lane(lane, false, cx));
        }

        let header = WorkspacePageHeader {
            workspace: self,
            sidebar_width,
            viewport_width: viewport.width,
            inline_panel: panel_open && !compact_panel,
            details_open,
            chat_visible: !panel_maximized,
        }
        .render(&theme, window, cx);
        let (column_header, native_chrome) = if reserve_native_controls {
            // A maximized panel reaches the left edge when the sidebar is collapsed.
            (
                None,
                Some(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(theme::TRAFFIC_LIGHT_PADDING + px(44.))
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
            .bg(theme.surface)
            .text_color(theme.text)
            .font_family(theme::UI_FONT_FAMILY)
            .on_action(cx.listener(Self::quit))
            .when(!settings_open, |workspace| {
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
            .child(self.render_sidebar_rail(sidebar_width, &theme, cx))
            .children(native_chrome)
            .when(
                self.active.is_some() && !(compact_panel && panel_open),
                |root| {
                    let placement = if panel_open {
                        HeaderControlsPlacement::Dock {
                            progress: panel_progress,
                        }
                    } else if !compact_panel && !self.surface_tools.maximized && panel_progress > 0.
                    {
                        HeaderControlsPlacement::ClosingDock {
                            painted_width,
                            remaining: self.surface_motion.remaining_close_fraction(panel_progress),
                        }
                    } else {
                        HeaderControlsPlacement::Closed
                    };
                    root.child(self.render_header_controls(placement, details_open, &theme, cx))
                },
            )
            .when_some(sheet, |root, panel| {
                root.child(
                    RightPanelSheet {
                        panel,
                        progress: panel_progress,
                    }
                    .render(&theme, cx),
                )
            })
            .children(popover_details)
            .when(
                self.context_menu
                    .as_ref()
                    .is_some_and(|menu| matches!(menu.kind, MenuKind::ChildSession(..))),
                |workspace| {
                    workspace.capture_key_down(cx.listener(
                        |workspace, event: &gpui::KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" && !event.is_held {
                                if let Some(focus) = workspace
                                    .context_menu
                                    .as_ref()
                                    .and_then(|menu| menu.return_focus.as_ref())
                                {
                                    window.focus(focus, cx);
                                }
                                workspace.close_context_menu(cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        },
                    ))
                },
            )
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
                compact_panel && panel_open && !self.details_popover_open && !settings_open,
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
            .when(settings_open, |workspace| {
                workspace.child(
                    div()
                        .id("modal-titlebar")
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(theme::TITLEBAR_HEIGHT)
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_settings(window, cx);
                        })),
                )
            })
            .children(painted_settings.map(|page| {
                let viewport = window.viewport_size();
                let radius = theme::RADIUS_XL;
                let inner_radius = radius - px(1.);
                let inset = if viewport.width >= px(1024.) {
                    px(40.)
                } else {
                    px(24.)
                };
                div()
                    .id("settings-overlay")
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .top(theme::TITLEBAR_HEIGHT)
                    .pb(inset)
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
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_settings(window, cx)
                    }))
                    .child(
                        div()
                            .id("settings-dialog")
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
                            .h((viewport.height - theme::TITLEBAR_HEIGHT - inset).min(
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
                            .shadow(crate::components::elevated_shadow())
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
                                            .w(crate::settings_page::navigation_width(
                                                viewport.width,
                                            ))
                                            .rounded_tl(inner_radius)
                                            .rounded_bl(inner_radius)
                                            .when(
                                                !page.read(cx).usage_only
                                                    && !page.read(cx).provider_add_only,
                                                |rail| rail.bg(theme.title_bar),
                                            ),
                                    )
                                    .child(page.clone()),
                            ),
                    )
                    .when(!settings_open, |overlay| {
                        overlay.child(div().absolute().inset_0().occlude())
                    })
            }))
            .children(self.device_setup.as_ref().map(|setup| setup.wizard.clone()))
            .children(crate::toast::viewport(window, &theme, cx))
            .children(self.render_context_menu(window.viewport_size().height, &theme, cx))
            .children(self.session_picker.as_ref().map(|(picker, _)| {
                deferred(
                    div()
                        .absolute()
                        .top(px(72.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(picker.clone()),
                )
                .with_priority(3)
            }))
    }
}
