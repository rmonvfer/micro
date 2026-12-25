mod add;
mod failures;
mod instance;
mod models;
mod sign_in;

use super::*;
use crate::components::{muted_button, primary_button, ProviderInstanceIcon};
pub(super) use add::{AddProviderDialog, AddStep};
pub(super) use failures::ProviderErrors;
use failures::{inline_failure, status_failure};
use instance::ProviderInstanceCard;
pub(in crate::settings_page) use sign_in::ProviderSignIn;

pub(super) struct ProviderSettingsPanel;

impl ProviderSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let statuses = match &page.providers {
            Load::Loading => return vec![loading_card("Loading providers…", theme)],
            Load::Failed(error) => {
                return vec![status_failure(page, error, true, theme, cx)];
            }
            Load::Ready(statuses) => statuses,
        };
        let settings = SettingsStore::get(cx);
        let interval = settings.provider_health_interval_secs;
        let wide = page.content_width(theme) >= px(768.);
        let current = statuses
            .iter()
            .find(|status| Some(&status.provider) == page.selected_provider.as_ref());
        let signed_in = statuses.iter().filter(|status| status.is_authenticated());
        let can_add = statuses.iter().any(|status| !status.is_authenticated());
        let caption = if page.provider_refreshing {
            "Refreshing providers".to_owned()
        } else if page.provider_errors.refresh.is_some() {
            "Refresh failed".to_owned()
        } else {
            match page
                .provider_checked_at
                .map(|timestamp| timestamp.elapsed().as_secs())
            {
                Some(0..=59) => "Checked just now".to_owned(),
                Some(seconds) => format!("Checked {}m ago", seconds / 60),
                None => "Checked unavailable".to_owned(),
            }
        };
        let header = div()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .px(theme.spacing(DynamicSpacing::Base16))
            .min_h(ButtonSize::Medium.rems())
            .child(
                div()
                    .text_size(LabelSize::Large.rems())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Providers"),
            )
            .when(can_add, |header| {
                header.child(
                    icon_button("add-provider", "plus", theme)
                        .aria_label("Add provider")
                        .tooltip(tooltip("Add provider"))
                        .on_click(cx.listener(|page, _, _, cx| page.open_add_provider(cx))),
                )
            })
            .child(div().flex_1())
            .child(
                muted_button("refresh-providers", Some("refresh-cw"), caption, theme)
                    .aria_label("Refresh provider status")
                    .tooltip(tooltip("Refresh provider status"))
                    .on_click(cx.listener(|page, _, _, cx| {
                        page.refresh_providers(cx);
                        page.load_models(cx);
                    })),
            );
        let hover = theme.control_hover();
        let active = theme.control_active();
        let hover_text = theme.text;
        let list = div()
            .id("provider-instance-list")
            .flex()
            .flex_col()
            .min_h_0()
            .when(wide, |list| {
                list.w(px(272.))
                    .h_full()
                    .flex_none()
                    .overflow_y_scroll()
                    .border_r_1()
            })
            .when(!wide, |list| list.border_b_1())
            .border_color(theme.hairline())
            .bg(theme.surface.blend(theme.badge_fill().opacity(0.4)))
            .children(signed_in.map(|status| ProviderInstanceCard::list(page, status, theme, cx)))
            .when(can_add, |list| {
                list.child(
                    div()
                        .id("provider-list-add")
                        .debug_selector(|| "provider-list-add".into())
                        .role(gpui::Role::Button)
                        .aria_label("Add provider")
                        .tab_index(0)
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base12))
                        .px(theme.spacing(DynamicSpacing::Base16))
                        .py(theme.spacing(DynamicSpacing::Base12))
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text_muted)
                        .hover(move |row| row.bg(hover).text_color(hover_text))
                        .active(move |row| row.bg(active))
                        .child(icon("plus", IconSize::Medium.rems(), theme.text_muted))
                        .child("Add provider")
                        .on_click(cx.listener(|page, _, _, cx| page.open_add_provider(cx))),
                )
            });
        let detail = div()
            .id("provider-instance-editor")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(wide, |pane| pane.h_full().overflow_y_scroll())
            .child(match current {
                Some(status) => {
                    ProviderInstanceCard::editor(page, status, theme, window, cx).into_any_element()
                }
                None => div()
                    .p(theme.spacing(DynamicSpacing::Base24))
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.text_muted)
                    .child("No providers configured.")
                    .into_any_element(),
            });
        let provider_card = card(theme)
            .overflow_hidden()
            .when(wide, |card| {
                let height = (page.viewport.height - px(176.)).clamp(px(512.), px(704.));
                card.flex_row().h(height)
            })
            .child(list)
            .child(detail);
        let providers = div()
            .id("providers")
            .anchor_scroll(page.search_anchor_for("Providers"))
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(header)
            .when_some(page.provider_errors.refresh.as_deref(), |panel, error| {
                panel.child(status_failure(page, error, false, theme, cx))
            })
            .child(provider_card);
        let interval_input = page.stepper(
            "provider-health-interval",
            interval as f32,
            (0., 86_400.),
            30.,
            interval.to_string(),
            theme,
            cx,
            |seconds, _, cx| {
                SettingsStore::update(cx, |settings| {
                    settings.provider_health_interval_secs = seconds as u64
                })
            },
        );
        let interval_row = page
            .setting_row(
                "Health check interval",
                "Refresh provider status and models in the background. Set to 0 to disable.",
                theme,
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(interval_input)
                    .child(
                        div()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child("seconds"),
                    ),
            );
        let advanced =
            SettingsSection::render("Advanced", vec![interval_row.into_any_element()], theme);
        vec![providers.into_any_element(), advanced.into_any_element()]
    }
}

