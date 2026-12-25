use std::ops::Range;

use anstyle_parse::{Params, Parser, Perform};
use gpui::{
    px, rgb, FontStyle, FontWeight, HighlightStyle, Hsla, StrikethroughStyle, StyledText,
    UnderlineStyle,
};

use crate::theme::{Appearance, Theme};

const DARK: [u32; 16] = [
    0x3b4048, 0xf47067, 0x57ab5a, 0xc69026, 0x539bf5, 0xb083f0, 0x39c5cf, 0xadbac7, 0x768390,
    0xff938a, 0x6bc46d, 0xdaaa3f, 0x6cb6ff, 0xdcbdfb, 0x56d4dd, 0xcdd9e5,
];
const LIGHT: [u32; 16] = [
    0x24292f, 0xcf222e, 0x116329, 0x7d4e00, 0x0550ae, 0x8250df, 0x1b7c83, 0x6e7781, 0x57606a,
    0xa40e26, 0x1a7f37, 0x633c01, 0x0969da, 0x6639ba, 0x3192aa, 0x8c959f,
];

fn indexed(index: u8, appearance: Appearance) -> Hsla {
    let rgb24 = match index {
        0..=15 => match appearance {
            Appearance::Dark => DARK[index as usize],
            Appearance::Light => LIGHT[index as usize],
        },
        16..=231 => {
            let i = u32::from(index - 16);
            let component = |n: u32| if n == 0 { 0 } else { 55 + n * 40 };
            (component(i / 36) << 16) | (component(i / 6 % 6) << 8) | component(i % 6)
        }
        232..=255 => u32::from(8 + (index - 232) * 10) * 0x010101,
    };
    rgb(rgb24).into()
}

