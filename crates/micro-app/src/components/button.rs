use gpui::{
    div, prelude::*, transparent_black, App, ClickEvent, Div, ElementId, Hsla, Length, MouseButton,
    Role, SharedString, Stateful, Toggled, Window,
};

use super::{icon, label::label_style, KeyBinding, LabelColor};
use crate::theme::{sizes::RADIUS_SM, ButtonSize, DynamicSpacing, IconSize, LabelSize, Theme};

#[derive(Clone, Copy, Default)]
pub enum ButtonStyle {
    #[default]
    Subtle,
    Filled,
    Outlined,
    Transparent,
    Tinted(Hsla),
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

struct ButtonFrame {
    id: ElementId,
    style: ButtonStyle,
    size: ButtonSize,
    label_size: LabelSize,
    disabled: bool,
    toggled: Option<bool>,
    accent: bool,
    on_click: Option<ClickHandler>,
}

impl ButtonFrame {
    fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: ButtonStyle::default(),
            size: ButtonSize::Default,
            label_size: LabelSize::Default,
            disabled: false,
            toggled: None,
            accent: false,
            on_click: None,
        }
    }

    fn foreground(&self, theme: &Theme) -> Hsla {
        if self.disabled {
            return LabelColor::Disabled.resolve(theme);
        }
        if self.accent {
            return theme.controls.on_primary;
        }
        if let ButtonStyle::Tinted(color) = self.style {
            return color;
        }
        theme.text
    }

    fn render(self, theme: &Theme) -> Stateful<Div> {
        let transparent = transparent_black();
        let text = self.foreground(theme);
        let (fill, hover, pressed, border, hover_border, hover_text) = match self.style {
            ButtonStyle::Subtle => (
                transparent,
                theme.ghost_hover,
                theme.ghost_element_active,
                transparent,
                transparent,
                text,
            ),
            ButtonStyle::Filled if self.accent => {
                let primary = theme.controls.primary;
                (
                    primary,
                    primary.blend(gpui::white().opacity(0.10)),
                    primary.blend(gpui::black().opacity(0.12)),
                    transparent,
                    transparent,
                    text,
                )
            }
            ButtonStyle::Filled => (
                theme.element_background,
                theme.control_hover(),
                theme.ghost_element_active,
                transparent,
                transparent,
                text,
            ),
            ButtonStyle::Outlined => (
                theme.element_background,
                theme.ghost_hover,
                theme.ghost_element_active,
                theme.border_variant,
                theme.border,
                text,
            ),
            ButtonStyle::Transparent => (
                transparent,
                transparent,
                transparent,
                transparent,
                transparent,
                theme.text_muted,
            ),
            ButtonStyle::Tinted(color) => (
                color.opacity(0.12),
                color.opacity(0.20),
                color.opacity(0.28),
                transparent,
                transparent,
                text,
            ),
        };
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        let padding = match self.size {
            ButtonSize::Large | ButtonSize::Medium => DynamicSpacing::Base08,
            ButtonSize::Default | ButtonSize::Compact => DynamicSpacing::Base04,
            ButtonSize::None => DynamicSpacing::Base00,
        };
        let ring = theme.border_focused;
        label_style(div().id(self.id), self.label_size)
            .relative()
            .role(Role::Button)
            .when_some(self.toggled, |button, on| {
                button.aria_toggled(Toggled::from(on))
            })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(self.size.rems())
            .gap(spacing(DynamicSpacing::Base04))
            .px(spacing(padding))
            .rounded(RADIUS_SM)
            .border_1()
            .border_color(border)
            .bg(
                if self.toggled == Some(true)
                    && matches!(self.style, ButtonStyle::Subtle | ButtonStyle::Transparent)
                {
                    theme.ghost_selected
                } else {
                    fill
                },
            )
            .text_color(text)
            .when(!self.disabled, |button| {
                button
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |style| {
                        style
                            .bg(hover)
                            .border_color(hover_border)
                            .text_color(hover_text)
                    })
                    .active(move |style| style.bg(pressed).border_color(hover_border))
                    .focus_visible(move |style| style.border_color(ring))
                    .when_some(self.on_click, |button, on_click| button.on_click(on_click))
            })
    }
}

