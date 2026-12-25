use super::model_control::{default_controls, reset_button};
use super::*;

impl SettingsPage {
    pub(super) fn new_thread_defaults(
        &self,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows = Vec::new();
        if let Load::Ready(micro) = &self.micro {
            let description = if micro.provider.is_some() || micro.model.is_some() {
                "Default model for new threads."
            } else {
                "Default model for new threads, selected automatically."
            };
            rows.push(
                self.setting_row("Model", description, theme)
                    .child(self.settings_model_controls(ModelTarget::NewThreads, theme, cx))
                    .into_any_element(),
            );
            let choices = [
                (SandboxMode::WorkspaceWrite, Access::AskForApproval.label()),
                (SandboxMode::ReadOnly, Access::ReadOnly.label()),
                (SandboxMode::Full, Access::Full.label()),
            ];
            let selected = micro.sandbox.mode;
            let controls = default_controls()
                .when(selected != SandboxMode::default(), |controls| {
                    controls.child(
                        reset_button(
                            "reset-default-permissions",
                            "Reset default permissions",
                            theme,
                        )
                        .on_click(cx.listener(|page, _, _, cx| {
                            page.change_micro(MicroChange::SandboxMode(SandboxMode::default()), cx);
                        })),
                    )
                })
                .child(self.default_select(
                    "default-thread-permissions",
                    "Default permissions",
                    Some(match selected {
                        SandboxMode::WorkspaceWrite => "lock",
                        SandboxMode::ReadOnly => "eye",
                        SandboxMode::Full => "shield-off",
                    }),
                    &choices,
                    selected,
                    theme,
                    cx,
                    |mode, page, cx| {
                        page.change_micro(MicroChange::SandboxMode(mode), cx);
                    },
                ));
            rows.push(
                self.setting_row(
                    "Permissions",
                    "Default permissions for new threads. Projects can override them.",
                    theme,
                )
                .child(controls)
                .into_any_element(),
            );
        }
        let controls = default_controls()
            .when(
                settings.new_thread_mode != NewThreadMode::default(),
                |controls| {
                    controls.child(
                        reset_button("reset-default-workspace", "Reset default workspace", theme)
                            .on_click(|_, _, cx| {
                                SettingsStore::update(cx, |s| {
                                    s.new_thread_mode = NewThreadMode::default()
                                });
                            }),
                    )
                },
            )
            .child(self.default_select(
                "default-thread-workspace",
                "Default workspace",
                None,
                &[
                    (NewThreadMode::Local, "Local"),
                    (NewThreadMode::Worktree, "Worktree"),
                ],
                settings.new_thread_mode,
                theme,
                cx,
                |mode, _, cx| SettingsStore::update(cx, |s| s.new_thread_mode = mode),
            ));
        rows.push(
            self.setting_row("Workspace", "Where new threads start.", theme)
                .child(controls)
                .into_any_element(),
        );
        SettingsSection::render("New threads", rows, theme).into_any_element()
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::model_picker::ModelPickerEvent;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use micro_config::Thinking;
    use micro_models::Catalog;
    use micro_types::ThinkingLevel;

    fn click(cx: &mut VisualTestContext, id: &'static str) {
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }

    #[test]
    fn model_and_supported_effort_save_and_reset_from_the_threads_page() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let catalog = Catalog::bundled();
        let target = catalog
            .models()
            .iter()
            .find(|m| m.id.contains('/') && m.thinking_levels().contains(&ThinkingLevel::High))
            .unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(dir.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        cx.run_until_parked();
        cx.update(|_, cx| {
            page.update(cx, |page, cx| {
                page.micro = Load::Ready(micro_settings::load_from(&config_path).unwrap());
                page.select_section(Section::Threads, cx);
                page.model_control.resolve = None;
                page.models_task = None;
                page.models = Load::Ready(engine::AvailableModels {
                    models: vec![ModelChoice::from(target)],
                    error: None,
                });
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(search_settings("reasoning effort").contains(&SearchResult {
            section: Section::Threads,
            label: "Default model"
        }));
        click(cx, "default-thread-model");
        cx.update(|window, cx| {
            let picker = page
                .read(cx)
                .model_control
                .picker
                .as_ref()
                .unwrap()
                .0
                .clone();
            assert!(picker.focus_handle(cx).contains_focused(window, cx));
            picker.update(cx, |_, cx| {
                cx.emit(ModelPickerEvent::Picked {
                    provider: target.provider.clone(),
                    id: target.id.clone(),
                })
            });
        });
        cx.run_until_parked();
        assert_eq!(
            micro_settings::load_from(&config_path).unwrap().model,
            Some(target.qualified_id())
        );
        cx.update(|window, cx| {
            assert!(page.read(cx).model_control.trigger_focus.is_focused(window));
            page.update(cx, |page, cx| {
                page.model_control.resolve = None;
                page.model_control.model = Some(engine::DraftModel {
                    provider: target.provider.clone(),
                    id: target.id.clone(),
                    name: target.name.clone(),
                    levels: target.thinking_levels(),
                });
                page.models_task = None;
                page.models = Load::Ready(engine::AvailableModels {
                    models: vec![ModelChoice::from(target)],
                    error: None,
                });
                cx.notify();
            });
        });
        click(cx, "default-thread-effort");
        click(cx, "default-thread-effort-1");
        assert_eq!(
            micro_settings::load_from(&config_path).unwrap().thinking,
            target.thinking_levels()[1]
        );
        click(cx, "reset-default-model");
        let reset = micro_settings::load_from(&config_path).unwrap();
        assert_eq!(
            (reset.model, reset.provider, reset.thinking),
            (None, None, Thinking::default())
        );
        click(cx, "default-thread-workspace");
        click(cx, "default-thread-workspace-1");
        cx.update(|_, cx| {
            assert_eq!(
                SettingsStore::get(cx).new_thread_mode,
                NewThreadMode::Worktree
            )
        });
        click(cx, "reset-default-workspace");
        click(cx, "default-thread-permissions");
        click(cx, "default-thread-permissions-1");
        assert_eq!(
            micro_settings::load_from(&config_path)
                .unwrap()
                .sandbox
                .mode,
            SandboxMode::ReadOnly
        );
    }
}
