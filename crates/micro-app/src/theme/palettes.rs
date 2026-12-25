use std::{collections::BTreeMap, fs::OpenOptions, io::Write};

use objc2_app_kit::NSWorkspace;
use serde::{Deserialize, Serialize};

use super::*;
use crate::settings::{ColorScheme, Settings, ThemePreferences};

type Colors = BTreeMap<String, String>;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ThemeDocument {
    pub version: u8,
    pub id: String,
    pub name: String,
    appearance: String,
    colors: Colors,
    #[serde(default)]
    variants: BTreeMap<String, Colors>,
    #[serde(flatten)]
    metadata: BTreeMap<String, serde_json::Value>,
}

impl Appearance {
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

impl ThemeDocument {
    pub fn name_for(&self, mode: Appearance) -> String {
        format!("{} {}", self.name, mode.label())
    }

    fn colors(&self, mode: Appearance) -> Option<&Colors> {
        let key = mode.label().to_ascii_lowercase();
        self.variants
            .get(&key)
            .or_else(|| (self.appearance == key).then_some(&self.colors))
    }

    pub fn color(&self, mode: Appearance, role: &str) -> &str {
        self.colors(mode)
            .and_then(|colors| colors.get(role))
            .map_or("#808080", String::as_str)
    }

    pub fn set_color(&mut self, mode: Appearance, role: &str, value: &str) -> Result<()> {
        let color = theme_color(value.trim())?;
        let key = mode.label().to_ascii_lowercase();
        let colors = if self.appearance == key && !self.variants.contains_key(&key) {
            &mut self.colors
        } else {
            self.variants.entry(key).or_default()
        };
        colors.insert(role.to_owned(), color_string(color));
        Ok(())
    }

    fn native(&self, mode: Appearance, source: ThemeSource) -> Result<Theme> {
        let c = |key| theme_color(self.color(mode, key));
        let authored = |key| {
            self.colors(mode)
                .and_then(|colors| colors.get(key))
                .map(|value| theme_color(value))
                .transpose()
        };
        let optional = |key, fallback| authored(key)?.map_or_else(|| c(fallback), Ok);
        Ok(Theme {
            name: self.name_for(mode).into(),
            appearance: mode,
            source,
            ui_density: UiDensity::default(),
            ui_rem_size: px(16.),
            content: Some(ContentColors {
                message_surface: c("messageSurface")?,
                message_foreground: c("messageForeground")?,
                code_foreground: c("codeForeground")?,
                composer_surface: c("surfaceRaised")?,
                sidebar_foreground: c("sidebarForeground")?,
                sidebar_muted_foreground: c("sidebarMutedForeground")?,
                error_foreground: c("errorForeground")?,
                error_surface: c("errorSurface")?,
            }),
            controls: ControlColors {
                input_border: c("input")?,
                input_fill: c("surface")?,
                primary: c("accent")?,
                on_primary: c("accentForeground")?,
                message_action: c("messageAction")?,
                message_action_foreground: c("messageActionForeground")?,
                ink: c("iconMuted")?,
                toolbar_ink: c("toolbarForeground")?,
                hover: c("toolbarControlHover")?,
                selected: c("accentSurface")?,
            },
            surface: c("canvas")?,
            elevated_surface: c("surfaceOverlay")?,
            glass_opacity: 80,
            title_bar: c("sidebar")?,
            status_bar: c("toolbar")?,
            panel_background: optional("panel.background", "sidebar")?,
            tab_bar_background: optional("tab_bar.background", "toolbar")?,
            tab_active_background: optional("tab.active_background", "codeBackground")?,
            tab_inactive_background: optional("tab.inactive_background", "toolbar")?,
            border: c("border")?,
            border_variant: c("sidebarBorder")?,
            border_focused: optional("border.focused", "focus")?,
            element_background: c("accentSurface")?,
            ghost_hover: c("sidebarRowHover")?,
            ghost_selected: c("sidebarRowSelected")?,
            ghost_element_active: optional("ghost_element.active", "sidebarRowSelected")?,
            scrollbar_thumb: authored("scrollbar.thumb.background")?
                .map_or_else(|| c("textMuted").map(|color| color.opacity(0.45)), Ok)?,
            text: c("text")?,
            text_muted: c("textMuted")?,
            text_placeholder: c("placeholder")?,
            text_accent: c("focus")?,
            editor_background: c("codeBackground")?,
            status: StatusColors {
                success: gpui::rgb(0x00bc7d).into(),
                warning: c("warning")?,
                error: c("error")?,
            },
            terminal: TerminalColors {
                background: to_rgb(c("terminalBackground")?),
                foreground: to_rgb(c("terminalForeground")?),
                cursor: to_rgb(c("terminalCursor")?),
                ansi: default_ansi(),
            },
        })
    }

