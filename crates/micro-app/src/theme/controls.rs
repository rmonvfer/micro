use super::Theme;
use gpui::Hsla;

/// Interactive colors for controls on a content surface. Sidebar rows have a
/// separate palette because their selected fill can match the content canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlColors {
    pub input_border: Hsla,
    pub input_fill: Hsla,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub message_action: Hsla,
    pub message_action_foreground: Hsla,
    pub ink: Hsla,
    pub toolbar_ink: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
}

impl ControlColors {
    pub(crate) fn new(surface: Hsla, text: Hsla, input: Hsla, primary: Hsla) -> Self {
        let on_primary = if contrast(primary, gpui::white()) >= contrast(primary, gpui::black()) {
            gpui::white()
        } else {
            gpui::black()
        };
        Self {
            input_border: input,
            input_fill: surface,
            primary,
            on_primary,
            message_action: primary,
            message_action_foreground: on_primary,
            ink: text,
            toolbar_ink: text,
            hover: surface.blend(text.opacity(0.06)),
            selected: surface.blend(text.opacity(0.13)),
        }
    }

    pub(super) fn resolve(&mut self, canvas: Hsla, toolbar: Hsla, text: Hsla) {
        self.input_fill = canvas.blend(self.input_fill);
        self.input_border = canvas.blend(self.input_border);
        self.selected = canvas.blend(self.selected);
        self.hover = canvas.blend(self.hover);
        self.ink = distinguish(self.selected, self.ink, text, 4.5);
        self.toolbar_ink = distinguish(toolbar, self.toolbar_ink, text, 4.5);
    }
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub struct SidebarSearchColors {
    pub fill: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub ring: Hsla,
    pub text: Hsla,
    pub placeholder: Hsla,
}

impl Theme {
    pub fn sidebar_search(&self) -> SidebarSearchColors {
        let fill = self.title_bar;
        let text = self
            .content
            .map_or(self.text, |colors| colors.sidebar_foreground);
        let placeholder = self.content.map_or(self.text_placeholder, |colors| {
            colors.sidebar_muted_foreground
        });
        let hover = fill.blend(self.ghost_hover);
        let readable = |color, minimum| {
            let ink = distinguish(fill, color, text, minimum);
            distinguish(hover, ink, text, minimum)
        };
        SidebarSearchColors {
            fill,
            hover,
            border: distinguish(fill, self.border_variant, self.text, 1.3),
            ring: readable(hover.blend(self.text_accent.opacity(0.7)), 3.),
            text: readable(text, 4.5),
            placeholder: readable(placeholder, 4.5),
        }
    }
}

fn distinguish(surface: Hsla, color: Hsla, toward: Hsla, ratio: f32) -> Hsla {
    let color = surface.blend(color);
    if contrast(surface, color) >= ratio {
        return color;
    }
    let toward = if contrast(surface, toward) >= ratio {
        toward
    } else if contrast(surface, gpui::black()) > contrast(surface, gpui::white()) {
        gpui::black()
    } else {
        gpui::white()
    };
    (1..=16)
        .map(|step| color.blend(toward.opacity(step as f32 / 16.)))
        .find(|color| contrast(surface, *color) >= ratio)
        .unwrap_or(toward)
}

pub(super) fn contrast(a: Hsla, b: Hsla) -> f32 {
    fn luminance(color: Hsla) -> f32 {
        let c = color.to_rgb();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
