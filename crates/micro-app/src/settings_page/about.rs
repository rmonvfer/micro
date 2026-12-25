use super::*;

struct Notice {
    name: &'static str,
    license: &'static str,
    text: &'static str,
}

const NOTICES: &[Notice] = &[
    Notice {
        name: "IBM Plex Sans",
        license: "SIL Open Font License",
        text: include_str!("../../assets/app/fonts/ibm-plex-sans/license.txt"),
    },
    Notice {
        name: "Lucide",
        license: "ISC and MIT",
        text: include_str!("../../assets/app/icons/LICENSE"),
    },
    Notice {
        name: "models.dev",
        license: "MIT",
        text: include_str!("../../assets/app/providers/LICENSE-models.dev"),
    },
    Notice {
        name: "T3 Code",
        license: "MIT",
        text: include_str!("../../assets/app/icons/LICENSE-t3code"),
    },
    Notice {
        name: "Terminal themes",
        license: "Bundled notices",
        text: include_str!("../../assets/app/themes/LICENSES"),
    },
];

pub(super) struct AboutSettingsPanel;

impl AboutSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let version = env!("CARGO_PKG_VERSION");
        let hover = theme.control_hover();
        let active = theme.control_active();
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Version"),
            )
            .child(
                div()
                    .id("copy-app-version")
                    .role(gpui::Role::Button)
                    .tab_index(0)
                    .aria_label(format!("Copy version {version}"))
                    .tooltip(tooltip("Copy version"))
                    .cursor_pointer()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(theme.hairline())
                    .bg(theme.badge_fill())
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(active))
                    .text_size(px(11.))
                    .font_family(theme::FONT_FAMILY)
                    .text_color(theme.text_muted)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(version.to_owned()))
                    })
                    .child(version),
            );
        let row = div()
            .id("app-version")
            .anchor_scroll(page.search_anchor_for("Version"))
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(16.))
            .py(px(12.))
            .child(title)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child("Current version of the application."),
            );
        let legal = page
            .setting_row(
                "Open-source licenses",
                "Notices for the fonts, icons, and themes used by Harness.",
                theme,
            )
            .child(
                button("view-licenses", None, "View licenses", theme).on_click(
                    cx.listener(|page, _, _, cx| page.select_section(Section::Licenses, cx)),
                ),
            );
        vec![
            SettingsSection::render("App", vec![row.into_any_element()], theme).into_any_element(),
            SettingsSection::render("Legal", vec![legal.into_any_element()], theme)
                .into_any_element(),
        ]
    }
}

pub(super) struct OpenSourceLicenses;

impl OpenSourceLicenses {
    pub(super) fn render(
        page: &SettingsPage,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let query = page.license_search.read(cx).text().trim().to_lowercase();
        let notices: Vec<_> = NOTICES
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.name.to_lowercase().contains(&query) || n.license.to_lowercase().contains(&query)
            })
            .map(|(index, notice)| Self::row(page, index, notice, theme, cx))
            .collect();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(16.))
            .gap(px(8.))
            .min_h(px(28.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Third-party notices"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(format!("{} / {}", notices.len(), NOTICES.len())),
                    )
                    .child(
                        field_frame(
                            page.license_search.focus_handle(cx).is_focused(window),
                            theme,
                        )
                        .w(px(176.))
                        .gap(px(6.))
                        .child(icon("search", px(12.), theme.text_muted))
                        .child(page.license_search.clone()),
                    ),
            );
        let body = if notices.is_empty() {
            card(theme)
                .py(px(32.))
                .px(px(16.))
                .text_center()
                .text_color(theme.text_muted)
                .text_size(px(14.))
                .child("No licenses match that search.")
        } else {
            SettingsGroup::render(notices, theme)
        };
        vec![div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(header)
            .child(body)
            .into_any_element()]
    }

    fn row(
        page: &SettingsPage,
        index: usize,
        notice: &'static Notice,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> AnyElement {
        let expanded = page.license_expanded == Some(index);
        let hover = theme.control_hover();
        let header = div()
            .id(("license", index))
            .role(gpui::Role::Button)
            .aria_label(notice.name)
            .tab_index(0)
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .py(px(12.))
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |page, _, _, cx| {
                page.license_expanded = (!expanded).then_some(index);
                cx.notify();
            }))
            .child(icon(
                if expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                px(14.),
                theme.text_muted,
            ))
            .child(div().flex_1().text_size(px(14.)).child(notice.name))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(notice.license),
            );
        div()
            .child(header)
            .when(expanded, |row| {
                row.child(
                    div()
                        .px(px(16.))
                        .pb(px(12.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .font_family(theme::FONT_FAMILY)
                        .text_color(theme.text_muted)
                        .child(notice.text),
                )
            })
            .into_any_element()
    }
}
