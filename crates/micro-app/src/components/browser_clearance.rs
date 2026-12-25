use std::panic::Location;

use gpui::{
    point, px, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Point, Size, Window,
};

pub(crate) struct BrowserClearance {
    pub(super) content: AnyElement,
    pub(super) tooltip: bool,
}

impl BrowserClearance {
    pub(crate) fn popover(content: AnyElement) -> Self {
        Self {
            content,
            tooltip: false,
        }
    }
}

/// Move the measured overlay before its hitboxes are registered. WebKit is a
/// native subview, so increasing the GPUI paint priority cannot cover it.
impl Element for BrowserClearance {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.content.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut offset = Point::default();
        if let Some((view, page)) = crate::native_view::visible_browser(window)
            && bounds.intersects(&page.dilate(px(6.)))
        {
            // Menus must stay still as the pointer enters them.
            let pointer = self.tooltip.then(|| window.mouse_position());
            if let Some(origin) = placement(bounds, page, window.viewport_size(), pointer) {
                offset = origin - bounds.origin;
            } else if bounds.intersects(&page) {
                // A narrow split can leave no space on any side. The browser
                // canvas mounts the same view again on the next frame.
                crate::native_view::hide_native_view(&view);
            }
        }
        window.with_element_offset(offset, |window| self.content.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content.paint(window, cx);
    }
}

fn placement(
    card: Bounds<Pixels>,
    page: Bounds<Pixels>,
    viewport: Size<Pixels>,
    pointer: Option<Point<Pixels>>,
) -> Option<Point<Pixels>> {
    let gap = px(6.);
    let page = page.dilate(gap);
    if !card.intersects(&page) {
        return None;
    }
    let above = page.top() - card.size.height;
    let left = page.left() - card.size.width;
    let sides = [
        point(left, card.top()),
        point(page.right(), card.top()),
        point(card.left(), page.bottom()),
        point(card.left(), above),
    ];
    let around_pointer = pointer.map(|p| {
        [
            point(card.left(), above.min(p.y - gap - card.size.height)),
            point(p.x - gap - card.size.width, above),
            point(p.x + gap, above),
        ]
    });
    sides
        .into_iter()
        .chain(around_pointer.into_iter().flatten())
        .filter(|origin| {
            let rect = Bounds::new(*origin, card.size);
            rect.left() >= px(0.)
                && rect.top() >= px(0.)
                && rect.right() <= viewport.width
                && rect.bottom() <= viewport.height
        })
        .min_by_key(|origin| {
            let rect = Bounds::new(*origin, card.size);
            let delta = *origin - card.origin;
            (
                pointer.is_some_and(|p| rect.contains(&p)),
                delta.x.abs() + delta.y.abs(),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn oversized_popovers_require_the_browser_to_yield() {
        let viewport = size(px(620.), px(480.));
        let page = Bounds::new(point(px(260.), px(68.)), size(px(360.), px(412.)));
        let card = Bounds::new(point(px(10.), px(90.)), size(px(310.), px(280.)));
        assert_eq!(placement(card, page, viewport, None), None);
    }

    #[test]
    fn toolbar_labels_and_chat_popovers_clear_webkit() {
        let viewport = size(px(1200.), px(800.));
        let page = Bounds::new(point(px(700.), px(68.)), size(px(500.), px(732.)));
        for (origin, dimensions, pointer) in [
            ((1030., 58.), (155., 28.), (1026., 52.)),
            ((630., 30.), (280., 52.), (620., 18.)),
            ((510., 330.), (310., 380.), (561., 718.)),
        ] {
            let card = Bounds::new(
                point(px(origin.0), px(origin.1)),
                size(px(dimensions.0), px(dimensions.1)),
            );
            let pointer = point(px(pointer.0), px(pointer.1));
            let origin = placement(card, page, viewport, Some(pointer)).unwrap();
            let placed = Bounds::new(origin, card.size);
            assert!(!placed.intersects(&page));
            assert!(!placed.contains(&pointer));
            assert!(placement(placed, page, viewport, Some(pointer)).is_none());
        }
    }
}