    fn complete(mut self, default: &Self) -> Result<Self> {
        anyhow::ensure!(
            self.version == 1 && !self.name.trim().is_empty(),
            "Invalid theme version or name"
        );
        anyhow::ensure!(
            matches!(self.appearance.as_str(), "light" | "dark"),
            "Invalid theme appearance"
        );
        for mode in [Appearance::Light, Appearance::Dark] {
            let mut colors = default.colors(mode).expect("bundled pair").clone();
            if let Some(overrides) = self.colors(mode) {
                for (key, value) in overrides {
                    if colors.contains_key(key) {
                        let color =
                            theme_color(value).with_context(|| format!("Invalid {key} color"))?;
                        colors.insert(key.clone(), color_string(color));
                    }
                }
            }
            if self.appearance == mode.label().to_ascii_lowercase() {
                self.colors = colors;
            } else {
                self.variants
                    .insert(mode.label().to_ascii_lowercase(), colors);
            }
        }
        self.variants.remove(&self.appearance);
        Ok(self)
    }
}

fn color_string(color: Hsla) -> String {
    let rgb = color.to_rgb();
    let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
    let rgba = u32::from_be_bytes([byte(rgb.r), byte(rgb.g), byte(rgb.b), byte(rgb.a)]);
    if rgba & 0xff == 0xff {
        format!("#{:06x}", rgba >> 8)
    } else {
        format!("#{rgba:08x}")
    }
}

fn theme_color(value: &str) -> Result<Hsla> {
    if let Some(parsed) = micro_theme::parse_color_function(value) {
        let (r, g, b) = parsed.map_err(anyhow::Error::msg)?;
        return Ok(Rgba {
            r: f32::from(r) / 255.,
            g: f32::from(g) / 255.,
            b: f32::from(b) / 255.,
            a: 1.,
        }
        .into());
    }
    parse_hex(value)
}

pub(super) fn registry() -> ThemeRegistry {
    let builtins: Vec<ThemeDocument> =
        serde_json::from_str(include_str!("../../assets/app/themes/t3-palettes.json"))
            .expect("bundled T3 palettes");
    let mut themes = load_all_themes();
    let mut documents = Vec::new();
    let default = builtins[0].clone();
    let mut add = |document: ThemeDocument, source| {
        if documents
            .iter()
            .any(|d: &Arc<ThemeDocument>| d.name == document.name)
        {
            return;
        }
        let halves =
            [Appearance::Light, Appearance::Dark].map(|mode| document.native(mode, source));
        if let [Ok(light), Ok(dark)] = halves {
            themes.extend([Arc::new(light), Arc::new(dark)]);
            documents.push(Arc::new(document));
        }
    };
    for document in builtins {
        add(document, ThemeSource::Bundled);
    }
    let mut paths: Vec<_> = fs::read_dir(user_theme_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let Some(document) = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<ThemeDocument>(&s).ok())
        else {
            continue;
        };
        if let Ok(document) = document.complete(&default) {
            add(document, ThemeSource::User);
        }
    }
    ThemeRegistry { themes, documents }
}

pub fn preferences(cx: &App) -> ThemePreferences {
    saved_preferences(SettingsStore::get(cx), cx.global::<ThemeRegistry>())
}

fn saved_preferences(settings: &Settings, registry: &ThemeRegistry) -> ThemePreferences {
    if let Some(saved) = &settings.theme_preferences
        && (settings.theme == saved.light || settings.theme == saved.dark)
    {
        return saved.clone();
    }
    let mut prefs = ThemePreferences {
        mode: ColorScheme::System,
        light: "T3 Code Light".into(),
        dark: "T3 Code Dark".into(),
    };
    if settings.theme != DEFAULT_THEME
        && let Some(chosen) = registry.find(&settings.theme)
    {
        match chosen.appearance {
            Appearance::Light => {
                prefs.light = settings.theme.clone();
                prefs.mode = ColorScheme::Light;
            }
            Appearance::Dark => {
                prefs.dark = settings.theme.clone();
                prefs.mode = ColorScheme::Dark;
            }
        }
    }
    prefs
}

