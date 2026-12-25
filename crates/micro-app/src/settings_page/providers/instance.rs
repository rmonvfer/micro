use super::models::ProviderModelsSection;
use super::*;
use crate::components::TruncateText;

pub(super) struct ProviderInstanceCard;

impl ProviderInstanceCard {
    pub(super) fn list(
        page: &SettingsPage,
        status: &ProviderStatus,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> AnyElement {
        let id = status.provider.clone();
        let settings = SettingsStore::get(cx);
        let name = settings
            .provider_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| provider_name(&id));
        let enabled = !settings.disabled_providers.contains(&id);
        let selected = page.selected_provider.as_ref() == Some(&id);
        let enabled_id = id.clone();
        let hover = theme.control_hover();
        let active_fill = theme.control_active();
        div()
            .id(SharedString::from(format!("provider-instance-{id}")))
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base12))
            .px(theme.spacing(DynamicSpacing::Base16))
            .min_h(theme.spacing(DynamicSpacing::Base48) + theme.spacing(DynamicSpacing::Base24))
            .py(theme.spacing(DynamicSpacing::Base12))
            .border_b_1()
            .border_color(theme.hairline())
            .when(selected, |row| row.bg(active_fill))
            .when(!selected, |row| row.hover(move |row| row.bg(hover)))
            .child(
                div()
                    .id(SharedString::from(format!("select-provider-{id}")))
                    .role(gpui::Role::Button)
                    .tab_index(0)
                    .aria_label(format!("Select {name}"))
                    .aria_toggled(selected.into())
                    .cursor_pointer()
                    .flex()
                    .items_start()
                    .min_w_0()
                    .flex_1()
                    .gap(theme.spacing(DynamicSpacing::Base12))
                    .child(
                        ProviderInstanceIcon::provider(&id, &name)
                            .render(IconSize::Medium.px(theme), theme),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(theme.spacing(DynamicSpacing::Base02))
                            .child(
                                div()
                                    .truncate_text()
                                    .text_size(LabelSize::Default.rems())
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(name.clone()),
                            )
                            .child(Self::status(status, enabled, theme)),
                    )
                    .on_click(
                        cx.listener(move |page, _, _, cx| page.select_provider(id.clone(), cx)),
                    ),
            )
            .child(page.toggle(
                format!("Enable {name}"),
                enabled,
                true,
                theme,
                cx,
                move |on, _, cx| {
                    SettingsStore::update(cx, |settings| {
                        if on {
                            settings.disabled_providers.remove(&enabled_id);
                        } else {
                            settings.disabled_providers.insert(enabled_id.clone());
                        }
                    });
                },
            ))
            .into_any_element()
    }

    fn status(status: &ProviderStatus, enabled: bool, theme: &Theme) -> Div {
        let (label, color) = if !enabled {
            ("Disabled", theme.text_muted)
        } else if status.needs_refresh {
            ("Needs attention", theme.warning())
        } else if status.is_authenticated() {
            (
                match status.method {
                    AuthMethod::ApiKey => "Authenticated · API key",
                    AuthMethod::OAuth => "Authenticated · Account",
                },
                theme.success(),
            )
        } else {
            ("Not authenticated", theme.text_muted)
        };
        div()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text_muted)
            .child(
                div()
                    .size(crate::theme::sizes::INDICATOR_SIZE)
                    .flex_none()
                    .rounded_full()
                    .bg(color),
            )
            .child(label)
    }

    pub(super) fn editor(
        page: &SettingsPage,
        status: &ProviderStatus,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Div {
        let settings = SettingsStore::get(cx);
        let name = settings
            .provider_names
            .get(&status.provider)
            .cloned()
            .unwrap_or_else(|| provider_name(&status.provider));
        let enabled = !settings.disabled_providers.contains(&status.provider);
        let action_id = status.provider.clone();
        let reconnect_id = status.provider.clone();
        let signing_out = page.signing_out.contains(&action_id);
        let identity = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .min_h(ButtonSize::Medium.rems())
                    .child(
                        ProviderInstanceIcon::provider(&status.provider, &name)
                            .render(IconSize::Medium.px(theme), theme),
                    )
                    .child(
                        div()
                            .text_size(LabelSize::Large.rems())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name),
                    ),
            )
            .child(
                page.setting_row("Status", "", theme)
                    .child(Self::status(status, enabled, theme)),
            )
            .child(
                div().border_t_1().border_color(theme.hairline()).child(
                    page.setting_row("Display name", "", theme).child(
                        field_frame(
                            page.provider_name_input.focus_handle(cx).is_focused(window),
                            theme,
                        )
                        .min_w_0()
                        .max_w(px(224.))
                        .flex_1()
                        .child(page.provider_name_input.clone()),
                    ),
                ),
            );
        div()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base24))
            .py(theme.spacing(DynamicSpacing::Base16))
            .child(identity)
            .child(
                div()
                    .child(group_caption("Setup", theme))
                    .child(
                        page.setting_row(
                            "Account",
                            provider_detail(status, micro_auth::now_ms()),
                            theme,
                        )
                        .when(status.needs_refresh, |row| {
                            row.child(
                                button("provider-reconnect", None, "Sign in", theme).on_click(
                                    cx.listener(move |page, _, window, cx| {
                                        page.begin_provider_login(reconnect_id.clone(), window, cx);
                                    }),
                                ),
                            )
                        })
                        .when(
                            matches!(status.source, CredentialSource::Stored),
                            |row| {
                                row.child(
                                    button(
                                        "provider-sign-out",
                                        None,
                                        if signing_out {
                                            "Signing out…"
                                        } else {
                                            "Sign out"
                                        },
                                        theme,
                                    )
                                    .debug_selector(|| "provider-sign-out".into())
                                    .when(signing_out, |b| b.opacity(0.55).cursor_default())
                                    .when(!signing_out, |b| {
                                        b.on_click(cx.listener(move |page, _, _, cx| {
                                            page.sign_out(action_id.clone(), cx)
                                        }))
                                    }),
                                )
                            },
                        ),
                    )
                    .when_some(
                        page.provider_errors.account.get(&status.provider),
                        |setup, message| {
                            setup.child(inline_failure("provider-account-error", message, theme))
                        },
                    ),
            )
            .child(ProviderModelsSection::render(
                page,
                &status.provider,
                theme,
                window,
                cx,
            ))
    }
}
