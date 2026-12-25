use crate::theme::{DynamicSpacing, IconSize, LabelSize};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle,
    Focusable, FontWeight, KeyDownEvent, Render, Subscription, Task, Window,
};
use micro_device::device::setup::LocalSupport;

use crate::{
    components::{button, icon, outline_button, primary_button, Switch},
    settings::SettingsStore,
    theme::{self, ActiveThemeExt, Theme},
};

pub(super) enum SetupEvent {
    Cancelled,
    Completed,
}

pub(super) struct DeviceSetup {
    step: usize,
    focus: FocusHandle,
    support: Option<LocalSupport>,
    probe: Option<Task<()>>,
    checking: bool,
    _settings: Subscription,
}

impl DeviceSetup {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let mut setup = Self {
            step: 0,
            focus: cx.focus_handle(),
            support: None,
            probe: None,
            checking: false,
            _settings: cx.observe_global::<SettingsStore>(|setup, cx| {
                if !SettingsStore::get(cx).device_support {
                    setup.probe = None;
                    setup.checking = false;
                    setup.support = None;
                } else if setup.support.is_none() && !setup.checking {
                    setup.check(cx);
                }
                cx.notify();
            }),
        };
        setup.check(cx);
        setup
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if !SettingsStore::get(cx).device_support {
            return;
        }
        self.checking = true;
        let probe = cx
            .background_executor()
            .spawn(async { LocalSupport::check() });
        self.probe = Some(cx.spawn(async move |setup, cx| {
            let support = probe.await;
            let _ = setup.update(cx, |setup, cx| {
                setup.support = Some(support);
                setup.checking = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.checking || !SettingsStore::get(cx).device_support {
            return;
        }
        if self.step == 2 {
            SettingsStore::update(cx, |settings| settings.device_onboarding_completed = true);
            cx.emit(SetupEvent::Completed);
        } else {
            self.step += 1;
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if self.step == 0 {
            cx.emit(SetupEvent::Cancelled);
        } else {
            self.step -= 1;
        }
        cx.notify();
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug(
        &mut self,
        command: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        match command {
            "status" => {}
            "check" if !self.checking => self.check(cx),
            "next" if !self.checking => self.next(cx),
            "enable" => SettingsStore::update(cx, |settings| settings.device_support = true),
            "cancel" => cx.emit(SetupEvent::Cancelled),
            _ => anyhow::bail!("Setup is busy or the command is unavailable"),
        }
        Ok(serde_json::json!({
            "step": self.step,
            "expanded": true,
            "checking": self.checking,
            "tools": self.support.as_ref().map(|support| serde_json::json!({
                "ios": support.ios,
                "android": support.android,
                "emulator": support.emulator,
            })),
            "devices": self.support.as_ref().map(|support| serde_json::json!({
                "ios": support.ios_count,
                "android": support.android_count,
            })),
            "agent_access": SettingsStore::get(cx).device_agent_access,
            "completed": SettingsStore::get(cx).device_onboarding_completed,
        })
        .to_string())
    }

    fn devices(&self, theme: &Theme) -> AnyElement {
        let Some(support) = &self.support else {
            return div()
                .text_color(theme.text_muted)
                .child("Checking connected devices…")
                .into_any_element();
        };
        let ios = match (support.ios, support.ios_count) {
            (false, _) => "Full Xcode with simctl is required for iOS simulator discovery.".into(),
            (true, 0) => {
                "Xcode is available. Add a Simulator runtime in Xcode Settings → Components.".into()
            }
            (true, 1) => "1 iOS simulator found.".into(),
            (true, count) => format!("{count} iOS simulators found."),
        };
        let android = match (support.android, support.android_count) {
            (false, _) => "Android SDK Platform-Tools are required for Android device discovery.".into(),
            (true, 0) => "ADB is available. Create an emulator in Android Studio → Device Manager or connect an Android device.".into(),
            (true, 1) => "1 Android device found.".into(),
            (true, count) => format!("{count} Android devices found."),
        };
        let platform_row = |name, ready, message: String| {
            div()
                .flex()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .px(theme.spacing(DynamicSpacing::Base12))
                .py(theme.spacing(DynamicSpacing::Base08))
                .rounded(theme::sizes::RADIUS_LG)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.card_surface())
                .child(icon(
                    if ready { "check" } else { "circle-alert" },
                    IconSize::Medium.px(theme),
                    if ready {
                        theme.success()
                    } else {
                        theme.text_muted
                    },
                ))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .child(name)
                        .child(
                            div()
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted)
                                .child(message),
                        ),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(platform_row(
                "iOS",
                support.ios && support.ios_count > 0,
                ios,
            ))
            .child(platform_row(
                "Android",
                support.android && support.android_count > 0,
                android,
            ))
            .children(
                support
                    .discovery_errors
                    .iter()
                    .map(|message| div().text_color(theme.error()).child(message.clone())),
            )
            .into_any_element()
    }

    fn steps(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .gap(theme.spacing(DynamicSpacing::Base12))
            .children(
                ["Device hub", "Simulators", "Agent access"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let previous = index < self.step;
                        let current = index == self.step;
                        let color = if current {
                            theme.text_accent
                        } else {
                            theme.text_muted
                        };
                        div()
                            .id(("device-setup-step", index))
                            .flex()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base06))
                            .child(
                                div()
                                    .size(theme.spacing(DynamicSpacing::Base20))
                                    .rounded(theme::sizes::RADIUS_SM)
                                    .border_1()
                                    .border_color(if current || previous {
                                        theme.text_accent
                                    } else {
                                        theme.hairline()
                                    })
                                    .bg(if previous {
                                        theme.text_accent
                                    } else if current {
                                        theme.surface.blend(theme.text_accent.opacity(0.10))
                                    } else {
                                        theme.badge_fill()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(color)
                                    .when(previous, |badge| {
                                        badge.child(icon(
                                            "check",
                                            IconSize::Small.px(theme),
                                            theme.surface,
                                        ))
                                    })
                                    .when(!previous, |badge| badge.child((index + 1).to_string())),
                            )
                            .child(
                                div()
                                    .text_color(if current {
                                        theme.text
                                    } else {
                                        theme.text_muted
                                    })
                                    .child(label),
                            )
                            .when(previous && !self.checking, |step| {
                                step.cursor_pointer().on_click(cx.listener(
                                    move |setup, _, _, cx| {
                                        setup.step = index;
                                        cx.notify();
                                    },
                                ))
                            })
                    }),
            )
    }

    fn body(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = SettingsStore::get(cx);
        let enabled = settings.device_support;
        let agent = settings.device_agent_access;
        let mut section = div()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base12));
        if self.step != 1 {
            let hub = self.step == 0;
            let (id, title, description, checked) = if hub {
                ("enable-device-hub", "Enable the device hub", "Use the device hub on this machine to stream and control iOS simulators and Android devices.", enabled)
            } else {
                (
                    "allow-agent-control",
                    "Allow agent control",
                    "Allow agents to inspect and control devices on this machine.",
                    agent,
                )
            };
            let toggle = Switch {
                id: id.into(),
                checked,
                enabled: hub || enabled,
                animate: false,
            }
            .render(theme)
            .aria_label(title)
            .on_click(move |_, _, cx| {
                SettingsStore::update(cx, |settings| {
                    if hub {
                        settings.device_support = !checked;
                        if checked {
                            settings.device_agent_access = false;
                        }
                    } else if settings.device_support {
                        settings.device_agent_access = !checked;
                    }
                })
            });
            let note = if !hub {
                Some("Leave this off to keep manual device controls without giving agents access.")
            } else if enabled {
                Some("Device hub is ready.")
            } else {
                None
            };
            section = section
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(theme.spacing(DynamicSpacing::Base16))
                        .child(
                            div()
                                .flex_1()
                                .text_color(theme.text_muted)
                                .child(description),
                        )
                        .child(toggle),
                )
                .children(note.map(|text| {
                    div()
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(text)
                }));
        }

        let no_devices = self
            .support
            .as_ref()
            .is_some_and(|support| support.ios_count == 0 && support.android_count == 0);
        if self.step == 1 || self.step == 0 && enabled && no_devices {
            let label = if self.checking {
                "Checking…"
            } else {
                "Check again"
            };
            let check = button("check-device-setup", None, label, theme)
                .when(!self.checking, |button| {
                    button.on_click(cx.listener(|setup, _, _, cx| setup.check(cx)))
                });
            section = section
                .child(div().font_weight(FontWeight::MEDIUM).child("Check simulator support"))
                .child(self.devices(theme))
                .child(div().text_size(LabelSize::Small.rems()).text_color(theme.text_muted)
                    .child("You can use either platform. Fixing a missing platform does not block the other one."))
                .child(div().child(check));
        }
        section
    }
}

impl EventEmitter<SetupEvent> for DeviceSetup {}

impl Focusable for DeviceSetup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DeviceSetup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ready = SettingsStore::get(cx).device_support && !self.checking;
        let header = div()
            .flex_none()
            .px(theme.spacing(DynamicSpacing::Base24))
            .py(theme.spacing(DynamicSpacing::Base20))
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(
                div()
                    .text_size(LabelSize::Large.rems())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Set up devices"),
            )
            .child(div().text_color(theme.text_muted).child(
                "Review what runs on this environment before using simulators and emulators.",
            ))
            .child(self.steps(&theme, cx));
        let body = div()
            .id("device-setup-body")
            .min_h_0()
            .overflow_y_scroll()
            .border_y_1()
            .border_color(theme.hairline())
            .px(theme.spacing(DynamicSpacing::Base24))
            .py(theme.spacing(DynamicSpacing::Base20))
            .child(self.body(&theme, cx));
        let back = outline_button("device-setup-back", &theme)
            .child(if self.step == 0 { "Cancel" } else { "Back" })
            .on_click(cx.listener(|setup, _: &ClickEvent, _, cx| setup.back(cx)));
        let next = primary_button(
            "device-setup-next",
            if self.step == 2 { "Done" } else { "Continue" },
            &theme,
        )
        .when(!ready, |button| button.opacity(0.5).tab_index(-1))
        .when(ready, |button| {
            button.on_click(cx.listener(|setup, _: &ClickEvent, _, cx| setup.next(cx)))
        });
        let footer = div()
            .flex_none()
            .flex()
            .justify_end()
            .px(theme.spacing(DynamicSpacing::Base24))
            .py(theme.spacing(DynamicSpacing::Base16))
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(back)
            .child(next);
        let dialog_inset = theme.spacing(DynamicSpacing::Base12);
        let inset = dialog_inset.to_pixels(theme.ui_rem_size);
        let title_bar_height = theme::title_bar_height_at_rem(theme.ui_rem_size);
        let height = (window.viewport_size().height - title_bar_height - inset * 2.).max(px(100.));
        let dialog = theme::elevated(theme::Elevation::ModalSurface, &theme)
            .id("device-setup-dialog")
            .debug_selector(|| "device-setup-dialog".into())
            .role(gpui::Role::Dialog)
            .aria_label("Set up devices")
            .track_focus(&self.focus)
            .key_context("DeviceSetup")
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(SetupEvent::Cancelled);
                }
                cx.stop_propagation();
            }))
            .on_click(|_, _, cx| cx.stop_propagation())
            .occlude()
            .w_full()
            .max_w(px(576.))
            .max_h(height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(theme.text)
            .text_size(LabelSize::Default.rems())
            .child(header)
            .child(body)
            .child(footer);
        div()
            .id("device-setup-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(theme.surface.opacity(0.60))
            .p(dialog_inset)
            .pt(title_bar_height + inset)
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SetupEvent::Cancelled)))
            .child(dialog)
    }
}
