//! List, row, detail, metadata, and table components for plugin views.

use super::{clean_text, icon_svg, node, slot, tone_color};
use crate::plugin::tree::Node;
use crate::plugin::view::PluginView;
use crate::theme::{self, ActiveThemeExt};
use gpui::{div, prelude::*, px, AnyElement, Context, IntoElement, MouseButton, Window};

pub(super) fn render(
    view: &mut PluginView,
    id: u64,
    found: &Node,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let el = match found.kind.as_str() {
        "VirtualList" | "GroupedList" => {
            let handle = view.scrolls.entry(id).or_default().clone();
            let children: Vec<AnyElement> = found
                .children
                .iter()
                .map(|child| node(view, *child, window, cx))
                .collect();
            div()
                .id(("plugin-vlist", id))
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .children(children)
                .into_any_element()
        }
        "ListGroup" => {
            let title = clean_text(found.text("title").unwrap_or_default());
            let count = found.number("count").map(|n| n as i64);
            let collapsible = found.flag("collapsible");
            let is_collapsed = collapsible && view.collapsed.contains(&id);
            let actions = slot(view, found, "actions", window, cx);
            let children: Vec<AnyElement> = if is_collapsed {
                Vec::new()
            } else {
                found
                    .children
                    .iter()
                    .map(|child| node(view, *child, window, cx))
                    .collect()
            };
            let mut hdr = div()
                .id(("plugin-group", id))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.))
                .py(px(6.))
                .bg(theme.surface)
                .border_b_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .children(collapsible.then(|| {
                            icon_svg(
                                if is_collapsed {
                                    "chevron-right"
                                } else {
                                    "chevron-down"
                                },
                                theme::ICON_XSMALL,
                                theme.text_muted,
                            )
                        }))
                        .child(
                            div()
                                .text_size(theme::TEXT_SMALL)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child(title),
                        )
                        .children(count.map(|n| {
                            div()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(theme::RADIUS_SM)
                                .bg(theme.badge_fill())
                                .text_size(px(11.))
                                .text_color(theme.text_muted)
                                .child(n.to_string())
                        })),
                )
                .children(actions);
            if collapsible {
                hdr = hdr.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| {
                        if !view.collapsed.remove(&id) {
                            view.collapsed.insert(id);
                        }
                        cx.notify();
                    }),
                );
            }
            div()
                .flex()
                .flex_col()
                .w_full()
                .child(hdr)
                .children(children)
                .into_any_element()
        }
        "ListRow" => {
            let leading = slot(view, found, "leading", window, cx);
            let trailing = slot(view, found, "trailing", window, cx);
            let meta = slot(view, found, "meta", window, cx);
            let title = found.text("title").map(clean_text);
            let subtitle = found.text("subtitle").map(clean_text);
            let selected = found.flag("selected");
            let disabled = found.flag("disabled");
            let on_click = found.callback("onClick");
            let children: Vec<AnyElement> = found
                .children
                .iter()
                .map(|child| node(view, *child, window, cx))
                .collect();

            let mut row = div()
                .id(("plugin-row", id))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .gap(px(10.))
                .border_b_1()
                .border_color(theme.hairline())
                .bg(if selected {
                    theme.control_active()
                } else {
                    gpui::transparent_black()
                })
                .children(leading)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .children(title.map(|t| {
                            div()
                                .text_size(theme::TEXT_DEFAULT)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if disabled {
                                    theme.text_disabled()
                                } else {
                                    theme.text
                                })
                                .truncate()
                                .child(t)
                        }))
                        .children(subtitle.map(|s| {
                            div()
                                .text_size(theme::TEXT_SMALL)
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(s)
                        }))
                        .children(meta)
                        .children(children),
                )
                .children(trailing);

            if !disabled && on_click.is_some() {
                row = row.cursor_pointer().hover(|s| s.bg(theme.control_hover()));
                if let Some(cb) = on_click {
                    row = row.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, _, cx| {
                            view.event(cb, Vec::new(), cx);
                        }),
                    );
                }
            }
            row.into_any_element()
        }
        "DetailRow" => {
            let icon = found
                .text("icon")
                .map(|name| icon_svg(name, theme::ICON_SMALL, theme.text_muted));
            let label = clean_text(found.text("label").unwrap_or_default());
            let value = found.text("value").map(clean_text);
            let badge = found.text("badge").map(clean_text);
            let trailing = slot(view, found, "trailing", window, cx);
            let on_click = found.callback("onClick");
            let mut row = div()
                .id(("plugin-detail-row", id))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .h(px(32.))
                .px(px(8.))
                .rounded(theme::RADIUS_MD)
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .min_w_0()
                        .children(icon)
                        .child(
                            div()
                                .text_size(theme::TEXT_SMALL)
                                .text_color(theme.text)
                                .truncate()
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .children(value.map(|v| {
                            div()
                                .text_size(theme::TEXT_SMALL)
                                .text_color(theme.text_muted)
                                .child(v)
                        }))
                        .children(badge.map(|b| {
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(theme::RADIUS_SM)
                                .bg(theme.badge_fill())
                                .text_size(px(11.))
                                .text_color(theme.text_muted)
                                .child(b)
                        }))
                        .children(trailing),
                );
            if let Some(cb) = on_click {
                row = row
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.control_hover()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, _, cx| {
                            view.event(cb, Vec::new(), cx);
                        }),
                    );
            }
            row.into_any_element()
        }
        "MetaList" => {
            let children: Vec<AnyElement> = found
                .children
                .iter()
                .map(|child| node(view, *child, window, cx))
                .collect();
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(6.))
                .children(children)
                .into_any_element()
        }
        "MetaRow" => {
            let label = clean_text(found.text("label").unwrap_or_default());
            let value = found.text("value").map(clean_text);
            let tone = tone_color(found.text("tone"), &theme);
            let children: Vec<AnyElement> = found
                .children
                .iter()
                .map(|child| node(view, *child, window, cx))
                .collect();
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .gap(px(12.))
                .py(px(2.))
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text_muted)
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .text_size(theme::TEXT_SMALL)
                        .text_color(tone)
                        .children(value.map(|v| div().child(v)))
                        .children(children),
                )
                .into_any_element()
        }
        "Table" => {
            let cols = found
                .props
                .get("columns")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let rows = found
                .props
                .get("rows")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let on_row = found.callback("onRowClick");
            let header = div()
                .flex()
                .flex_row()
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .bg(theme.card_surface())
                .border_b_1()
                .border_color(theme.hairline())
                .children(cols.iter().map(|col| {
                    let label = clean_text(
                        col.get("label")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default(),
                    );
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(theme::TEXT_SMALL)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(label)
                }));
            let body = rows.into_iter().enumerate().map(|(ridx, row_val)| {
                let row_for_cb = row_val.clone();
                let mut r = div()
                    .id(("plugin-trow", id * 1000 + ridx as u64))
                    .flex()
                    .flex_row()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .children(cols.iter().map(|col| {
                        let key = col.get("key").and_then(|v| v.as_str()).unwrap_or("");
                        let cell = row_val
                            .get(key)
                            .map(|v| match v {
                                serde_json::Value::String(s) => clean_text(s),
                                other => other.to_string(),
                            })
                            .unwrap_or_default();
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme.text)
                            .truncate()
                            .child(cell)
                    }));
                if let Some(cb) = on_row {
                    r = r
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.control_hover()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, _, _, cx| {
                                view.event(cb, vec![row_for_cb.clone()], cx);
                            }),
                        );
                }
                r
            });
            div()
                .flex()
                .flex_col()
                .w_full()
                .rounded(theme::RADIUS_MD)
                .border_1()
                .border_color(theme.hairline())
                .overflow_hidden()
                .child(header)
                .children(body)
                .into_any_element()
        }
        _ => return None,
    };
    Some(el)
}
