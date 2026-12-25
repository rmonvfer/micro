use gpui::{div, prelude::*, relative, DefiniteLength, Div, Hsla, SharedString};

use crate::theme::{LabelSize, Theme, UI_FONT_FAMILY};

/// IBM Plex Sans has an ascent of 1.025 em and a descent of 0.275 em.
pub const UI_LABEL_LINE_HEIGHT: DefiniteLength = relative(1.3);

pub trait TruncateText: Styled {
    /// Fit a single line during text layout without clipping its glyphs in paint.
    fn truncate_text(self) -> Self {
        self.min_w_0().whitespace_nowrap().text_ellipsis()
    }
}

impl<T: Styled> TruncateText for T {}

#[derive(Clone, Copy, Default)]
pub enum LabelColor {
    #[default]
    Default,
    Muted,
    Accent,
    Disabled,
}

impl LabelColor {
    pub(super) fn resolve(self, theme: &Theme) -> Hsla {
        match self {
            Self::Default => theme.text,
            Self::Muted => theme.text_muted,
            Self::Accent => theme.text_accent,
            Self::Disabled => theme.text_disabled(),
        }
    }
}

pub struct Label {
    text: SharedString,
    size: LabelSize,
    color: LabelColor,
}

impl Label {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            size: LabelSize::Default,
            color: LabelColor::Default,
        }
    }

    pub fn size(mut self, size: LabelSize) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: LabelColor) -> Self {
        self.color = color;
        self
    }

    pub fn render(self, theme: &Theme) -> Div {
        label_style(div(), self.size)
            .text_color(self.color.resolve(theme))
            .child(self.text)
    }
}

pub(super) fn label_style<T: Styled>(element: T, size: LabelSize) -> T {
    element
        .font_family(UI_FONT_FAMILY)
        .text_size(size.rems())
        .line_height(UI_LABEL_LINE_HEIGHT)
}

#[cfg(test)]
mod tests {
    use gpui::{px, Context, TestAppContext, Window};

    use super::*;

    struct NarrowLabel;

    impl Render for NarrowLabel {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(16.));
            let mut label = div()
                .id("label")
                .truncate_text()
                .flex_1()
                .debug_selector(|| "label".into());
            assert!(label.style().overflow.x.is_none());
            assert!(label.style().overflow.y.is_none());
            assert!(label.text_style().text_overflow.is_some());

            label_style(div(), LabelSize::Default)
                .flex()
                .items_center()
                .w(px(90.))
                .child(label.child("Changes with a long filename"))
                .child(div().w(px(24.)).h(px(20.)).flex_none())
        }
    }

    #[test]
    fn label_fits_available_width_with_room_for_descenders() {
        let mut app = TestAppContext::single();
        let (_, cx) = app.add_window_view(|_, _| NarrowLabel);
        cx.run_until_parked();
        let bounds = cx.debug_bounds("label").unwrap();
        assert_eq!(bounds.size.width, px(66.));
        assert!(bounds.size.height >= px(18.));
    }
}
