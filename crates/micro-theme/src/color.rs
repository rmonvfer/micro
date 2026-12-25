//! UI-independent color types and parsers (hex, OKLCH, OKHSL, ANSI 256).

use crate::oklab;
use crate::oklab::Rgb;

/// A UI-neutral color value that maps cleanly to both terminal and GPU renderers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeColor {
    Rgb(u8, u8, u8),
    Indexed(u8),
    #[default]
    Reset,
}

impl ThemeColor {
    /// Convert this color to an sRGB triple, resolving 256-color palette indices.
    pub fn to_rgb(self) -> Option<Rgb> {
        match self {
            ThemeColor::Rgb(r, g, b) => Some((r, g, b)),
            ThemeColor::Indexed(index) => Some(ansi256_to_rgb(index)),
            ThemeColor::Reset => None,
        }
    }
}

/// Whether a background is light or dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalTheme {
    Dark,
    Light,
}

/// Classify an sRGB background color as light or dark using WCAG relative luminance.
pub fn theme_for_rgb((r, g, b): Rgb) -> TerminalTheme {
    if relative_luminance(r, g, b) >= 0.5 {
        TerminalTheme::Light
    } else {
        TerminalTheme::Dark
    }
}

fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
    let linear = |channel: u8| {
        let value = channel as f64 / 255.0;
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// A 256-color palette index as RGB.
pub fn ansi256_to_rgb(index: u8) -> Rgb {
    const BASIC: [Rgb; 16] = [
        (0x00, 0x00, 0x00),
        (0x80, 0x00, 0x00),
        (0x00, 0x80, 0x00),
        (0x80, 0x80, 0x00),
        (0x00, 0x00, 0x80),
        (0x80, 0x00, 0x80),
        (0x00, 0x80, 0x80),
        (0xc0, 0xc0, 0xc0),
        (0x80, 0x80, 0x80),
        (0xff, 0x00, 0x00),
        (0x00, 0xff, 0x00),
        (0xff, 0xff, 0x00),
        (0x00, 0x00, 0xff),
        (0xff, 0x00, 0xff),
        (0x00, 0xff, 0xff),
        (0xff, 0xff, 0xff),
    ];

    if index < 16 {
        return BASIC[index as usize];
    }
    if index < 232 {
        let cube = index as u16 - 16;
        let step = |n: u16| if n == 0 { 0 } else { (55 + n * 40) as u8 };
        return (step(cube / 36), step((cube % 36) / 6), step(cube % 6));
    }
    let gray = 8 + (index as u16 - 232) * 10;
    (gray as u8, gray as u8, gray as u8)
}

/// The 256-color palette index nearest an RGB color.
pub fn rgb_to_ansi256((r, g, b): Rgb) -> u8 {
    let distance = |index: u8| {
        let (x, y, z) = ansi256_to_rgb(index);
        let delta = |a: u8, b: u8| (a as i32 - b as i32).pow(2);
        delta(r, x) + delta(g, y) + delta(b, z)
    };
    let level = |channel: u8| match channel {
        0..=47 => 0,
        48..=114 => 1,
        value => (value as u16 - 35) / 40,
    } as u8;
    let cube = 16 + 36 * level(r) + 6 * level(g) + level(b);

    let average = (r as u16 + g as u16 + b as u16) / 3;
    let gray = 232 + (average.saturating_sub(3) / 10).min(23) as u8;

    if distance(gray) < distance(cube) {
        gray
    } else {
        cube
    }
}

/// Parse a three- or six-digit hex string (with or without leading `#`).
pub fn parse_hex(text: &str) -> Result<Rgb, String> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    if !matches!(hex.len(), 3 | 6) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("#{hex} is not a three- or six-digit hex color"));
    }
    let digits: String = match hex.len() {
        3 => hex.chars().flat_map(|digit| [digit, digit]).collect(),
        _ => hex.to_string(),
    };
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).unwrap_or_default();
    Ok((channel(0), channel(2), channel(4)))
}

/// Parse an `oklch(L C H)` or `okhsl(H S L)` color function.
/// Lightness and saturation accept fractions or `%`; hue accepts degrees with optional `deg`.
pub fn parse_color_function(text: &str) -> Option<Result<Rgb, String>> {
    let lower = text.trim().to_ascii_lowercase();
    let (kind, inner) = lower
        .strip_prefix("oklch(")
        .map(|rest| ("oklch", rest))
        .or_else(|| lower.strip_prefix("okhsl(").map(|rest| ("okhsl", rest)))?;
    let Some(inner) = inner.strip_suffix(')') else {
        return Some(Err(format!("{text} is missing its closing parenthesis")));
    };
    let parts: Vec<&str> = inner.split_whitespace().collect();
    if parts.len() != 3 {
        return Some(Err(format!("{text} needs three values")));
    }
    let number = |part: &str| part.parse::<f64>().ok().filter(|value| value.is_finite());
    let fraction = |part: &str| match part.strip_suffix('%') {
        Some(percent) => number(percent).map(|value| value / 100.0),
        None => number(part),
    };
    let degrees = |part: &str| number(part.strip_suffix("deg").unwrap_or(part));
    let invalid = || Err(format!("{text} is not a valid {kind} color"));

    let rgb = match kind {
        "oklch" => {
            let (Some(lightness), Some(chroma), Some(hue)) =
                (fraction(parts[0]), number(parts[1]), degrees(parts[2]))
            else {
                return Some(invalid());
            };
            if !(0.0..=1.0).contains(&lightness) || chroma < 0.0 {
                return Some(invalid());
            }
            oklab::oklch_to_rgb(lightness, chroma, hue)
        }
        _ => {
            let (Some(hue), Some(saturation), Some(lightness)) =
                (degrees(parts[0]), fraction(parts[1]), fraction(parts[2]))
            else {
                return Some(invalid());
            };
            if !(0.0..=1.0).contains(&saturation) || !(0.0..=1.0).contains(&lightness) {
                return Some(invalid());
            }
            oklab::okhsl_to_rgb(hue, saturation, lightness)
        }
    };
    Some(Ok(rgb))
}

/// Parse a standalone color string (`#rgb`, `#rrggbb`, `oklch(...)`, or `okhsl(...)`).
pub fn parse_color(text: &str) -> Result<Rgb, String> {
    let trimmed = text.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some(result) = parse_color_function(trimmed) {
        return result;
    }
    Err(format!("unsupported color format: {text}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_oklch_and_okhsl_with_units() {
        assert_eq!(parse_hex("#8abeb7").unwrap(), (0x8a, 0xbe, 0xb7));
        assert_eq!(parse_hex("0af").unwrap(), (0x00, 0xaa, 0xff));
        assert!(parse_hex("1234").is_err());

        let a = parse_color("oklch(0.7 0.12 180)").unwrap();
        let b = parse_color("oklch(70% 0.12 180deg)").unwrap();
        assert_eq!(a, b);

        let c = parse_color("okhsl(210deg 60% 50%)").unwrap();
        let d = parse_color("okhsl(210 0.6 0.5)").unwrap();
        assert_eq!(c, d);
    }

    #[test]
    fn classifies_light_and_dark_backgrounds() {
        assert_eq!(theme_for_rgb((255, 255, 255)), TerminalTheme::Light);
        assert_eq!(theme_for_rgb((18, 18, 22)), TerminalTheme::Dark);
    }
}
