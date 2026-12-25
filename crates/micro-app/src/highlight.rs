//! Syntax highlighting for code blocks and diffs.
//!
//! Uses syntect's bundled grammars and themes. Only foreground colors and
//! bold/italic styles are taken from the syntect theme; backgrounds and the
//! default text color come from the app theme so highlighted code blends in.

use std::{cell::RefCell, collections::VecDeque, ops::Range, path::Path, sync::OnceLock};

use gpui::{FontStyle, FontWeight, HighlightStyle, Rgba};
use syntect::{
    easy::HighlightLines,
    highlighting::{self, ThemeSet},
    parsing::{SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

use crate::theme::{Appearance, Theme};

const DARK_THEME: &str = "base16-ocean.dark";
const LIGHT_THEME: &str = "InspiredGitHub";

/// Common fence tokens that syntect's bundled grammars do not recognize,
/// mapped to the closest bundled grammar.
const LANGUAGE_ALIASES: [(&str, &str); 10] = [
    ("typescript", "js"),
    ("ts", "js"),
    ("tsx", "js"),
    ("jsx", "js"),
    ("mjs", "js"),
    ("cjs", "js"),
    ("shell", "bash"),
    ("console", "bash"),
    ("zsh", "bash"),
    ("jsonc", "json"),
];

fn syntax_set() -> &'static SyntaxSet {
    static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme_set() -> &'static ThemeSet {
    static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();
    THEME_SET.get_or_init(ThemeSet::load_defaults)
}

fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    let language = language.trim();
    if language.is_empty() {
        return None;
    }
    let syntaxes = syntax_set();
    let lowercase = language.to_ascii_lowercase();
    let token = LANGUAGE_ALIASES
        .iter()
        .find(|(alias, _)| *alias == lowercase)
        .map_or(lowercase.as_str(), |(_, target)| *target);
    syntaxes
        .find_syntax_by_token(token)
        .or_else(|| syntaxes.find_syntax_by_token(language))
}

type Spans = Vec<(Range<usize>, HighlightStyle)>;

struct HighlightedBlock {
    code: Box<str>,
    syntax: &'static SyntaxReference,
    appearance: Appearance,
    spans: Spans,
}

impl HighlightedBlock {
    fn bytes(&self) -> usize {
        self.code.len() + std::mem::size_of_val(self.spans.as_slice())
    }
}

// Scrolling and editing the composer redraw the same code blocks each frame.
// Bound both source and span storage, and never lock a background highlighter.
thread_local! {
    static BLOCKS: RefCell<VecDeque<HighlightedBlock>> = const { RefCell::new(VecDeque::new()) };
}

/// Highlight `code` written in `language` (a fence token, file extension, or
/// grammar name). Returns sorted, non-overlapping byte ranges into `code`;
/// unknown languages yield no highlights.
pub fn highlight(
    code: &str,
    language: Option<&str>,
    theme: &Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(syntax) = language.and_then(find_syntax) else {
        return Vec::new();
    };
    const BUDGET: usize = 2 * 1024 * 1024;
    if let Some(spans) = BLOCKS.with_borrow_mut(|blocks| {
        let index = blocks.iter().position(|block| {
            std::ptr::eq(block.syntax, syntax)
                && block.appearance == theme.appearance
                && block.code.as_ref() == code
        })?;
        let block = blocks.remove(index)?;
        let spans = block.spans.clone();
        blocks.push_front(block);
        Some(spans)
    }) {
        return spans;
    }
    let spans = highlight_block(code, syntax, theme);
    let bytes = code.len() + std::mem::size_of_val(spans.as_slice());
    if bytes <= BUDGET / 4 {
        BLOCKS.with_borrow_mut(|blocks| {
            let mut used = blocks.iter().map(HighlightedBlock::bytes).sum::<usize>();
            while blocks.len() >= 128 || used + bytes > BUDGET {
                let Some(oldest) = blocks.pop_back() else {
                    break;
                };
                used -= oldest.bytes();
            }
            blocks.push_front(HighlightedBlock {
                syntax,
                appearance: theme.appearance,
                code: code.into(),
                spans: spans.clone(),
            });
        });
    }
    spans
}

