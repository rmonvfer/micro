mod chat_lane;
pub use chat_lane::ChatLane;
mod file_icon;
pub use file_icon::{directory_icon, file_icon, has_language_icon, language_icon, tree_row_icon};
mod control;
pub(crate) use control::{focus_ring, tonal_control_colors};
pub use control::{input_frame, outline_button, toolbar_button, Switch};
mod provider_instance_icon;

pub use provider_instance_icon::ProviderInstanceIcon;

mod window_popover;
pub(crate) use window_popover::window_popover;

use std::time::Duration;

use gpui::{
    div, hsla, percentage, point, prelude::*, px, svg, Animation, AnimationExt, AnyElement,
    AnyView, App, BoxShadow, Context, Div, ElementId, Hsla, Pixels, SharedString, Stateful, Svg,
    Transformation, Window,
};

use crate::theme::{self, Theme};

/// A bundled Lucide icon, tinted with `color`.
pub fn icon(name: &'static str, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .flex_none()
        .size(size)
        .text_color(color)
}

/// A small label that floats over the element it describes.
pub struct TextTooltip {
    text: SharedString,
}

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::ActiveThemeExt::theme(&**cx).clone();
        div()
            .max_w(px(320.))
            .px(px(8.))
            .py(px(4.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.menu_surface())
            .shadow(elevated_shadow())
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(theme::TEXT_SMALL)
            .text_color(theme.text)
            .child(self.text.clone())
    }
}

/// Build a tooltip that says `text`, for an element's `.tooltip(..)`.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| TextTooltip { text }).into()
    }
}

/// A rotating loader icon for work in progress.
pub fn spinner(id: impl Into<ElementId>, size: Pixels, color: Hsla) -> AnyElement {
    icon("loader-circle", size, color)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900)).repeat(),
            |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
}

/// A bordered button with a label and an optional leading icon.
pub fn button(
    id: impl Into<ElementId>,
    icon_name: Option<&'static str>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    outline_button(id, theme)
        .aria_label(label.clone())
        .children(icon_name.map(|name| icon(name, theme::ICON_SMALL, theme.controls.ink)))
        .child(label)
}

pub fn muted_button(
    id: impl Into<ElementId>,
    icon_name: Option<&'static str>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    control::button_frame(id, control::ButtonVariant::Muted, theme)
        .aria_label(label.clone())
        .children(icon_name.map(|name| icon(name, theme::ICON_SMALL, theme.controls.ink)))
        .child(label)
}

pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    control::button_frame(id, control::ButtonVariant::Primary, theme)
        .aria_label(label.clone())
        .child(label)
}

/// A square, borderless button holding one small icon.
pub fn icon_button(id: impl Into<ElementId>, name: &'static str, theme: &Theme) -> Stateful<Div> {
    toolbar_button(id, name, px(24.), theme::ICON_SMALL, None, theme)
}

/// A soft ambient shadow for floating popovers and context menus only.
pub fn elevated_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.12),
        offset: point(px(0.), px(6.)),
        blur_radius: px(16.),
        spread_radius: px(-2.),
        inset: false,
    }]
}

/// The floating card that holds context menu items.
pub fn menu_surface(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(200.))
        .p(px(4.))
        .rounded(theme::RADIUS_LG)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.menu_surface())
        .shadow(elevated_shadow())
        .font_family(theme::UI_FONT_FAMILY)
}

/// One clickable line of a context menu.
pub fn menu_item(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = theme.control_hover();
    let active = theme.control_active();
    let label = label.into();
    div()
        .id(id)
        .role(gpui::Role::MenuItem)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(28.))
        .px(px(8.))
        .rounded(theme::RADIUS_MD)
        .cursor_pointer()
        .text_size(theme::TEXT_DEFAULT)
        .text_color(theme.text)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .child(icon(icon_name, px(16.), theme.controls.ink))
        .child(label)
}

pub fn menu_separator(theme: &Theme) -> Div {
    div().mx(px(8.)).my(px(4.)).h(px(1.)).bg(theme.hairline())
}

/// A small heading above a run of menu items.
pub fn menu_caption(label: &'static str, theme: &Theme) -> Div {
    div()
        .px(px(8.))
        .py(px(6.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_size(theme::TEXT_SMALL)
        .text_color(theme.text_muted)
        .child(label)
}

/// A square swatch or icon choice inside a menu row.
pub fn menu_choice(id: impl Into<ElementId>, selected: bool, theme: &Theme) -> Stateful<Div> {
    let hover = theme.control_hover();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(theme::RADIUS_MD)
        .cursor_pointer()
        .border_1()
        .border_color(if selected {
            theme.text_accent
        } else {
            gpui::transparent_black()
        })
        .when(selected, |s| s.bg(theme.control_active()))
        .hover(move |style| style.bg(hover))
}

#[derive(Clone, Debug)]
pub enum RowIcon {
    Glyph(&'static str),
    File(SharedString),
    Directory,
}

impl RowIcon {
    pub fn render(&self, size: Pixels, tint: Hsla, theme: &Theme) -> AnyElement {
        match self {
            Self::Glyph(name) => icon(name, size, tint).into_any_element(),
            Self::File(path) => file_icon(path, size, theme),
            Self::Directory => directory_icon(size, theme),
        }
    }
}

impl From<&'static str> for RowIcon {
    fn from(name: &'static str) -> Self {
        Self::Glyph(name)
    }
}

/// The floating preview that follows the cursor while dragging a tab.
pub struct DragPreview {
    pub label: SharedString,
    pub icon: RowIcon,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::ActiveThemeExt::theme(&**cx).clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .px(px(10.))
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(theme.border)
            .bg(theme.menu_surface())
            .shadow(elevated_shadow())
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(theme::TEXT_SMALL)
            .text_color(theme.text)
            .child(
                self.icon
                    .render(theme::ICON_SMALL, theme.text_muted, &theme),
            )
            .child(self.label.clone())
    }
}
