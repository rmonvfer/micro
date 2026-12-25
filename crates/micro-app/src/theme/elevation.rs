use gpui::{div, hsla, px, BoxShadow, Div, Styled};

use super::{sizes::RADIUS_LG, Appearance, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevation {
    ElevatedSurface,
    ModalSurface,
}

impl Elevation {
    pub fn shadow(self, theme: &Theme) -> Vec<BoxShadow> {
        let light = theme.appearance == Appearance::Light;
        let layer = |y, blur, alpha| {
            BoxShadow::new(px(0.), px(y), hsla(0., 0., 0., alpha)).blur_radius(px(blur))
        };
        match self {
            Self::ElevatedSurface => vec![
                layer(2., 3., 0.12),
                layer(1., 0., if light { 0.03 } else { 0.06 }),
            ],
            Self::ModalSurface => vec![
                layer(2., 3., if light { 0.06 } else { 0.12 }),
                layer(3., 6., if light { 0.06 } else { 0.08 }),
                layer(6., 12., 0.04),
                layer(1., 0., if light { 0.04 } else { 0.12 }),
            ],
        }
    }
}

pub fn elevated(level: Elevation, theme: &Theme) -> Div {
    div()
        .bg(theme.elevated_surface)
        .rounded(RADIUS_LG)
        .border_1()
        .border_color(theme.border_variant)
        .shadow(level.shadow(theme))
}
