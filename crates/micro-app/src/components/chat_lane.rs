use gpui::{div, prelude::*, px, Div, Pixels};

/// The heading, transcript and composer share one column inside the visible chat pane.
#[derive(Clone, Copy, PartialEq)]
pub struct ChatLane {
    pub compact: bool,
    pub width: Pixels,
    pub gutter: Pixels,
    /// Distance from the canvas's right edge to the last usable chat pixel.
    details_inset: Pixels,
}

impl ChatLane {
    pub const DETAILS_CLEARANCE: Pixels = px(32.);

    pub fn for_width(width: Pixels) -> Self {
        let gutter = (px(8.) + (width - px(560.)) / 12.).clamp(px(8.), px(48.));
        Self {
            compact: width < px(640.),
            width,
            gutter,
            details_inset: px(0.),
        }
    }

    pub fn with_details(mut self, inset: Pixels) -> Self {
        self.details_inset = inset;
        self
    }

    pub fn details_inset(self) -> Pixels {
        self.details_inset
    }

    pub fn content_width(self, maximum: Pixels) -> Pixels {
        let centered = maximum.min(self.width - self.gutter * 2.);
        centered
            .min(self.width - self.details_inset - self.gutter)
            .max(px(0.))
    }

    pub fn inset_end(self, maximum: Pixels) -> Pixels {
        if self.details_inset == px(0.) {
            return px(0.);
        }
        let width = self.content_width(maximum);
        let right = self.width - self.details_inset;
        let left = ((self.width - width) / 2.)
            .min(right - width)
            .max(self.gutter);
        (self.width - left * 2. - width).max(px(0.))
    }

    pub fn frame(self, maximum: Pixels) -> Div {
        div()
            .flex()
            .w_full()
            .min_w_0()
            .justify_center()
            .pl(self.gutter)
            .pr(self.gutter + self.inset_end(maximum))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_gutter_tracks_available_space_without_a_jump_at_toolbar_breakpoint() {
        for (width, gutter) in [
            (320., 8.),
            (560., 8.),
            (680., 18.),
            (800., 28.),
            (1040., 48.),
            (1600., 48.),
        ] {
            assert_eq!(ChatLane::for_width(px(width)).gutter, px(gutter));
        }
        let narrow = ChatLane::for_width(px(639.));
        let wide = ChatLane::for_width(px(640.));
        assert!(narrow.compact && !wide.compact);
        assert!(wide.gutter - narrow.gutter < px(1.));
    }
}
