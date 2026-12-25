use super::*;
use crate::components::FadeText;
use crate::{
    components::{IconButton, KeyBinding, Tab, TabBar},
    settings::SettingsStore,
    theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize},
    workspace::workspace_header::sidebar_collapsed_chrome_width,
};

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
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        div()
            .id(tab.label())
            .flex()
            .items_center()
            .h(DynamicSpacing::Base32.rems(cx))
            .gap(DynamicSpacing::Base08.rems(cx))
            .px(DynamicSpacing::Base06.rems(cx))
            .rounded(theme::sizes::RADIUS_SM)
            .border_1()
            .border_color(if self.highlighted {
                theme.border_variant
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
            .child(icon(tab.icon(), IconSize::Medium.rems(), theme.text))
            .child(
                div()
                    .flex_1()
                    .text_size(LabelSize::Default.rems())
                    .child(tab.label()),
            )
            .child(KeyBinding::new(tab.shortcut()).render(theme))
    }
}

pub(super) struct PanelTabCloseButton {
    pub(super) tab: SurfaceTab,
    pub(super) title: String,
}

impl PanelTabCloseButton {
    pub(super) fn render(
        self,
        theme: &Theme,
        on_close: impl Fn(&SurfaceTab, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let Self { tab, title } = self;
        IconButton::new(("close-surface-tab", tab.key()), "x")
            .size(ButtonSize::None)
            .icon_size(IconSize::XSmall)
            .render(theme)
            .aria_label(format!("Close {title}"))
            .tooltip(tooltip(format!("Close {title}")))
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render(
        self,
        reserve_native_controls: bool,
        title_bar_height: Pixels,
        theme: &Theme,
        workspace: &Workspace,
        cx: &mut Context<Workspace>,
    ) -> gpui::Stateful<gpui::Div> {
        let tab_reserved_width = workspace.surface_tabbar_controls_inset(cx);
        let mut strip = div()
            .id("surface-tab-strip")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&workspace.surface_tools.tab_scroll);
        let active_index = self
            .tabs
            .iter()
            .position(|tab| *tab == self.active)
            .expect("active surface belongs to the tab strip");
        for (index, tab) in self.tabs.into_iter().enumerate() {
            let selected = self.active == tab;
            let name = workspace.surface_title(tab, cx);
            let tint = if selected {
                theme.text
            } else {
                theme.text_muted
            };
            let hover = theme.ghost_hover;
            let group = tab.hover_group();
            let label = if selected {
                FadeText::new(name.clone(), theme.tab_active_background)
            } else {
                FadeText::new(name.clone(), theme.tab_inactive_background).group(
                    group.clone(),
                    theme.tab_bar_background.blend(theme.ghost_hover),
                    theme.tab_bar_background.blend(theme.ghost_element_active),
                )
            };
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
                SurfaceTab::SideChat(id) => {
                    gpui::ElementId::from(("side-chat-tab", id.element_id()))
                }
                _ => gpui::ElementId::from(tab.label()),
            };
            let close = PanelTabCloseButton {
                tab,
                title: name.clone(),
            }
            .render(
                theme,
                cx.listener(|this, tab: &SurfaceTab, window, cx| {
                    this.close_surface(*tab, window, cx);
                }),
            );
            strip = strip.child(
                Tab::new(id, index, active_index)
                    .group(group)
                    .start_slot(
                        icon.render(
                            IconSize::XSmall
                                .rems()
                                .to_pixels(SettingsStore::ui_rem_size(cx)),
                            tint,
                            theme,
                        ),
                    )
                    .end_slot(close)
                    .render(theme)
                    .h(title_bar_height)
                    .when(selected, |row| {
                        row.debug_selector(|| "active-surface-tab".into())
                    })
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .max_w(gpui::rems(10.))
                    .when_some(editing, |row, input| {
                        row.child(
                            div()
                                .id("device-tab-name")
                                .debug_selector(|| "device-tab-name".into())
                                .w(gpui::rems(6.))
                                .min_w_0()
                                .px(DynamicSpacing::Base04.rems(cx))
                                .bg(theme.editor_background)
                                .rounded(theme::sizes::RADIUS_SM)
                                .border_1()
                                .border_color(theme.border_focused)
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
                            label
                                .render()
                                .id("tab-label")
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
                                }),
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
        let add = icon_button("add-surface", "plus", theme)
            .debug_selector(|| "add-surface".into())
            .flex_none()
            .tooltip(tooltip("Add panel surface"))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.open_surface_menu(SurfaceMenu::Add, event.position(), window, cx);
            }));
        titlebar_region("surface-tabbar", true, cx)
            .debug_selector(|| "surface-tabbar".into())
            .flex_none()
            .w_full()
            .child(
                TabBar::new("surface-tabbar-frame")
                    .tabs(strip)
                    .end_slot(add)
                    .render(theme)
                    .h(title_bar_height)
                    .pl(if reserve_native_controls {
                        sidebar_collapsed_chrome_width(cx)
                    } else {
                        px(0.)
                    })
                    .pr(tab_reserved_width),
            )
    }
}
