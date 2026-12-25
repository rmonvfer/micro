use super::*;
use crate::settings::BackgroundActivity;

mod diagnostics;
pub(super) use diagnostics::{Diagnostics, DiagnosticsSettingsPanel};

const PROFILES: &[(BackgroundActivity, &str)] = &[
    (BackgroundActivity::Balanced, "Balanced"),
    (BackgroundActivity::Performance, "Performance"),
    (BackgroundActivity::BatterySaver, "Battery saver"),
];

pub(super) struct MaintenanceSettingsPanel;

impl MaintenanceSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let mut updates = Vec::new();
        match &page.micro {
            Load::Ready(config) => {
                let switch = page
                    .toggle(
                        "provider-update-checks",
                        config.live_models,
                        true,
                        theme,
                        cx,
                        |on, page, cx| page.change_micro(MicroChange::LiveModels(on), cx),
                    )
                    .aria_label("Provider update checks")
                    .debug_selector(|| "provider-update-checks".into());
                updates.push(page.setting_row("Provider update checks", "Fetch current model listings from connected providers when loading the model catalog.", theme).child(switch).into_any_element());
            }
            Load::Loading => updates.push(loading_card("Loading provider update checks…", theme)),
            Load::Failed(message) => updates.push(
                notice_card(
                    "Could not load provider update checks",
                    message.clone(),
                    theme,
                )
                .into_any_element(),
            ),
        }
        updates.push(
            page.setting_row(
                "Continue threads after restarts",
                "This local agent requires you to resume interrupted work after a restart.",
                theme,
            )
            .child(
                div()
                    .flex_none()
                    .text_size(LabelSize::Default.rems())
                    .line_height(UI_LABEL_LINE_HEIGHT)
                    .text_color(theme.text_muted)
                    .child("Unavailable"),
            )
            .into_any_element(),
        );
        let background = page.select_preference(
            "background-activity",
            PROFILES,
            settings.background_activity,
            theme,
            cx,
            |choice, settings| settings.background_activity = choice,
        );
        let policy = match settings.background_activity {
            BackgroundActivity::Balanced => "Pause provider health and catalog probes while the window is inactive.",
            BackgroundActivity::Performance => "Refresh provider health and model listings while Providers is open, including in an inactive window.",
            BackgroundActivity::BatterySaver => "Pause provider health and catalog probes on battery power or while the window is inactive.",
        };
        let activity = page
            .setting_row("Background activity", policy, theme)
            .child(background);
        let awake = page.setting_row("Keep awake while agents work", "Prevent idle system sleep while an agent is working. Closing a laptop lid still puts it to sleep.", theme)
            .child(page.toggle("keep-awake-while-agents-work", settings.keep_awake_while_working, true, theme, cx, |on, _, cx| {
                SettingsStore::update(cx, |settings| settings.keep_awake_while_working = on);
            }).aria_label("Keep awake while agents work"));
        let diagnostics = page
            .setting_row(
                "Diagnostics",
                "Inspect live processes and resource use on this computer.",
                theme,
            )
            .child(
                button("view-diagnostics", None, "View diagnostics", theme)
                    .debug_selector(|| "view-diagnostics".into())
                    .on_click(
                        cx.listener(|page, _, _, cx| page.select_section(Section::Diagnostics, cx)),
                    ),
            );
        vec![
            SettingsSection::render("Updates", updates, theme).into_any_element(),
            SettingsSection::render(
                "Background activity",
                vec![activity.into_any_element(), awake.into_any_element()],
                theme,
            )
            .into_any_element(),
            SettingsSection::render("Diagnostics", vec![diagnostics.into_any_element()], theme)
                .into_any_element(),
        ]
    }
}

impl SettingsPage {
    pub(super) fn background_probe_due(
        &self,
        active: bool,
        cx: &App,
    ) -> Option<BackgroundActivity> {
        let settings = SettingsStore::get(cx);
        let profile = settings.background_activity;
        let interval = settings.provider_health_interval_secs;
        (interval > 0
            && !self.provider_refreshing
            && (profile == BackgroundActivity::Performance || active)
            && self
                .provider_checked_at
                .is_none_or(|last| last.elapsed().as_secs() >= interval))
        .then_some(profile)
    }
}

pub(super) use crate::services::diagnostics::on_external_power;
pub(crate) use crate::services::diagnostics::AwakeWhileWorking;

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dev-control")]
    use gpui::{Modifiers, TestAppContext};
    use std::process::Command;

    #[test]
    fn idle_sleep_assertion_is_shared_across_updates_and_released_after_work() {
        let mut active = AwakeWhileWorking::default();
        active.set(true);
        let id = active.assertion_pid().unwrap();
        active.set(true);
        assert_eq!(active.assertion_pid().unwrap(), id);
        active.set(false);
        assert!(active.assertion_pid().is_none());
        let after = Command::new("/bin/ps")
            .args(["-p", &id.to_string(), "-o", "pid="])
            .output()
            .unwrap();
        assert!(after.stdout.is_empty());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn maintenance_updates_catalog_settings_and_opens_local_process_diagnostics() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("micro.json");
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(|window, cx| {
            let mut page = SettingsPage::new(window, cx);
            page.select_section(Section::Maintenance, cx);
            page
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            page.update(cx, |page, cx| {
                page.micro = Load::Ready(micro_settings::load_from(&config).unwrap());
                page.provider_checked_at = None;
                page.provider_refreshing = false;
                assert_eq!(
                    page.background_probe_due(true, cx),
                    Some(BackgroundActivity::Balanced)
                );
                assert_eq!(page.background_probe_due(false, cx), None);
                SettingsStore::update(cx, |settings| {
                    settings.background_activity = BackgroundActivity::Performance
                });
                assert_eq!(
                    page.background_probe_due(false, cx),
                    Some(BackgroundActivity::Performance)
                );
                cx.notify();
            })
        });
        cx.run_until_parked();
        let toggle = cx.debug_bounds("provider-update-checks").unwrap();
        cx.simulate_click(toggle.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(micro_settings::load_from(&config).unwrap().live_models);
        let open = cx.debug_bounds("view-diagnostics").unwrap();
        let activity = cx.debug_bounds("background-activity").unwrap();
        assert_eq!(activity.size.height, open.size.height);
        assert_eq!(open.size.height, px(28.));
        cx.simulate_click(open.center(), Modifiers::default());
        cx.run_until_parked();
        page.read_with(cx, |page, _| {
            assert_eq!(page.section, Section::Diagnostics);
            assert!(page.diagnostics.last_pid_is(std::process::id()));
        });
        let refresh = cx.debug_bounds("refresh-diagnostics").unwrap();
        cx.simulate_click(refresh.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| page.diagnostics.sample_count() >= 2));
    }
}