/// A labeled button with optional icon and shortcut.
pub struct Button {
    frame: ButtonFrame,
    label: SharedString,
    icon: Option<&'static str>,
    keybinding: Option<KeyBinding>,
    muted: bool,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            frame: ButtonFrame {
                size: ButtonSize::Medium,
                ..ButtonFrame::new(id)
            },
            label: label.into(),
            icon: None,
            keybinding: None,
            muted: false,
        }
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.frame.style = style;
        self.frame.accent = false;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.frame.size = size;
        self
    }

    pub fn label_size(mut self, size: LabelSize) -> Self {
        self.frame.label_size = size;
        self
    }

    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = Some(name);
        self
    }

    pub fn keybinding(mut self, keybinding: KeyBinding) -> Self {
        self.keybinding = Some(keybinding);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.frame.disabled = disabled;
        self
    }

    pub fn toggled(mut self, toggled: bool) -> Self {
        self.frame.toggled = Some(toggled);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.frame.on_click = Some(Box::new(handler));
        self
    }

    pub fn accent(mut self) -> Self {
        self.frame.style = ButtonStyle::Filled;
        self.frame.accent = true;
        self
    }

    pub(super) fn muted(mut self) -> Self {
        self.muted = true;
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let icon_color = if self.frame.disabled
            || self.frame.accent
            || matches!(self.frame.style, ButtonStyle::Tinted(_))
        {
            self.frame.foreground(theme)
        } else {
            theme.text_muted
        };
        let muted = self.muted && !self.frame.disabled;
        self.frame
            .render(theme)
            .aria_label(self.label.clone())
            .when(muted, |button| button.text_color(theme.text_muted))
            .children(
                self.icon
                    .map(|name| icon(name, IconSize::Small.rems(), icon_color)),
            )
            .child(self.label)
            .children(self.keybinding.map(|keybinding| keybinding.render(theme)))
    }

    pub(super) fn outline_frame(id: impl Into<ElementId>, theme: &Theme) -> Stateful<Div> {
        let mut frame = ButtonFrame::new(id);
        frame.style = ButtonStyle::Outlined;
        frame.size = ButtonSize::Medium;
        frame.render(theme)
    }
}

/// A compact button with a single glyph and an accessible name.
pub struct IconButton {
    frame: ButtonFrame,
    name: &'static str,
    glyph: Length,
    geometry: Option<Length>,
    wide: bool,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, name: &'static str) -> Self {
        Self {
            frame: ButtonFrame::new(id),
            name,
            glyph: IconSize::Medium.rems().into(),
            geometry: None,
            wide: false,
        }
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.frame.size = size;
        self
    }

    /// Keep the button frame's horizontal padding around the glyph.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    pub fn icon_size(mut self, size: IconSize) -> Self {
        self.glyph = size.rems().into();
        self
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.frame.style = style;
        self.frame.accent = false;
        self
    }

    pub fn accent(mut self) -> Self {
        self.frame.style = ButtonStyle::Filled;
        self.frame.accent = true;
        self
    }

    pub fn toggled(mut self, toggled: bool) -> Self {
        self.frame.toggled = Some(toggled);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.frame.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.frame.on_click = Some(Box::new(handler));
        self
    }

    pub(super) fn fixed(mut self, size: Length, glyph: Length, toggled: Option<bool>) -> Self {
        self.geometry = Some(size);
        self.glyph = glyph;
        self.frame.toggled = toggled;
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let geometry = self
            .geometry
            .unwrap_or_else(|| self.frame.size.rems().into());
        let tint = if self.frame.disabled
            || self.frame.accent
            || matches!(self.frame.style, ButtonStyle::Tinted(_))
        {
            self.frame.foreground(theme)
        } else if self.frame.toggled == Some(true) {
            LabelColor::Accent.resolve(theme)
        } else {
            theme.text_muted
        };
        self.frame
            .render(theme)
            .aria_label(SharedString::from(self.name.replace('-', " ")))
            .when(!self.wide, |button| button.size(geometry).px_0())
            // Toolbar buttons also live inside the draggable native title bar.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon(self.name, self.glyph, tint))
    }
}
