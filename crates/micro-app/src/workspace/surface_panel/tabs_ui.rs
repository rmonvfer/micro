use super::*;

pub(super) struct SurfaceLauncherAction {
    pub(super) tab: SurfaceTab,
    pub(super) highlighted: bool,
}

impl SurfaceLauncherAction {
    pub(super) fn render(
        self,
        theme: &Theme,
        cx: &mut Context<Workspace>,
    ) -> gpui::Stateful<gpui::Div> {
        let tab = self.tab;
        let hover = theme.control_hover();
        let active = theme.control_active();
        div()
            .id(tab.label())
            .flex()
            .items_center()
            .h(px(32.))
            .gap(px(10.))
            .px(px(10.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if self.highlighted {
                theme.hairline()
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .when(self.highlighted, |row| row.bg(active))
            .when(!self.highlighted, |row| row.hover(move |row| row.bg(hover)))
            .active(move |row| row.bg(active))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.launcher_highlight = Some(tab);
                } else if this.launcher_highlight == Some(tab) {
                    this.launcher_highlight = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.select_surface(tab, window, cx)
            }))
            .child(icon(tab.icon(), px(16.), theme.text))
            .child(div().flex_1().text_size(px(14.)).child(tab.label()))
            .child(
                div()
                    .px(px(5.))
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(theme.hairline())
                    .bg(theme.badge_fill())
                    .text_color(theme.text_muted)
                    .text_size(theme::TEXT_SMALL)
                    .child(tab.shortcut()),
            )
    }
}

pub(super) struct PanelTabCloseButton {
    pub(super) tab: SurfaceTab,
    pub(super) title: String,
    pub(super) glyph: AnyElement,
    pub(super) tint: gpui::Hsla,
    pub(super) hover: gpui::Hsla,
}

impl PanelTabCloseButton {
    pub(super) fn render(
        self,
        on_close: impl Fn(&SurfaceTab, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let Self {
            tab,
            title,
            glyph,
            tint,
            hover,
        } = self;
        div()
            .id(("close-surface-tab", tab.key()))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(16.))
            .rounded(theme::RADIUS_SM)
            .hover(move |button| button.bg(hover))
            .aria_label(format!("Close {title}"))
            .tooltip(tooltip(format!("Close {title}")))
            .child(
                div()
                    .flex()
                    .child(glyph)
                    .group_hover(tab.hover_group(), |icon| icon.invisible()),
            )
            .child(
                icon("x", px(12.), tint)
                    .absolute()
                    .invisible()
                    .group_hover(tab.hover_group(), |icon| icon.visible()),
            )
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_close(&tab, window, cx);
            })
    }
}

#[derive(Clone)]
pub(super) struct RightPanelTabs {
    pub(super) tabs: Vec<SurfaceTab>,
    pub(super) active: SurfaceTab,
}

impl RightPanelTabs {
    pub(super) fn new(tabs: Vec<SurfaceTab>, selected: SurfaceTab) -> Option<Self> {
        let active = if tabs.contains(&selected) {
            selected
        } else {
            *tabs.first()?
        };
        Some(Self { tabs, active })
    }

