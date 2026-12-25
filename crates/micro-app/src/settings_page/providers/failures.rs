use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(in crate::settings_page) struct ProviderErrors {
    pub(in crate::settings_page) refresh: Option<String>,
    pub(in crate::settings_page) expanded: bool,
    pub(in crate::settings_page) account: HashMap<String, String>,
    pub(super) models: HashMap<String, String>,
}

impl SettingsPage {
    pub(in crate::settings_page) fn provider_status_error(&self) -> Option<&str> {
        match &self.providers {
            Load::Failed(message) => Some(message.as_str()),
            _ => self.provider_errors.refresh.as_deref(),
        }
    }
}

pub(super) fn inline_failure(id: &'static str, message: &str, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Alert)
        .aria_label(message.to_owned())
        .debug_selector(move || id.into())
        .px(theme.spacing(DynamicSpacing::Base16))
        .py(theme.spacing(DynamicSpacing::Base08))
        .min_w_0()
        .text_size(LabelSize::Small.rems())
        .line_height(relative(1.375))
        .text_color(theme.error_foreground())
        .child(message.to_owned())
}

pub(super) fn status_failure(
    page: &SettingsPage,
    message: &str,
    full: bool,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> AnyElement {
    let expandable = message.chars().count() > 180 || message.contains('\n');
    let expanded = page.provider_errors.expanded;
    let message = div()
        .id("provider-status-message")
        .role(gpui::Role::Alert)
        .debug_selector(|| "provider-status-message".into())
        .min_w_0()
        .max_w(px(576.))
        .text_size(LabelSize::Small.rems())
        .line_height(relative(1.375))
        .when(full, |text| {
            text.font_family(theme::FONT_FAMILY)
                .text_color(theme.text_muted)
        })
        .when(!full, |text| text.text_color(theme.error_foreground()))
        .when(expandable && !expanded, |text| text.line_clamp(3))
        .child(message.to_owned());
    let retry = button("retry-provider-status", None, "Retry setup status", theme)
        .debug_selector(|| "retry-provider-status".into())
        .when(page.provider_refreshing, |button| {
            button.opacity(0.55).cursor_default()
        })
        .when(!page.provider_refreshing, |button| {
            button.on_click(cx.listener(|page, _, _, cx| page.refresh_providers(cx)))
        });
    let mut group = div()
        .min_w_0()
        .flex()
        .flex_col()
        .items_start()
        .gap(theme.spacing(DynamicSpacing::Base08));
    if full {
        group = group
            .min_h(px(240.))
            .justify_center()
            .items_center()
            .child(icon(
                "server",
                crate::theme::IconSize::Large.px(theme),
                theme.text_muted,
            ))
            .child(
                div()
                    .text_size(LabelSize::Large.rems())
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Provider settings are unavailable"),
            )
            .child(
                div()
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.text_muted)
                    .child("Harness could not read the local credential store."),
            );
    }
    group = group
        .child(message)
        .when(expandable, |group| {
            let label = if expanded {
                "Show less"
            } else {
                "Show full error"
            };
            group.child(
                muted_button("provider-error-details", None, label, theme)
                    .debug_selector(|| "provider-error-details".into())
                    .aria_expanded(expanded)
                    .on_click(cx.listener(|page, _, _, cx| {
                        page.provider_errors.expanded = !page.provider_errors.expanded;
                        cx.notify();
                    })),
            )
        })
        .child(retry);
    if full {
        SettingsSection::render(
            "Providers",
            vec![group
                .p(theme.spacing(DynamicSpacing::Base16))
                .into_any_element()],
            theme,
        )
        .into_any_element()
    } else {
        group.into_any_element()
    }
}