fn highlight_block(code: &str, syntax: &SyntaxReference, theme: &Theme) -> Spans {
    let theme_name = match theme.appearance {
        Appearance::Dark => DARK_THEME,
        Appearance::Light => LIGHT_THEME,
    };
    let Some(syntect_theme) = theme_set().themes.get(theme_name) else {
        log::error!("syntect theme \"{theme_name}\" is missing");
        return Vec::new();
    };
    let default_foreground = syntect_theme.settings.foreground;

    let mut highlighter = HighlightLines::new(syntax, syntect_theme);
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut offset = 0;
    for line in LinesWithEndings::from(code) {
        let regions = match highlighter.highlight_line(line, syntax_set()) {
            Ok(regions) => regions,
            Err(error) => {
                log::warn!("syntax highlighting failed: {error}");
                return highlights;
            }
        };
        for (style, text) in regions {
            let range = offset..offset + text.len();
            offset = range.end;
            if text.trim().is_empty() {
                continue;
            }
            let Some(highlight) = to_highlight_style(style, default_foreground) else {
                continue;
            };
            match highlights.last_mut() {
                Some((last_range, last_style))
                    if last_range.end == range.start && *last_style == highlight =>
                {
                    last_range.end = range.end;
                }
                _ => highlights.push((range, highlight)),
            }
        }
    }
    highlights
}

/// Convert a syntect style, leaving text in the theme's default foreground
/// unstyled so it takes the app's text color.
fn to_highlight_style(
    style: highlighting::Style,
    default_foreground: Option<highlighting::Color>,
) -> Option<HighlightStyle> {
    let bold = style.font_style.contains(highlighting::FontStyle::BOLD);
    let italic = style.font_style.contains(highlighting::FontStyle::ITALIC);
    let is_default_color = default_foreground == Some(style.foreground);
    if is_default_color && !bold && !italic {
        return None;
    }
    let foreground = style.foreground;
    Some(HighlightStyle {
        color: (!is_default_color).then(|| {
            Rgba {
                r: foreground.r as f32 / 255.,
                g: foreground.g as f32 / 255.,
                b: foreground.b as f32 / 255.,
                a: foreground.a as f32 / 255.,
            }
            .into()
        }),
        font_weight: bold.then_some(FontWeight::BOLD),
        font_style: italic.then_some(FontStyle::Italic),
        ..HighlightStyle::default()
    })
}

/// The highlighting language for a file path, taken from its extension or,
/// for extensionless files such as `Makefile`, its file name.
pub fn language_for_path(path: &str) -> Option<String> {
    let path = Path::new(path);
    let token = path
        .extension()
        .or_else(|| path.file_name())?
        .to_str()?
        .to_string();
    find_syntax(&token).map(|_| token)
}

