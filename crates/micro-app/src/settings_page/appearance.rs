mod panel_animations;
mod preset_library;
mod theme_library;
mod theme_wireframe;
mod thread_details_items;

use super::*;
use crate::settings::{ColorScheme, ThemePreferences};
use crate::theme::ThemeDocument;
use gpui::{Bounds, MouseDownEvent, MouseMoveEvent, StyledImage};

pub(super) struct ThemeEditor {
    seed: Arc<ThemeDocument>,
    name: Entity<TextInput>,
    light_accent: Entity<TextInput>,
    dark_accent: Entity<TextInput>,
}

struct Preview {
    canvas: String,
    sidebar: String,
    surface: String,
    accent_surface: String,
    accent: String,
    message_surface: String,
    action: String,
}

fn hex(color: Hsla) -> String {
    format!("#{:06x}", u32::from(color.to_rgb()) >> 8)
}

impl Preview {
    fn of(doc: &ThemeDocument, mode: Appearance) -> Self {
        let color = |key| doc.color(mode, key).to_owned();
        let mut p = Self {
            canvas: color("canvas"),
            sidebar: color("sidebar"),
            surface: color("surface"),
            accent_surface: color("accentSurface"),
            accent: color("accent"),
            message_surface: color("messageSurface"),
            action: color("messageAction"),
        };
        if doc.id == "t3-code" {
            let colors = match mode {
                Appearance::Light => [
                    "#fafafa", "#ffffff", "#f4f4f5", "#f4f4f5", "#e4e4e7", "#4f46e5",
                ],
                Appearance::Dark => [
                    "#0f0f10", "#121212", "#27272a", "#1c1c1f", "#27272a", "#8b9cff",
                ],
            };
            [
                p.sidebar,
                p.surface,
                p.accent_surface,
                p.accent,
                p.message_surface,
                p.action,
            ] = colors.map(str::to_owned);
        }
        p
    }

    fn selected(name: &str, mode: Appearance, registry: &ThemeRegistry) -> Self {
        if let Some(doc) = registry
            .documents
            .iter()
            .find(|doc| doc.name_for(mode) == name)
        {
            return Self::of(doc, mode);
        }
        if let Some(t) = registry.find(name) {
            return Self {
                canvas: hex(t.surface),
                sidebar: hex(t.title_bar),
                surface: hex(t.elevated_surface),
                accent_surface: hex(t.element_background),
                accent: hex(t.text_accent),
                message_surface: hex(t.user_bubble()),
                action: hex(t.text_accent),
            };
        }
        Self::of(&registry.documents[0], mode)
    }
}

fn preview_image(svg: String) -> gpui::Img {
    gpui::img(Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Svg,
        svg.into_bytes(),
    )))
}