    pub(super) fn render(
        self,
        compact: bool,
        closing: bool,
        reserve_native_controls: bool,
        theme: &Theme,
        workspace: &Workspace,
        cx: &mut Context<Workspace>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut strip = div()
            .id("surface-tab-strip")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .gap(px(4.))
            .overflow_x_scroll()
            .track_scroll(&workspace.surface_tools.tab_scroll);
        for tab in self.tabs {
            let selected = self.active == tab;
            let name = workspace.surface_title(tab, cx);
            let tint = if selected {
                theme.text
            } else {
                theme.controls.ink
            };
            let hover = theme.control_hover();
            let active = theme.control_active();
            let group = tab.hover_group();
            let icon = if let SurfaceTab::File(id) = tab
                && let Some(preview) = workspace.surface_tools.previews.get(&id)
            {
                RowIcon::File(preview.read(cx).path.to_string_lossy().into_owned().into())
            } else if let SurfaceTab::Device(id) = tab
                && let Some((view, _)) = workspace.surface_tools.devices.get(&id)
            {
                view.read(cx).tab_icon().into()
            } else {
                tab.icon().into()
            };
            let device_id = if let SurfaceTab::Device(id) = tab {
                Some(id)
            } else {
                None
            };
            let metadata = device_id.and_then(|id| {
                workspace
                    .surface_tools
                    .devices
                    .get(&id)?
                    .0
                    .read(cx)
                    .tab_metadata()
            });
            let editing = workspace
                .surface_tools
                .device_rename
                .as_ref()
                .filter(|rename| Some(rename.id) == device_id)
                .map(|rename| rename.input.clone());
            let renaming = editing.is_some();
            let tooltip_title = name.clone();
            let id = match tab {
                SurfaceTab::File(id) => gpui::ElementId::from(("preview-tab", id as usize)),
                SurfaceTab::Browser(id) => gpui::ElementId::from(("browser-tab", id as usize)),
                SurfaceTab::Device(id) => gpui::ElementId::from(("device-tab", id as usize)),
                SurfaceTab::Plugin(id) => gpui::ElementId::from(("plugin-tab", id as usize)),
                SurfaceTab::SideChat(id) => {
                    gpui::ElementId::from(("side-chat-tab", id.element_id()))
                }
                _ => gpui::ElementId::from(tab.label()),
            };
            strip = strip.child(
                div()
                    .id(id)
                    .group(group)
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .flex()
                    .max_w(px(144.))
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .h(px(24.))
                    .pl(px(6.))
                    .pr(px(8.))
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(if selected {
                        theme.hairline()
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(tint)
                    .when(selected, |row| row.bg(active))
                    .when(!selected, |row| {
                        row.hover(move |row| row.bg(hover))
                            .active(move |row| row.bg(active))
                    })
                    .child(
                        PanelTabCloseButton {
                            tab,
                            title: if device_id.is_some() {
                                name.clone()
                            } else {
                                tab.label().into()
                            },
                            glyph: icon.render(px(12.), tint, theme),
                            tint,
                            hover,
                        }
                        .render(cx.listener(
                            |this, tab: &SurfaceTab, window, cx| {
                                this.close_surface(*tab, window, cx);
                            },
                        )),
                    )
                    .when_some(editing, |row, input| {
                        row.child(
                            div()
                                .id("device-tab-name")
                                .debug_selector(|| "device-tab-name".into())
                                .w(px(96.))
                                .min_w_0()
                                .px(px(4.))
                                .bg(theme.control_fill())
                                .rounded(theme::RADIUS_SM)
                                .border_1()
                                .border_color(theme.text_accent)
                                .on_mouse_down_out(cx.listener(|workspace, _, window, cx| {
                                    let focused =
                                        workspace.surface_tools.device_rename.as_ref().is_some_and(
                                            |rename| {
                                                rename.input.focus_handle(cx).is_focused(window)
                                            },
                                        );
                                    workspace.finish_device_tab_rename(true, cx);
                                    if focused {
                                        window.blur(cx);
                                    }
                                }))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(input),
                        )
                    })
                    .when(!renaming, |row| {
                        row.child(
                            div()
                                .id("tab-label")
                                .min_w_0()
                                .truncate()
                                .when_some(device_id, |label, id| {
                                    label.debug_selector(|| "device-tab-title".into()).on_click(
                                        cx.listener(
                                            move |workspace, event: &ClickEvent, window, cx| {
                                                if event.click_count() == 2
                                                    && !event.modifiers().shift
                                                {
                                                    cx.stop_propagation();
                                                    workspace.select_surface(tab, window, cx);
                                                    workspace
                                                        .start_device_tab_rename(id, window, cx);
                                                }
                                            },
                                        ),
                                    )
                                })
                                .when(workspace.surface_tools.preview == Some(tab), |label| {
                                    label.italic()
                                })
                                .child(name.clone()),
                        )
                        .tooltip(move |window, cx| {
                            if let Some(metadata) = &metadata {
                                cx.new(|_| DeviceTabTooltip {
                                    title: tooltip_title.clone(),
                                    metadata: metadata.clone(),
                                })
                                .into()
                            } else {
                                tooltip(tooltip_title.clone())(window, cx)
                            }
                        })
                    })
                    .on_drag(
                        DraggedSurface {
                            tab,
                            title: name.into(),
                            icon,
                        },
                        |drag, _, _, cx| {
                            cx.new(|_| crate::components::DragPreview {
                                label: drag.title.clone(),
                                icon: drag.icon.clone(),
                            })
                        },
                    )
                    .drag_over::<DraggedSurface>(move |row, _, _, _| row.bg(hover))
                    .on_drop(cx.listener(move |this, drag: &DraggedSurface, _, cx| {
                        let mut tabs = this.open_surfaces(cx);
                        if let (Some(from), Some(to)) = (
                            tabs.iter().position(|tab| *tab == drag.tab),
                            tabs.iter().position(|item| *item == tab),
                        ) {
                            tabs.remove(from);
                            tabs.insert(to, drag.tab);
                            this.surface_tools.order = tabs;
                            this.state_changed(cx);
                        }
                    }))
                    .on_mouse_up(
                        gpui::MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_surface(tab, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            this.open_surface_menu(
                                SurfaceMenu::Tab(tab),
                                event.position,
                                window,
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if renaming {
                            return;
                        }
                        if event.click_count() == 2 && this.surface_tools.preview == Some(tab) {
                            this.surface_tools.preview = None;
                        }
                        this.select_surface(tab, window, cx);
                    })),
            );
        }
        strip = strip.child(
            icon_button("add-surface", "plus", theme)
                .flex_none()
                .tooltip(tooltip("Add panel surface"))
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    this.open_surface_menu(SurfaceMenu::Add, event.position(), window, cx);
                })),
        );
        titlebar_region("surface-tabbar", !compact, cx)
            .debug_selector(|| "surface-tabbar".into())
            .flex()
            .flex_none()
            .h(theme::TITLEBAR_HEIGHT)
            .items_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(theme.hairline())
            .pl(if reserve_native_controls {
                theme::TRAFFIC_LIGHT_PADDING + px(44.)
            } else {
                px(8.)
            })
            .pr(if compact {
                px(12.)
            } else {
                theme::PANEL_CONTROLS_WIDTH
            })
            .child(strip)
            .when(compact && !closing, |bar| {
                bar.child(workspace.render_header_controls(
                    HeaderControlsPlacement::Sheet,
                    workspace.details_popover_open,
                    theme,
                    cx,
                ))
            })
    }
}
