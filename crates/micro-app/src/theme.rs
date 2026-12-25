//! Colors, fonts, and sizes for the app chrome and terminal.
//!
//! Themes come from three places: Zed-format theme files bundled with the
//! app (all MIT licensed, see `assets/themes/LICENSES`), the themes that ship with Ghostty
//! when it is installed, and user theme files in the config directory.
//! Ghostty themes only describe terminal colors, so their interface colors
//! are derived by blending the terminal background toward its foreground.

mod controls;
pub(super) use controls::ControlColors;
mod elevation;
mod palettes;
pub mod sizes;
mod spacing;
pub use elevation::{elevated, Elevation};
#[cfg(test)]
pub(crate) use palettes::install_test_theme;
pub use palettes::{apply, choose, import, preferences, save_document, ThemeDocument};
#[cfg(all(test, feature = "dev-control"))]
pub use sizes::TITLE_BAR_MIN_HEIGHT;
pub use sizes::{
    title_bar_height, title_bar_height_at_rem, ButtonSize, IconSize, LabelSize,
    PANEL_HEADER_HEIGHT, TAB_BAR_HEIGHT,
};
pub use spacing::DynamicSpacing;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{anyhow, Context as _, Result};
use gpui::{
    px, App, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Global, Hsla, Pixels, Rems,
    Rgba, SharedString,
};
use libghostty_vt::style::RgbColor;
use serde::Deserialize;

use crate::settings::{SettingsStore, UiDensity};

/// Primary terminal font family, with fallbacks that ship with macOS.
pub const FONT_FAMILY: &str = "JetBrainsMono Nerd Font";
const FONT_FALLBACKS: [&str; 2] = ["JetBrains Mono", "Menlo"];
/// Bundled font for interface chrome.
pub const UI_FONT_FAMILY: &str = "IBM Plex Sans";

pub const SIDEBAR_WIDTH: Pixels = px(256.);
pub const SIDEBAR_MIN_WIDTH: Pixels = px(208.);
/// Floating menus stay below the native window controls.
pub const POPUP_MARGINS: gpui::Edges<Pixels> = gpui::Edges {
    top: px(0.),
    left: px(8.),
    right: px(8.),
    bottom: px(8.),
};
/// Horizontal space reserved for the macOS traffic lights.
pub const TRAFFIC_LIGHT_PADDING: Pixels = px(78.);

pub const DEFAULT_THEME: &str = "T3 Code Dark";

const BUNDLED_THEME_FILES: [&str; 13] = [
    include_str!("../assets/app/themes/one.json"),
    include_str!("../assets/app/themes/ayu.json"),
    include_str!("../assets/app/themes/gruvbox.json"),
    include_str!("../assets/app/themes/catppuccin.json"),
    include_str!("../assets/app/themes/tokyo-night.json"),
    include_str!("../assets/app/themes/rose-pine.json"),
    include_str!("../assets/app/themes/github.json"),
    include_str!("../assets/app/themes/dracula.json"),
    include_str!("../assets/app/themes/nord.json"),
    include_str!("../assets/app/themes/everforest.json"),
    include_str!("../assets/app/themes/kanagawa.json"),
    include_str!("../assets/app/themes/solarized.json"),
    include_str!("../assets/app/themes/vesper.json"),
];
const GHOSTTY_THEME_DIRS: [&str; 1] =
    ["/Applications/Ghostty.app/Contents/Resources/ghostty/themes"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeSource {
    Bundled,
    User,
    Ghostty,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalColors {
    pub background: RgbColor,
    pub foreground: RgbColor,
    pub cursor: RgbColor,
    pub ansi: [RgbColor; 16],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: SharedString,
    pub appearance: Appearance,
    pub source: ThemeSource,
    pub controls: ControlColors,
    pub content: Option<ContentColors>,
    pub ui_density: UiDensity,
    pub ui_rem_size: Pixels,
    pub surface: Hsla,
    pub elevated_surface: Hsla,
    pub glass_opacity: u8,
    pub title_bar: Hsla,
    pub status_bar: Hsla,
    pub panel_background: Hsla,
    pub tab_bar_background: Hsla,
    pub tab_active_background: Hsla,
    pub tab_inactive_background: Hsla,
    pub border: Hsla,
    pub border_variant: Hsla,
    pub border_focused: Hsla,
    pub element_background: Hsla,
    pub ghost_hover: Hsla,
    pub ghost_element_active: Hsla,
    pub ghost_selected: Hsla,
    pub scrollbar_thumb: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_placeholder: Hsla,
    pub text_accent: Hsla,
    /// Background of the code editor area; often matches `surface`.
    pub editor_background: Hsla,
    pub status: StatusColors,
    pub terminal: TerminalColors,
}

/// Content roles supplied by a theme file with separately authored message and code colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentColors {
    message_surface: Hsla,
    message_foreground: Hsla,
    code_foreground: Hsla,
    composer_surface: Hsla,
    sidebar_foreground: Hsla,
    sidebar_muted_foreground: Hsla,
    error_foreground: Hsla,
    error_surface: Hsla,
}

/// Colors that signal an outcome, read from Zed's `success`, `warning`, and
/// `error` keys when present and otherwise taken from the ANSI palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusColors {
    pub success: Hsla,
    pub warning: Hsla,
    pub error: Hsla,
}

