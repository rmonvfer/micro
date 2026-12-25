mod browser_clearance;
pub(crate) use browser_clearance::BrowserClearance;
mod button;
mod context_menu;
mod decoration;
mod fade_text;
mod key_binding;
mod label;
mod list;
mod tab;
mod tooltip;

pub use button::{Button, ButtonStyle, IconButton};
pub(crate) use context_menu::MenuItem;
pub use context_menu::{ContextMenu, MenuEntry};
pub use decoration::{Divider, Indicator};
pub use fade_text::FadeText;
pub use key_binding::KeyBinding;
pub use label::{Label, LabelColor, TruncateText, UI_LABEL_LINE_HEIGHT};
pub use list::{ListHeader, ListItem, ListItemSpacing, ListSeparator, ListSubHeader};
pub use tab::{Tab, TabBar};
pub use tooltip::Tooltip;

/// Modal hitboxes and paint must sit above workspace popovers and toasts.
pub(crate) const MODAL_LAYER: usize = 13;
pub(crate) const MODAL_MENU_BACKDROP: usize = MODAL_LAYER + 1;
pub(crate) const MODAL_MENU: usize = MODAL_MENU_BACKDROP + 1;

mod chat_lane;
pub use chat_lane::ChatLane;
mod file_icon;
pub use file_icon::{directory_icon, file_icon, has_language_icon, language_icon, tree_row_icon};
mod control;
pub(crate) use control::{focus_ring, tonal_control_colors};
pub use control::{input_frame, outline_button, toolbar_button, Checkbox, Switch};
mod provider_instance_icon;

pub use provider_instance_icon::ProviderInstanceIcon;

mod window_popover;
pub(crate) use window_popover::window_popover;

use std::time::Duration;

use gpui::{
    percentage, prelude::*, svg, Animation, AnimationExt, AnyElement, AnyView, App, Context, Div,
    ElementId, Hsla, Length, Pixels, SharedString, Stateful, Svg, Transformation, Window,
};

use crate::theme::{
    self, elevated, ButtonSize, DynamicSpacing, Elevation, IconSize, LabelSize, Theme,
};

/// A bundled interface icon, tinted with `color`.
pub fn icon(name: &'static str, size: impl Into<Length>, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .flex_none()
        .size(size.into())
        .text_color(color)
}

/// Build a tooltip that says `text`, for an element's `.tooltip(..)`.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    Tooltip::new(text).build()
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
    let button = Button::new(id, label).style(ButtonStyle::Outlined);
    match icon_name {
        Some(name) => button.icon(name),
        None => button,
    }
    .render(theme)
}

pub fn muted_button(
    id: impl Into<ElementId>,
    icon_name: Option<&'static str>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let button = Button::new(id, label).muted();
    match icon_name {
        Some(name) => button.icon(name),
        None => button,
    }
    .render(theme)
}

pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    Button::new(id, label).accent().render(theme)
}

/// A square, borderless button holding one small icon.
pub fn icon_button(id: impl Into<ElementId>, name: &'static str, theme: &Theme) -> Stateful<Div> {
    IconButton::new(id, name).render(theme)
}

/// The floating card that holds context menu items.
pub fn menu_surface(theme: &Theme) -> Div {
    ContextMenu::surface(theme)
}

/// One clickable line of a context menu.
pub fn menu_item(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    ContextMenu::row(id, label.clone(), theme)
        .child(icon(icon_name, IconSize::Small.rems(), theme.text_muted))
        .child(label)
}

pub fn menu_separator(theme: &Theme) -> Div {
    ListSeparator.render(theme)
}

/// A small heading above a run of menu items.
pub fn menu_caption(label: &'static str, theme: &Theme) -> Div {
    ListSubHeader::new(label).render(theme)
}

/// A square swatch or icon choice inside a menu row.
pub fn menu_choice(id: impl Into<ElementId>, selected: bool, theme: &Theme) -> Stateful<Div> {
    Button::outline_frame(id, theme)
        .size(ButtonSize::Default.rems())
        .px_0()
        .aria_toggled(gpui::Toggled::from(selected))
        .when(selected, |button| {
            button
                .border_color(theme.border_focused)
                .bg(theme.ghost_selected)
        })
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
        elevated(Elevation::ElevatedSurface, &theme)
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.for_density(theme.ui_density))
            .h(ButtonSize::Medium.rems())
            .px(DynamicSpacing::Base08.for_density(theme.ui_density))
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text)
            .child(
                self.icon
                    .render(IconSize::Small.px(&theme), theme.text_muted, &theme),
            )
            .child(self.label.clone())
    }
}

#[cfg(test)]
mod tests;

/// Fade content into its final layout without moving pointer targets.
pub(crate) fn reveal(
    id: impl Into<ElementId>,
    content: impl Styled + IntoElement + 'static,
    cx: &App,
) -> AnyElement {
    let duration = cx
        .try_global::<crate::settings::SettingsStore>()
        .map_or(125, |_| {
            crate::settings::SettingsStore::get(cx)
                .panel_animation_duration_ms
                .min(125)
        });
    if cx.reduce_motion() || duration == 0 {
        return content.into_any_element();
    }
    content
        .with_animation(
            id,
            Animation::new(Duration::from_millis(duration.into())),
            |element, progress| element.opacity(1. - (1. - progress).powi(3)),
        )
        .into_any_element()
}