fn mode_for(prefs: &ThemePreferences, system: gpui::WindowAppearance) -> Appearance {
    match prefs.mode {
        ColorScheme::Light => Appearance::Light,
        ColorScheme::Dark => Appearance::Dark,
        ColorScheme::System => match system {
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => Appearance::Dark,
            _ => Appearance::Light,
        },
    }
}

pub fn choose(cx: &mut App, change: impl FnOnce(&mut ThemePreferences)) {
    let mut prefs = preferences(cx);
    change(&mut prefs);
    let name = match mode_for(&prefs, cx.window_appearance()) {
        Appearance::Light => prefs.light.clone(),
        Appearance::Dark => prefs.dark.clone(),
    };
    SettingsStore::update(cx, |settings| {
        settings.theme = name;
        settings.theme_preferences = Some(prefs);
    });
}

struct NativeMode(ColorScheme);
impl Global for NativeMode {}

pub fn apply(cx: &mut App) {
    let prefs = preferences(cx);
    if cx
        .try_global::<NativeMode>()
        .is_none_or(|previous| previous.0 != prefs.mode)
    {
        cx.set_global(NativeMode(prefs.mode));
        cx.set_window_appearance(match prefs.mode {
            ColorScheme::Light => Some(gpui::WindowAppearance::Light),
            ColorScheme::Dark => Some(gpui::WindowAppearance::Dark),
            ColorScheme::System => None,
        });
    }
    let name = match mode_for(&prefs, cx.window_appearance()) {
        Appearance::Light => prefs.light,
        Appearance::Dark => prefs.dark,
    };
    let mut palette = resolve(cx.global::<ThemeRegistry>(), &name);
    let settings = SettingsStore::get(cx);
    let system = NSWorkspace::sharedWorkspace();
    if system.accessibilityDisplayShouldIncreaseContrast()
        || system.accessibilityDisplayShouldReduceTransparency()
    {
        let mut effective = settings.clone();
        if system.accessibilityDisplayShouldIncreaseContrast() {
            effective.appearance_contrast = effective.appearance_contrast.max(135);
        }
        if system.accessibilityDisplayShouldReduceTransparency() {
            effective.glass_opacity = 100;
        }
        adjust_interface(Arc::make_mut(&mut palette), &effective);
    } else {
        adjust_interface(Arc::make_mut(&mut palette), settings);
    }
    if cx
        .try_global::<ActiveTheme>()
        .is_none_or(|active| active.0 != palette)
    {
        cx.set_global(ActiveTheme(palette));
    }
}

fn adjust_interface(theme: &mut Theme, settings: &Settings) {
    theme.ui_density = settings.density;
    theme.ui_rem_size = settings.ui_rem_size();
    let backdrop = match theme.appearance {
        Appearance::Light => gpui::white(),
        Appearance::Dark => gpui::black(),
    };
    theme.surface = backdrop.blend(theme.surface);
    theme.glass_opacity = settings.glass_opacity.min(100);
    for surface in [
        &mut theme.elevated_surface,
        &mut theme.title_bar,
        &mut theme.status_bar,
        &mut theme.panel_background,
        &mut theme.tab_bar_background,
        &mut theme.tab_active_background,
        &mut theme.tab_inactive_background,
        &mut theme.element_background,
        &mut theme.editor_background,
    ] {
        *surface = theme.surface.blend(*surface);
    }
    let base = f32::from(settings.appearance_contrast.min(100)) / 100.;
    let boost = f32::from(settings.appearance_contrast.saturating_sub(100)) / 100.;
    let target = match theme.appearance {
        Appearance::Light => gpui::black(),
        Appearance::Dark => gpui::white(),
    };
    let foreground = theme.text;
    if let Some(content) = &mut theme.content {
        content.message_surface = theme.surface.blend(content.message_surface);
        content.sidebar_foreground = theme
            .title_bar
            .blend(content.sidebar_foreground.opacity(base))
            .blend(target.opacity(boost));
        content.sidebar_muted_foreground = theme
            .title_bar
            .blend(content.sidebar_muted_foreground.opacity(base))
            .blend(target.opacity(boost));
        content.message_foreground = content
            .message_surface
            .blend(content.message_foreground.opacity(base))
            .blend(target.opacity(boost));
        content.code_foreground = theme
            .editor_background
            .blend(content.code_foreground.opacity(base))
            .blend(target.opacity(boost));
    }
    for color in [
        &mut theme.text,
        &mut theme.text_muted,
        &mut theme.text_placeholder,
        &mut theme.text_accent,
    ] {
        *color = theme
            .surface
            .blend(color.opacity(base))
            .blend(target.opacity(boost));
    }
    theme
        .controls
        .resolve(theme.surface, theme.status_bar, theme.text);
    for color in [
        &mut theme.border,
        &mut theme.border_variant,
        &mut theme.controls.input_border,
    ] {
        *color = theme
            .surface
            .blend(color.opacity(base))
            .blend(foreground.opacity(boost / 4.));
    }
}

