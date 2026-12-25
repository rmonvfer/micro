use super::*;
use crate::workspace::Workspace;

pub(super) struct ProjectsSettings;

impl SettingsPage {
    pub(crate) fn open_project(&mut self, project: PathBuf, cx: &mut Context<Self>) {
        self.select_section(Section::Projects, cx);
        self.workspace_project = Some(project);
        self.search_target = Some((
            "Selected project",
            gpui::ScrollAnchor::for_handle(self.scroll.clone()),
            Cell::new(false),
        ));
        cx.notify();
    }
}

impl ProjectsSettings {
    pub(super) fn render(
        page: &SettingsPage,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let mut projects = window
            .root::<Workspace>()
            .flatten()
            .map(|workspace| workspace.read(cx).recent_projects.clone())
            .unwrap_or_default();
        if let Some(project) = &page.workspace_project
            && !projects.contains(project)
        {
            projects.insert(0, project.clone());
        }
        let add = button("settings-open-project", Some("plus"), "Open folder…", theme)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsPageEvent::OpenProjects)));
        let actions = div()
            .id("settings-project-actions")
            .anchor_scroll(page.search_anchor_for("Open project folder"))
            .flex()
            .items_center()
            .justify_between()
            .px(px(16.))
            .min_h(px(28.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Projects"),
            )
            .child(add);
        let rows = if projects.is_empty() {
            vec![div()
                .p(px(16.))
                .text_size(px(14.))
                .text_color(theme.text_muted)
                .child("No projects open.")
                .into_any_element()]
        } else {
            projects
                .into_iter()
                .map(|project| {
                    let title = store::project_name(&project);
                    let path = shorten_home(&project);
                    div()
                        .id(SharedString::from(format!(
                            "settings-project-{}",
                            project.display()
                        )))
                        .when(page.workspace_project.as_ref() == Some(&project), |row| {
                            row.anchor_scroll(page.search_anchor_for("Selected project"))
                                .debug_selector(|| "selected-settings-project".into())
                                .bg(theme.control_active())
                        })
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(12.))
                        .child(icon("folder", px(16.), theme.text_muted))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .flex_1()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(theme.text_muted)
                                        .child(path),
                                ),
                        )
                        .child(
                            button(
                                SharedString::from(format!("reveal-project-{}", project.display())),
                                None,
                                "Reveal",
                                theme,
                            )
                            .on_click(move |_, _, cx| cx.reveal_path(&project)),
                        )
                        .into_any_element()
                })
                .collect()
        };
        vec![div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(actions)
            .child(SettingsGroup::render(rows, theme))
            .into_any_element()]
    }
}
