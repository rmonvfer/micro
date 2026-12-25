//! Layout components for plugin views.

use super::{clean_text, emit_cb, icon_svg, node, slot, space_px, tone_color};
use crate::plugin::tree::Node;
use crate::plugin::view::PluginView;
use crate::theme::{self, ActiveThemeExt};
use gpui::{div, prelude::*, px, relative, AnyElement, Context, IntoElement, MouseButton, Window};

pub(super) fn render(
    view: &mut PluginView,
    id: u64,
    found: &Node,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let el = match found.kind.as_str() {
        "Page" => {
            let gap = space_px(found.number("gap"), 0.0);
            let pad = space_px(found.number("padding"), 0.0);
            let sidebar = slot(view, found, "sidebar", window, cx);
            let children = render_children(view, found, window, cx);
            let body = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .size_full()
                .p(px(pad))
                .gap(px(gap))
                .children(children);
            if let Some(side) = sidebar {
                div()
                    .flex()
                    .flex_row()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .bg(theme.surface)
                    .child(
                        div()
                            .w(px(260.))
                            .flex_none()
                            .h_full()
                            .border_r_1()
                            .border_color(theme.hairline())
                            .child(side),
                    )
                    .child(body)
                    .into_any_element()
            } else {
                body.bg(theme.surface).into_any_element()
            }
        }
        "PageHeader" => {
            let title = clean_text(found.text("title").unwrap_or_default());
            let subtitle = found.text("subtitle").map(clean_text);
            let icon_el = found
                .text("icon")
                .map(|name| icon_svg(name, px(18.), theme.text_muted));
            let actions = slot(view, found, "actions", window, cx);
            let children = render_children(view, found, window, cx);
            div()
                .flex()
                .flex_col()
                .w_full()
                .flex_none()
                .px(px(16.))
                .py(px(12.))
                .gap(px(8.))
                .border_b_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.))
                                .min_w_0()
                                .children(icon_el)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(16.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme.text)
                                                .truncate()
                                                .child(title),
                                        )
                                        .children(subtitle.map(|sub| {
                                            div()
                                                .text_size(theme::TEXT_SMALL)
                                                .text_color(theme.text_muted)
                                                .truncate()
                                                .child(sub)
                                        })),
                                ),
                        )
                        .children(actions),
                )
                .children(if children.is_empty() {
                    None
                } else {
                    Some(div().flex().flex_col().gap(px(6.)).children(children))
                })
                .into_any_element()
        }
        "Surface" => {
            let pad = space_px(found.number("padding"), 12.0);
            let gap = space_px(found.number("gap"), 8.0);
            let children = render_children(view, found, window, cx);
            div()
                .flex()
                .flex_col()
                .size_full()
                .min_w_0()
                .min_h_0()
                .bg(theme.surface)
                .p(px(pad))
                .gap(px(gap))
                .children(children)
                .into_any_element()
        }
        "Row" => {
            let gap = space_px(found.number("gap"), 8.0);
            let pad = space_px(found.number("padding"), 0.0);
            let wrap = found.flag("wrap");
            let children = render_children(view, found, window, cx);
            let mut row = div().flex().flex_row().gap(px(gap)).p(px(pad)).min_w_0();
            row = match found.text("align") {
                Some("start") => row.items_start(),
                Some("end") => row.items_end(),
                Some("stretch") => row.items_stretch(),
                _ => row.items_center(),
            };
            row = match found.text("justify") {
                Some("between") => row.justify_between(),
                Some("end") => row.justify_end(),
                Some("center") => row.justify_center(),
                _ => row.justify_start(),
            };
            if wrap {
                row = row.flex_wrap();
            }
            if found.flag("fill") {
                row = row.w_full();
            }
            row.children(children).into_any_element()
        }
        "Column" => {
            let gap = space_px(found.number("gap"), 8.0);
            let pad = space_px(found.number("padding"), 0.0);
            let children = render_children(view, found, window, cx);
            let mut col = div().flex().flex_col().gap(px(gap)).p(px(pad)).min_w_0();
            col = match found.text("align") {
                Some("center") => col.items_center(),
                Some("end") => col.items_end(),
                Some("stretch") => col.items_stretch(),
                _ => col.items_start(),
            };
            if found.flag("fill") {
                col = col.size_full();
            }
            col.children(children).into_any_element()
        }
        "Split" => {
            let ratio = view
                .split_ratio
                .get(&id)
                .copied()
                .or_else(|| found.number("ratio").map(|r| r as f32))
                .unwrap_or(0.45)
                .clamp(0.15, 0.85);
            let left = slot(view, found, "left", window, cx)
                .or_else(|| found.children.first().map(|c| node(view, *c, window, cx)));
            let right = slot(view, found, "right", window, cx)
                .or_else(|| found.children.get(1).map(|c| node(view, *c, window, cx)));
            div()
                .flex()
                .flex_row()
                .size_full()
                .min_w_0()
                .min_h_0()
                .children(left.map(|el| {
                    div()
                        .w(relative(ratio))
                        .h_full()
                        .min_w_0()
                        .min_h_0()
                        .border_r_1()
                        .border_color(theme.hairline())
                        .child(el)
                }))
                .children(right.map(|el| div().flex_1().h_full().min_w_0().min_h_0().child(el)))
                .into_any_element()
        }
        "Section" => {
            let title = found.text("title").map(clean_text);
            let subtitle = found.text("subtitle").map(clean_text);
            let collapsible = found.flag("collapsible");
            let is_collapsed = collapsible
                && (view.collapsed.contains(&id)
                    || (!view.collapsed.contains(&id)
                        && found.flag("defaultCollapsed")
                        && !view.open.contains(&id)));
            let actions = slot(view, found, "actions", window, cx);
            let children = if is_collapsed {
                Vec::new()
            } else {
                render_children(view, found, window, cx)
            };
            let header = title.map(|title| {
                let chevron = collapsible.then(|| {
                    icon_svg(
                        if is_collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        theme::ICON_XSMALL,
                        theme.text_muted,
                    )
                });
                let mut h = div()
                    .id(("plugin-section", id))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .py(px(4.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .children(chevron)
                            .child(
                                div()
                                    .text_size(theme::TEXT_SMALL)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(title),
                            )
                            .children(subtitle.map(|sub| {
                                div()
                                    .text_size(theme::TEXT_SMALL)
                                    .text_color(theme.text_muted)
                                    .child(sub)
                            })),
                    )
                    .children(actions);
                if collapsible {
                    h = h.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, _, cx| {
                            if view.collapsed.contains(&id) {
                                view.collapsed.remove(&id);
                                view.open.insert(id);
                            } else {
                                view.collapsed.insert(id);
                                view.open.remove(&id);
                            }
                            cx.notify();
                        }),
                    );
                }
                h
            });
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(6.))
                .children(header)
                .children(children)
                .into_any_element()
        }
        "Tabs" => {
            let tabs = found
                .props
                .get("tabs")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let prop_value = found.text("value").map(str::to_string);
            let active_id = if let Some(seen) = view.tab_seen.get(&id) {
                if *seen != prop_value {
                    view.tab_choice.remove(&id);
                    view.tab_seen.remove(&id);
                    prop_value.clone()
                } else {
                    view.tab_choice.get(&id).cloned().or(prop_value.clone())
                }
            } else {
                prop_value.clone()
            }
            .or_else(|| found.text("defaultValue").map(str::to_string))
            .or_else(|| {
                tabs.first()
                    .and_then(|t| t.get("id").and_then(|v| v.as_str()).map(str::to_string))
            });
            let cb = found.callback("onChange");
            let tab_bar = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(theme.hairline())
                .children(tabs.iter().enumerate().filter_map(|(idx, item)| {
                    let tab_id = item.get("id")?.as_str()?.to_string();
                    let label = clean_text(
                        item.get("label")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&tab_id),
                    );
                    let badge = item.get("badge").and_then(|v| v.as_str()).map(clean_text);
                    let is_active = active_id.as_deref() == Some(tab_id.as_str());
                    let tab_id_click = tab_id.clone();
                    let prop_for_click = prop_value.clone();
                    Some(
                        div()
                            .id(("plugin-tab", id * 1000 + idx as u64))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(theme::RADIUS_MD)
                            .cursor_pointer()
                            .bg(if is_active {
                                theme.control_active()
                            } else {
                                gpui::transparent_black()
                            })
                            .text_size(theme::TEXT_SMALL)
                            .font_weight(if is_active {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if is_active {
                                theme.text
                            } else {
                                theme.text_muted
                            })
                            .hover(|s| s.bg(theme.control_hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |view, _, _, cx| {
                                    view.tab_choice.insert(id, tab_id_click.clone());
                                    view.tab_seen.insert(id, prop_for_click.clone());
                                    if let Some(cb) = cb {
                                        view.event(
                                            cb,
                                            vec![serde_json::Value::String(tab_id_click.clone())],
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(label)
                            .children(badge.map(|b| {
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(theme::RADIUS_SM)
                                    .bg(theme.badge_fill())
                                    .text_size(px(11.))
                                    .text_color(theme.text_muted)
                                    .child(b)
                            })),
                    )
                }));
            let children = render_children(view, found, window, cx);
            div()
                .flex()
                .flex_col()
                .size_full()
                .min_w_0()
                .min_h_0()
                .child(tab_bar)
                .child(div().flex_1().min_h_0().min_w_0().children(children))
                .into_any_element()
        }
        "Scroll" => {
            let handle = view.scrolls.entry(id).or_default().clone();
            let children = render_children(view, found, window, cx);
            let mut scroller = div()
                .id(("plugin-scroll", id))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .children(children);
            if let Some(max_h) = found.number("maxHeight") {
                scroller = scroller.max_h(px(max_h as f32));
            }
            scroller.into_any_element()
        }
        "Card" => {
            let pad = space_px(found.number("padding"), 12.0);
            let gap = space_px(found.number("gap"), 6.0);
            let interactive = found.flag("interactive") || found.callback("onClick").is_some();
            let children = render_children(view, found, window, cx);
            let mut card = div()
                .id(("plugin-card", id))
                .flex()
                .flex_col()
                .w_full()
                .p(px(pad))
                .gap(px(gap))
                .rounded(theme::RADIUS_LG)
                .bg(theme.card_surface())
                .border_1()
                .border_color(theme.hairline())
                .children(children);
            if interactive {
                card = card.cursor_pointer().hover(|s| s.bg(theme.control_hover()));
                if let Some(cb) = found.callback("onClick") {
                    card = card.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, _, cx| {
                            view.event(cb, Vec::new(), cx);
                        }),
                    );
                }
            }
            card.into_any_element()
        }
        "Divider" => {
            if found.flag("vertical") {
                div()
                    .w(px(1.))
                    .h_full()
                    .flex_none()
                    .bg(theme.hairline())
                    .into_any_element()
            } else if let Some(label) = found.text("label").map(clean_text) {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .child(div().flex_1().h(px(1.)).bg(theme.hairline()))
                    .child(
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme.text_muted)
                            .child(label),
                    )
                    .child(div().flex_1().h(px(1.)).bg(theme.hairline()))
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .h(px(1.))
                    .flex_none()
                    .bg(theme.hairline())
                    .into_any_element()
            }
        }
        "Spacer" => {
            if found.flag("flex") || found.number("size").is_none() {
                div().flex_1().into_any_element()
            } else {
                let sz = space_px(found.number("size"), 8.0);
                div().size(px(sz)).flex_none().into_any_element()
            }
        }
        _ => return None,
    };
    let _ = emit_cb;
    let _ = tone_color;
    Some(el)
}

fn render_children(
    view: &mut PluginView,
    found: &Node,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> Vec<AnyElement> {
    found
        .children
        .iter()
        .map(|child| node(view, *child, window, cx))
        .collect()
}
