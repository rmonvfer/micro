use gpui::{
    div, ease_in_out, point, prelude::*, px, Animation, AnimationExt, AnyElement, BoxShadow, Div,
    ElementId, FontWeight, Hsla, MouseButton, Pixels, Role, SharedString, Stateful, Toggled,
};
use std::time::Duration;

use super::icon;
use crate::theme::{self, Appearance, Theme};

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

#[derive(Clone, Copy)]
pub(super) enum ButtonVariant {
    Outline,
    Muted,
    Primary,
}

pub(super) fn button_frame(
    id: impl Into<ElementId>,
    variant: ButtonVariant,
    theme: &Theme,
) -> Stateful<Div> {
    let colors = theme.controls;
    let ring = theme.text_accent;
    let fill = theme.control_fill();
    let hover_fill = theme.control_hover();
    let active_fill = theme.control_active();
    let border_color = theme.control_border();
    let (background, border, foreground, hover, pressed) = match variant {
        ButtonVariant::Outline => (fill, border_color, theme.text, hover_fill, active_fill),
        ButtonVariant::Muted => (
            gpui::transparent_black(),
            gpui::transparent_black(),
            theme.text_muted,
            hover_fill,
            active_fill,
        ),
        ButtonVariant::Primary => {
            let hover = colors.primary.blend(gpui::white().opacity(0.10));
            let active = colors.primary.blend(gpui::black().opacity(0.12));
            let rim = colors.primary.blend(gpui::black().opacity(0.16));
            (colors.primary, rim, colors.on_primary, hover, active)
        }
    };
    let hover_text = if matches!(variant, ButtonVariant::Muted) {
        theme.text
    } else {
        foreground
    };
    let hover_border = if matches!(variant, ButtonVariant::Muted) {
        theme.hairline()
    } else {
        border
    };
    div()
        .id(id)
        .relative()
        .role(Role::Button)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.))
        .gap(px(6.))
        .px(px(10.))
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(border)
        .bg(background)
        .cursor_pointer()
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::MEDIUM)
        .text_color(foreground)
        .hover(move |style| {
            style
                .bg(hover)
                .border_color(hover_border)
                .text_color(hover_text)
        })
        .active(move |style| style.bg(pressed).border_color(hover_border))
        .focus_visible(move |style| {
            style
                .border_color(ring)
                .shadow(focus_ring(ring.opacity(0.55), 1.5))
        })
}

/// A bordered action or select trigger with keyboard focus and pressed states.
pub fn outline_button(id: impl Into<ElementId>, theme: &Theme) -> Stateful<Div> {
    button_frame(id, ButtonVariant::Outline, theme)
}

/// An icon control that retains its geometry when selected or focused.
pub fn toolbar_button(
    id: impl Into<ElementId>,
    name: &'static str,
    size: Pixels,
    glyph: Pixels,
    pressed: Option<bool>,
    theme: &Theme,
) -> Stateful<Div> {
    let colors = theme.controls;
    let ring = theme.text_accent;
    let hover_fill = theme.control_hover();
    let active_fill = theme.control_active();
    let hairline = theme.hairline();
    let selected = pressed == Some(true);
    div()
        .id(id)
        .relative()
        .role(Role::Button)
        .tab_index(0)
        .aria_label(SharedString::from(name.replace('-', " ")))
        .when_some(pressed, |button, on| button.aria_toggled(Toggled::from(on)))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(if selected {
            hairline
        } else {
            gpui::transparent_black()
        })
        .cursor_pointer()
        .when(selected, |s| s.bg(active_fill))
        .hover(move |s| {
            s.bg(if selected { active_fill } else { hover_fill })
                .border_color(if selected {
                    hairline
                } else {
                    gpui::transparent_black()
                })
        })
        .active(move |s| s.bg(active_fill))
        .focus_visible(move |s| {
            s.border_color(ring)
                .shadow(focus_ring(ring.opacity(0.55), 1.5))
        })
        // Toolbar buttons also live inside the draggable native title bar.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(
            name,
            glyph,
            if pressed.is_some() {
                colors.toolbar_ink
            } else {
                colors.ink
            },
        ))
}

pub fn input_frame(focused: bool, theme: &Theme) -> Div {
    let dark = theme.appearance == Appearance::Dark;
    let fill = theme
        .surface
        .blend(theme.text.opacity(if dark { 0.045 } else { 0.025 }));
    let border = if focused {
        theme.text_accent
    } else {
        theme.control_border()
    };
    div()
        .flex()
        .items_center()
        .h(px(32.))
        .px(px(10.))
        .rounded(theme::RADIUS_MD)
        .bg(fill)
        .border_1()
        .border_color(border)
}

/// A crisp toggle switch matching the app's unified 6px/4px geometry and border rules.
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
        let dark = theme.appearance == Appearance::Dark;
        let thumb = div()
            .absolute()
            .top(px(1.))
            .size(px(14.))
            .rounded(theme::RADIUS_SM)
            .bg(if checked {
                theme.controls.on_primary
            } else if dark {
                theme.text.opacity(0.8)
            } else {
                gpui::white()
            });
        let thumb: AnyElement = if animate {
            thumb
                .with_animation(
                    (id.clone(), usize::from(checked)),
                    Animation::new(Duration::from_millis(140)).with_easing(ease_in_out),
                    move |thumb, delta| {
                        thumb.left(px(1. + 12. * if checked { delta } else { 1. - delta }))
                    },
                )
                .into_any_element()
        } else {
            thumb
                .left(px(if checked { 13. } else { 1. }))
                .into_any_element()
        };
        let ring = theme.text_accent;
        let fill = if checked {
            theme.controls.primary
        } else {
            theme.badge_fill()
        };
        let border = if checked {
            theme.controls.primary.blend(gpui::black().opacity(0.16))
        } else {
            theme.control_border()
        };
        let pressed_fill = fill.blend(theme.text.opacity(0.08));
        div()
            .id(id.clone())
            .role(Role::Switch)
            .aria_label(SharedString::from(id.replace('-', " ")))
            .aria_toggled(Toggled::from(checked))
            .relative()
            .flex_none()
            .w(px(30.))
            .h(px(18.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(border)
            .bg(fill)
            .when(enabled, |s| {
                s.tab_index(0)
                    .cursor_pointer()
                    .active(move |s| s.bg(pressed_fill))
                    .focus_visible(move |s| s.shadow(focus_ring(ring.opacity(0.6), 1.5)))
            })
            .when(!enabled, |s| s.opacity(0.55))
            .child(thumb)
    }
}