/// Smallest per-channel difference at which two colors read as distinct.
const DISTINCT_COLOR_THRESHOLD: f32 = 0.02;

impl Theme {
    pub fn spacing(&self, spacing: DynamicSpacing) -> Rems {
        spacing.for_density(self.ui_density)
    }

    pub fn text_disabled(&self) -> Hsla {
        self.text_placeholder.opacity(0.5)
    }

    pub fn terminal_background(&self) -> Hsla {
        to_hsla(self.terminal.background)
    }

    pub fn success(&self) -> Hsla {
        self.status.success
    }

    pub fn warning(&self) -> Hsla {
        self.status.warning
    }

    pub fn error(&self) -> Hsla {
        self.status.error
    }

    pub fn error_foreground(&self) -> Hsla {
        self.content
            .map_or(self.status.error, |colors| colors.error_foreground)
    }

    pub fn error_surface(&self) -> Hsla {
        self.content.map_or_else(
            || self.surface.blend(self.status.error.opacity(0.10)),
            |colors| self.surface.blend(colors.error_surface),
        )
    }

    pub fn card_surface(&self) -> Hsla {
        self.controls.input_fill
    }

    /// Subtle, uniform 1px structural border for cards, panes, menus, code blocks, and dividers.
    /// Guaranteed visible even on pitch-black dark themes where `border_variant` is near-black.
    pub fn hairline(&self) -> Hsla {
        let floor = self.surface.blend(self.text.opacity(match self.appearance {
            Appearance::Light => 0.09,
            Appearance::Dark => 0.12,
        }));
        let authored = self.surface.blend(self.border_variant);
        if controls::contrast(self.surface, authored) >= controls::contrast(self.surface, floor) {
            authored
        } else {
            floor
        }
    }

    /// Crisp 1px perimeter border for interactive controls (buttons, inputs, selects, search bars).
    pub fn control_border(&self) -> Hsla {
        let floor = self.surface.blend(self.text.opacity(match self.appearance {
            Appearance::Light => 0.14,
            Appearance::Dark => 0.16,
        }));
        let authored = self.surface.blend(self.controls.input_border);
        if controls::contrast(self.surface, authored) >= controls::contrast(self.surface, floor) {
            authored
        } else {
            floor
        }
    }

    /// Resting fill for bordered interactive buttons and select triggers.
    pub fn control_fill(&self) -> Hsla {
        match self.appearance {
            Appearance::Light => self.elevated_surface,
            Appearance::Dark => self.surface.blend(self.text.opacity(0.065)),
        }
    }

    /// Hover fill for buttons, toolbar icons, menu rows, tabs, and list items.
    pub fn control_hover(&self) -> Hsla {
        self.surface.blend(self.text.opacity(match self.appearance {
            Appearance::Light => 0.06,
            Appearance::Dark => 0.105,
        }))
    }

    /// Active / pressed / selected fill for controls and rows.
    pub fn control_active(&self) -> Hsla {
        self.surface.blend(self.text.opacity(match self.appearance {
            Appearance::Light => 0.095,
            Appearance::Dark => 0.15,
        }))
    }

    /// Tonal fill for micro badges, keycaps, and inline code pills.
    pub fn badge_fill(&self) -> Hsla {
        self.surface.blend(self.text.opacity(match self.appearance {
            Appearance::Light => 0.055,
            Appearance::Dark => 0.085,
        }))
    }

    pub fn menu_surface(&self) -> Hsla {
        let opacity = f32::from(self.glass_opacity) / 100.;
        self.surface
            .blend(self.elevated_surface.opacity(0.18 + 0.82 * opacity))
    }

