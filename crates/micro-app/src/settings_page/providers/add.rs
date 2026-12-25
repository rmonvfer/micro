use super::*;
use crate::components::TruncateText;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::settings_page) enum AddStep {
    Provider,
    Identity,
    Authenticate,
}

pub(in crate::settings_page) struct AddProviderDialog;

impl AddProviderDialog {
    pub(in crate::settings_page) fn overlay(
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> impl IntoElement {
        div()
            .id("add-provider-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.surface.opacity(0.7))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|page, _, _, cx| {
                page.cancel_provider_login(cx);
                page.show_all_providers = false;
                cx.notify();
            }))
            .child(
                card(theme)
                    .id("add-provider-dialog")
                    .w(px(768.).min(page.viewport.width - px(64.)))
                    .max_w_full()
                    .h((page.viewport.height - px(152.)).clamp(px(220.), px(520.)))
                    .bg(theme.surface)
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(Self::render(page, theme, cx)),
            )
    }

    pub(in crate::settings_page) fn render(
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Div {
        let selected = page.provider_to_add.clone();
        let step = page.provider_step;
        let connected = page
            .provider_login
            .as_ref()
            .is_some_and(|(login, _)| login.read(cx).finished());
        let content = match step {
            AddStep::Provider => div()
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("Provider"),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .children(Self::options(page, theme, cx)),
                ),
            AddStep::Identity => div()
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("Display name"),
                )
                .child(
                    div()
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child("Shown in the provider list."),
                )
                .child(field_frame(false, theme).child(page.provider_label.clone())),
            AddStep::Authenticate => {
                div().children(page.provider_login.as_ref().map(|(login, _)| login.clone()))
            }
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(theme.spacing(DynamicSpacing::Base24))
                    .pr(theme.spacing(DynamicSpacing::Base12))
                    .h(theme.spacing(DynamicSpacing::Base48))
                    .flex_none()
                    .child(
                        div()
                            .text_size(LabelSize::Large.rems())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Add provider"),
                    )
                    .child(
                        icon_button("dismiss-add-provider", "x", theme)
                            .aria_label("Close")
                            .on_click(cx.listener(|page, _, window, cx| page.dismiss(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("add-provider-options")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .px(theme.spacing(DynamicSpacing::Base24))
                    .pb(theme.spacing(DynamicSpacing::Base16))
                    .child(
                        div()
                            .mb(theme.spacing(DynamicSpacing::Base16))
                            .text_size(LabelSize::Default.rems())
                            .text_color(theme.text_muted)
                            .child("Add an account or configure a provider on this device."),
                    )
                    .child(ProviderWizardSteps::render(page, theme, cx))
                    .when(
                        step == AddStep::Authenticate || !matches!(page.providers, Load::Failed(_)),
                        |body| body.child(content),
                    )
                    .when_some(page.provider_status_error(), |body, error| {
                        body.child(status_failure(page, error, false, theme, cx))
                    })
                    .when(
                        step == AddStep::Provider && matches!(page.providers, Load::Loading),
                        |body| body.child(loading_card("Loading providers…", theme)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .px(theme.spacing(DynamicSpacing::Base24))
                    .py(theme.spacing(DynamicSpacing::Base12))
                    .border_t_1()
                    .border_color(theme.hairline())
                    .child(
                        button(
                            "cancel-add-provider",
                            None,
                            if step == AddStep::Identity {
                                "Back"
                            } else {
                                "Cancel"
                            },
                            theme,
                        )
                        .debug_selector(|| "cancel-provider-setup".into())
                        .on_click(cx.listener(|page, _, window, cx| {
                            if page.provider_step == AddStep::Identity {
                                page.provider_step = AddStep::Provider;
                                cx.notify();
                            } else {
                                page.dismiss(window, cx);
                            }
                        })),
                    )
                    .child(
                        primary_button(
                            "connect-provider",
                            match step {
                                AddStep::Provider => "Next",
                                AddStep::Identity => "Continue to sign-in",
                                AddStep::Authenticate => "Done",
                            },
                            theme,
                        )
                        .debug_selector(|| "provider-wizard-next".into())
                        .when(
                            selected.is_none() || (step == AddStep::Authenticate && !connected),
                            |b| b.opacity(0.5).cursor_default(),
                        )
                        .when_some(selected, |b, id| {
                            b.on_click(cx.listener(move |page, _, window, cx| {
                                match page.provider_step {
                                    AddStep::Provider => {
                                        page.provider_step = AddStep::Identity;
                                        window.focus(&page.provider_label.focus_handle(cx), cx);
                                    }
                                    AddStep::Identity => {
                                        let label =
                                            page.provider_label.read(cx).text().trim().to_owned();
                                        SettingsStore::update(cx, |settings| {
                                            if label.is_empty() || label == provider_name(&id) {
                                                settings.provider_names.remove(&id);
                                            } else {
                                                settings.provider_names.insert(id.clone(), label);
                                            }
                                        });
                                        page.begin_provider_login(id.clone(), window, cx);
                                    }
                                    AddStep::Authenticate if connected => {
                                        page.select_provider(id.clone(), cx);
                                        page.dismiss(window, cx);
                                    }
                                    AddStep::Authenticate => {}
                                }
                                cx.notify();
                            }))
                        }),
                    ),
            )
    }
    fn options(
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let selected = &page.provider_to_add;
        if let Load::Ready(statuses) = &page.providers {
            statuses
                .iter()
                .filter(|status| !status.is_authenticated())
                .map(|status| {
                    let id = status.provider.clone();
                    let name = provider_name(&id);
                    let current = selected.as_ref() == Some(&id);
                    let hover = theme.control_hover();
                    let active = theme.control_active();
                    div()
                        .id(SharedString::from(format!("add-provider-option-{id}")))
                        .debug_selector({
                            let selector = format!("add-provider-option-{id}");
                            move || selector
                        })
                        .role(gpui::Role::RadioButton)
                        .tab_index(0)
                        .aria_label(name.clone())
                        .aria_toggled(current.into())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .w(relative(0.48))
                        .h(theme.spacing(DynamicSpacing::Base40))
                        .px(theme.spacing(DynamicSpacing::Base12))
                        .rounded(RADIUS_MD)
                        .border_1()
                        .border_color(if current {
                            theme.text_accent
                        } else {
                            theme.control_border()
                        })
                        .bg(if current {
                            active
                        } else {
                            theme.control_fill()
                        })
                        .when(!current, |row| {
                            row.hover(move |row| row.bg(hover))
                                .active(move |row| row.bg(active))
                        })
                        .child(
                            ProviderInstanceIcon::provider(&id, &name)
                                .render(IconSize::Medium.px(theme), theme),
                        )
                        .child(
                            div()
                                .truncate_text()
                                .text_size(LabelSize::Default.rems())
                                .child(name),
                        )
                        .on_click(cx.listener(move |page, _, _, cx| {
                            let name = SettingsStore::get(cx)
                                .provider_names
                                .get(&id)
                                .cloned()
                                .unwrap_or_else(|| provider_name(&id));
                            page.provider_label
                                .update(cx, |input, cx| input.set_text(name, cx));
                            page.provider_to_add = Some(id.clone());
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        }
    }
}

struct ProviderWizardSteps;

impl ProviderWizardSteps {
    fn render(
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> impl IntoElement {
        let steps = [
            (AddStep::Provider, "Provider"),
            (AddStep::Identity, "Identity"),
            (AddStep::Authenticate, "Sign in"),
        ];
        let hover = theme.control_hover();
        let active_press = theme.control_active();
        div()
            .flex()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .mb(theme.spacing(DynamicSpacing::Base20))
            .p(theme.spacing(DynamicSpacing::Base04))
            .rounded(RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.badge_fill())
            .children(steps.into_iter().enumerate().map(|(index, (step, label))| {
                let active = page.provider_step == step;
                let can_visit = page.provider_step != AddStep::Authenticate
                    && step != AddStep::Authenticate
                    && page.provider_to_add.is_some();
                div()
                    .id(("provider-setup-step", index))
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .rounded(RADIUS_MD)
                    .border_1()
                    .border_color(if active {
                        theme.control_border()
                    } else {
                        gpui::transparent_black()
                    })
                    .py(theme.spacing(DynamicSpacing::Base08))
                    .px(theme.spacing(DynamicSpacing::Base08))
                    .text_size(LabelSize::Default.rems())
                    .text_color(if active { theme.text } else { theme.text_muted })
                    .when(active, |row| row.bg(theme.control_fill()))
                    .when(can_visit, |row| {
                        row.role(gpui::Role::Button)
                            .aria_label(label)
                            .tab_index(0)
                            .cursor_pointer()
                            .when(!active, |r| {
                                r.hover(move |r| r.bg(hover))
                                    .active(move |r| r.bg(active_press))
                            })
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.provider_step = step;
                                cx.notify();
                            }))
                    })
                    .child(
                        div()
                            .size(ButtonSize::Default.rems())
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(RADIUS_SM)
                            .border_1()
                            .border_color(if active {
                                theme.controls.primary.blend(gpui::black().opacity(0.16))
                            } else {
                                theme.hairline()
                            })
                            .bg(if active {
                                theme.controls.primary
                            } else {
                                theme.badge_fill()
                            })
                            .text_color(if active {
                                theme.controls.on_primary
                            } else {
                                theme.text_muted
                            })
                            .text_size(LabelSize::Small.rems())
                            .child((index + 1).to_string()),
                    )
                    .child(label)
            }))
    }
}
