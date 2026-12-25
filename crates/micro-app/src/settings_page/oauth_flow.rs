//! Shared OAuth device-code and browser link presentation for provider and plugin sign-in flows.

use gpui::{div, prelude::*, px, App, ClipboardItem, Div, ElementId, Window};

use crate::components::{button, icon_button, outline_button, spinner, tooltip};
use crate::theme::{self, Theme};

/// Validate that `url` is a trusted web address and open it in the default browser.
pub(super) fn open_trusted_url(url: &str) -> Result<(), &'static str> {
    match micro_auth::oauth::trusted_url(url, false) {
        Some(trusted) if micro_auth::oauth::open_browser(&trusted) => Ok(()),
        Some(_) => {
            Err("Could not open the sign-in page. Copy the link and open it in your browser.")
        }
        None => Err("This sign-in link is not a secure web address."),
    }
}

/// Monospace device-code chip with a copy-to-clipboard button.
pub(super) fn device_code_chip(copy_id: impl Into<ElementId>, code: String, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .px(px(8.))
                .py(px(4.))
                .rounded(theme::RADIUS_SM)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.badge_fill())
                .font_family(theme::FONT_FAMILY)
                .child(code.clone()),
        )
        .child(
            icon_button(copy_id, "copy", theme)
                .aria_label("Copy sign-in code")
                .tooltip(tooltip("Copy sign-in code"))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()))
                }),
        )
}

/// Open-browser + copy-link controls for OAuth browser and device sign-in steps.
pub(super) fn oauth_link_controls(
    open_id: impl Into<ElementId>,
    copy_id: impl Into<ElementId>,
    url: &str,
    theme: &Theme,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let copy = url.to_owned();
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            button(open_id, None, "Open browser", theme)
                .on_click(move |_, window, cx| on_open(window, cx)),
        )
        .child(
            icon_button(copy_id, "copy", theme)
                .aria_label("Copy sign-in link")
                .tooltip(tooltip("Copy sign-in link"))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                }),
        )
}

/// Compact inline OAuth device-code banner used by plugin account connections.
pub(super) fn inline_device_flow_banner(
    user_code: String,
    verification_uri: String,
    open_label: &'static str,
    theme: &Theme,
) -> Div {
    let code_copy = user_code.clone();
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .rounded(theme::RADIUS_MD)
        .bg(theme.card_surface())
        .border_1()
        .border_color(theme.hairline())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(spinner(
                    "device-auth-spin",
                    theme::ICON_XSMALL,
                    theme.text_muted,
                ))
                .child(
                    div()
                        .font_family(theme::FONT_FAMILY)
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(user_code),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text_muted)
                        .child("Copied to clipboard"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(
                    outline_button("plugin-copy-device-code", theme)
                        .child("Copy")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(code_copy.clone()));
                        }),
                )
                .child(
                    outline_button("plugin-open-device-url", theme)
                        .child(open_label)
                        .on_click(move |_, _, cx| {
                            if let Err(msg) = open_trusted_url(&verification_uri) {
                                crate::toast::error("Could not open sign-in page", msg, cx);
                            }
                        }),
                ),
        )
}