    /// Use the authored message fill, or derive one from an editor palette.
    pub fn user_bubble(&self) -> Hsla {
        self.content.map_or_else(
            || self.surface_variant(self.element_background, 0.06),
            |colors| colors.message_surface,
        )
    }

    pub fn message_foreground(&self) -> Hsla {
        self.content
            .map_or(self.text, |colors| colors.message_foreground)
    }

    pub fn composer_surface(&self) -> Hsla {
        let fill = self
            .content
            .map_or(self.elevated_surface, |colors| colors.composer_surface);
        self.surface
            .blend(fill.opacity(f32::from(self.glass_opacity) / 100.))
    }

    pub fn code_foreground(&self) -> Hsla {
        self.content
            .map_or(self.text, |colors| colors.code_foreground)
    }

    /// Code palettes may deliberately give code and canvas the same background.
    pub fn code_background(&self) -> Hsla {
        if self.content.is_some() {
            self.editor_background
        } else {
            self.surface_variant(self.editor_background, 0.09)
        }
    }

    /// `candidate` composited over `surface` if the result is visibly
    /// different from `surface`, otherwise `surface` tinted toward `text`.
    fn surface_variant(&self, candidate: Hsla, tint: f32) -> Hsla {
        let composited = self.surface.blend(candidate);
        if is_distinct(composited, self.surface) {
            composited
        } else {
            self.surface.blend(self.text.opacity(tint))
        }
    }
}

fn is_distinct(a: Hsla, b: Hsla) -> bool {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    [(a.r, b.r), (a.g, b.g), (a.b, b.b)]
        .iter()
        .any(|(x, y)| (x - y).abs() >= DISTINCT_COLOR_THRESHOLD)
}

/// Every theme available to pick from, in display order.
pub struct ThemeRegistry {
    themes: Vec<Arc<Theme>>,
    pub documents: Vec<Arc<ThemeDocument>>,
}

impl Global for ThemeRegistry {}

impl ThemeRegistry {
    pub fn themes(cx: &App) -> &[Arc<Theme>] {
        &cx.global::<Self>().themes
    }

    pub fn find(&self, name: &str) -> Option<Arc<Theme>> {
        self.themes
            .iter()
            .find(|theme| theme.name.as_ref() == name)
            .cloned()
    }
}

/// The theme currently applied to the interface and terminals.
pub struct ActiveTheme(Arc<Theme>);

impl Global for ActiveTheme {}

pub trait ActiveThemeExt {
    fn theme(&self) -> &Arc<Theme>;
}

impl ActiveThemeExt for App {
    fn theme(&self) -> &Arc<Theme> {
        &self.global::<ActiveTheme>().0
    }
}

/// Load every theme, activate the one named in settings, and follow
/// settings changes. Must run after the settings store is initialized.
pub fn init(cx: &mut App) {
    cx.set_global(palettes::registry());
    apply(cx);
    cx.observe_global::<SettingsStore>(apply).detach();
}

/// Rescan the theme library and apply changes to the chosen palette.
pub fn reload_themes(cx: &mut App) {
    cx.set_global(palettes::registry());
    apply(cx);
}

/// Make the named theme the one in use, and say whether there is one by that name.
pub fn select_theme(name: &str, cx: &mut App) -> bool {
    let Some(theme) = cx.global::<ThemeRegistry>().find(name) else {
        return false;
    };
    choose(cx, |prefs| match theme.appearance {
        Appearance::Light => {
            prefs.light = name.to_owned();
            prefs.mode = super::settings::ColorScheme::Light;
        }
        Appearance::Dark => {
            prefs.dark = name.to_owned();
            prefs.mode = super::settings::ColorScheme::Dark;
        }
    });
    true
}

fn resolve(registry: &ThemeRegistry, name: &str) -> Arc<Theme> {
    registry
        .find(name)
        .or_else(|| {
            log::warn!("theme \"{name}\" not found, using {DEFAULT_THEME}");
            registry.find(DEFAULT_THEME)
        })
        .or_else(|| registry.themes.first().cloned())
        .expect("bundled themes are always present")
}

