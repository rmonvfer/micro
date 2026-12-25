use super::*;

pub(super) const FOLDERS: &str = "Boring sidebar (group by project)";
pub(super) const MULTILINE: &str = "Two-line folder rows";

pub(super) struct LabsSettingsPanel;

impl LabsSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let row = BoringSidebarRow::render(page, settings, theme, cx);
        vec![
            SettingsSection::render("Beta", vec![row.into_any_element()], theme).into_any_element(),
        ]
    }
}

struct BoringSidebarRow;

impl BoringSidebarRow {
    fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Div {
        let control = page
            .toggle(
                "boring-sidebar",
                settings.sidebar_project_folders,
                true,
                theme,
                cx,
                |on, _, cx| {
                    SettingsStore::update(cx, |settings| settings.sidebar_project_folders = on);
                },
            )
            .aria_label(FOLDERS)
            .debug_selector(|| "boring-sidebar".into());
        let folders = page.setting_row(
            FOLDERS,
            "Group sidebar threads into project folders. Pinned threads stay on top and Settled stays below the folders.",
            theme,
        ).child(control);
        div()
            .child(folders)
            .when(settings.sidebar_project_folders, |section| {
                section.child(
                    div()
                        .mx(theme.spacing(DynamicSpacing::Base16))
                        .mb(theme.spacing(DynamicSpacing::Base08))
                        .border_l_1()
                        .border_color(theme.hairline())
                        .child(BoringSidebarMultilineRow::render(page, settings, theme, cx)),
                )
            })
    }
}

struct BoringSidebarMultilineRow;

impl BoringSidebarMultilineRow {
    fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> impl IntoElement {
        let control = page
            .toggle(
                "boring-sidebar-multiline",
                settings.sidebar_multiline_folder_rows,
                true,
                theme,
                cx,
                |on, _, cx| {
                    SettingsStore::update(cx, |settings| {
                        settings.sidebar_multiline_folder_rows = on
                    });
                },
            )
            .aria_label(MULTILINE)
            .debug_selector(|| "boring-sidebar-multiline".into());
        page.setting_row(
            MULTILINE,
            "Show the thread title on the first line and its checkout and model details below.",
            theme,
        )
        .child(control)
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};

    #[test]
    fn sidebar_labs_switches_show_the_nested_option_and_save_both_choices() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(path.clone(), cx);
            SettingsStore::update(cx, |settings| settings.sidebar_project_folders = false);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (_, cx) = app.add_window_view(|window, cx| {
            let mut page = SettingsPage::new(window, cx);
            page.select_section(Section::Labs, cx);
            page
        });
        cx.run_until_parked();
        let click = |cx: &mut gpui::VisualTestContext, name: &'static str| {
            let control = cx.debug_bounds(name).expect(name);
            cx.simulate_click(control.center(), Modifiers::default());
        };
        assert!(cx.debug_bounds("boring-sidebar-multiline").is_none());
        click(cx, "boring-sidebar");
        click(cx, "boring-sidebar-multiline");
        let settings: Settings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(settings.sidebar_project_folders && settings.sidebar_multiline_folder_rows);
        click(cx, "boring-sidebar");
        assert!(cx.debug_bounds("boring-sidebar-multiline").is_none());
        let settings: Settings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(!settings.sidebar_project_folders && settings.sidebar_multiline_folder_rows);
    }
}
