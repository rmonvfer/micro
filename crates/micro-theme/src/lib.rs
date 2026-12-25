//! UI-independent theme palette schema, color math, and JSON theme parser.

pub mod color;
pub mod oklab;

pub use color::ansi256_to_rgb;
pub use color::parse_color;
pub use color::parse_color_function;
pub use color::parse_hex;
pub use color::rgb_to_ansi256;
pub use color::theme_for_rgb;
pub use color::TerminalTheme;
pub use color::ThemeColor;
pub use oklab::Rgb;

use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;

/// What the directory of user themes is called.
pub const THEMES_DIR: &str = "themes";

/// The name reserved for the theme built from the terminal's own colors.
pub const SYSTEM: &str = "system";

/// Where a user's own themes live under micro's configuration directory.
pub fn themes_dir() -> Option<PathBuf> {
    micro_dirs::config_dir().map(|dir| dir.join(THEMES_DIR))
}

/// The path a named user theme would live at.
pub fn path_for(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
        return None;
    }
    themes_dir().map(|dir| dir.join(format!("{name}.json")))
}

/// A parsed JSON theme file before mapping onto a concrete renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub name: String,
    pub appearance: Option<TerminalTheme>,
    pub colors: Vec<(String, ThemeColor)>,
}

/// Parses a theme file, resolving `vars` references and checking that every required token exists.
pub fn parse(contents: &str, required: &[&str]) -> Result<Parsed, String> {
    let document: Value =
        serde_json::from_str(contents).map_err(|error| format!("not valid JSON: {error}"))?;

    let name = document
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "a theme needs a name".to_string())?;
    if name.contains('/') {
        return Err(format!(
            "theme name {name:?} contains '/', which is reserved for the light/dark form"
        ));
    }
    if name == SYSTEM {
        return Err(format!(
            "theme name {SYSTEM:?} is reserved for the terminal's own colors"
        ));
    }

    let appearance = match document.get("appearance") {
        None | Some(Value::Null) => None,
        Some(Value::String(word)) if word == "dark" => Some(TerminalTheme::Dark),
        Some(Value::String(word)) if word == "light" => Some(TerminalTheme::Light),
        Some(other) => {
            return Err(format!(
                "appearance must be \"dark\" or \"light\", found {other}"
            ))
        }
    };

    let vars = document.get("vars").and_then(Value::as_object);
    let colors = document
        .get("colors")
        .and_then(Value::as_object)
        .ok_or_else(|| "a theme needs a colors block".to_string())?;

    let mut resolved = Vec::with_capacity(required.len());
    for token in required {
        let value = colors
            .get(*token)
            .or_else(|| {
                (*token == "thinkingMax")
                    .then(|| colors.get("thinkingXhigh"))
                    .flatten()
            })
            .ok_or_else(|| format!("missing color: {token}"))?;
        let color = resolve(value, vars, &mut HashSet::new())
            .map_err(|error| format!("{token}: {error}"))?;
        resolved.push(((*token).to_string(), color));
    }

    if let Some(export) = document.get("export").and_then(Value::as_object) {
        for token in ["pageBg", "cardBg", "infoBg"] {
            if let Some(value) = export.get(token) {
                let color = resolve(value, vars, &mut HashSet::new())
                    .map_err(|error| format!("{token}: {error}"))?;
                resolved.push((token.to_string(), color));
            }
        }
    }

    Ok(Parsed {
        name: name.to_string(),
        appearance,
        colors: resolved,
    })
}

fn resolve(
    value: &Value,
    vars: Option<&serde_json::Map<String, Value>>,
    seen: &mut HashSet<String>,
) -> Result<ThemeColor, String> {
    if let Some(index) = value.as_u64() {
        return u8::try_from(index)
            .map(ThemeColor::Indexed)
            .map_err(|_| format!("color index {index} is outside 0-255"));
    }

    let Some(text) = value.as_str() else {
        return Err(format!("expected a color, found {value}"));
    };

    if text.is_empty() {
        return Ok(ThemeColor::Reset);
    }
    if let Some(hex) = text.strip_prefix('#') {
        let (r, g, b) = parse_hex(hex)?;
        return Ok(ThemeColor::Rgb(r, g, b));
    }
    if let Some(color) = parse_color_function(text) {
        let (r, g, b) = color?;
        return Ok(ThemeColor::Rgb(r, g, b));
    }

    if !seen.insert(text.to_string()) {
        return Err(format!("circular variable reference: {text}"));
    }
    let next = vars
        .and_then(|vars| vars.get(text))
        .ok_or_else(|| format!("unknown variable: {text}"))?;
    resolve(next, vars, seen)
}