fn load_all_themes() -> Vec<Arc<Theme>> {
    let mut themes: Vec<Arc<Theme>> = Vec::new();
    let mut push = |theme: Theme| {
        if !themes.iter().any(|existing| existing.name == theme.name) {
            themes.push(Arc::new(theme));
        }
    };

    for file in BUNDLED_THEME_FILES {
        match parse_zed_theme_family(file, ThemeSource::Bundled) {
            Ok(family) => {
                for theme in family {
                    if theme.name.as_ref() == "One Dark" {
                        push(graphite_theme(theme.clone()));
                    }
                    push(theme);
                }
            }
            Err(error) => log::error!("invalid bundled theme: {error:#}"),
        }
    }
    for theme in load_theme_dir(&user_theme_dir(), ThemeSource::User) {
        push(theme);
    }
    for dir in GHOSTTY_THEME_DIRS {
        for theme in load_theme_dir(Path::new(dir), ThemeSource::Ghostty) {
            push(theme);
        }
    }
    themes
}

/// The neutral interface palette shares One Dark's terminal colors.
fn graphite_theme(mut theme: Theme) -> Theme {
    theme.name = "Graphite".into();
    theme.surface = gpui::rgb(0x000000).into();
    theme.title_bar = theme.surface;
    theme.status_bar = theme.surface;
    theme.editor_background = gpui::rgb(0x0a0a0a).into();
    theme.elevated_surface = gpui::rgb(0x101010).into();
    theme.panel_background = theme.elevated_surface;
    theme.tab_bar_background = theme.panel_background;
    theme.tab_active_background = theme.editor_background;
    theme.tab_inactive_background = theme.tab_bar_background;
    theme.element_background = gpui::rgb(0x191a1d).into();
    theme.ghost_hover = gpui::rgb(0x121314).into();
    theme.ghost_selected = theme.element_background;
    theme.ghost_element_active = theme.ghost_selected;
    theme.border = gpui::rgb(0x292929).into();
    theme.border_variant = gpui::rgb(0x1d1d1d).into();
    theme.text = gpui::rgb(0xf1f3f7).into();
    theme.text_muted = gpui::rgb(0xa3a3a3).into();
    theme.text_placeholder = gpui::rgb(0x858585).into();
    theme.text_accent = gpui::rgb(0x79aaff).into();
    theme.border_focused = theme.text_accent;
    theme.scrollbar_thumb = theme.text_muted.opacity(0.45);
    theme
}

pub fn user_theme_dir() -> PathBuf {
    SettingsStore::config_dir().join("themes")
}

/// Load a directory of theme files: `.json` files in Zed's format or the
/// terminal interface's, and any other file in Ghostty's `key = value` format,
/// named after the file.
fn load_theme_dir(dir: &Path, source: ThemeSource) -> Vec<Theme> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();
    paths.sort();

    let mut themes = Vec::new();
    for path in paths {
        let loaded = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))
            .and_then(|contents| {
                if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    if serde_json::from_str::<ThemeDocument>(&contents).is_ok() {
                        return Ok(Vec::new());
                    }
                    parse_zed_theme_family(&contents, source).or_else(|_| {
                        parse_terminal_theme(&contents, source).map(|theme| vec![theme])
                    })
                } else {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    parse_ghostty_theme(&name, &contents, source).map(|theme| vec![theme])
                }
            });
        match loaded {
            Ok(family) => themes.extend(family),
            Err(error) => log::warn!("skipping theme {}: {error:#}", path.display()),
        }
    }
    themes
}

#[derive(Deserialize)]
struct ZedThemeFamily {
    themes: Vec<ZedTheme>,
}

#[derive(Deserialize)]
struct ZedTheme {
    name: String,
    appearance: String,
    style: serde_json::Map<String, serde_json::Value>,
}

const ANSI_NAMES: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

/// Read a theme written for the terminal interface, in the schema `micro_theme::Theme::from_json`
/// takes, into the native palette.
fn parse_terminal_theme(json: &str, source: ThemeSource) -> Result<Theme> {
    let name = micro_theme::Theme::user_theme_name(json).map_err(anyhow::Error::msg)?;
    let palette = micro_theme::Theme::from_json(json).map_err(anyhow::Error::msg)?;
    let light = palette.appearance == micro_theme::TerminalTheme::Light;
    let fallback = if light { "#ffffff" } else { "#15171c" };
    let mut style = serde_json::Map::new();
    for (native, token, default) in [
        ("background", "pageBg", fallback),
        ("surface.background", "cardBg", fallback),
        ("text", "text", if light { "#252529" } else { "#ededf0" }),
        ("text.muted", "muted", "#777780"),
        ("text.accent", "accent", "#5870b2"),
        ("border", "border", "#777780"),
        ("border.variant", "borderMuted", "#777780"),
        ("element.background", "userMessageBg", fallback),
        ("ghost_element.selected", "selectedBg", fallback),
        ("success", "success", "#38883d"),
        ("warning", "warning", "#b66f08"),
        ("error", "error", "#bb3333"),
    ] {
        let color = palette.token_rgb(token).map_or_else(
            || default.to_string(),
            |(red, green, blue)| format!("#{red:02x}{green:02x}{blue:02x}"),
        );
        style.insert(native.to_string(), serde_json::Value::String(color));
    }
    zed_theme(
        ZedTheme {
            name,
            appearance: if light { "light" } else { "dark" }.to_string(),
            style,
        },
        source,
    )
}

