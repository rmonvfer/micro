//! Feedback components (EmptyState, Alert, Skeleton, Spinner) for plugin views.

use super::{clean_text, icon_svg, slot, tone_color, tone_surface};
use crate::components;
use crate::plugin::tree::Node;
use crate::plugin::view::PluginView;
use crate::theme::{self, ActiveThemeExt};
use gpui::{div, prelude::*, px, AnyElement, Context, IntoElement, Window};

pub(super) fn render(
    view: &mut PluginView,
    id: u64,
    found: &Node,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let el = match found.kind.as_str() {
        "EmptyState" => {
            let title = clean_text(found.text("title").unwrap_or("Nothing here"));
            let desc = found
                .text("description")
                .or_else(|| found.text("subtitle"))
                .map(clean_text);
            let icon = found
                .text("icon")
                .map(|name| icon_svg(name, px(28.), theme.text_muted));
            let action = slot(view, found, "action", window, cx);
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .size_full()
                .p(px(24.))
                .gap(px(8.))
                .children(icon)
                .child(
                    div()
                        .text_size(theme::TEXT_DEFAULT)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(title),
                )
                .children(desc.map(|d| {
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text_muted)
                        .max_w(px(360.))
                        .child(d)
                }))
                .children(action)
                .into_any_element()
        }
        "Alert" => {
            let tone = found.text("tone").or(Some("info"));
            let fg = tone_color(tone, &theme);
            let bg = tone_surface(tone, &theme);
            let title = found.text("title").map(clean_text);
            let desc = found
                .text("description")
                .or_else(|| found.text("text"))
                .map(clean_text);
            let action = slot(view, found, "action", window, cx);
            let icon_name = match tone {
                Some("success") => "check-circle",
                Some("warning") => "alert-triangle",
                Some("danger") => "alert-circle",
                _ => "info",
            };
            div()
                .flex()
                .flex_row()
                .items_start()
                .justify_between()
                .w_full()
                .p(px(12.))
                .gap(px(10.))
                .rounded(theme::RADIUS_MD)
                .bg(bg)
                .border_1()
                .border_color(fg.opacity(0.25))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(8.))
                        .min_w_0()
                        .child(icon_svg(icon_name, theme::ICON_SMALL, fg))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .min_w_0()
                                .children(title.map(|t| {
                                    div()
                                        .text_size(theme::TEXT_SMALL)
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(t)
                                }))
                                .children(desc.map(|d| {
                                    div()
                                        .text_size(theme::TEXT_SMALL)
                                        .text_color(theme.text)
                                        .child(d)
                                })),
                        ),
                )
                .children(action)
                .into_any_element()
        }
        "Skeleton" => {
            let width = found.number("width").map(|w| px(w as f32));
            let height = px(found.number("height").unwrap_or(16.0) as f32);
            let mut sk = div()
                .h(height)
                .rounded(if found.flag("rounded") {
                    px(999.)
                } else {
                    theme::RADIUS_SM
                })
                .bg(theme.badge_fill());
            sk = match width {
                Some(w) => sk.w(w),
                None => sk.w_full(),
            };
            sk.into_any_element()
        }
        "Spinner" => {
            let size = match found.text("size") {
                Some("lg") => px(20.),
                Some("md") => px(16.),
                _ => theme::ICON_SMALL,
            };
            let color = tone_color(found.text("tone"), &theme);
            let label = found.text("label").map(clean_text);
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(components::spinner(("plugin-spin", id), size, color))
                .children(label.map(|l| {
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text_muted)
                        .child(l)
                }))
                .into_any_element()
        }
        _ => return None,
    };
    Some(el)
}