fn luminance(color: Hsla) -> f32 {
    let rgb = color.to_rgb();
    let linear = |value: f32| {
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

type Highlights = Vec<(Range<usize>, HighlightStyle)>;

struct TranscriptOutput {
    appearance: Appearance,
    text: String,
    ranges: Highlights,
    line: Vec<(char, HighlightStyle)>,
    cursor: usize,
    style: HighlightStyle,
    rendered_style: HighlightStyle,
    inverse: bool,
}

impl TranscriptOutput {
    fn parse(source: &str, appearance: Appearance) -> (String, Highlights) {
        let mut output = Self {
            appearance,
            text: String::with_capacity(source.len()),
            ranges: Vec::new(),
            line: Vec::new(),
            cursor: 0,
            style: HighlightStyle::default(),
            rendered_style: HighlightStyle::default(),
            inverse: false,
        };
        let mut parser = Parser::<anstyle_parse::Utf8Parser>::new();
        for byte in source.bytes() {
            parser.advance(&mut output, byte);
        }
        output.finish_line();
        (output.text, output.ranges)
    }

    fn finish_line(&mut self) {
        for (c, style) in self.line.drain(..) {
            let start = self.text.len();
            self.text.push(c);
            if style == HighlightStyle::default() || self.ranges.len() >= 2_000 {
                continue;
            }
            if let Some((range, previous)) = self.ranges.last_mut()
                && range.end == start
                && *previous == style
            {
                range.end = self.text.len();
                continue;
            }
            self.ranges.push((start..self.text.len(), style));
        }
        self.cursor = 0;
    }

    fn set_style(&mut self, params: &Params) {
        let mut codes = params.iter().flatten().copied();
        while let Some(code) = codes.next() {
            match code {
                0 => {
                    self.style = HighlightStyle::default();
                    self.inverse = false;
                }
                1 => self.style.font_weight = Some(FontWeight::SEMIBOLD),
                2 => self.style.fade_out = Some(0.35),
                3 => self.style.font_style = Some(FontStyle::Italic),
                4 => {
                    self.style.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    })
                }
                7 => self.inverse = true,
                9 => {
                    self.style.strikethrough = Some(StrikethroughStyle {
                        thickness: px(1.),
                        ..Default::default()
                    })
                }
                22 => {
                    self.style.font_weight = None;
                    self.style.fade_out = None;
                }
                23 => self.style.font_style = None,
                24 => self.style.underline = None,
                27 => self.inverse = false,
                29 => self.style.strikethrough = None,
                30..=37 => self.style.color = Some(indexed((code - 30) as u8, self.appearance)),
                90..=97 => self.style.color = Some(indexed((code - 82) as u8, self.appearance)),
                40..=47 => {
                    self.style.background_color = Some(indexed((code - 40) as u8, self.appearance))
                }
                100..=107 => {
                    self.style.background_color = Some(indexed((code - 92) as u8, self.appearance))
                }
                39 => self.style.color = None,
                49 => self.style.background_color = None,
                38 | 48 => {
                    let mut byte = || codes.next().and_then(|code| u8::try_from(code).ok());
                    let color = match byte() {
                        Some(5) => byte().map(|n| indexed(n, self.appearance)),
                        Some(2) => match (byte(), byte(), byte()) {
                            (Some(r), Some(g), Some(b)) => {
                                Some(rgb(u32::from_be_bytes([0, r, g, b])).into())
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(color) = color {
                        if code == 38 {
                            self.style.color = Some(color);
                        } else {
                            self.style.background_color = Some(color);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut style = self.style;
        if self.inverse {
            style.background_color = Some(
                self.style
                    .color
                    .unwrap_or_else(|| indexed(7, self.appearance)),
            );
            style.color = self.style.background_color;
        }
        if let Some(background) = style.background_color {
            let background = luminance(background);
            if style.color.is_none_or(|color| {
                let foreground = luminance(color);
                (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05) < 3.
            }) {
                style.color = Some(rgb(if background > 0.3 { 0x1f2328 } else { 0xffffff }).into());
            }
        }
        self.rendered_style = style;
    }
}

impl Perform for TranscriptOutput {
    fn print(&mut self, c: char) {
        if let Some(cell) = self.line.get_mut(self.cursor) {
            *cell = (c, self.rendered_style);
        } else {
            self.line.push((c, self.rendered_style));
        }
        self.cursor += 1;
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => {
                self.finish_line();
                self.text.push('\n');
            }
            b'\r' => self.cursor = 0,
            b'\t' => self.print('\t'),
            8 => self.cursor = self.cursor.saturating_sub(1),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: u8) {
        if ignore || !intermediates.is_empty() {
            return;
        }
        match action {
            b'm' => self.set_style(params),
            b'K' => match params
                .iter()
                .next()
                .and_then(|p| p.first())
                .copied()
                .unwrap_or(0)
            {
                0 => self.line.truncate(self.cursor),
                1 => {
                    let count = self.cursor + 1;
                    for cell in self.line.iter_mut().take(count) {
                        *cell = (' ', self.rendered_style);
                    }
                }
                2 => {
                    self.line.clear();
                    self.line.resize(self.cursor, (' ', self.rendered_style));
                }
                _ => {}
            },
            _ => {}
        }
    }
}

pub(super) fn styled(output: &str, theme: &Theme) -> StyledText {
    if !output
        .bytes()
        .any(|b| b.is_ascii_control() && b != b'\n' && b != b'\t')
    {
        return StyledText::new(output.to_owned());
    }
    let (text, ranges) = TranscriptOutput::parse(output, theme.appearance);
    StyledText::new(text).with_highlights(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_and_background_colors_keep_terminal_badges_legible() {
        let (text, runs) = TranscriptOutput::parse(
            "\x1b[7mPass\x1b[27m \x1b[48;2;0;0;0;38;2;4;4;4mFail",
            Appearance::Dark,
        );
        assert_eq!(text, "Pass Fail");
        assert_eq!(
            runs[0].1.background_color,
            Some(indexed(7, Appearance::Dark))
        );
        assert_eq!(runs[0].1.color, Some(rgb(0x1f2328).into()));
        assert_eq!(runs[1].1.color, Some(rgb(0xffffff).into()));
    }

    #[test]
    fn progress_control_characters_and_colors_are_rendered_as_text_runs() {
        let (text, runs) = TranscriptOutput::parse(
            "\x1b[31mUpdating…\r\x1b[2K\x1b[1;38;2;12;34;56m✓\x1b[0m done\r\n\x1b[38;5;160mStopped\x1b[0m",
            Appearance::Dark,
        );
        assert_eq!(text, "✓ done\nStopped");
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].0, 0.."✓".len());
        assert_eq!(runs[0].1.color, Some(rgb(0x0c2238).into()));
        assert_eq!(runs[0].1.font_weight, Some(FontWeight::SEMIBOLD));
        assert_eq!(runs[1].1.color, Some(rgb(0xd70000).into()));
    }
}