fn parse_zed_theme_family(json: &str, source: ThemeSource) -> Result<Vec<Theme>> {
    let family: ZedThemeFamily = serde_json::from_str(json).context("invalid theme JSON")?;
    family
        .themes
        .into_iter()
        .map(|theme| {
            let name = theme.name.clone();
            zed_theme(theme, source).with_context(|| format!("theme \"{name}\""))
        })
        .collect()
}

/// Build a theme from a Zed style map. Keys a theme omits fall back to the
/// closest related key, mirroring how Zed fills in incomplete themes.
fn zed_theme(theme: ZedTheme, source: ThemeSource) -> Result<Theme> {
    let style = &theme.style;
    let optional = |key: &str| -> Result<Option<Hsla>> {
        style
            .get(key)
            .and_then(|value| value.as_str())
            .map(parse_hex)
            .transpose()
    };
    let first = |keys: &[&str]| -> Result<Option<Hsla>> {
        for key in keys {
            if let Some(color) = optional(key)? {
                return Ok(Some(color));
            }
        }
        Ok(None)
    };
    let color = |keys: &[&str]| -> Result<Hsla> {
        first(keys)?.ok_or_else(|| anyhow!("missing \"{}\"", keys[0]))
    };

    let defaults = default_ansi();
    let mut ansi = [RgbColor { r: 0, g: 0, b: 0 }; 16];
    for (index, name) in ANSI_NAMES.iter().enumerate() {
        let normal = format!("terminal.ansi.{name}");
        let bright = format!("terminal.ansi.bright_{name}");
        ansi[index] = first(&[&normal, &bright])?.map_or(defaults[index], to_rgb);
        ansi[index + 8] = first(&[&bright, &normal])?.map_or(defaults[index + 8], to_rgb);
    }
    let cursor = style
        .get("players")
        .and_then(|players| players.get(0))
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.as_str())
        .map(parse_hex)
        .transpose()?;

    let text = color(&["text", "editor.foreground"])?;
    let surface = color(&["editor.background", "surface.background", "background"])?;
    let background = first(&["background"])?.unwrap_or(surface);
    let editor_background = first(&["editor.background"])?.unwrap_or(background);
    let panel_background = first(&["panel.background", "surface.background"])?.unwrap_or(surface);
    let tab_bar_background = optional("tab_bar.background")?.unwrap_or(panel_background);
    let title_bar = first(&["title_bar.background"])?.unwrap_or(background);
    let border = color(&["border", "border.variant"])?;
    let text_muted = first(&["text.muted"])?
        .filter(|color| is_distinct(*color, text))
        .unwrap_or_else(|| surface.blend(text.opacity(0.62)));
    let text_accent = first(&["text.accent"])?
        .or(cursor)
        .unwrap_or_else(|| to_hsla(ansi[12]));
    let ghost_selected = first(&["ghost_element.selected", "element.selected"])?
        .unwrap_or_else(|| surface.blend(text.opacity(0.14)));
    let terminal_background = first(&["terminal.background"])?.unwrap_or(editor_background);
    let terminal_foreground = first(&["terminal.foreground", "editor.foreground"])?.unwrap_or(text);
    let status_color = |keys: &[&str], ansi_index: usize| -> Result<Hsla> {
        Ok(first(keys)?.unwrap_or_else(|| to_hsla(ansi[ansi_index])))
    };

    Ok(Theme {
        name: theme.name.into(),
        appearance: if theme.appearance == "light" {
            Appearance::Light
        } else {
            Appearance::Dark
        },
        source,
        ui_density: UiDensity::default(),
        ui_rem_size: px(16.),
        surface,
        glass_opacity: 80,
        elevated_surface: first(&["elevated_surface.background"])?.unwrap_or(surface),
        title_bar,
        controls: ControlColors::new(surface, text_muted, border, text_accent),
        content: None,
        status_bar: first(&["status_bar.background"])?.unwrap_or(title_bar),
        panel_background,
        tab_bar_background,
        tab_active_background: optional("tab.active_background")?.unwrap_or(editor_background),
        tab_inactive_background: optional("tab.inactive_background")?.unwrap_or(tab_bar_background),
        border,
        border_variant: first(&["border.variant"])?.unwrap_or(border),
        border_focused: optional("border.focused")?.unwrap_or(text_accent),
        element_background: first(&["element.background"])?.unwrap_or(surface),
        ghost_hover: first(&["ghost_element.hover", "element.hover"])?
            .unwrap_or_else(|| surface.blend(text.opacity(0.08))),
        ghost_element_active: first(&["ghost_element.active", "element.active"])?
            .unwrap_or(ghost_selected),
        ghost_selected,
        scrollbar_thumb: optional("scrollbar.thumb.background")?
            .unwrap_or_else(|| text_muted.opacity(0.45)),
        text,
        text_muted,
        text_placeholder: first(&["text.placeholder", "text.disabled"])?.unwrap_or(text_muted),
        text_accent,
        editor_background,
        status: StatusColors {
            success: status_color(&["success", "created"], 2)?,
            warning: status_color(&["warning"], 3)?,
            error: status_color(&["error", "deleted"], 1)?,
        },
        terminal: TerminalColors {
            background: to_rgb(terminal_background),
            foreground: to_rgb(terminal_foreground),
            cursor: to_rgb(cursor.unwrap_or(text_accent)),
            ansi,
        },
    })
}

