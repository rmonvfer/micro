//! Content display components for plugin views.

use super::{clean_text, icon_svg, tone_color, tone_surface};
use crate::markdown::{Markdown, MarkdownStyle};
use crate::plugin::tree::Node;
use crate::plugin::view::PluginView;
use crate::theme::{self, ActiveThemeExt};
use gpui::{div, prelude::*, px, AnyElement, Context, IntoElement, Window};

pub(super) fn render(
    _view: &mut PluginView,
    id: u64,
    found: &Node,
    _window: &mut Window,
    cx: &mut Context<PluginView>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let el = match found.kind.as_str() {
        "Text" => {
            let text = clean_text(found.text("text").unwrap_or_default());
            let size = match found.text("size") {
                Some("xs") => px(11.),
                Some("sm") => theme::TEXT_SMALL,
                Some("lg") => px(16.),
                _ => theme::TEXT_DEFAULT,
            };
            let color = tone_color(found.text("tone"), &theme);
            let mut el = div().text_size(size).text_color(color).min_w_0();
            if found.flag("mono") {
                el = el.font_family(theme::FONT_FAMILY);
            }
            if found.text("weight") == Some("semibold") || found.flag("bold") {
                el = el.font_weight(gpui::FontWeight::SEMIBOLD);
            } else if found.text("weight") == Some("medium") {
                el = el.font_weight(gpui::FontWeight::MEDIUM);
            }
            if found.flag("truncate") {
                el = el.truncate();
            }
            el.child(text).into_any_element()
        }
        "Badge" => {
            let label = clean_text(
                found
                    .text("label")
                    .or_else(|| found.text("text"))
                    .unwrap_or_default(),
            );
            let fg = tone_color(found.text("tone"), &theme);
            let bg = tone_surface(found.text("tone"), &theme);
            let icon = found
                .text("icon")
                .map(|name| icon_svg(name, theme::ICON_XSMALL, fg));
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .py(px(2.))
                .rounded(theme::RADIUS_SM)
                .bg(bg)
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(fg)
                .children(icon)
                .child(label)
                .into_any_element()
        }
        "Icon" => {
            let name = found.text("name").unwrap_or("puzzle");
            let size = match found.text("size") {
                Some("xs") => theme::ICON_XSMALL,
                Some("lg") => px(20.),
                Some("md") => px(16.),
                _ => theme::ICON_SMALL,
            };
            let color = tone_color(found.text("tone"), &theme);
            icon_svg(name, size, color).into_any_element()
        }
        "Avatar" => {
            let name = clean_text(
                found
                    .text("name")
                    .or_else(|| found.text("label"))
                    .unwrap_or("?"),
            );
            let initials: String = name
                .split_whitespace()
                .filter_map(|w| w.chars().next())
                .take(2)
                .collect::<String>()
                .to_uppercase();
            let size = found.number("size").unwrap_or(24.0) as f32;
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(size))
                .rounded_full()
                .bg(theme.badge_fill())
                .text_size(px((size * 0.45).max(10.0)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(if initials.is_empty() {
                    "?".into()
                } else {
                    initials
                })
                .into_any_element()
        }
        "Markdown" => {
            let source = clean_text(
                found
                    .text("text")
                    .or_else(|| found.text("content"))
                    .unwrap_or_default(),
            );
            let md = Markdown::new(&source);
            md.render_with_matches(
                ("plugin-md", id),
                &theme,
                &MarkdownStyle::default(),
                &|_| Default::default(),
            )
        }
        "CodeBlock" => {
            let code = clean_text(
                found
                    .text("code")
                    .or_else(|| found.text("text"))
                    .unwrap_or_default(),
            );
            let lang = found.text("language").map(clean_text);
            div()
                .flex()
                .flex_col()
                .w_full()
                .rounded(theme::RADIUS_MD)
                .bg(theme.card_surface())
                .border_1()
                .border_color(theme.hairline())
                .overflow_hidden()
                .children(lang.map(|l| {
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(theme.hairline())
                        .text_size(px(11.))
                        .text_color(theme.text_muted)
                        .child(l)
                }))
                .child(
                    div()
                        .p(px(10.))
                        .font_family(theme::FONT_FAMILY)
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text)
                        .child(code),
                )
                .into_any_element()
        }
        "DiffSnippet" => {
            let diff = clean_text(
                found
                    .text("diff")
                    .or_else(|| found.text("text"))
                    .unwrap_or_default(),
            );
            let filename = found.text("filename").map(clean_text);
            let lines = diff.lines().map(|line| {
                let (bg, fg) = if line.starts_with('+') && !line.starts_with("+++") {
                    (
                        theme.surface.blend(theme.success().opacity(0.12)),
                        theme.success(),
                    )
                } else if line.starts_with('-') && !line.starts_with("---") {
                    (theme.error_surface(), theme.error_foreground())
                } else {
                    (gpui::transparent_black(), theme.text)
                };
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(1.))
                    .bg(bg)
                    .font_family(theme::FONT_FAMILY)
                    .text_size(theme::TEXT_SMALL)
                    .text_color(fg)
                    .child(line.to_string())
            });
            div()
                .flex()
                .flex_col()
                .w_full()
                .rounded(theme::RADIUS_MD)
                .bg(theme.card_surface())
                .border_1()
                .border_color(theme.hairline())
                .overflow_hidden()
                .children(filename.map(|f| {
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(theme.hairline())
                        .font_family(theme::FONT_FAMILY)
                        .text_size(px(11.))
                        .text_color(theme.text_muted)
                        .child(f)
                }))
                .children(lines)
                .into_any_element()
        }
        _ => return None,
    };
    Some(el)
}
