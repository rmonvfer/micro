use super::*;
use crate::components::TruncateText;
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use crate::{
    components::{button, icon, icon_button, muted_button, outline_button, spinner, tooltip},
    theme::{self, Theme},
};
use gpui::{FontWeight, SharedString};

impl DevicePanel {
    pub(super) fn render_selector(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let starting = self.boot_poll.is_some();
        let discovering = self.loading && self.devices.is_empty();
        let shell = div()
            .id("device-picker")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.tab_active_background)
            .text_color(theme.text)
            .children(self.render_discovery_notices(theme, cx));
        let mut picker = div()
            .id("device-picker-list")
            .debug_selector(|| "device-picker-list".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(theme.spacing(DynamicSpacing::Base20))
            .py(theme.spacing(DynamicSpacing::Base32))
            .flex()
            .flex_col()
            .items_center();

        if starting || discovering {
            let (title, description) = if starting {
                (
                    self.selected_name.as_deref().unwrap_or("Device"),
                    "Starting device… This can take a minute.",
                )
            } else {
                ("Devices", "Finding devices…")
            };
            return shell
                .child(
                    picker
                        .justify_center()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .child(spinner(
                            "finding-devices",
                            ButtonSize::Default.rems().to_pixels(theme.ui_rem_size),
                            theme.text_muted,
                        ))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(title.to_owned()),
                        )
                        .child(
                            div()
                                .text_size(LabelSize::Default.rems())
                                .text_color(theme.text_muted)
                                .child(description),
                        ),
                )
                .into_any_element();
        }