fn parse_ghostty_theme(name: &str, contents: &str, source: ThemeSource) -> Result<Theme> {
    let mut background = None;
    let mut foreground = None;
    let mut cursor = None;
    let mut ansi: [Option<RgbColor>; 16] = [None; 16];

    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "background" => background = Some(parse_rgb(value)?),
            "foreground" => foreground = Some(parse_rgb(value)?),
            "cursor-color" => cursor = Some(parse_rgb(value)?),
            "palette" => {
                let (index, color) = value
                    .split_once('=')
                    .ok_or_else(|| anyhow!("invalid palette entry \"{value}\""))?;
                let index: usize = index.trim().parse().context("invalid palette index")?;
                if index < 16 {
                    ansi[index] = Some(parse_rgb(color.trim())?);
                }
            }
            _ => {}
        }
    }

    let background = background.ok_or_else(|| anyhow!("missing background"))?;
    let foreground = foreground.ok_or_else(|| anyhow!("missing foreground"))?;
    let defaults = default_ansi();
    let ansi: [RgbColor; 16] = std::array::from_fn(|index| ansi[index].unwrap_or(defaults[index]));
    Ok(derive_theme(
        name,
        source,
        TerminalColors {
            background,
            foreground,
            cursor: cursor.unwrap_or(foreground),
            ansi,
        },
    ))
}

/// Build interface colors from terminal colors by stepping the background
/// toward the foreground, which works for light and dark palettes alike.
fn derive_theme(name: &str, source: ThemeSource, terminal: TerminalColors) -> Theme {
    let background = terminal.background;
    let foreground = terminal.foreground;
    let step = |amount: f32| to_hsla(mix(background, foreground, amount));
    let appearance = if luminance(background) > 0.5 {
        Appearance::Light
    } else {
        Appearance::Dark
    };

    Theme {
        name: SharedString::from(name.to_string()),
        appearance,
        source,
        ui_density: UiDensity::default(),
        ui_rem_size: px(16.),
        surface: step(0.04),
        glass_opacity: 80,
        elevated_surface: step(0.06),
        controls: ControlColors::new(
            step(0.04),
            step(0.75),
            step(0.23),
            to_hsla(terminal.ansi[12]),
        ),
        content: None,
        title_bar: step(0.08),
        status_bar: step(0.08),
        panel_background: step(0.04),
        tab_bar_background: step(0.04),
        tab_active_background: to_hsla(background),
        tab_inactive_background: step(0.04),
        border: step(0.16),
        border_variant: step(0.10),
        border_focused: to_hsla(terminal.ansi[12]),
        element_background: step(0.03),
        ghost_hover: step(0.10),
        ghost_selected: step(0.16),
        ghost_element_active: step(0.16),
        scrollbar_thumb: step(0.65).opacity(0.45),
        text: step(0.95),
        text_muted: step(0.65),
        text_placeholder: step(0.48),
        text_accent: to_hsla(terminal.ansi[12]),
        editor_background: to_hsla(background),
        status: StatusColors {
            success: to_hsla(terminal.ansi[2]),
            warning: to_hsla(terminal.ansi[3]),
            error: to_hsla(terminal.ansi[1]),
        },
        terminal,
    }
}

