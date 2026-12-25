use gpui::{
    div, point, prelude::*, px, ClickEvent, Context, Div, Focusable, MouseButton, Stateful,
};

use super::project_monogram;
use crate::{
    components::{icon, icon_button, spinner, tooltip},
    store::project_name,
    theme::{self, Theme},
    workspace::{MenuKind, OpenSettings, Workspace},
};

pub(super) struct SidebarChromeHeader<'a> {
    pub(super) workspace: &'a Workspace,
    pub(super) searching: bool,
    pub(super) focused: bool,
}

impl SidebarChromeHeader<'_> {
    pub(super) fn render(self, theme: &Theme, cx: &mut Context<Workspace>) -> Div {
        let workspace = self.workspace;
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
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .h(px(48.))
            .child(
                div()
                    .id("sidebar-search")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(if self.focused {
                        theme.text_accent
                    } else {
                        theme.control_border()
                    })
                    .cursor_text()
                    .bg(theme.control_fill())
                    .hover({
                        let hover = theme.control_hover();
                        move |style| style.bg(hover)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        window.focus(&this.thread_search.focus_handle(cx), cx);
                    }))
                    .child(icon(
                        "search",
                        px(16.),
                        if self.focused {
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
                    .when(self.searching, |row| {
                        row.child(
                            icon_button("clear-sidebar-search", "x", theme)
                                .size(px(18.))
                                .rounded(theme::RADIUS_SM)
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
                let active_fill = theme.control_active();
                let control_border = theme.control_border();
                header.child(
                    sidebar_button("sidebar-project-menu", theme)
                        .size(px(28.))
                        .tooltip(tooltip(scope_label))
                        .when(menu_open || scoped, |button| {
                            button.bg(active_fill).border_color(control_border)
                        })
                        .when(!scoped, |button| {
                            button.child(icon("folder", px(16.), theme.text_muted))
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
                            this.open_context_menu(
                                MenuKind::ProjectScope,
                                point(
                                    event.position().x - px(14.),
                                    theme::TITLEBAR_HEIGHT + px(42.),
                                ),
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
                    .size(px(28.))
                    .child(spinner(
                        "sidebar-creating-worktree",
                        theme::ICON_XSMALL,
                        theme.text_muted,
                    ))
                    .into_any_element()
            } else {
                let fill = theme.control_fill();
                let border = theme.control_border();
                sidebar_button("sidebar-new-thread", theme)
                    .size(px(30.))
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(border)
                    .bg(fill)
                    .child(icon("square-pen", px(15.), theme.text))
                    .tooltip(tooltip("New thread · ⌘N"))
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        let current = this.active_project(cx);
                        if let Some(project) = current.filter(|_| event.modifiers().shift) {
                            this.start_default_thread(Some(project), window, cx);
                        } else {
                            this.open_context_menu(
                                MenuKind::NewThread,
                                point(
                                    event.position().x - px(14.),
                                    theme::TITLEBAR_HEIGHT + px(42.),
                                ),
                                cx,
                            );
                        }
                    }))
                    .into_any_element()
            })
    }
}

pub(super) struct SidebarChromeFooter {
    pub(super) settings_open: bool,
    /// The key of the plugin page open in the main area, if any.
    pub(super) active_plugin_page: Option<String>,
}

impl SidebarChromeFooter {
    pub(super) fn render(self, theme: &Theme, cx: &mut Context<Workspace>) -> Div {
        let hover = theme.control_hover();
        let active = theme.control_active();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .pt(px(4.))
            .pb(px(8.))
            .when(self.settings_open, |footer| {
                footer.child(
                    div()
                        .id("sidebar-back")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .h(px(32.))
                        .rounded(theme::RADIUS_MD)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(active))
                        .text_size(px(14.))
                        .text_color(theme.text_muted)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_settings(window, cx)
                        }))
                        .child("←")
                        .child("Back"),
                )
            })
            .when(!self.settings_open, |footer| {
                let pages: Vec<_> = crate::plugin::PluginHub::get(cx)
                    .map(|hub| {
                        hub.read(cx)
                            .registry()
                            .pages
                            .iter()
                            .filter(|p| p.footer)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                footer
                    .child(SidebarUtilityButton::Settings.render(theme, cx))
                    .child(SidebarUtilityButton::Plugins.render(theme, cx))
                    .when(
                        crate::settings::SettingsStore::get(cx).sidebar_usage,
                        |footer| footer.child(SidebarUtilityButton::Usage.render(theme, cx)),
                    )
                    .children(pages.into_iter().enumerate().map(|(idx, page)| {
                        let key = page.view.key();
                        let icon_name = if crate::assets::Assets::has_icon(&page.icon) {
                            page.icon.clone()
                        } else {
                            "puzzle".to_string()
                        };
                        let active_page = self.active_plugin_page.as_ref() == Some(&key);
                        let hover = theme.control_hover();
                        let active = theme.control_active();
                        div()
                            .id(("sidebar-plugin-page", idx))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(32.))
                            .rounded(theme::RADIUS_MD)
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .bg(if active_page {
                                active
                            } else {
                                gpui::transparent_black()
                            })
                            .cursor_pointer()
                            .hover(move |button| button.bg(hover))
                            .active(move |button| button.bg(active))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                gpui::svg()
                                    .path(format!("icons/{icon_name}.svg"))
                                    .flex_none()
                                    .size(px(16.))
                                    .text_color(if active_page {
                                        theme.text
                                    } else {
                                        theme.text_muted
                                    }),
                            )
                            .tooltip(tooltip(page.title))
                            .on_click(cx.listener(move |workspace, _: &ClickEvent, window, cx| {
                                workspace.open_plugin_page(&key, window, cx);
                            }))
                    }))
            })
    }
}

#[derive(Clone, Copy)]
enum SidebarUtilityButton {
    Settings,
    Plugins,
    Usage,
}

impl SidebarUtilityButton {
    fn render(self, theme: &Theme, cx: &mut Context<Workspace>) -> Stateful<Div> {
        let (id, asset, label) = match self {
            Self::Settings => ("sidebar-settings", "settings", "Settings · ⌘,"),
            Self::Plugins => ("sidebar-plugins", "puzzle", "Plugins & marketplace"),
            Self::Usage => ("sidebar-usage", "chart-no-axes-column", "Usage and cost"),
        };
        sidebar_button(id, theme)
            .child(icon(asset, px(16.), theme.text_muted))
            .tooltip(tooltip(label))
            .on_click(
                cx.listener(move |workspace, _: &ClickEvent, window, cx| match self {
                    Self::Settings => workspace.open_settings(&OpenSettings, window, cx),
                    Self::Plugins => workspace.open_plugins(window, cx),
                    Self::Usage => workspace.open_usage(window, cx),
                }),
            )
    }
}

fn sidebar_button(id: &'static str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let hover = theme.control_hover();
    let active = theme.control_active();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(move |button| button.bg(hover))
        .active(move |button| button.bg(active))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
