use super::*;
use crate::components::TruncateText;

pub(super) struct ColorSchemeSelector<'a> {
    pub light: &'a Preview,
    pub dark: &'a Preview,
    pub selected: ColorScheme,
}
impl ColorSchemeSelector<'_> {
    pub(super) fn render(self, theme: &Theme) -> Div {
        let Self {
            light,
            dark,
            selected,
        } = self;
        div()
            .flex()
            .gap(theme.spacing(DynamicSpacing::Base12))
            .children(
                [
                    (ColorScheme::System, "System"),
                    (ColorScheme::Light, "Light"),
                    (ColorScheme::Dark, "Dark"),
                ]
                .into_iter()
                .map(|(mode, label)| {
                    let active = mode == selected;
                    let hover = theme.control_hover();
                    let active_fill = theme.control_active();
                    div()
                        .id(SharedString::from(format!("color-scheme-{label}")))
                        .flex_col()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .p(theme.spacing(DynamicSpacing::Base08))
                        .gap(theme.spacing(DynamicSpacing::Base06))
                        .rounded(RADIUS_LG)
                        .border_1()
                        .border_color(if active {
                            theme.text_accent
                        } else {
                            theme.hairline()
                        })
                        .bg(if active {
                            active_fill
                        } else {
                            theme.card_surface()
                        })
                        .when(!active, |tile| tile.hover(move |style| style.bg(hover)))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| theme::choose(cx, |p| p.mode = mode))
                        .child(
                            div()
                                .w_full()
                                .rounded(RADIUS_MD)
                                .overflow_hidden()
                                .border_1()
                                .border_color(theme.hairline())
                                .child(
                                    theme_wireframe::ThemeWireframe { light, dark, mode }.render(),
                                ),
                        )
                        .child(
                            div()
                                .text_center()
                                .text_size(LabelSize::Small.rems())
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active { theme.text } else { theme.text_muted })
                                .child(label),
                        )
                }),
            )
    }
}
pub(super) struct ThemeLibraryCard<'a> {
    pub document: Arc<ThemeDocument>,
    pub prefs: &'a ThemePreferences,
}
impl ThemeLibraryCard<'_> {
    pub(super) fn render(self, theme: &Theme, cx: &mut Context<SettingsPage>) -> Stateful<Div> {
        let Self { document, prefs } = self;
        let select = document.clone();
        let duplicate = document.clone();
        let hover = theme.control_hover();
        div()
            .id(SharedString::from(format!("theme-family-{}", document.id)))
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.card_surface())
            .hover(move |style| style.bg(hover))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                theme::choose(cx, |p| {
                    p.light = select.name_for(Appearance::Light);
                    p.dark = select.name_for(Appearance::Dark);
                })
            })
            .child(
                ThemePreviewCircles {
                    document: &document,
                    prefs,
                }
                .render(theme),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .px(theme.spacing(DynamicSpacing::Base12))
                    .pt(theme.spacing(DynamicSpacing::Base08))
                    .pb(theme.spacing(DynamicSpacing::Base12))
                    .child(
                        div()
                            .flex_1()
                            .truncate_text()
                            .text_size(LabelSize::Default.rems())
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(document.name.clone()),
                    )
                    .child(
                        icon_button(
                            SharedString::from(format!("duplicate-theme-{}", document.id)),
                            "copy",
                            theme,
                        )
                        .tooltip(tooltip("Duplicate theme"))
                        .on_click(cx.listener(
                            move |page, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                page.edit_theme(duplicate.clone(), true, window, cx);
                            },
                        )),
                    ),
            )
    }
}
struct ThemePreviewCircles<'a> {
    document: &'a ThemeDocument,
    prefs: &'a ThemePreferences,
}
impl ThemePreviewCircles<'_> {
    fn render(self, theme: &Theme) -> Div {
        let Self { document, prefs } = self;
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .pt(theme.spacing(DynamicSpacing::Base12))
            .children(
                [Appearance::Light, Appearance::Dark]
                    .into_iter()
                    .map(|mode| {
                        let name = document.name_for(mode);
                        let active = match mode {
                            Appearance::Light => prefs.light == name,
                            Appearance::Dark => prefs.dark == name,
                        };
                        let palette = Preview::of(document, mode);
                        div()
                            .id(SharedString::from(format!("use-theme-{name}")))
                            .relative()
                            .size(px(66.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(tooltip(format!(
                                "Use for {} mode only",
                                mode.label().to_lowercase()
                            )))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                theme::choose(cx, |p| match mode {
                                    Appearance::Light => p.light = name.clone(),
                                    Appearance::Dark => p.dark = name.clone(),
                                });
                            })
                            .child(swatch(&palette, mode, theme))
                            .when(active, |container| {
                                container
                                    .child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(theme.text_accent),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom(px(1.))
                                            .right(px(1.))
                                            .size(px(20.))
                                            .rounded(RADIUS_SM)
                                            .border_1()
                                            .border_color(theme.hairline())
                                            .bg(theme.surface)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                preview_image(mode_icon(mode, theme.text))
                                                    .size(px(12.)),
                                            ),
                                    )
                            })
                    }),
            )
    }
}

fn mode_icon(mode: Appearance, color: Hsla) -> String {
    let paths = match mode {
        Appearance::Light => {
            r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M4.93 4.93l1.42 1.42m11.3 11.3 1.42 1.42m0-14.14-1.42 1.42m-11.3 11.3-1.42 1.42"/>"#
        }
        Appearance::Dark => {
            r#"<path d="M20.985 12.486a9 9 0 1 1-9.473-9.472.5.5 0 0 1 .497.742 6.5 6.5 0 0 0 8.236 8.232.5.5 0 0 1 .74.498Z"/>"#
        }
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="{}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{paths}</svg>"#,
        hex(color)
    )
}

fn swatch(p: &Preview, mode: Appearance, theme: &Theme) -> Div {
    let (ax, ay, bx, by, opacity, base) = match mode {
        Appearance::Light => (72, 22, 18, 82, 0.72, gpui::white()),
        Appearance::Dark => (28, 78, 82, 18, 0.62, gpui::rgb(0x09090b).into()),
    };
    let canvas: Hsla =
        gpui::rgb(u32::from_str_radix(p.canvas.trim_start_matches('#'), 16).unwrap_or_default())
            .into();
    let base = hex(canvas.blend(base.opacity(0.2)));
    let accent = &p.accent;
    let action = &p.action;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="56" height="56" viewBox="0 0 56 56"><defs><radialGradient id="a" cx="{ax}%" cy="{ay}%" r="62%"><stop stop-color="{accent}"/><stop offset=".48" stop-color="{accent}" stop-opacity="{opacity}"/><stop offset="1" stop-color="{accent}" stop-opacity="0"/></radialGradient><radialGradient id="b" cx="{bx}%" cy="{by}%" r="60%"><stop stop-color="{action}" stop-opacity=".45"/><stop offset="1" stop-color="{action}" stop-opacity="0"/></radialGradient></defs><circle cx="28" cy="28" r="28" fill="{base}"/><circle cx="28" cy="28" r="28" fill="url(#b)"/><circle cx="28" cy="28" r="28" fill="url(#a)"/></svg>"#
    );
    div()
        .size(px(56.))
        .rounded_full()
        .overflow_hidden()
        .border_1()
        .border_color(theme.hairline())
        .child(
            preview_image(svg)
                .size_full()
                .object_fit(gpui::ObjectFit::Fill),
        )
}