/// xterm's default 16 colors, used for palette entries a theme omits.
fn default_ansi() -> [RgbColor; 16] {
    [
        0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f,
        0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
    ]
    .map(hex_to_rgb)
}

fn mix(from: RgbColor, to: RgbColor, amount: f32) -> RgbColor {
    let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    RgbColor {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
    }
}

fn luminance(color: RgbColor) -> f32 {
    (0.2126 * color.r as f32 + 0.7152 * color.g as f32 + 0.0722 * color.b as f32) / 255.
}

/// Parse `#rgb`, `#rrggbb`, or `#rrggbbaa` (the leading `#` is optional).
fn parse_hex(value: &str) -> Result<Hsla> {
    let hex = value.trim().trim_start_matches('#');
    let expanded: String = if hex.len() == 3 {
        hex.chars().flat_map(|ch| [ch, ch]).collect()
    } else {
        hex.to_string()
    };
    let parsed =
        u32::from_str_radix(&expanded, 16).with_context(|| format!("invalid color \"{value}\""))?;
    let (rgb, alpha) = match expanded.len() {
        6 => (parsed, 0xff),
        8 => (parsed >> 8, parsed & 0xff),
        _ => return Err(anyhow!("invalid color \"{value}\"")),
    };
    Ok(Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.,
        g: ((rgb >> 8) & 0xff) as f32 / 255.,
        b: (rgb & 0xff) as f32 / 255.,
        a: alpha as f32 / 255.,
    }
    .into())
}

fn parse_rgb(value: &str) -> Result<RgbColor> {
    parse_hex(value).map(to_rgb)
}

pub fn terminal_font(weight: FontWeight, style: FontStyle) -> Font {
    Font {
        family: FONT_FAMILY.into(),
        features: FontFeatures::disable_ligatures(),
        fallbacks: Some(FontFallbacks::from_fonts(
            FONT_FALLBACKS
                .iter()
                .map(|family| family.to_string())
                .collect(),
        )),
        weight,
        style,
    }
}

pub fn hex_to_rgb(hex: u32) -> RgbColor {
    RgbColor {
        r: (hex >> 16) as u8,
        g: (hex >> 8) as u8,
        b: hex as u8,
    }
}

pub fn to_hsla(color: RgbColor) -> Hsla {
    Rgba {
        r: color.r as f32 / 255.,
        g: color.g as f32 / 255.,
        b: color.b as f32 / 255.,
        a: 1.,
    }
    .into()
}

