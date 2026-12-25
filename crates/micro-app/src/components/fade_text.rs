use std::panic::Location;

use gpui::{
    div, linear_color_stop, linear_gradient, point, prelude::*, px, rems, size, AnyElement, App,
    AvailableSpace, Bounds, ContentMask, Div, Element, ElementId, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, Pixels, ShapedLine, SharedString, Style, TextAlign, Window,
};

use super::TruncateText;

struct FadeGroup {
    name: SharedString,
    hover: Hsla,
    pressed: Hsla,
}

/// A single-line label that fades into its surface when it runs out of room.
pub struct FadeText {
    text: SharedString,
    background: Hsla,
    group: Option<FadeGroup>,
    fade_start: bool,
}

impl FadeText {
    pub fn new(text: impl Into<SharedString>, background: Hsla) -> Self {
        Self {
            text: text.into(),
            background,
            group: None,
            fade_start: false,
        }
    }

    /// Keep the end of a path visible when its leading directories overflow.
    pub fn fade_start(mut self) -> Self {
        self.fade_start = true;
        self
    }

    /// Match the visible fills of the parent row while hovered or pressed.
    pub fn group(mut self, name: impl Into<SharedString>, hover: Hsla, pressed: Hsla) -> Self {
        self.group = Some(FadeGroup {
            name: name.into(),
            hover,
            pressed,
        });
        self
    }

    pub fn render(self) -> Div {
        let opaque = self.background.a >= 1.
            && self
                .group
                .as_ref()
                .is_none_or(|group| group.hover.a >= 1. && group.pressed.a >= 1.);
        let text = if self.text.contains(['\n', '\r']) {
            self.text.replace(['\n', '\r'], " ").into()
        } else {
            self.text
        };
        if opaque {
            div().min_w_0().flex().child(FadeLine {
                text,
                background: self.background,
                group: self.group,
                fade_start: self.fade_start,
            })
        } else {
            // A solid overlay would show through a translucent surface.
            div().truncate_text().child(text)
        }
    }
}

struct FadeLine {
    text: SharedString,
    background: Hsla,
    group: Option<FadeGroup>,
    fade_start: bool,
}

fn fade_bounds(bounds: Bounds<Pixels>, width: Pixels, rem: Pixels) -> Option<Bounds<Pixels>> {
    if width <= bounds.size.width || bounds.size.width <= px(0.) {
        return None;
    }
    let fade_width = rems(3.).to_pixels(rem).min(bounds.size.width * 0.5);
    Some(Bounds {
        origin: point(bounds.right() - fade_width, bounds.top()),
        size: size(fade_width, bounds.size.height),
    })
}

