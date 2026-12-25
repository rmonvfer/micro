//! OAuth device-code and browser link presentation for provider sign-in flows.

use gpui::{div, prelude::*, App, ClipboardItem, Div, ElementId, Window};

use crate::components::{button, icon_button, tooltip};
use crate::theme::{self, sizes::RADIUS_SM, DynamicSpacing, Theme};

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
        .gap(theme.spacing(DynamicSpacing::Base06))
        .child(
            div()
                .px(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base04))
                .rounded(RADIUS_SM)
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
        .gap(theme.spacing(DynamicSpacing::Base06))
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