fn to_rgb(color: Hsla) -> RgbColor {
    let rgba = color.to_rgb();
    RgbColor {
        r: (rgba.r * 255.).round() as u8,
        g: (rgba.g * 255.).round() as u8,
        b: (rgba.b * 255.).round() as u8,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn terminal_theme_colors_are_mapped_into_the_native_palette() {
        let colors: serde_json::Map<String, serde_json::Value> = micro_theme::Theme::TOKEN_NAMES
            .iter()
            .map(|name| (name.to_string(), serde_json::json!("#c4cbd4")))
            .collect();
        let data = serde_json::json!({
            "name": "Slate Test",
            "appearance": "dark",
            "colors": colors,
            "export": { "pageBg": "#101214", "cardBg": "#202224" }
        });
        let theme = parse_terminal_theme(&data.to_string(), ThemeSource::User).unwrap();
        assert_eq!(theme.name.as_ref(), "Slate Test");
        assert_eq!(
            to_rgb(theme.surface),
            RgbColor {
                r: 32,
                g: 34,
                b: 36
            }
        );
        assert_eq!(
            theme.terminal.background,
            RgbColor {
                r: 16,
                g: 18,
                b: 20
            }
        );
    }

    #[test]
    fn bundled_themes_all_parse() {
        let mut names = HashSet::new();
        for (index, file) in BUNDLED_THEME_FILES.iter().enumerate() {
            let family = parse_zed_theme_family(file, ThemeSource::Bundled)
                .unwrap_or_else(|error| panic!("bundled file {index}: {error:#}"));
            assert!(!family.is_empty(), "bundled file {index} has no themes");
            for theme in family {
                let key_colors = [
                    ("surface", theme.surface),
                    ("text", theme.text),
                    ("text_muted", theme.text_muted),
                    ("accent", theme.text_accent),
                    ("success", theme.success()),
                    ("warning", theme.warning()),
                    ("error", theme.error()),
                    ("user_bubble", theme.user_bubble()),
                    ("code_background", theme.code_background()),
                ];
                for (label, color) in key_colors {
                    assert!(
                        !color.is_transparent(),
                        "{}: {label} is transparent",
                        theme.name
                    );
                }
                assert!(
                    names.insert(theme.name.to_string()),
                    "duplicate theme name {}",
                    theme.name
                );
            }
        }
        assert!(names.contains("One Dark"));
    }

    #[test]
    fn missing_zed_keys_fall_back() {
        let json = r##"{"themes": [{"name": "Sparse", "appearance": "light", "style": {
            "background": "#fafafa", "text": "#202020", "border": "#cccccc",
            "terminal.ansi.green": "#00aa00", "error": "#dd0000"
        }}]}"##;
        let theme = parse_zed_theme_family(json, ThemeSource::User)
            .unwrap()
            .remove(0);
        assert_eq!(theme.appearance, Appearance::Light);
        assert_eq!(to_rgb(theme.surface), hex_to_rgb(0xfafafa));
        assert_eq!(theme.terminal.background, hex_to_rgb(0xfafafa));
        assert_eq!(theme.terminal.foreground, hex_to_rgb(0x202020));
        assert_eq!(theme.terminal.ansi[10], hex_to_rgb(0x00aa00));
        assert_eq!(to_rgb(theme.success()), hex_to_rgb(0x00aa00));
        assert_eq!(to_rgb(theme.error()), hex_to_rgb(0xdd0000));
        assert_ne!(theme.user_bubble(), theme.surface);
        assert_ne!(theme.code_background(), theme.surface);
    }

    #[test]
    fn one_dark_matches_known_colors() {
        let themes = parse_zed_theme_family(BUNDLED_THEME_FILES[0], ThemeSource::Bundled).unwrap();
        let one_dark = themes
            .iter()
            .find(|theme| theme.name.as_ref() == "One Dark")
            .unwrap();
        assert_eq!(one_dark.terminal.background, hex_to_rgb(0x282c34));
        assert_eq!(one_dark.terminal.ansi[1], hex_to_rgb(0xe06c75));
        assert_eq!(one_dark.terminal.cursor, hex_to_rgb(0x74ade8));
        assert_eq!(one_dark.appearance, Appearance::Dark);
    }

    #[test]
    fn ghostty_theme_parses_and_derives_ui() {
        let contents = "\
# comment
palette = 0=#45475a
palette = 1=#f38ba8
palette = 12=#74a8fc
background = #1e1e2e
foreground = #cdd6f4
cursor-color = #f5e0dc
";
        let theme =
            parse_ghostty_theme("Catppuccin Mocha", contents, ThemeSource::Ghostty).unwrap();
        assert_eq!(theme.terminal.background, hex_to_rgb(0x1e1e2e));
        assert_eq!(theme.terminal.ansi[1], hex_to_rgb(0xf38ba8));
        // Missing entries fall back to xterm defaults.
        assert_eq!(theme.terminal.ansi[2], hex_to_rgb(0x00cd00));
        assert_eq!(theme.terminal.cursor, hex_to_rgb(0xf5e0dc));
        assert_eq!(theme.appearance, Appearance::Dark);
        assert_eq!(to_rgb(theme.text_accent), hex_to_rgb(0x74a8fc));
    }

    #[test]
    fn light_ghostty_theme_is_detected() {
        let theme = parse_ghostty_theme(
            "Paper",
            "background = #f8f8f8\nforeground = #222222\n",
            ThemeSource::Ghostty,
        )
        .unwrap();
        assert_eq!(theme.appearance, Appearance::Light);
    }

    #[test]
    fn ghostty_theme_without_background_is_rejected() {
        assert!(
            parse_ghostty_theme("Broken", "foreground = #ffffff\n", ThemeSource::Ghostty).is_err()
        );
    }

    #[test]
    fn parses_short_and_alpha_hex() {
        assert_eq!(to_rgb(parse_hex("#abc").unwrap()), hex_to_rgb(0xaabbcc));
        let translucent = parse_hex("#74ade83d").unwrap();
        assert!((translucent.a - 0x3d as f32 / 255.).abs() < 0.001);
    }
}
