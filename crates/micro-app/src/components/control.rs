use gpui::{
    div, ease_in_out, point, prelude::*, px, Animation, AnimationExt, AnyElement, BoxShadow, Div,
    ElementId, Hsla, Length, Role, SharedString, Stateful, Toggled,
};
use std::time::Duration;

use super::{icon, Button, IconButton};
use crate::theme::{
    sizes::{RADIUS_SM, RADIUS_XS},
    ButtonSize, DynamicSpacing, IconSize, Theme,
};

pub(crate) fn focus_ring(color: gpui::Hsla, width: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(width),
        inset: true,
    }]
}

pub(crate) fn tonal_control_colors(theme: &Theme) -> (Hsla, Hsla, Hsla, Hsla) {
    (
        theme.control_fill(),
        theme.control_hover(),
        theme.control_active(),
        theme.control_border(),
    )
}

/// A bordered action or select trigger with keyboard focus and pressed states.
pub fn outline_button(id: impl Into<ElementId>, theme: &Theme) -> Stateful<Div> {
    Button::outline_frame(id, theme)
}

/// An icon control that retains its geometry when selected or focused.
pub fn toolbar_button(
    id: impl Into<ElementId>,
    name: &'static str,
    size: impl Into<Length>,
    glyph: impl Into<Length>,
    pressed: Option<bool>,
    theme: &Theme,
) -> Stateful<Div> {
    IconButton::new(id, name)
        .fixed(size.into(), glyph.into(), pressed)
        .render(theme)
}

pub fn input_frame(focused: bool, theme: &Theme) -> Div {
    let border = if focused {
        theme.border_focused
    } else {
        theme.border_variant
    };
    div()
        .flex()
        .items_center()
        .h(ButtonSize::Medium.rems())
        .px(DynamicSpacing::Base08.for_density(theme.ui_density))
        .text_size(crate::theme::LabelSize::Default.rems())
        .line_height(super::UI_LABEL_LINE_HEIGHT)
        .rounded(RADIUS_SM)
        .bg(theme.element_background)
        .border_1()
        .border_color(border)
}

/// A compact on/off track with an animated thumb.
pub struct Switch {
    pub id: SharedString,
    pub checked: bool,
    pub enabled: bool,
    pub animate: bool,
}

impl Switch {
    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let Self {
            id,
            checked,
            enabled,
            animate,
        } = self;
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        let width = spacing(DynamicSpacing::Base32);
        let height = spacing(DynamicSpacing::Base20);
        let thumb_size = spacing(DynamicSpacing::Base12);
        let inset = spacing(DynamicSpacing::Base02);
        let thumb = div()
            .relative()
            .size(thumb_size)
            .rounded_full()
            .bg(if checked {
                theme.controls.on_primary
            } else {
                theme.text_muted
            });
        let start = inset.to_pixels(theme.ui_rem_size);
        let distance = (width - thumb_size - inset * 2.).to_pixels(theme.ui_rem_size) - px(1.) * 2.;
        let thumb: AnyElement = if animate {
            thumb
                .with_animation(
                    (id.clone(), usize::from(checked)),
                    Animation::new(Duration::from_millis(140)).with_easing(ease_in_out),
                    move |thumb, delta| {
                        thumb.left(start + distance * if checked { delta } else { 1. - delta })
                    },
                )
                .into_any_element()
        } else {
            thumb
                .left(if checked { start + distance } else { start })
                .into_any_element()
        };
        let ring = theme.border_focused;
        let fill = if checked {
            theme.controls.primary
        } else {
            theme.element_background
        };
        let border = if checked {
            theme.controls.primary
        } else {
            theme.border_variant
        };
        let hover = fill.blend(theme.text.opacity(0.08));
        div()
            .id(id.clone())
            .role(Role::Switch)
            .aria_label(SharedString::from(id.replace('-', " ")))
            .aria_toggled(Toggled::from(checked))
            .relative()
            .flex_none()
            .w(width)
            .h(height)
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(fill)
            .when(enabled, |track| {
                track
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |track| track.bg(hover))
                    .focus_visible(move |track| track.border_color(ring))
            })
            .when(!enabled, |track| track.opacity(0.55))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .child(thumb),
            )
    }
}

/// A checkbox frame with focus, checked and disabled states.
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    decorative: bool,
    pub disabled: bool,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            decorative: false,
            disabled: false,
        }
    }

    pub(crate) fn decorative(mut self) -> Self {
        self.decorative = true;
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let ring = theme.border_focused;
        let hover = theme.ghost_hover;
        let primary = theme.controls.primary;
        let foreground = theme.controls.on_primary;
        div()
            .id(self.id)
            .when(!self.decorative, |checkbox| {
                checkbox
                    .role(Role::CheckBox)
                    .aria_toggled(Toggled::from(self.checked))
            })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ButtonSize::None.rems())
            .rounded(RADIUS_XS)
            .border_1()
            .border_color(if self.checked { primary } else { theme.border })
            .bg(if self.checked {
                primary
            } else {
                theme.element_background
            })
            .when(!self.disabled && !self.decorative, |checkbox| {
                checkbox
                    .tab_index(0)
                    .cursor_pointer()
                    .focus_visible(move |checkbox| checkbox.border_color(ring))
                    .when(!self.checked, |checkbox| {
                        checkbox.hover(move |checkbox| checkbox.bg(hover))
                    })
            })
            .when(self.disabled, |checkbox| checkbox.opacity(0.55))
            .when(self.checked, |checkbox| {
                checkbox.child(icon("check", IconSize::XSmall.rems(), foreground))
            })
    }
}