impl SettingsPage {
    pub(super) fn open_add_provider(&mut self, cx: &mut Context<Self>) {
        self.cancel_provider_login(cx);
        self.provider_to_add = None;
        self.provider_step = AddStep::Provider;
        self.show_all_providers = true;
        cx.notify();
    }

    pub(super) fn select_provider(&mut self, id: String, cx: &mut Context<Self>) {
        let name = SettingsStore::get(cx)
            .provider_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| provider_name(&id));
        self.provider_name_input
            .update(cx, |input, cx| input.set_text(name, cx));
        self.provider_model_filter
            .update(cx, |input, cx| input.set_text("", cx));
        self.selected_provider = Some(id);
        cx.notify();
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};

    #[test]
    fn provider_setup_keeps_the_selected_instance_while_the_dialog_is_open() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        cx.run_until_parked();
        page.update_in(cx, |page, _, cx| {
            page.section = Section::Providers;
            page.providers = Load::Ready(vec![
                ProviderStatus {
                    provider: "google".into(),
                    method: AuthMethod::ApiKey,
                    source: CredentialSource::Stored,
                    needs_refresh: false,
                    expires: None,
                },
                ProviderStatus {
                    provider: "openai".into(),
                    method: AuthMethod::ApiKey,
                    source: CredentialSource::Missing,
                    needs_refresh: false,
                    expires: None,
                },
            ]);
            page.select_provider("google".into(), cx);
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let bounds = cx.debug_bounds(id).expect(id);
            cx.simulate_click(bounds.center(), Modifiers::default());
        };
        cx.run_until_parked();
        click(cx, "provider-list-add");
        click(cx, "add-provider-option-openai");
        click(cx, "provider-wizard-next");
        cx.update(|_, cx| {
            let page = page.read(cx);
            assert!(page.provider_step == AddStep::Identity);
            assert_eq!(page.selected_provider.as_deref(), Some("google"));
            assert_eq!(page.provider_to_add.as_deref(), Some("openai"));
            assert_eq!(page.provider_label.read(cx).text(), provider_name("openai"));
        });
    }
}
