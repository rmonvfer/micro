use micro_device::device::setup::LocalSupport;

use super::*;
use crate::components::window_popover;

const DEVICE_RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

fn version_details(
    page: &SettingsPage,
    id: &'static str,
    label: &'static str,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> impl IntoElement {
    let open = page.open_dropdown == Some(id);
    let hover = theme.control_hover();
    let active = theme.control_active();
    let accent = theme.text_accent;
    div()
        .relative()
        .child(
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .tab_index(0)
                .aria_label(format!(
                    "{label}: version {DEVICE_RUNTIME_VERSION}. Show details"
                ))
                .aria_expanded(open)
                .cursor_pointer()
                .px(px(5.))
                .py(px(1.))
                .rounded(theme::RADIUS_SM)
                .border_1()
                .border_color(if open { accent } else { theme.hairline() })
                .bg(theme.badge_fill())
                .font_family(theme::FONT_FAMILY)
                .text_size(px(11.))
                .text_color(theme.text_muted)
                .hover(move |style| style.bg(hover))
                .active(move |style| style.bg(active))
                .focus_visible(move |style| style.border_color(accent))
                .on_click(cx.listener(move |page, _, _, cx| {
                    page.open_dropdown = Some(id);
                    cx.notify();
                }))
                .child(format!("v{DEVICE_RUNTIME_VERSION}")),
        )
        .when(open, |trigger| {
            trigger.child(page.dropdown_backdrop(cx)).child(
                div().absolute().top(px(22.)).right_0().child(
                    deferred(window_popover(
                        Anchor::TopRight,
                        None,
                        px(0.),
                        menu_surface(theme)
                            .id("device-version-details")
                            .debug_selector(|| "device-version-details".into())
                            .occlude()
                            .p(px(12.))
                            .gap(px(6.))
                            .text_color(theme.text)
                            .child(div().font_weight(gpui::FontWeight::MEDIUM).child(label))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .gap(px(12.))
                                    .child(
                                        div().text_color(theme.text_muted).child("Bundled version"),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::FONT_FAMILY)
                                            .child(DEVICE_RUNTIME_VERSION),
                                    ),
                            ),
                    ))
                    .with_priority(2),
                ),
            )
        })
}

fn description_with_version(
    description: &'static str,
    version_prefix: &'static str,
    version: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(3.))
        .child(description)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .child(version_prefix)
                .child(version),
        )
}

impl SettingsPage {
    pub(super) fn sync_device_settings(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Devices || !SettingsStore::get(cx).device_support {
            self.device_host_check_task = None;
            self.device_host_check = None;
            self.device_local_probe = None;
            self.device_local_support = None;
            return;
        }
        if self.device_local_support.is_none() && self.device_local_probe.is_none() {
            self.refresh_local_device_support(cx);
        }
    }

    pub(super) fn refresh_local_device_support(&mut self, cx: &mut Context<Self>) {
        if !SettingsStore::get(cx).device_support || self.device_local_probe.is_some() {
            return;
        }
        let check = cx
            .background_executor()
            .spawn(async { LocalSupport::check() });
        self.device_local_probe = Some(cx.spawn(async move |entity, cx| {
            let support = check.await;
            let _ = entity.update(cx, |page, cx| {
                page.device_local_probe = None;
                page.device_local_support = Some(support);
                cx.notify();
            });
        }));
        cx.notify();
    }
}

pub(super) fn render(
    page: &SettingsPage,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> Vec<AnyElement> {
    let settings = SettingsStore::get(cx);
    let enabled = settings.device_support;
    let agent_access = settings.device_agent_access;
    let hub_row = SettingsRow::render_with_description(
        "Use devices",
        Some(description_with_version(
            "Open simulators and emulators in the Device panel.",
            "Hub:",
            version_details(page, "device-hub-version", "Device hub", theme, cx),
        )),
        theme,
    );
    let agent_row = SettingsRow::render_with_description(
        "Agents can use devices",
        Some(description_with_version(
            "New agent sessions can open and drive these devices.",
            "agent-device:",
            version_details(page, "agent-device-version", "Agent device", theme, cx),
        )),
        theme,
    );
    let rows = vec![
        page.layout_setting_row("Use devices", hub_row)
            .child(
                page.toggle("device-support", enabled, true, theme, cx, |on, _, cx| {
                    SettingsStore::update(cx, |settings| {
                        settings.device_support = on;
                        if on {
                            settings.device_onboarding_completed = true;
                        } else {
                            settings.device_agent_access = false;
                        }
                    })
                })
                .aria_label("Device hub")
                .debug_selector(|| "device-support".into()),
            )
            .into_any_element(),
        page.layout_setting_row("Agents can use devices", agent_row)
            .child(
                page.toggle(
                    "device-agent-access",
                    enabled && agent_access,
                    enabled,
                    theme,
                    cx,
                    |on, _, cx| {
                        SettingsStore::update(cx, |settings| settings.device_agent_access = on)
                    },
                )
                .aria_label("Agent device access")
                .debug_selector(|| "device-agent-access".into()),
            )
            .into_any_element(),
    ];
    vec![
        SettingsSection::render("Devices", rows, theme).into_any_element(),
        device_sources::render(page, theme, cx),
    ]
}
