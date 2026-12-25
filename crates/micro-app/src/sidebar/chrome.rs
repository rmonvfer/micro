use gpui::{
    div, point, prelude::*, px, ClickEvent, Context, Div, FocusHandle, Focusable, MouseButton,
    OperatingSystem, Stateful, Window,
};

use super::project_monogram;
use crate::{
    components::{icon, icon_button, spinner, tooltip, Button, IconButton, KeyBinding},
    store::project_name,
    theme::{self, ActiveThemeExt as _, ButtonSize, DynamicSpacing, IconSize, LabelSize, Theme},
    workspace::{FocusSidebarFilter, MenuKind, OpenPalette, OpenSettings, Workspace},
};

pub(super) struct SidebarChromeHeader<'a> {
    pub(super) width: gpui::Pixels,
    pub(super) workspace: &'a Workspace,
    pub(super) searching: bool,
}

impl SidebarChromeHeader<'_> {
    pub(super) fn render(self, theme: &Theme, window: &Window, cx: &mut Context<Workspace>) -> Div {
        let workspace = self.workspace;
        let focused = workspace.thread_search.focus_handle(cx).is_focused(window);
        let rem = crate::settings::SettingsStore::ui_rem_size(cx);
        let shortcut = if focused || self.searching || self.width < rem * 16. {
            None
        } else {
            window
                .highest_precedence_binding_for_action(&FocusSidebarFilter)
                .map(|binding| {
                    let keys = binding
                        .keystrokes()
                        .iter()
                        .map(|key| key.unparse(OperatingSystem::Mac))
                        .collect::<Vec<_>>()
                        .join(" ");
                    KeyBinding::new(keys)
                        .render(theme)
                        .debug_selector(|| "sidebar-filter-shortcut".into())
                })
        };
        let icon_small = IconSize::Small.rems().to_pixels(rem);
        let icon_xsmall = IconSize::XSmall.rems().to_pixels(rem);
        let colors = theme.sidebar_search();
        let creating = workspace.creating_worktree.is_some();
        let menu_open = workspace
            .context_menu
            .as_ref()
            .is_some_and(|menu| menu.kind == MenuKind::ProjectScope);

        let scoped = !workspace.sidebar_project_scope.is_empty();
        let scope_label = if scoped {
            format!(
                "Projects · {}",
                workspace
                    .sidebar_project_scope
                    .iter()
                    .map(|project| project_name(project))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            "Projects".to_string()
        };
        let has_projects = !workspace.recent_projects.is_empty()
            || workspace
                .threads
                .values()
                .any(|thread| !thread.read(cx).state.chat);
        div()
            .debug_selector(|| "sidebar-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(DynamicSpacing::Base04.rems(cx))
            .pl(DynamicSpacing::Base06.rems(cx) * 2.)
            .pr(DynamicSpacing::Base06.rems(cx))
            .h(theme.panel_toolbar_height())
            .border_b_1()
            .border_color(if focused {
                colors.ring
            } else {
                theme.border_variant
            })
            .child(
                div()
                    .id("sidebar-search")
                    .debug_selector(|| "sidebar-search".into())
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(DynamicSpacing::Base06.rems(cx))
                    .h(ButtonSize::Medium.rems())
                    .cursor_text()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        window.focus(&this.thread_search.focus_handle(cx), cx);
                    }))
                    .child(icon(
                        "search",
                        icon_small,
                        if focused {
                            colors.text
                        } else {
                            colors.placeholder
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(workspace.thread_search.clone()),
                    )
                    .children(shortcut)
                    .when(self.searching, |row| {
                        row.child(
                            icon_button("clear-sidebar-search", "x", theme)
                                .debug_selector(|| "clear-sidebar-search".into())
                                .size(ButtonSize::Compact.rems())
                                .rounded(theme::sizes::RADIUS_SM)
                                .tooltip(tooltip("Clear search"))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.thread_search
                                        .update(cx, |input, cx| input.set_text("", cx));
                                    window.focus(&this.thread_search.focus_handle(cx), cx);
                                })),
                        )
                    }),
            )
            .when(has_projects, |header| {
                let active_fill = theme.ghost_element_active;
                let control_border = theme.control_border();
                header.child(
                    sidebar_button("sidebar-project-menu", theme)
                        .size(ButtonSize::Medium.rems())
                        .role(gpui::Role::Button)
                        .aria_label(scope_label.clone())
                        .aria_expanded(menu_open)
                        .tab_index(0)
                        .track_focus(&workspace.sidebar_navigation.project_scope)
                        .tooltip(tooltip(scope_label))
                        .when(menu_open || scoped, |button| {
                            button.bg(active_fill).border_color(control_border)
                        })
                        .when(!scoped, |button| {
                            button.child(icon(
                                "sliders-horizontal",
                                IconSize::Medium.rems(),
                                theme.text_muted,
                            ))
                        })
                        .children(
                            workspace
                                .sidebar_project_scope
                                .iter()
                                .take(2)
                                .enumerate()
                                .map(|(index, path)| {
                                    let glyph = project_monogram(&project_name(path), theme);
                                    if workspace.sidebar_project_scope.len() > 1 {
                                        glyph
                                            .size(px(14.))
                                            .when(index != 0, |glyph| glyph.ml(px(-4.)))
                                    } else {
                                        glyph
                                    }
                                }),
                        )
                        .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                            this.project_search
                                .update(cx, |input, cx| input.set_text("", cx));
                            this.open_context_menu_from(
                                MenuKind::ProjectScope,
                                point(
                                    event.position().x - px(14.),
                                    theme::title_bar_height(window)
                                        + cx.theme()
                                            .panel_toolbar_height()
                                            .to_pixels(window.rem_size()),
                                ),
                                this.sidebar_navigation.project_scope.clone(),
                                cx,
                            );
                            window.focus(&this.project_search.focus_handle(cx), cx);
                        })),
                )
            })
            .child(if creating {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(ButtonSize::Medium.rems())
                    .child(spinner(
                        "sidebar-creating-worktree",
                        icon_xsmall,
                        theme.text_muted,
                    ))
                    .into_any_element()
            } else {
                IconButton::new("sidebar-new-thread", "plus")
                    .size(ButtonSize::Medium)
                    .render(theme)
                    .track_focus(&workspace.sidebar_navigation.new_thread)
                    .tooltip(tooltip("New thread · ⌘N"))
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        let current = this.active_project(cx);
                        if let Some(project) = current.filter(|_| event.modifiers().shift) {
                            this.start_default_thread(Some(project), window, cx);
                        } else {
                            this.open_context_menu_from(
                                MenuKind::NewThread,
                                point(
                                    event.position().x - px(14.),
                                    theme::title_bar_height(window)
                                        + cx.theme()
                                            .panel_toolbar_height()
                                            .to_pixels(window.rem_size()),
                                ),
                                this.sidebar_navigation.new_thread.clone(),
                                cx,
                            );
                            window.focus(&this.sidebar_navigation.menu, cx);
                        }
                    }))
                    .into_any_element()
            })
    }
}

