use std::{cell::RefCell, rc::Rc};

use gpui::{canvas, prelude::*, px, AnyElement, Bounds, Pixels, StyledText, TextLayout};

use crate::{theme::Theme, transcript_blur};

#[derive(Default)]
struct Backdrop {
    bounds: Bounds<Pixels>,
    text: Vec<(TextLayout, Bounds<Pixels>)>,
}

/// Text layouts are available during prepaint. The titlebar paints before the
/// transcript, while the floating composer paints after it.
#[derive(Clone, Default)]
pub(crate) struct ComposerGlass {
    composer: Rc<RefCell<Backdrop>>,
    titlebar: Rc<RefCell<Backdrop>>,
}

impl ComposerGlass {
    pub(crate) fn capture(&self, text: &StyledText) -> AnyElement {
        let state = self.composer.clone();
        let layout = text.layout().clone();
        let capture = self.titlebar_capture(text);
        canvas(capture, move |_, _, window, _| {
            let mut backdrop = state.borrow_mut();
            let region = backdrop.bounds.intersect(&window.content_mask().bounds);
            if region.size.width > px(0.)
                && region.size.height > px(0.)
                && layout.bounds().intersects(&region)
            {
                backdrop.text.push((layout, region));
            }
        })
        .absolute()
        .size_full()
        .into_any_element()
    }

    pub(crate) fn label(&self, label: String) -> gpui::Div {
        let text = StyledText::new(label);
        let capture = canvas(self.titlebar_capture(&text), |_, _, _, _| ())
            .absolute()
            .size_full();
        gpui::div().relative().child(text).child(capture)
    }

    fn titlebar_capture(
        &self,
        text: &StyledText,
    ) -> impl FnOnce(Bounds<Pixels>, &mut gpui::Window, &mut gpui::App) + use<> {
        let titlebar = self.titlebar.clone();
        let header_layout = text.layout().clone();
        move |_, window, _| {
            let mut backdrop = titlebar.borrow_mut();
            let mut clip = window.content_mask().bounds;
            let bar = backdrop.bounds;
            // Only extend the transcript's top clip, never a nested scroller
            // or an intervening toolbar. Preserve horizontal pane clipping.
            if bar.size.height > px(0.)
                && header_layout.bounds().intersects(&bar)
                && clip.top() <= bar.bottom() + px(1.)
            {
                clip.size.height += clip.top() - bar.top();
                clip.origin.y = bar.top();
                backdrop.text.push((header_layout, bar.intersect(&clip)));
            }
        }
    }

    pub(crate) fn layer(&self, theme: &Theme) -> impl IntoElement {
        Self::surface(&self.composer, theme, 0.65)
    }

    pub(crate) fn titlebar_layer(&self, theme: &Theme) -> AnyElement {
        Self::surface(&self.titlebar, theme, 0.50).into_any_element()
    }

    fn surface(state: &Rc<RefCell<Backdrop>>, theme: &Theme, strength: f32) -> impl IntoElement {
        let measure = state.clone();
        let paint = state.clone();
        let tint = theme
            .text
            .opacity((1. - f32::from(theme.glass_opacity) / 100.) * strength);
        canvas(
            move |bounds, _, _| {
                let mut backdrop = measure.borrow_mut();
                backdrop.bounds = bounds;
                backdrop.text.clear();
            },
            move |_, _, window, _| {
                let mut backdrop = paint.borrow_mut();
                backdrop.bounds = Bounds::default();
                for (layout, region) in backdrop.text.drain(..) {
                    transcript_blur::paint(&layout, region, tint, window);
                }
            },
        )
        .absolute()
        .size_full()
    }
}
