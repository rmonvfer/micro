use gpui::{point, px, rems, Pixels, Point, Rems, Window};

use crate::settings::UiDensity;

use super::{DynamicSpacing, Theme};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelSize {
    Large,
    #[default]
    Default,
    ToolCall,
    Small,
    XSmall,
}

impl LabelSize {
    pub fn rems(self) -> Rems {
        rems(
            match self {
                Self::Large => 16.,
                Self::Default => 14.,
                Self::ToolCall => 13.,
                Self::Small => 12.,
                Self::XSmall => 10.,
            } / 16.,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconSize {
    Indicator,
    XSmall,
    Small,
    #[default]
    Medium,
    Large,
}

impl IconSize {
    pub fn rems(self) -> Rems {
        rems(
            match self {
                Self::Indicator => 10.,
                Self::XSmall => 12.,
                Self::Small => 14.,
                Self::Medium => 16.,
                Self::Large => 24.,
            } / 16.,
        )
    }

    pub fn px(self, theme: &Theme) -> Pixels {
        self.rems().to_pixels(theme.ui_rem_size)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Large,
    Medium,
    #[default]
    Default,
    Compact,
    None,
}

impl ButtonSize {
    pub fn rems(self) -> Rems {
        rems(
            match self {
                Self::Large => 32.,
                Self::Medium => 28.,
                Self::Default => 22.,
                Self::Compact => 18.,
                Self::None => 16.,
            } / 16.,
        )
    }
}

pub const RADIUS_XS: Rems = rems(0.125);
pub const RADIUS_SM: Rems = rems(0.25);
pub const RADIUS_MD: Rems = rems(0.375);
pub const RADIUS_LG: Rems = rems(0.5);

/// Primary text in conversation messages and the message input.
pub const CHAT_TEXT_SIZE: Rems = rems(1.);
pub const TITLE_BAR_MIN_HEIGHT: Pixels = px(34.);
pub const TAB_BAR_HEIGHT: DynamicSpacing = DynamicSpacing::Base32;
pub const PANEL_HEADER_HEIGHT: DynamicSpacing = DynamicSpacing::Base32;
pub const LIST_INDENT: Rems = rems(12. / 16.);
pub const LIST_ROW_HEIGHT: Rems = rems(24. / 16.);
pub const LIST_SUBHEADER_HEIGHT: Rems = rems(20. / 16.);
pub const INDICATOR_SIZE: Rems = rems(6. / 16.);
pub const MENU_MIN_WIDTH: Rems = rems(200. / 16.);
pub const TOOLTIP_MAX_WIDTH: Rems = rems(288. / 16.);
pub const PICKER_WIDTH: Rems = rems(34.);
pub const PICKER_MAX_HEIGHT: Rems = rems(24.);
pub const PICKER_QUERY_HEIGHT: Rems = rems(36. / 16.);
pub const PICKER_TOP_INSET: Rems = rems(5.);
pub const PICKER_EFFORT_WIDTH: Rems = rems(12.);

impl Theme {
    pub fn panel_toolbar_height(&self) -> Rems {
        let height = match self.ui_density {
            UiDensity::Compact => 32.,
            UiDensity::Default => 34.,
            UiDensity::Comfortable => 36.,
        };
        rems(height / 16.)
    }
}

pub fn title_bar_height(window: &Window) -> Pixels {
    title_bar_height_at_rem(window.rem_size())
}

pub fn title_bar_height_at_rem(rem_size: Pixels) -> Pixels {
    (1.75 * rem_size).max(TITLE_BAR_MIN_HEIGHT)
}

pub fn traffic_light_position(rem_size: Pixels) -> Point<Pixels> {
    point(px(12.), (title_bar_height_at_rem(rem_size) - px(12.)) / 2.)
}