pub fn save_document(mut document: ThemeDocument, cx: &mut App) -> Result<()> {
    document.name = document.name.trim().to_owned();
    anyhow::ensure!(
        !document.name.is_empty() && document.name.chars().count() <= 48,
        "Choose a name of 1–48 characters."
    );
    let registry = cx.global::<ThemeRegistry>();
    for mode in [Appearance::Light, Appearance::Dark] {
        anyhow::ensure!(
            registry.find(&document.name_for(mode)).is_none(),
            "This theme name is already in use."
        );
    }
    let slug: String = document
        .name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    document.id = format!(
        "custom-{}-{}",
        slug.trim_matches('-'),
        micro_types::now_ms()
    );
    let filename = format!("{}.json", document.id);
    let bytes = serde_json::to_vec_pretty(&document)?;
    write_theme(&filename, &bytes)?;
    reload_themes(cx);
    choose(cx, |p| {
        p.light = document.name_for(Appearance::Light);
        p.dark = document.name_for(Appearance::Dark);
    });
    Ok(())
}

fn write_theme(filename: &str, bytes: &[u8]) -> Result<()> {
    let dir = user_theme_dir();
    fs::create_dir_all(&dir)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(filename))?
        .write_all(bytes)?;
    Ok(())
}

pub fn import(path: &Path, cx: &mut App) -> Result<()> {
    let contents = fs::read_to_string(path)?;
    if let Ok(document) = serde_json::from_str::<ThemeDocument>(&contents) {
        let default = &cx.global::<ThemeRegistry>().documents[0];
        return save_document(document.complete(default)?, cx);
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid filename")?;
    let family = if path.extension().is_some_and(|ext| ext == "json") {
        parse_zed_theme_family(&contents, ThemeSource::User)
            .or_else(|_| parse_terminal_theme(&contents, ThemeSource::User).map(|t| vec![t]))?
    } else {
        vec![parse_ghostty_theme(filename, &contents, ThemeSource::User)?]
    };
    let theme = family.first().context("No themes found in this file")?;
    anyhow::ensure!(
        family
            .iter()
            .all(|item| cx.global::<ThemeRegistry>().find(&item.name).is_none()),
        "A theme with this name is already installed."
    );
    write_theme(filename, contents.as_bytes())?;
    reload_themes(cx);
    select_theme(&theme.name, cx);
    Ok(())
}

#[cfg(test)]
pub(crate) fn install_test_theme(cx: &mut App) {
    let themes: Vec<ThemeDocument> =
        serde_json::from_str(include_str!("../../assets/app/themes/t3-palettes.json")).unwrap();
    let mut theme = themes[0]
        .native(Appearance::Light, ThemeSource::Bundled)
        .unwrap();
    adjust_interface(&mut theme, &Settings::default());
    cx.set_global(ActiveTheme(Arc::new(theme)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn documents() -> Vec<ThemeDocument> {
        serde_json::from_str(include_str!("../../assets/app/themes/t3-palettes.json")).unwrap()
    }

    #[test]
    fn light_surfaces_keep_their_authored_colors_at_every_glass_setting() {
        let doc = &documents()[0];
        let github = parse_zed_theme_family(BUNDLED_THEME_FILES[6], ThemeSource::Bundled)
            .unwrap()
            .into_iter()
            .find(|palette| palette.name.as_ref() == "GitHub Light")
            .unwrap();
        for opacity in [40, 80, 100] {
            let settings = Settings {
                glass_opacity: opacity,
                ..Default::default()
            };
            let mut t3 = doc.native(Appearance::Light, ThemeSource::Bundled).unwrap();
            adjust_interface(&mut t3, &settings);
            assert_eq!(color_string(t3.surface), "#fcfcfc");
            assert_eq!(color_string(t3.card_surface()), "#ffffff");
            assert_eq!(color_string(t3.elevated_surface), "#ffffff");
            assert_eq!(color_string(t3.title_bar), "#fafafa");
            assert_eq!(color_string(t3.ghost_selected), "#ffffff");
            assert_eq!(color_string(t3.sidebar_search().hover), "#fcfcfc");
            assert_eq!(color_string(t3.controls.selected), "#f4f4f5");
            assert_eq!(color_string(t3.error_foreground()), "#c10007");
            assert_eq!(color_string(t3.error_surface()), "#fcebec");
            let mut github = github.clone();
            adjust_interface(&mut github, &settings);
            for background in [
                github.surface,
                github.card_surface(),
                github.menu_surface(),
                github.composer_surface(),
                github.tab_active_background,
            ] {
                assert_eq!(color_string(background), "#ffffff");
            }
        }
    }

    #[test]
    fn controls_are_legible_in_every_bundled_color_scheme() {
        for document in documents() {
            for mode in [Appearance::Dark, Appearance::Light] {
                let mut theme = document.native(mode, ThemeSource::Bundled).unwrap();
                adjust_interface(&mut theme, &Settings::default());
                let colors = theme.controls;
                for bg in [theme.surface, colors.hover, colors.selected] {
                    assert!(
                        super::super::controls::contrast(bg, colors.ink) >= 4.5,
                        "{} control foreground",
                        theme.name
                    );
                }
                assert_eq!(
                    colors.selected,
                    theme
                        .surface
                        .blend(theme_color(document.color(mode, "accentSurface")).unwrap()),
                    "{} selected control",
                    theme.name
                );
            }
        }
    }

    #[test]
    fn library_contains_the_six_source_pairs_in_order() {
        let docs = documents();
        let names: Vec<_> = docs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            ["T3 Code", "T3 Chat", "Grove", "Ocean", "Ember", "Iris"]
        );
        for doc in docs {
            let light = doc.native(Appearance::Light, ThemeSource::Bundled).unwrap();
            let dark = doc.native(Appearance::Dark, ThemeSource::Bundled).unwrap();
            assert!(light.surface.l > dark.surface.l, "{}", doc.name);
            assert_eq!(
                light.text_accent,
                theme_color(doc.color(Appearance::Light, "focus")).unwrap()
            );
            assert_eq!(
                dark.text_accent,
                theme_color(doc.color(Appearance::Dark, "focus")).unwrap()
            );
        }
    }

    #[test]
    fn desktop_standard_and_themed_action_roles_match_the_painted_palette() {
        let docs = documents();
        let light = docs[0]
            .native(Appearance::Light, ThemeSource::Bundled)
            .unwrap();
        let dark = docs[0]
            .native(Appearance::Dark, ThemeSource::Bundled)
            .unwrap();
        assert_eq!(color_string(light.user_bubble()), "#ebebed");
        assert_eq!(color_string(dark.surface), "#000000");
        assert_eq!(color_string(dark.user_bubble()), "#1e1e1e");
        let ocean = docs.iter().find(|doc| doc.id == "ocean").unwrap();
        for mode in [Appearance::Dark, Appearance::Light] {
            let theme = ocean.native(mode, ThemeSource::Bundled).unwrap();
            assert_ne!(theme.controls.message_action, theme.text_accent);
            assert_eq!(
                theme.controls.message_action,
                theme_color(ocean.color(mode, "messageAction")).unwrap()
            );
            assert_eq!(
                theme.user_bubble(),
                theme_color(ocean.color(mode, "messageSurface")).unwrap()
            );
            assert_eq!(
                theme.message_foreground(),
                theme_color(ocean.color(mode, "messageForeground")).unwrap()
            );
            assert_eq!(
                theme.code_background(),
                theme_color(ocean.color(mode, "codeBackground")).unwrap()
            );
        }
    }

    #[test]
    fn sidebar_search_retains_a_visible_edge_and_readable_text_on_its_composited_fill() {
        for doc in documents() {
            for mode in [Appearance::Light, Appearance::Dark] {
                for level in [50, 100, 200] {
                    let mut theme = doc.native(mode, ThemeSource::Bundled).unwrap();
                    adjust_interface(
                        &mut theme,
                        &Settings {
                            appearance_contrast: level,
                            ..Settings::default()
                        },
                    );
                    let colors = theme.sidebar_search();
                    let contrast = super::super::controls::contrast;
                    assert_eq!(colors.fill, theme.title_bar);
                    assert_eq!(colors.hover, colors.fill.blend(theme.ghost_hover));
                    assert!(
                        contrast(colors.fill, colors.border) >= 1.30,
                        "{}",
                        theme.name
                    );
                    for background in [colors.fill, colors.hover] {
                        assert_eq!(background.a, 1.);
                        assert!(contrast(background, colors.ring) >= 3., "{}", theme.name);
                        assert!(contrast(background, colors.text) >= 4.5, "{}", theme.name);
                        assert!(
                            contrast(background, colors.placeholder) >= 4.5,
                            "{}",
                            theme.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn structural_surfaces_are_opaque_across_modes_and_glass_levels() {
        let doc = &documents()[0];
        for mode in [Appearance::Light, Appearance::Dark] {
            let mut base = doc.native(mode, ThemeSource::User).unwrap();
            base.surface = parse_hex("#5590b055").unwrap();
            base.elevated_surface = parse_hex("#eac2fa80").unwrap();
            base.title_bar.a = 0.2;
            base.status_bar.a = 0.3;
            base.editor_background.a = 0.4;
            base.element_background.a = 0.5;
            let fills = [40, 80, 100].map(|opacity| {
                let mut theme = base.clone();
                adjust_interface(
                    &mut theme,
                    &Settings {
                        glass_opacity: opacity,
                        ..Settings::default()
                    },
                );
                for surface in [
                    theme.surface,
                    theme.elevated_surface,
                    theme.title_bar,
                    theme.status_bar,
                    theme.editor_background,
                    theme.element_background,
                ] {
                    assert_eq!(surface.a, 1., "{mode:?} at {opacity}%");
                }
                theme.menu_surface()
            });
            assert_ne!(fills[0], fills[1]);
            assert_ne!(fills[1], fills[2]);
        }
    }

    #[test]
    fn mode_and_variant_selection_preserve_an_existing_theme() {
        let mut graphite = documents()[0]
            .native(Appearance::Dark, ThemeSource::User)
            .unwrap();
        graphite.name = "Graphite".into();
        let registry = ThemeRegistry {
            themes: vec![Arc::new(graphite)],
            documents: vec![],
        };
        let mut settings = Settings {
            theme: "Graphite".into(),
            ..Settings::default()
        };
        let saved = saved_preferences(&settings, &registry);
        assert_eq!(saved.mode, ColorScheme::Dark);
        assert_eq!(saved.dark, "Graphite");
        let mut pair = ThemePreferences {
            mode: ColorScheme::System,
            light: "Ocean Light".into(),
            dark: "Grove Dark".into(),
        };
        settings.theme = pair.dark.clone();
        settings.theme_preferences = Some(pair.clone());
        assert_eq!(saved_preferences(&settings, &registry), pair);
        assert_eq!(
            mode_for(&pair, gpui::WindowAppearance::Light),
            Appearance::Light
        );
        assert_eq!(
            mode_for(&pair, gpui::WindowAppearance::VibrantDark),
            Appearance::Dark
        );
        pair.mode = ColorScheme::Light;
        assert_eq!(
            mode_for(&pair, gpui::WindowAppearance::Dark),
            Appearance::Light
        );
        pair.mode = ColorScheme::Dark;
        assert_eq!(
            mode_for(&pair, gpui::WindowAppearance::Light),
            Appearance::Dark
        );
    }

    #[test]
    fn imports_complete_both_modes_and_preserve_custom_metadata() {
        let default = &documents()[0];
        let raw = r##"{"version":1,"id":"garden","name":"Garden","appearance":"light","colors":{"canvas":"#fdfdfa","accent":"oklch(0.5 0 0)"},"variants":{"dark":{"canvas":"#10203090"}},"css":".room {}"}"##;
        let mut doc: ThemeDocument = serde_json::from_str(raw).unwrap();
        doc = doc.complete(default).unwrap();
        assert_eq!(doc.color(Appearance::Light, "accent"), "#636363");
        assert_eq!(doc.color(Appearance::Dark, "canvas"), "#10203090");
        assert_eq!(
            doc.color(Appearance::Dark, "text"),
            default.color(Appearance::Dark, "text")
        );
        doc.set_color(Appearance::Dark, "accent", "#556699")
            .unwrap();
        let encoded = serde_json::to_value(doc).unwrap();
        assert_eq!(encoded["variants"]["dark"]["accent"], "#556699");
        assert_eq!(encoded["css"], ".room {}");
    }
}
