use gpui::{anchored, div, point, prelude::*, px, Anchor, Pixels, Point};

use crate::theme::{POPUP_MARGINS, TITLEBAR_HEIGHT};

/// Place the popup in the window's content area. GPUI snaps an anchored element
/// only after its layout bounds cross the window edge. A transparent top inset
/// reserves the title bar in those bounds without shifting the visible trigger.
pub(crate) fn window_popover(
    anchor: Anchor,
    position: Option<Point<Pixels>>,
    gap: Pixels,
    content: impl IntoElement,
) -> impl IntoElement {
    let offset = match anchor {
        Anchor::TopLeft | Anchor::TopRight => gap - TITLEBAR_HEIGHT,
        _ => gap,
    };
    let popup = anchored().anchor(anchor).offset(point(px(0.), offset));
    let popup = match position {
        Some(position) => popup.position(position),
        None => popup,
    };
    popup
        .snap_to_window_with_margin(POPUP_MARGINS)
        .child(div().pt(TITLEBAR_HEIGHT).child(content))
}
