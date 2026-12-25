use gpui::{anchored, div, point, prelude::*, px, Anchor, AnyElement, App, Pixels, Point, Window};

use crate::theme::{title_bar_height, POPUP_MARGINS};

/// Place the popup in the window's content area. GPUI snaps an anchored element
/// only after its layout bounds cross the window edge. A transparent top inset
/// reserves the title bar in those bounds without shifting the visible trigger.
pub(crate) fn window_popover(
    anchor: Anchor,
    position: Option<Point<Pixels>>,
    gap: Pixels,
    content: impl IntoElement,
) -> impl IntoElement {
    WindowPopover {
        anchor,
        position,
        gap,
        content: content.into_any_element(),
    }
}

#[derive(IntoElement)]
struct WindowPopover {
    anchor: Anchor,
    position: Option<Point<Pixels>>,
    gap: Pixels,
    content: AnyElement,
}

impl RenderOnce for WindowPopover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let title_bar_height = title_bar_height(window);
        let offset = match self.anchor {
            Anchor::TopLeft | Anchor::TopRight => self.gap - title_bar_height,
            _ => self.gap,
        };
        let popup = anchored().anchor(self.anchor).offset(point(px(0.), offset));
        let popup = match self.position {
            Some(position) => popup.position(position),
            None => popup,
        };
        popup
            .snap_to_window_with_margin(POPUP_MARGINS)
            .child(super::reveal(
                "popover-appearance",
                div()
                    .pt(title_bar_height)
                    .child(super::BrowserClearance::popover(self.content)),
                cx,
            ))
    }
}