        let saved_unavailable = self.selected.as_ref().is_some_and(|key| {
            self.devices
                .iter()
                .all(|device| &device.routing_key() != key)
        });
        let mut list = div()
            .w_full()
            .max_w(px(576.))
            .debug_selector(|| "device-picker-content".into())
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base24));

        if self.missing_source.is_some() {
            list = list.child(notice(
                "The saved device source is no longer configured.",
                theme,
            ));
        } else if saved_unavailable {
            list = list.child(notice("The selected device is unavailable.", theme));
        }
        for (platform, devices) in device_groups(&self.devices) {
            let title = match platform {
                Platform::Ios => "iOS Simulators",
                Platform::Android if devices.iter().any(|device| device.is_android_hardware()) => {
                    "Android Devices"
                }
                Platform::Android => "Android Emulators",
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.spacing(DynamicSpacing::Base12))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .text_size(LabelSize::Default.rems())
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_muted)
                            .child(icon(
                                "smartphone",
                                IconSize::Medium.px(theme),
                                theme.text_muted,
                            ))
                            .child(title),
                    )
                    .child(
                        div()
                            .id(title)
                            .debug_selector(move || format!("device-group-{title}"))
                            .border_1()
                            .border_color(theme.hairline())
                            .rounded(theme::sizes::RADIUS_LG)
                            .bg(theme.card_surface())
                            .overflow_hidden()
                            .children(devices.into_iter().enumerate().map(|(index, device)| {
                                self.render_device_row(device, index > 0, theme, cx)
                            })),
                    ),
            );
        }

        let stoppable = self
            .devices
            .iter()
            .filter(|device| self.can_stop_in_picker(device))
            .cloned()
            .collect::<Vec<_>>();
        let has_running_virtual = self
            .devices
            .iter()
            .any(|device| device.booted && !device.is_android_hardware());
        let empty = self.devices.is_empty();
        if empty {
            picker = picker.justify_center();
            list = list.child(
                div()
                    .id("device-empty")
                    .debug_selector(|| "device-empty".into())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.text_muted)
                    .child(icon(
                        "smartphone",
                        IconSize::Large.px(theme),
                        theme.text_muted,
                    ))
                    .child("No simulators, emulators, or authorized Android devices were found."),
            );
        } else if self.discovery_warnings.is_empty()
            && !self
                .devices
                .iter()
                .any(|device| device.platform == Platform::Android)
        {
            list = list.child(
                div().text_size(LabelSize::Default.rems()).text_color(theme.text_muted)
                    .child("No Android devices found. Create an emulator in Android Studio or connect an authorized device, then refresh."),
            );
        }

        shell
            .child(
                picker.child(
                    list.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .when(empty, |actions| actions.justify_center())
                            .child(
                                button("refresh-devices", None, "Refresh devices", theme)
                                    .debug_selector(|| "refresh-devices".into())
                                    .when(self.loading, |button| {
                                        button.opacity(0.5).cursor_default()
                                    })
                                    .when(!self.loading, |button| {
                                        button.on_click(
                                            cx.listener(|panel, _, _, cx| panel.refresh(cx)),
                                        )
                                    }),
                            )
                            .when(has_running_virtual, |actions| {
                                actions.child(
                                    button("stop-all-devices", None, "Stop all devices", theme)
                                        .debug_selector(|| "stop-all-devices".into())
                                        .when(stoppable.is_empty(), |button| {
                                            button.opacity(0.5).cursor_default()
                                        })
                                        .when(!stoppable.is_empty(), |button| {
                                            button.on_click(cx.listener(move |panel, _, _, cx| {
                                                panel.stop_devices(stoppable.clone(), cx)
                                            }))
                                        }),
                                )
                            }),
                    ),
                ),
            )
            .into_any_element()
    }

    fn render_device_row(
        &self,
        device: &Device,
        divided: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let key = device.routing_key();
        let host = device
            .host
            .as_ref()
            .map_or("Local", |host| host.label.as_str());
        let hardware = device.is_android_hardware();
        let state = if device.booted { "Running" } else { "Stopped" };
        let physical = if hardware { " · Physical" } else { "" };
        let device_status = format!("· {}{physical} · {state}", device.version);
        let stopping = self.stopping.contains(&key);
        let open = device.clone();
        let stop = device.clone();
        let label = if device.booted { "Open" } else { "Start" };
        let glyph = if device.booted {
            "external-link"
        } else {
            "play"
        };
        let selected = self.selected.as_deref() == Some(key.as_str());
        let hover = theme.control_hover();
        let active = theme.control_active();
        div()
            .id(SharedString::from(format!("device-{key}")))
            .debug_selector({
                let key = key.clone();
                move || format!("device-row-{key}")
            })
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base12))
            .p(theme.spacing(DynamicSpacing::Base12))
            .when(divided, |row| {
                row.border_t_1().border_color(theme.hairline())
            })
            .when(selected, |row| row.bg(active))
            .hover(move |row| row.bg(hover))
            .child(
                div()
                    .size(ButtonSize::Large.rems())
                    .flex_none()
                    .flex()
                    .justify_center()
                    .items_center()
                    .border_1()
                    .border_color(theme.hairline())
                    .rounded(theme::sizes::RADIUS_MD)
                    .bg(theme.control_fill())
                    .child(icon(
                        "smartphone",
                        IconSize::Medium.px(theme),
                        theme.text_muted,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(LabelSize::Default.rems())
                            .font_weight(FontWeight::MEDIUM)
                            .truncate_text()
                            .child(device.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child(div().truncate_text().child(host.to_owned()))
                            .child(div().flex_none().child(device_status)),
                    ),
            )
            .when(device.booted && !hardware, |row| {
                row.child(
                    outline_button(SharedString::from(format!("stop-{key}")), theme)
                        .size(ButtonSize::Medium.rems())
                        .px_0()
                        .debug_selector({
                            let key = key.clone();
                            move || format!("device-stop-{key}")
                        })
                        .aria_label(format!("Stop {}", device.name))
                        .tooltip(tooltip("Stop device"))
                        .when(stopping, |button| {
                            button.opacity(0.64).cursor_default().child(spinner(
                                "stopping-device",
                                IconSize::Small.px(theme),
                                theme.text_muted,
                            ))
                        })
                        .when(!stopping, |button| {
                            button
                                .child(icon(
                                    "square",
                                    IconSize::Small.px(theme),
                                    theme.controls.ink,
                                ))
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    panel.stop_devices(vec![stop.clone()], cx);
                                }))
                        }),
                )
            })
            .when(hardware, |row| {
                row.tooltip(tooltip(format!("Serial {}", device.id)))
            })
            .child(
                button(
                    SharedString::from(format!("select-device-{key}")),
                    Some(glyph),
                    label,
                    theme,
                )
                .debug_selector(|| "select-device".into())
                .aria_label(format!("{label} {}", device.name))
                .when(stopping, |button| button.opacity(0.5).cursor_default())
                .when(!stopping, |button| {
                    button.on_click(cx.listener(move |panel, _, _, cx| {
                        if open.booted {
                            panel.select(open.clone(), cx);
                        } else {
                            panel.boot_device(open.clone(), cx);
                        }
                    }))
                }),
            )
            .into_any_element()
    }

    pub(super) fn replace_discovery_warnings(&mut self, warnings: Vec<DiscoveryWarning>) {
        self.dismissed_discovery
            .retain(|warning| warnings.contains(warning));
        if self
            .discovery_details
            .as_ref()
            .is_some_and(|key| !warnings.iter().any(|warning| &warning.key == key))
        {
            self.discovery_details = None;
        }
        self.discovery_warnings = warnings;
    }

    fn render_discovery_notices(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut notices = Vec::new();
        for warning in &self.discovery_warnings {
            if self.dismissed_discovery.contains(warning) {
                continue;
            }
            let key = warning.key.clone();
            let dismissed = warning.clone();
            let expanded = self.discovery_details.as_ref() == Some(&key);
            let host = &warning.label;
            notices.push(
                div()
                    .id(SharedString::from(format!("device-warning-{key}")))
                    .debug_selector(|| "device-discovery-warning".into())
                    .border_b_1()
                    .border_color(theme.hairline())
                    .px(theme.spacing(DynamicSpacing::Base12))
                    .py(theme.spacing(DynamicSpacing::Base04))
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .child(
                                div()
                                    .flex()
                                    .min_w_0()
                                    .items_start()
                                    .gap(theme.spacing(DynamicSpacing::Base08))
                                    .child(icon(
                                        "circle-alert",
                                        IconSize::Small.px(theme),
                                        theme.warning(),
                                    ))
                                    .child(warning.summary()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(theme.spacing(DynamicSpacing::Base02))
                                    .when(
                                        warning.ios_incomplete || warning.android_incomplete,
                                        |buttons| {
                                            buttons.child(
                                                warning_button(
                                                    "retry",
                                                    if self.loading {
                                                        "Retrying…"
                                                    } else {
                                                        "Retry"
                                                    },
                                                    theme,
                                                )
                                                .debug_selector(|| "device-warning-retry".into())
                                                .aria_label(format!(
                                                    "Retry device discovery on {host}"
                                                ))
                                                .when(self.loading, |button| {
                                                    button.opacity(0.64).cursor_default()
                                                })
                                                .when(!self.loading, |button| {
                                                    button.on_click(cx.listener(
                                                        |panel, _, _, cx| {
                                                            if !panel.loading {
                                                                panel.refresh(cx);
                                                            }
                                                        },
                                                    ))
                                                }),
                                            )
                                        },
                                    )
                                    .child(
                                        warning_button("details", "Details", theme)
                                            .debug_selector(|| "device-warning-details".into())
                                            .aria_label(format!("Details for {host}"))
                                            .on_click(cx.listener(move |panel, _, _, cx| {
                                                panel.discovery_details =
                                                    (!expanded).then(|| key.clone());
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        icon_button("dismiss", "x", theme)
                                            .aria_label(format!(
                                                "Dismiss device warning for {host}"
                                            ))
                                            .debug_selector(|| "device-warning-dismiss".into())
                                            .on_click(cx.listener(move |panel, _, _, cx| {
                                                panel.dismissed_discovery.push(dismissed.clone());
                                                panel.discovery_details = None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(expanded, |row| {
                        row.child(
                            div()
                                .id("warning-detail")
                                .debug_selector(|| "device-warning-detail".into())
                                .max_h(px(128.))
                                .overflow_y_scroll()
                                .my(theme.spacing(DynamicSpacing::Base04))
                                .p(theme.spacing(DynamicSpacing::Base08))
                                .rounded(theme::sizes::RADIUS_MD)
                                .border_1()
                                .border_color(theme.hairline())
                                .bg(theme.card_surface())
                                .font_family(theme::FONT_FAMILY)
                                .child(warning.detail.clone()),
                        )
                    })
                    .into_any_element(),
            );
        }
        if !self.errors.is_empty() {
            notices.push(
                error_notice("device-operation-error", self.errors.join("\n"), theme)
                    .child(
                        icon_button("dismiss-device-error", "x", theme)
                            .aria_label("Dismiss device error")
                            .debug_selector(|| "dismiss-device-error".into())
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.errors.clear();
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = &self.stop_error {
            notices.push(
                error_notice("device-stop-error", error.clone(), theme)
                    .child(
                        icon_button("dismiss-stop-error", "x", theme)
                            .aria_label("Dismiss device error")
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.stop_error = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        notices
    }

    fn can_stop_in_picker(&self, device: &Device) -> bool {
        device.booted
            && !device.is_android_hardware()
            && !self.stopping.contains(&device.routing_key())
    }

    fn stop_devices(&mut self, devices: Vec<Device>, cx: &mut Context<Self>) {
        let devices = devices
            .into_iter()
            .filter(|device| self.can_stop_in_picker(device))
            .collect::<Vec<_>>();
        if devices.is_empty() {
            return;
        }
        self.stop_error = None;
        self.stopping
            .extend(devices.iter().map(Device::routing_key));
        let executor = cx.background_executor().clone();
        let jobs = devices
            .into_iter()
            .map(|device| {
                executor.spawn(async move {
                    (device.routing_key(), device_backend::stop(&device).err())
                })
            })
            .collect::<Vec<_>>();
        cx.spawn(async move |entity, cx| {
            let results = futures::future::join_all(jobs).await;
            let _ = entity.update(cx, |panel, cx| {
                let mut errors = Vec::new();
                for (key, error) in results {
                    panel.stopping.remove(&key);
                    errors.extend(error);
                }
                panel.stop_error = (!errors.is_empty()).then(|| errors.join("\n"));
                panel.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn notice(error: &str, theme: &Theme) -> gpui::Div {
    div()
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text_muted)
        .p(theme.spacing(DynamicSpacing::Base08))
        .rounded(theme::sizes::RADIUS_LG)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.card_surface())
        .child(error.to_owned())
}

fn device_groups(devices: &[Device]) -> impl Iterator<Item = (Platform, Vec<&Device>)> {
    [Platform::Ios, Platform::Android]
        .into_iter()
        .filter_map(move |platform| {
            let mut group = devices
                .iter()
                .filter(|device| device.platform == platform)
                .collect::<Vec<_>>();
            group.sort_by(|a, b| {
                b.booted
                    .cmp(&a.booted)
                    .then_with(|| a.name.cmp(&b.name))
                    .then_with(|| a.routing_key().cmp(&b.routing_key()))
            });
            (!group.is_empty()).then_some((platform, group))
        })
}

pub(super) fn started_device_matches(request: &Device, candidate: &Device) -> bool {
    candidate.booted
        && candidate.platform == request.platform
        && (candidate.routing_key() == request.routing_key()
            || (request.id.starts_with("avd:")
                && !candidate.is_android_hardware()
                && candidate.id.starts_with("emulator-")
                && request.host == candidate.host
                && request.name == candidate.name))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DiscoveryWarning {
    key: String,
    label: String,
    detail: String,
    ios_incomplete: bool,
    android_incomplete: bool,
}

impl DiscoveryWarning {
    pub(super) fn from_listing(host: Option<&SshDeviceHost>, errors: Vec<String>) -> Option<Self> {
        if errors.is_empty() {
            return None;
        }
        Some(Self {
            key: host.map_or_else(|| "local".into(), |host| format!("ssh:{}", host.id)),
            label: host.map_or_else(|| "Local".into(), |host| host.label.clone()),
            ios_incomplete: errors.iter().any(|error| {
                error.contains("xcrun:") || error.starts_with("Could not read simulator list")
            }),
            android_incomplete: errors.iter().any(|error| error.contains("adb:")),
            detail: errors.join("\n"),
        })
    }

    fn summary(&self) -> String {
        match (self.ios_incomplete, self.android_incomplete) {
            (true, true) => format!("iOS and Android lists on {} may be incomplete.", self.label),
            (true, false) => format!("iOS list on {} may be incomplete.", self.label),
            (false, true) => format!("Android list on {} may be incomplete.", self.label),
            (false, false) => format!("Device discovery on {} reported a warning.", self.label),
        }
    }
}

fn warning_button(
    id: &'static str,
    text: &'static str,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    muted_button(id, None, text, theme)
        .h(ButtonSize::Default.rems())
        .px(theme.spacing(DynamicSpacing::Base06))
        .rounded(theme::sizes::RADIUS_MD)
        .text_size(LabelSize::Small.rems())
}

fn error_notice(id: &'static str, error: String, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_start()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .px(theme.spacing(DynamicSpacing::Base12))
        .py(theme.spacing(DynamicSpacing::Base08))
        .border_b_1()
        .border_color(theme.hairline())
        .bg(theme.error_surface())
        .text_size(LabelSize::Small.rems())
        .text_color(theme.error())
        .child(icon(
            "circle-alert",
            IconSize::Small.px(theme),
            theme.error(),
        ))
        .child(
            div()
                .id("error-text")
                .flex_1()
                .min_w_0()
                .max_h(px(128.))
                .overflow_y_scroll()
                .child(error),
        )
}
