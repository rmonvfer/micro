use crate::theme::{DynamicSpacing, LabelSize};
use gpui::{
    anchored, deferred, div, point, prelude::*, px, Anchor, AnyElement, Context, MouseButton,
    Pixels, Point, Role,
};

use super::{Action, ThreadDetails, DETAIL_ITEMS};
use crate::{
    components::{menu_item, menu_separator, menu_surface, reveal, window_popover},
    settings::SettingsStore,
    theme::{self, Theme},
    thread_view::context_indicator::ContextIndicator,
};

impl ThreadDetails {
    pub(super) fn context_meter(
        &self,
        meter: ContextIndicator,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let open = SettingsStore::get(cx).thread_details_context_expanded;
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(meter.details_trigger(open, theme).on_click(cx.listener(
                move |details, _, window, cx| {
                    SettingsStore::update(cx, |settings| {
                        settings.thread_details_context_expanded = !open;
                    });
                    if !open && let Some(index) = details.context_section {
                        details.scroll.scroll_to_item(index);
                    }
                    window.focus(&details.focus, cx);
                    cx.notify();
                },
            )))
            .when(open, |section| {
                section.child(reveal(
                    "details-context-content",
                    div().child(meter.details_breakdown(
                        &self.thread,
                        theme,
                        cx,
                        cx.listener(|details, _, window, cx| {
                            SettingsStore::update(cx, |settings| {
                                settings.thread_details_context_expanded = false;
                            });
                            window.focus(&details.focus, cx);
                            cx.notify();
                        }),
                    )),
                    cx,
                ))
            })
            .into_any_element()
    }

    pub(super) fn row_with_menu(
        &self,
        trigger: AnyElement,
        options: Vec<AnyElement>,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        if options.is_empty() {
            return trigger;
        }
        div()
            .relative()
            .child(trigger)
            .child(div().absolute().top_full().right_0().child(self.menu_popup(
                None,
                Anchor::TopRight,
                options,
                theme,
                cx,
            )))
            .into_any_element()
    }

    pub(super) fn menu_popup(
        &self,
        at: Option<Point<Pixels>>,
        anchor: Anchor,
        rows: Vec<AnyElement>,
        theme: &Theme,
        _cx: &Context<Self>,
    ) -> AnyElement {
        let options = menu_surface(theme)
            .id("thread-details-menu")
            .debug_selector(|| "thread-details-menu".into())
            .role(Role::Menu)
            .occlude()
            .w(px(236.).min(self.viewport.width - px(16.)))
            .max_h(
                (self.viewport.height
                    - theme::title_bar_height_at_rem(theme.ui_rem_size)
                    - px(16.))
                .max(px(0.)),
            )
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(rows);
        deferred(window_popover(anchor, at, px(4.), options))
            .with_priority(3)
            .into_any_element()
    }

    pub(super) fn menu_backdrop(&self, cx: &Context<Self>) -> AnyElement {
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("thread-details-menu-backdrop")
                    .w(self.viewport.width)
                    .h(self.viewport.height)
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|details, _, window, cx| {
                            cx.stop_propagation();
                            details.action(Action::Back, window, cx);
                        }),
                    ),
            ),
        )
        .with_priority(2)
        .into_any_element()
    }

    pub(super) fn customize_rows(&self, theme: &Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        let settings = crate::settings::SettingsStore::get(cx);
        let mut rows = vec![div()
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base06))
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text_muted)
            .child("Show in thread details")
            .into_any_element()];
        for item in DETAIL_ITEMS {
            let checked = item.enabled(settings);
            rows.push(
                menu_item(
                    format!("thread-visible-{}", item.id),
                    if checked { "square-check" } else { "square" },
                    item.label,
                    theme,
                )
                .debug_selector(move || format!("thread-visible-{}", item.id))
                .role(Role::MenuItemCheckBox)
                .aria_toggled(checked.into())
                .tab_index(0)
                .flex_none()
                .on_click(cx.listener(move |details, _, window, cx| {
                    details.action(Action::Visibility(item), window, cx)
                }))
                .into_any_element(),
            );
        }
        let customized = super::customized_items(settings);
        rows.push(menu_separator(theme).into_any_element());
        rows.push(
            menu_item(
                "thread-reset-details",
                "rotate-ccw",
                "Reset to default",
                theme,
            )
            .debug_selector(|| "thread-reset-details".into())
            .flex_none()
            .when(customized, |row| {
                row.tab_index(0)
                    .on_click(cx.listener(|details, _, window, cx| {
                        details.action(Action::ResetVisibility, window, cx)
                    }))
            })
            .when(!customized, |row| row.opacity(0.5).cursor_default())
            .into_any_element(),
        );
        rows.push(
            menu_item("thread-details-refresh", "refresh-cw", "Refresh", theme)
                .tab_index(0)
                .flex_none()
                .on_click(
                    cx.listener(|details, _, window, cx| {
                        details.action(Action::Refresh, window, cx)
                    }),
                )
                .into_any_element(),
        );
        rows
    }
}
