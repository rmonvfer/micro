use gpui::{div, prelude::*, Div, Hsla};

use crate::theme::{sizes::INDICATOR_SIZE, Theme};

pub struct Divider {
    vertical: bool,
    muted: bool,
}

impl Divider {
    pub fn horizontal() -> Self {
        Self {
            vertical: false,
            muted: false,
        }
    }

    pub fn vertical() -> Self {
        Self {
            vertical: true,
            muted: false,
        }
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    pub fn render(self, theme: &Theme) -> Div {
        div()
            .flex_none()
            .when(self.vertical, |line| line.w_px().h_full())
            .when(!self.vertical, |line| line.h_px().w_full())
            .bg(if self.muted {
                theme.border_variant
            } else {
                theme.border
            })
    }
}

/// A small circular status marker.
pub struct Indicator(Hsla);

impl Indicator {
    pub fn new(color: Hsla) -> Self {
        Self(color)
    }

    pub fn render(self) -> Div {
        div()
            .flex_none()
            .size(INDICATOR_SIZE)
            .rounded_full()
            .bg(self.0)
    }
}
