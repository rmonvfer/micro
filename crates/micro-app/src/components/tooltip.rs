use gpui::{prelude::*, AnyView, App, Context, SharedString, Window};

use super::{KeyBinding, Label};
use crate::theme::{elevated, sizes::TOOLTIP_MAX_WIDTH, ActiveThemeExt, DynamicSpacing, Elevation};

/// A compact floating label with an optional shortcut.
pub struct Tooltip {
    title: SharedString,
    keybinding: Option<KeyBinding>,
}

impl Tooltip {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            keybinding: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn title(&self) -> &str {
        self.title.as_ref()
    }

    pub fn keybinding(mut self, keybinding: KeyBinding) -> Self {
        self.keybinding = Some(keybinding);
        self
    }

    pub fn build(self) -> impl Fn(&mut Window, &mut App) -> AnyView {
        move |_, cx| {
            cx.new(|_| Self {
                title: self.title.clone(),
                keybinding: self.keybinding.clone(),
            })
            .into()
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        let label = elevated(Elevation::ElevatedSurface, theme)
            .flex()
            .items_center()
            .max_w(TOOLTIP_MAX_WIDTH)
            .px(spacing(DynamicSpacing::Base08))
            .py(spacing(DynamicSpacing::Base04))
            .gap(spacing(DynamicSpacing::Base16))
            .child(Label::new(self.title.clone()).render(theme).min_w_0())
            .children(
                self.keybinding
                    .clone()
                    .map(|keybinding| keybinding.render(theme)),
            );
        super::browser_clearance::BrowserClearance {
            content: label.into_any_element(),
            tooltip: true,
        }
    }
}
