use gpui::{div, prelude::*, Div, SharedString};

use super::{Label, LabelColor};
use crate::theme::{DynamicSpacing, LabelSize, Theme};

/// A shortcut in GPUI keymap syntax, with one glyph or label per key.
#[derive(Clone)]
pub struct KeyBinding(SharedString);

impl KeyBinding {
    pub fn new(shortcut: impl Into<SharedString>) -> Self {
        Self(shortcut.into())
    }

    pub fn render(self, theme: &Theme) -> Div {
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(spacing(DynamicSpacing::Base06))
            .children(self.0.split_whitespace().map(|stroke| {
                let (modifiers, key) = stroke.rsplit_once('-').unwrap_or(("", stroke));
                let modifiers: Vec<_> = modifiers.split('-').collect();
                let keys = [
                    (&["ctrl", "control"][..], "⌃"),
                    (&["alt", "opt", "option"][..], "⌥"),
                    (&["shift"][..], "⇧"),
                    (&["cmd", "command", "super", "platform", "meta"][..], "⌘"),
                ]
                .into_iter()
                .filter_map(|(aliases, glyph)| {
                    aliases
                        .iter()
                        .any(|alias| modifiers.contains(alias))
                        .then_some(glyph)
                })
                .map(str::to_owned)
                .chain(std::iter::once(key_label(key)));
                div()
                    .flex()
                    .items_center()
                    .gap(spacing(DynamicSpacing::Base04))
                    .children(keys.map(|key| {
                        Label::new(key)
                            .size(LabelSize::Small)
                            .color(LabelColor::Muted)
                            .render(theme)
                    }))
            }))
    }
}

fn key_label(key: &str) -> String {
    match key {
        "" => "-",
        "enter" | "return" => "↩",
        "escape" | "esc" => "⎋",
        "tab" => "⇥",
        "backspace" => "⌫",
        "delete" => "⌦",
        "space" => "␣",
        "up" => "↑",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "home" => "↖",
        "end" => "↘",
        "pageup" => "⇞",
        "pagedown" => "⇟",
        _ => return key.to_uppercase(),
    }
    .to_owned()
}