impl Element for FadeLine {
    type RequestLayoutState = (ShapedLine, Pixels, TextAlign);
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text_style = window.text_style();
        let line_height = window.line_height();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(
            self.text.clone(),
            font_size,
            &[text_style.to_run(self.text.len())],
            None,
        );
        let width = line.width;
        let mut style = Style {
            flex_grow: 1.,
            ..Style::default()
        };
        style.min_size.width = px(0.).into();
        let layout = window.request_measured_layout(style, move |known, available, _, _| {
            let constrained_width = match available.width {
                AvailableSpace::Definite(available) => width.min(available),
                _ => width,
            };
            size(
                known.width.unwrap_or(constrained_width),
                known.height.unwrap_or(line_height),
            )
        });
        (layout, (line, line_height, text_style.text_align))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (line, _, _): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mut fade = fade_bounds(bounds, line.width, window.rem_size())?;
        if self.fade_start {
            fade.origin.x = bounds.left();
        }
        let gradient = |color: Hsla| {
            linear_gradient(
                if self.fade_start { 270. } else { 90. },
                linear_color_stop(color, 1.),
                linear_color_stop(color.opacity(0.), 0.),
            )
        };
        let overlay = div()
            .id(format!("label-fade:{}", self.text))
            .w(fade.size.width)
            .h(fade.size.height)
            .bg(gradient(self.background))
            .when_some(self.group.as_ref(), |overlay, group| {
                let hover = gradient(group.hover);
                let pressed = gradient(group.pressed);
                overlay
                    .group_hover(group.name.clone(), move |style| style.bg(hover))
                    .group_active(group.name.clone(), move |style| style.bg(pressed))
            });
        #[cfg(test)]
        let overlay = overlay.debug_selector(|| "label-fade-overlay".into());
        let mut overlay = overlay.into_any_element();
        overlay.prepaint_as_root(
            fade.origin,
            fade.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        Some(overlay)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (line, line_height, align): &mut Self::RequestLayoutState,
        overlay: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if bounds.size.width <= px(0.) {
            return;
        }
        let mask = overlay.as_ref().map(|_| {
            let parent = window.content_mask().bounds;
            ContentMask {
                bounds: Bounds::from_corners(
                    point(bounds.left(), parent.top()),
                    point(bounds.right(), parent.bottom()),
                ),
            }
        });
        let origin = point(
            bounds.left(),
            bounds.top() + (bounds.size.height - *line_height) * 0.5,
        );
        let alignment = if overlay.is_some() {
            if self.fade_start {
                TextAlign::Right
            } else {
                TextAlign::Left
            }
        } else {
            *align
        };
        let result = window.with_content_mask(mask, |window| {
            line.paint(
                origin,
                *line_height,
                alignment,
                Some(bounds.size.width),
                window,
                cx,
            )
        });
        if let Err(error) = result {
            log::error!("Failed to paint label: {error:#}");
        }
        if let Some(overlay) = overlay {
            overlay.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{hsla, Context, TestAppContext};

    struct FadeProbe(SharedString);

    impl Render for FadeProbe {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(16.));
            let base = hsla(0., 0., 0.1, 1.);
            let hover = hsla(0., 0., 0.2, 1.);
            let pressed = hsla(0., 0., 0.3, 1.);
            div()
                .id("fade-probe")
                .group("fade-probe")
                .flex()
                .w(px(90.))
                .child(
                    FadeText::new(self.0.clone(), base)
                        .group("fade-probe", hover, pressed)
                        .render()
                        .flex_1()
                        .text_size(px(14.))
                        .debug_selector(|| "fade-label".into()),
                )
                .child(div().w(px(24.)).h(px(20.)).flex_none())
        }
    }

    #[test]
    fn paint_adds_fade_only_when_the_label_overflows() {
        let mut app = TestAppContext::single();
        let (probe, cx) =
            app.add_window_view(|_, _| FadeProbe("An overflowing thread title".into()));
        cx.run_until_parked();
        let label = cx.debug_bounds("fade-label").unwrap();
        let overlay = cx.debug_bounds("label-fade-overlay").unwrap();
        assert_eq!(label.size.width, px(66.));
        assert_eq!(overlay.right(), label.right());
        assert_eq!(overlay.size.width, px(33.));

        probe.update(cx, |probe, cx| {
            probe.0 = "Short".into();
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("label-fade-overlay").is_none());
    }

    #[test]
    fn fade_covers_only_the_end_of_an_overflowing_label() {
        let label = Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(120.), px(18.)),
        };
        assert_eq!(fade_bounds(label, px(120.), px(16.)), None);
        assert_eq!(fade_bounds(label, px(119.), px(16.)), None);
        assert_eq!(
            fade_bounds(label, px(122.), px(16.)),
            Some(Bounds {
                origin: point(px(82.), px(20.)),
                size: size(px(48.), px(18.)),
            })
        );
        let narrow = Bounds {
            size: size(px(12.), px(18.)),
            ..label
        };
        assert_eq!(
            fade_bounds(narrow, px(122.), px(16.)).unwrap().size.width,
            px(6.)
        );
    }
}
