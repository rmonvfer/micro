use gpui::{rems, App, Pixels, Rems};

use crate::settings::{SettingsStore, UiDensity};

/// Spacing at default density and a 16px rem, scaled by the window's UI font size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynamicSpacing {
    Base00,
    Base01,
    Base02,
    Base03,
    Base04,
    Base06,
    Base08,
    Base12,
    Base16,
    Base20,
    Base24,
    Base32,
    Base40,
    Base48,
}

impl DynamicSpacing {
    pub fn for_density(self, density: UiDensity) -> Rems {
        let (compact, default, comfortable) = match self {
            Self::Base00 => (0., 0., 0.),
            Self::Base01 => (1., 1., 2.),
            Self::Base02 => (1., 2., 4.),
            Self::Base03 => (2., 3., 4.),
            Self::Base04 => (2., 4., 6.),
            Self::Base06 => (3., 6., 8.),
            Self::Base08 => (4., 8., 10.),
            Self::Base12 => (10., 12., 14.),
            Self::Base16 => (14., 16., 18.),
            Self::Base20 => (18., 20., 22.),
            Self::Base24 => (20., 24., 28.),
            Self::Base32 => (28., 32., 36.),
            Self::Base40 => (36., 40., 44.),
            Self::Base48 => (44., 48., 52.),
        };
        let value = match density {
            UiDensity::Compact => compact,
            UiDensity::Default => default,
            UiDensity::Comfortable => comfortable,
        };
        rems(value / 16.)
    }

    pub fn rems(self, cx: &App) -> Rems {
        self.for_density(SettingsStore::ui_density(cx))
    }

    pub fn px(self, cx: &App) -> Pixels {
        self.rems(cx).to_pixels(SettingsStore::ui_rem_size(cx))
    }
}