/// Split sorted, non-overlapping highlights over lines joined with `\n`
/// into per-line highlights with line-relative ranges.
pub(super) fn split_by_line(
    ranges: &[(Range<usize>, HighlightStyle)],
    line_lengths: impl Iterator<Item = usize>,
) -> Vec<Vec<(Range<usize>, HighlightStyle)>> {
    let mut lines = Vec::new();
    let mut next = 0;
    let mut start = 0;
    for length in line_lengths {
        let end = start + length;
        let mut line = Vec::new();
        while let Some((range, style)) = ranges.get(next) {
            if range.start >= end {
                break;
            }
            let clipped = range.start.max(start)..range.end.min(end);
            if clipped.start < clipped.end {
                line.push((clipped.start - start..clipped.end - start, *style));
            }
            // A range reaching past this line and its newline continues on
            // the next one.
            if range.end > end + 1 {
                break;
            }
            next += 1;
        }
        lines.push(line);
        start = end + 1;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{StatusColors, TerminalColors, ThemeSource};
    use gpui::{hsla, px};
    use libghostty_vt::style::RgbColor;

    fn test_theme(appearance: Appearance) -> Theme {
        let color = hsla(0., 0., 0.5, 1.);
        let black = RgbColor { r: 0, g: 0, b: 0 };
        Theme {
            name: "Test".into(),
            appearance,
            source: ThemeSource::Bundled,
            ui_density: Default::default(),
            ui_rem_size: px(16.),
            surface: color,
            elevated_surface: color,
            glass_opacity: 80,
            title_bar: color,
            status_bar: color,
            panel_background: color,
            tab_bar_background: color,
            tab_active_background: color,
            tab_inactive_background: color,
            border: color,
            border_variant: color,
            border_focused: color,
            element_background: color,
            ghost_hover: color,
            ghost_element_active: color,
            ghost_selected: color,
            scrollbar_thumb: color,
            controls: crate::theme::ControlColors::new(color, color, color, color),
            content: None,
            text: color,
            text_muted: color,
            text_placeholder: color,
            text_accent: color,
            editor_background: color,
            status: StatusColors {
                success: color,
                warning: color,
                error: color,
            },
            terminal: TerminalColors {
                background: black,
                foreground: black,
                cursor: black,
                ansi: [black; 16],
            },
        }
    }

    #[test]
    fn cached_blocks_follow_source_grammar_and_appearance() {
        let code = "fn main() { let n = 123; }";
        for appearance in [Appearance::Dark, Appearance::Light, Appearance::Dark] {
            let theme = test_theme(appearance);
            for (text, language) in [
                (code, "rust"),
                (code, "js"),
                ("fn foo() {}", "rust"),
                (code, "rust"),
            ] {
                assert_eq!(
                    highlight(text, Some(language), &theme),
                    highlight_block(text, find_syntax(language).unwrap(), &theme)
                );
            }
        }
        for index in 0..150 {
            highlight(
                &format!("let item = {index};"),
                Some("rust"),
                &test_theme(Appearance::Light),
            );
        }
        BLOCKS.with_borrow(|blocks| assert!(blocks.len() <= 128));
    }

    #[test]
    fn bundled_themes_exist() {
        assert!(theme_set().themes.contains_key(DARK_THEME));
        assert!(theme_set().themes.contains_key(LIGHT_THEME));
    }

    #[test]
    fn rust_code_is_highlighted_within_bounds() {
        let code = "fn main() {\n    let café = \"naïve\"; // ünïcode\n}\n";
        for appearance in [Appearance::Dark, Appearance::Light] {
            let highlights = highlight(code, Some("rust"), &test_theme(appearance));
            assert!(!highlights.is_empty());
            let mut previous_end = 0;
            for (range, style) in &highlights {
                assert!(range.start >= previous_end);
                assert!(range.start < range.end);
                assert!(range.end <= code.len());
                assert!(code.is_char_boundary(range.start));
                assert!(code.is_char_boundary(range.end));
                assert!(style.background_color.is_none());
                previous_end = range.end;
            }
        }
    }

    #[test]
    fn language_lookup_is_case_insensitive() {
        let theme = test_theme(Appearance::Dark);
        assert!(!highlight("fn main() {}", Some("RS"), &theme).is_empty());
        assert!(!highlight("fn main() {}", Some("Rust"), &theme).is_empty());
        assert!(!highlight("const a = 1;", Some("ts"), &theme).is_empty());
    }

    #[test]
    fn unknown_language_is_not_highlighted() {
        let theme = test_theme(Appearance::Dark);
        assert!(highlight("fn main() {}", Some("not-a-language"), &theme).is_empty());
        assert!(highlight("fn main() {}", None, &theme).is_empty());
        assert!(highlight("fn main() {}", Some(""), &theme).is_empty());
    }

    #[test]
    fn languages_resolve_from_paths() {
        assert_eq!(language_for_path("src/main.rs").as_deref(), Some("rs"));
        assert_eq!(language_for_path("web/app.tsx").as_deref(), Some("tsx"));
        assert_eq!(language_for_path("Makefile").as_deref(), Some("Makefile"));
        assert_eq!(language_for_path("notes.unknownext"), None);
        assert_eq!(language_for_path(""), None);
    }
}