macro_rules! tokens {
    ($($(#[$note:meta])* $field:ident => $name:literal),* $(,)?) => {
        /// A UI-independent theme palette containing all semantic color tokens.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct Theme {
            pub name: String,
            pub appearance: TerminalTheme,
            $($(#[$note])* pub $field: ThemeColor,)*
            pub surface: ThemeColor,
            pub status: ThemeColor,
            pub user: ThemeColor,
            pub info_bg: ThemeColor,
        }

        impl Theme {
            /// Every token name, in schema order.
            pub const TOKEN_NAMES: &'static [&'static str] = &[$($name),*];

            pub fn token(&self, name: &str) -> Option<ThemeColor> {
                match name {
                    $($name => Some(self.$field),)*
                    "cardBg" => Some(self.surface),
                    "pageBg" => Some(self.status),
                    "infoBg" => Some(self.info_bg),
                    _ => None,
                }
            }

            pub fn token_rgb(&self, name: &str) -> Option<Rgb> {
                self.token(name)?.to_rgb()
            }

            /// The name of the theme a file declares, validating its schema.
            pub fn user_theme_name(contents: &str) -> Result<String, String> {
                parse(contents, Theme::TOKEN_NAMES).map(|parsed| parsed.name)
            }

            /// Parse a full theme palette from the schema's JSON representation.
            pub fn from_json(contents: &str) -> Result<Self, String> {
                let parsed = parse(contents, Theme::TOKEN_NAMES)?;
                let lookup = |token: &str| {
                    parsed
                        .colors
                        .iter()
                        .find(|(name, _)| name == token)
                        .map(|(_, color)| *color)
                        .unwrap_or(ThemeColor::Reset)
                };
                let appearance = parsed.appearance.unwrap_or(match lookup("text") {
                    ThemeColor::Rgb(r, g, b) => match theme_for_rgb((r, g, b)) {
                        TerminalTheme::Light => TerminalTheme::Dark,
                        TerminalTheme::Dark => TerminalTheme::Light,
                    },
                    _ => TerminalTheme::Dark,
                });

                Ok(Theme {
                    name: parsed.name,
                    appearance,
                    $($field: lookup($name),)*
                    surface: lookup("cardBg"),
                    status: lookup("pageBg"),
                    user: lookup("border"),
                    info_bg: lookup("infoBg"),
                })
            }
        }
    };
}

tokens! {
    accent => "accent",
    border => "border",
    border_accent => "borderAccent",
    border_muted => "borderMuted",
    success => "success",
    error => "error",
    warning => "warning",
    muted => "muted",
    dim => "dim",
    text => "text",
    thinking_text => "thinkingText",

    selected_bg => "selectedBg",
    user_message_bg => "userMessageBg",
    user_message_text => "userMessageText",
    custom_message_bg => "customMessageBg",
    custom_message_text => "customMessageText",
    custom_message_label => "customMessageLabel",
    tool_pending_bg => "toolPendingBg",
    tool_success_bg => "toolSuccessBg",
    tool_error_bg => "toolErrorBg",
    tool_title => "toolTitle",
    tool_output => "toolOutput",

    md_heading => "mdHeading",
    md_link => "mdLink",
    md_link_url => "mdLinkUrl",
    md_code => "mdCode",
    md_code_block => "mdCodeBlock",
    md_code_block_border => "mdCodeBlockBorder",
    md_quote => "mdQuote",
    md_quote_border => "mdQuoteBorder",
    md_hr => "mdHr",
    md_list_bullet => "mdListBullet",

    tool_diff_added => "toolDiffAdded",
    tool_diff_removed => "toolDiffRemoved",
    tool_diff_context => "toolDiffContext",

    syntax_comment => "syntaxComment",
    syntax_keyword => "syntaxKeyword",
    syntax_function => "syntaxFunction",
    syntax_variable => "syntaxVariable",
    syntax_string => "syntaxString",
    syntax_number => "syntaxNumber",
    syntax_type => "syntaxType",
    syntax_operator => "syntaxOperator",
    syntax_punctuation => "syntaxPunctuation",

    thinking_off => "thinkingOff",
    thinking_minimal => "thinkingMinimal",
    thinking_low => "thinkingLow",
    thinking_medium => "thinkingMedium",
    thinking_high => "thinkingHigh",
    thinking_xhigh => "thinkingXhigh",
    thinking_max => "thinkingMax",

    bash_mode => "bashMode",
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_theme_json() -> String {
        let mut colors = serde_json::Map::new();
        for token in Theme::TOKEN_NAMES {
            let value = match *token {
                "accent" => "brand",
                "text" => "#e5e7eb",
                "border" => "oklch(65% 0.08 240deg)",
                _ => "#1f2937",
            };
            colors.insert((*token).to_string(), Value::String(value.to_string()));
        }
        serde_json::json!({
            "name": "nord-custom",
            "vars": { "brand": "#88c0d0" },
            "colors": colors,
            "export": { "cardBg": "#2e3440" }
        })
        .to_string()
    }

    #[test]
    fn parses_full_theme_json_and_resolves_vars_and_oklch() {
        let json = sample_theme_json();
        assert_eq!(Theme::user_theme_name(&json).unwrap(), "nord-custom");

        let theme = Theme::from_json(&json).unwrap();
        assert_eq!(theme.name, "nord-custom");
        assert_eq!(theme.appearance, TerminalTheme::Dark);
        assert_eq!(theme.token_rgb("accent"), Some((0x88, 0xc0, 0xd0)));
        assert_eq!(theme.token_rgb("cardBg"), Some((0x2e, 0x34, 0x40)));
        assert!(theme.token_rgb("border").is_some());
    }

    #[test]
    fn rejects_reserved_and_circular_theme_definitions() {
        let reserved = r##"{"name":"system","colors":{}}"##;
        assert!(parse(reserved, &[]).is_err());

        let circular = r##"{"name":"bad","vars":{"a":"b","b":"a"},"colors":{"accent":"a"}}"##;
        let err = parse(circular, &["accent"]).unwrap_err();
        assert!(err.contains("circular"), "{err}");
    }
}