pub(super) struct SidebarChromeFooter {
    pub(super) width: gpui::Pixels,
    pub(super) palette_focus: FocusHandle,
    pub(super) settings_open: bool,
}

impl SidebarChromeFooter {
    pub(super) fn render(self, theme: &Theme, window: &Window, cx: &mut Context<Workspace>) -> Div {
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        div()
            .debug_selector(|| "sidebar-footer".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(DynamicSpacing::Base04.rems(cx))
            .px(DynamicSpacing::Base08.rems(cx))
            .h(theme::PANEL_HEADER_HEIGHT.rems(cx) + DynamicSpacing::Base04.rems(cx))
            .border_t_1()
            .border_color(theme.border_variant)
            .when(self.settings_open, |footer| {
                footer.child(
                    div()
                        .id("sidebar-back")
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base06.rems(cx))
                        .px(DynamicSpacing::Base08.rems(cx))
                        .h(ButtonSize::Default.rems())
                        .rounded(theme::sizes::RADIUS_SM)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(active))
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_settings(window, cx)
                        }))
                        .child("←")
                        .child("Back"),
                )
            })
            .when(!self.settings_open, |footer| {
                let utilities = div()
                    .id("sidebar-utilities")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .overflow_x_scroll()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .child(SidebarUtilityButton::Settings.render(theme, cx))
                    .when(
                        crate::settings::SettingsStore::get(cx).sidebar_usage,
                        |footer| footer.child(SidebarUtilityButton::Usage.render(theme, cx)),
                    );
                footer
                    .child(utilities)
                    .child(self.render_palette_button(theme, window, cx))
            })
    }

    fn render_palette_button(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Workspace>,
    ) -> Stateful<Div> {
        let label = "Command Palette";
        let hint = window
            .highest_precedence_binding_for_action(&OpenPalette)
            .map_or_else(
                || label.to_string(),
                |binding| {
                    let keys = binding
                        .keystrokes()
                        .iter()
                        .map(|key| key.unparse(OperatingSystem::Mac))
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!("{label} · {keys}")
                },
            );
        let button = if self.width >= theme.ui_rem_size * 14.5 {
            Button::new("sidebar-command-palette", "Commands")
                .icon("zap")
                .render(theme)
        } else {
            IconButton::new("sidebar-command-palette", "zap")
                .wide()
                .render(theme)
        };
        button
            .track_focus(&self.palette_focus)
            .debug_selector(|| "sidebar-command-palette".into())
            .aria_label(label)
            .tooltip(tooltip(hint))
            .on_click(cx.listener(|workspace, _: &ClickEvent, window, cx| {
                window.focus(&workspace.sidebar_navigation.command_palette, cx);
                workspace.open_palette(&OpenPalette, window, cx);
            }))
    }
}

#[derive(Clone, Copy)]
enum SidebarUtilityButton {
    Settings,
    Usage,
}

impl SidebarUtilityButton {
    fn render(self, theme: &Theme, cx: &mut Context<Workspace>) -> Stateful<Div> {
        let (id, asset, label) = match self {
            Self::Settings => ("sidebar-settings", "settings", "Settings · ⌘,"),
            Self::Usage => ("sidebar-usage", "chart-no-axes-column", "Usage and cost"),
        };
        IconButton::new(id, asset)
            .render(theme)
            .tooltip(tooltip(label))
            .on_click(
                cx.listener(move |workspace, _: &ClickEvent, window, cx| match self {
                    Self::Settings => workspace.open_settings(&OpenSettings, window, cx),
                    Self::Usage => workspace.open_usage(window, cx),
                }),
            )
    }
}

fn sidebar_button(id: &'static str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let hover = theme.ghost_hover;
    let active = theme.ghost_element_active;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(ButtonSize::Default.rems())
        .rounded(theme::sizes::RADIUS_SM)
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(move |button| button.bg(hover))
        .active(move |button| button.bg(active))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