impl SettingsPage {
    pub(super) fn render_appearance(
        &self,
        settings: &Settings,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            self.appearance_library(theme, window, cx)
                .into_any_element(),
            self.appearance_interface(settings, theme, window, cx)
                .into_any_element(),
            SettingsSection::render(
                "Typography",
                vec![
                    self.setting_row(
                        "Interface font size",
                        "Size of text in the interface and conversation.",
                        theme,
                    )
                    .child(self.stepper(
                        "ui-font-size",
                        settings.ui_font_size,
                        UI_FONT_SIZE_RANGE,
                        1.,
                        format!("{} pt", settings.ui_font_size),
                        theme,
                        cx,
                        |size, _, cx| {
                            SettingsStore::update(cx, |settings| settings.ui_font_size = size)
                        },
                    ))
                    .into_any_element(),
                    self.setting_row(
                        "Density",
                        "Spacing between messages and interface rows.",
                        theme,
                    )
                    .child(self.segmented(
                        "density",
                        &[
                            (UiDensity::Compact, "Compact"),
                            (UiDensity::Default, "Default"),
                            (UiDensity::Comfortable, "Comfortable"),
                        ],
                        settings.density,
                        theme,
                        cx,
                        |density, _, cx| {
                            SettingsStore::update(cx, |settings| settings.density = density)
                        },
                    ))
                    .into_any_element(),
                    self.setting_row(
                        "Code font",
                        "Font family for code blocks, diffs, and tool output.",
                        theme,
                    )
                    .child(text_field(&self.code_font, window, theme, cx))
                    .into_any_element(),
                    self.word_wrap_row(settings, theme, cx),
                ],
                theme,
            )
            .into_any_element(),
        ]
    }

    fn render_theme_group(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = self.theme_search.read(cx).text().trim().to_lowercase();
        let filter = self.theme_filter;
        let matches: Vec<Arc<Theme>> = ThemeRegistry::themes(cx)
            .iter()
            .filter(|candidate| filter.matches(candidate))
            .filter(|candidate| query.is_empty() || candidate.name.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let total = matches.len();
        let hidden = total.saturating_sub(self.theme_limit);
        let active = cx.theme().name.clone();
        let available = f32::from(self.content_width(theme));
        let columns = ((available + 8.) / 264.).floor().max(1.) as u16;
        let search_focused = self.theme_search.focus_handle(cx).is_focused(window);

        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .pb(theme.spacing(DynamicSpacing::Base08))
                    .child(group_caption("Theme library", theme))
                    .child(
                        button("import-theme", Some("folder"), "Import theme file", theme)
                            .on_click(cx.listener(|page, _, _, cx| page.import_theme(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.spacing(DynamicSpacing::Base12))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .child(
                                field_frame(search_focused, theme)
                                    .flex_1()
                                    .min_w_0()
                                    .gap(theme.spacing(DynamicSpacing::Base08))
                                    .child(icon("search", IconSize::Small.rems(), theme.text_muted))
                                    .child(
                                        div().flex_1().min_w_0().child(self.theme_search.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(LabelSize::Small.rems())
                                            .text_color(theme.text_placeholder)
                                            .child(SharedString::from(total.to_string())),
                                    ),
                            )
                            .child(self.segmented(
                                "theme-filter",
                                &[
                                    (AppearanceFilter::All, "All"),
                                    (AppearanceFilter::Dark, "Dark"),
                                    (AppearanceFilter::Light, "Light"),
                                ],
                                self.theme_filter,
                                theme,
                                cx,
                                |filter, page, cx| {
                                    page.theme_filter = filter;
                                    page.theme_limit = THEME_PAGE_SIZE;
                                    cx.notify();
                                },
                            )),
                    )
                    .child(if matches.is_empty() {
                        div()
                            .py(theme.spacing(DynamicSpacing::Base24))
                            .flex()
                            .justify_center()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child("No themes match.")
                            .into_any_element()
                    } else {
                        div()
                            .grid()
                            .grid_cols(columns)
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .children(matches.into_iter().take(self.theme_limit).map(|candidate| {
                                let selected = candidate.name == active;
                                preset_library::preset_card(candidate, selected, theme)
                            }))
                            .into_any_element()
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .when(hidden > 0, |footer| {
                                footer.child(
                                    button(
                                        "more-themes",
                                        Some("chevron-down"),
                                        format!("Show more ({hidden})"),
                                        theme,
                                    )
                                    .on_click(cx.listener(
                                        |page, _: &ClickEvent, _, cx| {
                                            page.theme_limit += THEME_PAGE_SIZE;
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                button(
                                    "open-themes-folder",
                                    Some("folder"),
                                    "Themes Folder",
                                    theme,
                                )
                                .on_click(
                                    |_: &ClickEvent, _, cx| {
                                        let directory = theme::user_theme_dir();
                                        if let Err(error) = std::fs::create_dir_all(&directory) {
                                            log::warn!(
                                                "failed to create {}: {error}",
                                                directory.display()
                                            );
                                        }
                                        cx.open_with_system(&directory);
                                    },
                                ),
                            )
                            .child(
                                button("reload-themes", Some("refresh-cw"), "Reload", theme)
                                    .on_click(|_: &ClickEvent, _, cx| theme::reload_themes(cx)),
                            ),
                    ),
            )
    }

    pub(super) fn appearance_library(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let prefs = theme::preferences(cx);
        let registry = cx.global::<ThemeRegistry>();
        let light = Preview::selected(&prefs.light, Appearance::Light, registry);
        let dark = Preview::selected(&prefs.dark, Appearance::Dark, registry);
        let documents = registry.documents.clone();
        let seed = documents
            .iter()
            .find(|doc| doc.name_for(theme.appearance) == theme.name.as_ref())
            .cloned()
            .unwrap_or_else(|| documents[0].clone());
        let width = f32::from(self.content_width(theme));
        let columns = ((width + 8.) / 264.).floor().max(1.) as u16;
        div()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base12))
            .child(
                div()
                    .id("color-scheme")
                    .anchor_scroll(self.search_anchor_for("Color scheme"))
                    .child(group_caption("Color scheme", theme)),
            )
            .child(
                theme_library::ColorSchemeSelector {
                    light: &light,
                    dark: &dark,
                    selected: prefs.mode,
                }
                .render(theme),
            )
            .child(
                div()
                    .id("theme-families")
                    .anchor_scroll(self.search_anchor_for("Themes"))
                    .pt(theme.spacing(DynamicSpacing::Base20))
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(
                        div()
                            .text_size(LabelSize::Large.rems())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Themes"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .child(
                                button("create-theme", Some("palette"), "Create theme", theme)
                                    .on_click(cx.listener(
                                        move |page, _: &ClickEvent, window, cx| {
                                            page.edit_theme(seed.clone(), false, window, cx)
                                        },
                                    )),
                            )
                            .child(
                                button("add-theme", Some("plus"), "Add theme", theme).on_click(
                                    cx.listener(|page, _: &ClickEvent, _, cx| {
                                        page.theme_picker_open = !page.theme_picker_open;
                                        page.theme_editor = None;
                                        page.theme_error = None;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    ),
            )
            .when_some(self.theme_error.as_ref(), |body, error| {
                body.child(notice_card(
                    "Theme could not be saved",
                    error.clone(),
                    theme,
                ))
            })
            .when_some(self.theme_editor.as_ref(), |body, editor| {
                body.child(self.theme_editor_panel(editor, theme, window, cx))
            })
            .when(self.theme_picker_open, |body| {
                body.child(self.render_theme_group(theme, window, cx))
            })
            .child(
                div()
                    .grid()
                    .grid_cols(columns)
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .children(documents.into_iter().map(|doc| {
                        theme_library::ThemeLibraryCard {
                            document: doc,
                            prefs: &prefs,
                        }
                        .render(theme, cx)
                    })),
            )
    }

    pub(super) fn appearance_interface(
        &self,
        settings: &Settings,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let widths = [
            (ChatWidth::Comfortable, "Comfortable"),
            (ChatWidth::Wide, "Wide"),
            (ChatWidth::Full, "Full"),
            (ChatWidth::Narrow, "Narrow"),
        ];
        let current = widths
            .iter()
            .find(|(w, _)| *w == settings.chat_width)
            .expect("known width")
            .1;
        SettingsSection::render(
            "Interface",
            vec![
                self.setting_row(
                    "Contrast",
                    "Adjust the contrast of colors and borders across the interface.",
                    theme,
                )
                .child(slider(
                    "contrast",
                    settings.appearance_contrast,
                    50,
                    200,
                    1,
                    "%",
                    theme,
                    |s, v| s.appearance_contrast = v,
                ))
                .into_any_element(),
                self.setting_row(
                    "Glass opacity",
                    "Higher values make menus, dialogs, and the composer more solid.",
                    theme,
                )
                .child(slider(
                    "glass-opacity",
                    settings.glass_opacity.into(),
                    40,
                    100,
                    1,
                    "%",
                    theme,
                    |s, v| s.glass_opacity = v as u8,
                ))
                .into_any_element(),
                self.setting_row(
                    "Chat width",
                    "Set how wide messages and the composer can grow on large screens.",
                    theme,
                )
                .child(
                    self.preference_dropdown(
                        "chat-width",
                        current.into(),
                        widths
                            .iter()
                            .map(|(width, label)| DropdownItem {
                                label: (*label).into(),
                                group: None,
                                selected: *width == settings.chat_width,
                            })
                            .collect(),
                        theme,
                        cx,
                        move |index, _, cx| {
                            SettingsStore::update(cx, |s| s.chat_width = widths[index].0)
                        },
                    ),
                )
                .into_any_element(),
                thread_details_items::ThreadDetailsItemsRow::render(self, settings, theme, cx),
                panel_animations::advanced(self, settings, theme, window, cx),
            ],
            theme,
        )
    }

    fn edit_theme(
        &mut self,
        seed: Arc<ThemeDocument>,
        duplicate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let make_input = |label: &'static str, initial: &str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = TextInput::new(label, cx);
                field.set_text(initial, cx);
                field
            })
        };
        let name = make_input(
            "Theme name",
            &if duplicate {
                format!("{} copy", seed.name)
            } else {
                String::new()
            },
            cx,
        );
        window.focus(&name.focus_handle(cx), cx);
        self.theme_editor = Some(ThemeEditor {
            name,
            light_accent: make_input("#1b4ed8", seed.color(Appearance::Light, "accent"), cx),
            dark_accent: make_input("#346bf1", seed.color(Appearance::Dark, "accent"), cx),
            seed,
        });
        self.theme_picker_open = false;
        self.theme_error = None;
        cx.notify();
    }

    fn theme_editor_panel(
        &self,
        editor: &ThemeEditor,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let field = |label: &'static str, input: &Entity<TextInput>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(theme.spacing(DynamicSpacing::Base12))
                .child(label)
                .child(text_field(input, window, theme, cx))
        };
        card(theme)
            .p(theme.spacing(DynamicSpacing::Base12))
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(field("Name", &editor.name))
            .child(field("Light accent", &editor.light_accent))
            .child(field("Dark accent", &editor.dark_accent))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(
                        button("cancel-theme-editor", None, "Cancel", theme).on_click(cx.listener(
                            |page, _, _, cx| {
                                page.theme_editor = None;
                                page.theme_error = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("save-theme-editor", None, "Save theme", theme)
                            .on_click(cx.listener(|page, _, _, cx| page.save_edited_theme(cx))),
                    ),
            )
    }

    fn save_edited_theme(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.theme_editor else {
            return;
        };
        let mut document = (*editor.seed).clone();
        document.name = editor.name.read(cx).text().to_owned();
        let result = (|| -> anyhow::Result<()> {
            for (mode, input) in [
                (Appearance::Light, &editor.light_accent),
                (Appearance::Dark, &editor.dark_accent),
            ] {
                let value = input.read(cx).text();
                if value != editor.seed.color(mode, "accent") {
                    for key in ["accent", "focus", "messageAction"] {
                        document.set_color(mode, key, value)?;
                    }
                }
            }
            theme::save_document(document, cx)
        })();
        match result {
            Ok(()) => {
                self.theme_editor = None;
                self.theme_error = None;
            }
            Err(error) => self.theme_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    pub(super) fn import_theme(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import theme".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            if let Some(path) = paths.first() {
                let _ = this.update(cx, |page, cx| {
                    match theme::import(path, cx) {
                        Ok(()) => {
                            page.theme_picker_open = false;
                            page.theme_error = None;
                        }
                        Err(e) => page.theme_error = Some(format!("{e:#}")),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

#[allow(clippy::too_many_arguments)]
fn slider(
    id: &'static str,
    value: u16,
    min: u16,
    max: u16,
    step: u16,
    suffix: &'static str,
    theme: &Theme,
    change: fn(&mut Settings, u16),
) -> Div {
    let fraction = (value - min) as f32 / (max - min) as f32;
    let track = Rc::new(std::cell::Cell::<Option<Bounds<Pixels>>>::new(None));
    let measured = track.clone();
    let adjust = move |position: Pixels, cx: &mut App| {
        if let Some(bounds) = track.get() {
            let fraction =
                (f32::from(position - bounds.left()) / f32::from(bounds.size.width)).clamp(0., 1.);
            SettingsStore::update(cx, |s| {
                change(
                    s,
                    min + (fraction * f32::from(max - min) / f32::from(step)).round() as u16 * step,
                )
            });
        }
    };
    let drag = adjust.clone();
    div()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base12))
        .child(
            div()
                .min_w(theme.spacing(DynamicSpacing::Base48))
                .text_center()
                .text_size(LabelSize::Default.rems())
                .line_height(UI_LABEL_LINE_HEIGHT)
                .text_color(theme.text_muted)
                .child(format!("{value}{suffix}")),
        )
        .child(
            div()
                .w(rems(9.25))
                .px(theme.spacing(DynamicSpacing::Base08))
                .h(ButtonSize::Medium.rems())
                .flex()
                .items_center()
                .cursor_pointer()
                .on_children_prepainted(move |children, _, _| {
                    measured.set(children.first().copied())
                })
                .id(id)
                .focusable()
                .tab_stop(true)
                .on_key_down(move |event, _, cx| {
                    let target = match event.keystroke.key.as_str() {
                        "left" | "down" => value.saturating_sub(step).max(min),
                        "right" | "up" => value.saturating_add(step).min(max),
                        "home" => min,
                        "end" => max,
                        _ => return,
                    };
                    SettingsStore::update(cx, |settings| change(settings, target));
                    cx.stop_propagation();
                })
                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
                    adjust(e.position.x, cx)
                })
                .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        drag(e.position.x, cx);
                    }
                })
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(theme.spacing(DynamicSpacing::Base06))
                        .rounded(RADIUS_SM)
                        .border_1()
                        .border_color(theme.hairline())
                        .bg(theme.badge_fill())
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(relative(fraction))
                                .rounded(RADIUS_SM)
                                .bg(theme.controls.primary),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(relative(fraction))
                                .ml(IconSize::Small.rems() * -0.5)
                                .top(theme.spacing(DynamicSpacing::Base04) * -1.)
                                .size(IconSize::Small.rems())
                                .rounded(RADIUS_SM)
                                .border_1()
                                .border_color(theme.control_border())
                                .bg(theme.control_fill()),
                        ),
                ),
        )
}
