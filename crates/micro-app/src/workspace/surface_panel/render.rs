use super::*;
use crate::{
    components::KeyBinding,
    theme::{DynamicSpacing, LabelSize},
};

impl Workspace {
    pub(in crate::workspace) fn render_surface_launcher(
        &self,
        limit: Pixels,
        compact: bool,
        reserve_native_controls: bool,
        title_bar_height: Pixels,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_project = self.active_project(cx).is_some();
        let side_chat = self.can_start_side_chat(cx);
        div()
            .id("surface-launcher")
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .h_full()
            .w(if compact || self.surface_tools.maximized {
                limit
            } else {
                self.diff_width.min(limit)
            })
            .bg(theme.panel_background)
            .border_l_1()
            .border_color(theme.border)
            .track_focus(&self.launcher_focus)
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers != gpui::Modifiers::default() {
                        return;
                    }
                    let key = event.keystroke.key.as_str();
                    if let Some(tab) = SurfaceTab::from_shortcut(key, has_project, side_chat) {
                        this.select_surface(tab, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    match key {
                        "left" | "up" | "right" | "down" => {
                            let backwards = matches!(event.keystroke.key.as_str(), "left" | "up");
                            this.launcher_highlight = Some(SurfaceTab::next_launcher(
                                this.launcher_highlight,
                                backwards,
                                has_project,
                                side_chat,
                            ));
                            cx.notify();
                        }
                        "enter" => {
                            if let Some(tab) = this.launcher_highlight {
                                this.select_surface(tab, window, cx);
                            }
                        }
                        "escape" if !event.is_held => this.toggle_surface_panel(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                titlebar_region("surface-launcher-header", true, cx)
                    .debug_selector(|| "surface-launcher-header".into())
                    .relative()
                    .flex()
                    .flex_none()
                    .h(title_bar_height)
                    .items_center()
                    .justify_end()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(1.))
                            .bg(theme.border),
                    )
                    .when(reserve_native_controls, |header| {
                        header.pl(
                            crate::workspace::workspace_header::sidebar_collapsed_chrome_width(cx),
                        )
                    })
                    .pr(theme.spacing(DynamicSpacing::Base06)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .px(theme.spacing(DynamicSpacing::Base06))
                    .pb(title_bar_height)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .max_w(px(320.))
                            .py(theme.spacing(DynamicSpacing::Base16))
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .child(
                                div()
                                    .text_center()
                                    .mb(theme.spacing(crate::theme::DynamicSpacing::Base08))
                                    .text_size(LabelSize::Default.rems())
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child("Open in this panel"),
                            )
                            .children(SurfaceTab::launcher_options(has_project, side_chat).map(
                                |tab| {
                                    SurfaceLauncherAction {
                                        tab,
                                        highlighted: self.launcher_highlight == Some(tab),
                                    }
                                    .render(theme, cx)
                                },
                            ))
                            .when(!has_project, |list| {
                                list.child(
                                    crate::components::button(
                                        "launcher-add-project",
                                        Some("folder"),
                                        "Add project for files and diffs",
                                        theme,
                                    )
                                    .on_click(cx.listener(
                                        |w, _, window, cx| {
                                            w.add_project(&crate::workspace::AddProject, window, cx)
                                        },
                                    )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn open_surface_menu(
        &mut self,
        menu: SurfaceMenu,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.surface_tools.menu = Some((menu, position));
        self.launcher_highlight = None;
        window.focus(&self.launcher_focus, cx);
        cx.notify();
    }

    pub(super) fn render_surface_menu(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (menu, position) = self.surface_tools.menu?;
        let has_project = self.active_project(cx).is_some();
        let side_chat = self.can_start_side_chat(cx);
        let body = crate::components::menu_surface(theme)
            .id("surface-menu")
            .occlude()
            .track_focus(&self.launcher_focus)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.surface_tools.menu = None;
                cx.notify();
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers != gpui::Modifiers::default() {
                        return;
                    }
                    if event.keystroke.key == "escape" {
                        this.surface_tools.menu = None;
                        this.focus_surface(this.surface_tab, window, cx);
                        cx.notify();
                    } else if matches!(menu, SurfaceMenu::Add) {
                        let key = event.keystroke.key.as_str();
                        if let Some(tab) = SurfaceTab::from_shortcut(key, has_project, side_chat) {
                            this.select_surface(tab, window, cx);
                        } else if matches!(key, "up" | "down") {
                            this.launcher_highlight = Some(SurfaceTab::next_launcher(
                                this.launcher_highlight,
                                key == "up",
                                has_project,
                                side_chat,
                            ));
                            cx.notify();
                        } else if key == "enter"
                            && let Some(tab) = this.launcher_highlight
                        {
                            this.select_surface(tab, window, cx);
                        } else {
                            return;
                        }
                    } else {
                        return;
                    }
                    cx.stop_propagation();
                }),
            );
        let body = match menu {
            SurfaceMenu::Add => {
                body.children(
                    SurfaceTab::launcher_options(has_project, side_chat).map(|tab| {
                        crate::components::menu_item(
                            ("add-panel-tab", tab.key()),
                            tab.icon(),
                            tab.label(),
                            theme,
                        )
                        .when(self.launcher_highlight == Some(tab), |row| {
                            row.bg(theme.control_active())
                        })
                        .child(div().flex_1())
                        .child(KeyBinding::new(tab.shortcut()).render(theme))
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.select_surface(tab, window, cx),
                        ))
                    }),
                )
            }
            SurfaceMenu::Tab(tab) => body
                .when_some(
                    match tab {
                        SurfaceTab::Device(id) => Some(id),
                        _ => None,
                    },
                    |menu, id| {
                        menu.child(
                            crate::components::menu_item(
                                "rename-device-tab",
                                "pencil",
                                "Rename",
                                theme,
                            )
                            .debug_selector(|| "rename-device-tab".into())
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.start_device_tab_rename(id, window, cx)
                                },
                            )),
                        )
                    },
                )
                .when(tab == SurfaceTab::Terminal, |menu| {
                    menu.child(
                        crate::components::menu_item(
                            "terminal-selection-to-chat",
                            "message-square",
                            "Add selection to chat",
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.surface_tools.menu = None;
                            let Some(thread) = this.active.clone() else {
                                return;
                            };
                            let Some(crate::workspace::TerminalSurface::Ready(panes)) =
                                this.terminal_surface(thread.entity_id(), TerminalDock::Right)
                            else {
                                return;
                            };
                            let terminal = panes.read(cx).active_terminal();
                            let selection =
                                terminal.update(cx, |terminal, _| terminal.selected_text());
                            if let Some(text) = selection {
                                let view = this.thread_view(&thread, window, cx);
                                view.update(cx, |view, cx| {
                                    view.add_terminal_selection(&text, window, cx)
                                });
                            } else {
                                crate::toast::error(
                                    "No terminal selection",
                                    "Select terminal output first.",
                                    cx,
                                );
                            }
                        })),
                    )
                    .child(
                        crate::components::menu_item(
                            "surface-bottom",
                            "panel-bottom",
                            "Dock terminal at bottom",
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.surface_tools.menu = None;
                            this.move_terminal(TerminalDock::Right, window, cx);
                        })),
                    )
                })
                .when_some(
                    match tab {
                        SurfaceTab::SideChat(id) => self.threads.get(&id).cloned(),
                        _ => None,
                    },
                    |menu, thread| {
                        menu.child(
                            crate::components::menu_item(
                                "side-chat-open-main",
                                "panel-left",
                                "Open in main view",
                                theme,
                            )
                            .on_click(cx.listener(
                                move |workspace, _, window, cx| {
                                    workspace.remove_surface(tab, cx);
                                    workspace.activate(thread.clone(), window, cx);
                                },
                            )),
                        )
                    },
                )
                .when(self.surface_tools.preview == Some(tab), |menu| {
                    menu.child(
                        crate::components::menu_item("keep-file-tab", "pin", "Keep open", theme)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.surface_tools.preview = None;
                                this.select_surface(tab, window, cx);
                            })),
                    )
                })
                .child(
                    crate::components::menu_item("close-tab", "x", "Close tab", theme).on_click(
                        cx.listener(move |this, _, window, cx| this.close_surface(tab, window, cx)),
                    ),
                )
                .when(self.open_surfaces(cx).len() > 1, |menu| {
                    menu.child(
                        crate::components::menu_item(
                            "close-other-tabs",
                            "layers",
                            "Close other tabs",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                for other in this.open_surfaces(cx) {
                                    if other != tab {
                                        this.remember_closed_surface(other, cx);
                                        this.remove_surface(other, cx);
                                    }
                                }
                                this.select_surface(tab, window, cx);
                            },
                        )),
                    )
                })
                .when(self.open_surfaces(cx).last() != Some(&tab), |menu| {
                    menu.child(
                        crate::components::menu_item(
                            "close-tabs-right",
                            "chevron-right",
                            "Close to the right",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                let tabs = this.open_surfaces(cx);
                                for other in
                                    tabs.into_iter().skip_while(|item| *item != tab).skip(1)
                                {
                                    this.remove_surface(other, cx);
                                }
                                this.select_surface(tab, window, cx);
                            },
                        )),
                    )
                })
                .child(
                    crate::components::menu_item("close-all-tabs", "x", "Close all", theme)
                        .on_click(cx.listener(|this, _, window, cx| {
                            for other in this.open_surfaces(cx) {
                                this.remove_surface(other, cx);
                            }
                            this.panel_display = PanelDisplay::Hidden;
                            this.surface_tools.maximized = false;
                            this.focus_active(window, cx);
                            this.state_changed(cx);
                        })),
                )
                .when(matches!(tab, SurfaceTab::File(_)), |menu| {
                    menu.child(
                        crate::components::menu_item(
                            "copy-tab-path",
                            "copy",
                            "Copy file path",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if let Some(SavedSurface::File(path)) = this.saved_surface(tab, cx)
                                {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        path.display().to_string(),
                                    ));
                                }
                                this.surface_tools.menu = None;
                                this.focus_surface(this.surface_tab, window, cx);
                                cx.notify();
                            },
                        )),
                    )
                }),
        };
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.))
                    .child(body),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::workspace) fn render_surface_panel(
        &mut self,
        diff: Option<Entity<DiffView>>,
        terminal: Option<crate::workspace::TerminalSurface>,
        width: Pixels,
        compact: bool,
        closing: bool,
        reserve_native_controls: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel_width = if closing {
            self.closing_surface_width.min(width)
        } else if compact || self.surface_tools.maximized {
            width
        } else {
            self.surface_panel_width(width)
        };
        let (tabs, view) = if closing {
            self.surface_tools.motion_content.clone()?
        } else {
            let mut open = self.open_surfaces(cx);
            open.retain(|tab| match tab {
                SurfaceTab::Terminal => terminal.is_some(),
                SurfaceTab::Diff => diff.is_some(),
                SurfaceTab::Files => self.surface_tools.files.is_some(),
                SurfaceTab::File(_) | SurfaceTab::SideChat(_) | SurfaceTab::Browser(_) => true,
                SurfaceTab::Device(id) => self.surface_tools.devices.contains_key(id),
                SurfaceTab::NewSideChat => false,
            });
            let tabs = RightPanelTabs::new(open, self.surface_tab)?;
            let view: Option<gpui::AnyView> = match tabs.active {
                SurfaceTab::NewSideChat => return None,
                SurfaceTab::SideChat(id) => {
                    let thread = self.threads.get(&id)?.clone();
                    if self.conversation_shown(&thread, cx) {
                        None
                    } else {
                        let view = self.thread_view(&thread, window, cx);
                        let width = if compact {
                            width
                        } else {
                            panel_width.min(width)
                        };
                        view.update(cx, |chat, cx| chat.set_canvas_width(width, true, cx));
                        Some(view.into())
                    }
                }
                SurfaceTab::Diff => Some(diff?.into()),
                SurfaceTab::Browser(id) => {
                    Some(self.surface_tools.browsers.get(&id)?.0.clone().into())
                }
                SurfaceTab::Device(id) => {
                    Some(self.surface_tools.devices.get(&id)?.0.clone().into())
                }
                SurfaceTab::Files => Some(self.surface_tools.files.as_ref()?.0.clone().into()),
                SurfaceTab::File(id) => Some(self.surface_tools.previews.get(&id)?.clone().into()),
                SurfaceTab::Terminal => Some(terminal?.into_view()),
            };
            self.surface_tools.motion_content = Some((tabs.clone(), view.clone()));
            (tabs, view)
        };
        let active = tabs.active;
        let title_bar_height = theme::title_bar_height(window);
        let content = match active {
            SurfaceTab::SideChat(id) => div()
                .id("side-chat-pane")
                .role(gpui::Role::Region)
                .aria_label("Side chat")
                .size_full()
                .when(
                    view.is_none()
                        || self
                            .threads
                            .get(&id)
                            .is_some_and(|thread| self.conversation_shown(thread, cx)),
                    |content| {
                        content.flex().items_center().justify_center().child(
                            crate::components::button(
                                "focus-side-conversation",
                                None,
                                "Go to conversation",
                                theme,
                            )
                            .on_click(cx.listener(
                                move |workspace, _, window, cx| {
                                    if let Some(thread) = workspace.threads.get(&id).cloned() {
                                        workspace.activate(thread, window, cx);
                                    }
                                },
                            )),
                        )
                    },
                )
                .when(
                    self.threads
                        .get(&id)
                        .is_some_and(|thread| !self.conversation_shown(thread, cx)),
                    |content| content.children(view),
                )
                .into_any_element(),
            SurfaceTab::Terminal => div()
                .size_full()
                .bg(theme.tab_active_background)
                .px(theme.spacing(DynamicSpacing::Base06))
                .pt(theme.spacing(DynamicSpacing::Base06))
                .children(view)
                .into_any_element(),
            _ => view?.into_any_element(),
        };
        Some(
            div()
                .id("right-surface-panel")
                .key_context("SurfacePanel")
                .on_action(cx.listener(|this, _: &NextSurface, window, cx| {
                    this.cycle_surface(1, window, cx)
                }))
                .on_action(cx.listener(|this, _: &PreviousSurface, window, cx| {
                    this.cycle_surface(-1, window, cx)
                }))
                .on_action(cx.listener(move |this, _: &CloseSurface, window, cx| {
                    this.close_surface(active, window, cx)
                }))
                .on_action(cx.listener(move |this, _: &AddSurface, window, cx| {
                    let size = window.viewport_size();
                    let width = panel_width;
                    this.open_surface_menu(
                        SurfaceMenu::Add,
                        gpui::point(size.width - width + px(12.), title_bar_height),
                        window,
                        cx,
                    );
                }))
                .relative()
                .flex()
                .flex_none()
                .flex_col()
                .w(if compact {
                    width
                } else {
                    panel_width.min(width)
                })
                .h_full()
                .overflow_hidden()
                .bg(theme.panel_background)
                .border_l_1()
                .border_color(theme.border)
                .child(tabs.render(reserve_native_controls, title_bar_height, theme, self, cx))
                .child(div().flex_1().min_w_0().min_h_0().child(content))
                .children(self.render_surface_menu(theme, cx))
                .into_any_element(),
        )
    }
}
