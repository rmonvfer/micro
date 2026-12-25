use crate::components::TruncateText;
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use std::{cell::Cell, rc::Rc};

use gpui::{
    div, prelude::*, AnyElement, App, Context, Div, Entity, Focusable, FontWeight, Render,
    SharedString, Task, Window,
};
use micro_device::device::{
    tools::{self, Action, Details, Setting},
    Device, Platform,
};

use super::{
    components::{button, icon, muted_button, Switch},
    text_input::TextInput,
    theme::{self, ActiveThemeExt, Theme},
};

pub(super) enum DeviceToolsEvent {
    AccessibilityFrames(bool),
}
impl gpui::EventEmitter<DeviceToolsEvent> for DeviceTools {}

pub(super) struct DeviceTools {
    overlay: bool,
    accessibility_available: bool,
    overlay_bounds: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    device: Device,
    details: Details,
    url: Entity<TextInput>,
    app: Entity<TextInput>,
    lat: Entity<TextInput>,
    lon: Entity<TextInput>,
    permission_app: Entity<TextInput>,
    permission: &'static str,
    alert: Entity<TextInput>,
    menu: Option<&'static str>,
    error: Option<String>,
    pending: Option<Task<()>>,
    events_open: bool,
    events: Entity<DeviceEventLog>,
}

#[derive(Default)]
pub(super) struct DeviceEventLog {
    entries: Vec<String>,
}

impl DeviceEventLog {
    pub(super) fn record(&mut self, summary: &str, cx: &mut Context<Self>) {
        self.entries.push(format!(
            "{}  {summary}",
            chrono::Local::now().format("%H:%M:%S")
        ));
        if self.entries.len() > 100 {
            self.entries.remove(0);
        }
        cx.notify();
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.entries.clear();
        cx.notify();
    }
}

const LOCATION_PRESETS: [(&str, &str, &str); 5] = [
    ("San Francisco", "37.7749", "-122.4194"),
    ("New York", "40.7128", "-74.006"),
    ("London", "51.5074", "-0.1278"),
    ("Stockholm", "59.3293", "18.0686"),
    ("Tokyo", "35.6762", "139.6503"),
];

fn action_label(action: &Action) -> &'static str {
    match action {
        Action::Open(_) => "Open URL",
        Action::Launch(_) => "Launch app",
        Action::Terminate(_) => "Terminate app",
        Action::Configure(_, _) => "Change setting",
        Action::Location(_, _) => "Set location",
        Action::ClearLocation => "Clear location",
        Action::Permission { .. } => "Change permission",
        Action::Push { .. } => "Send notification",
    }
}

impl DeviceTools {
    pub(super) fn new(
        device: Device,
        events: Entity<DeviceEventLog>,
        cx: &mut Context<Self>,
    ) -> Self {
        let ios = device.platform == Platform::Ios;
        let mut tools = Self {
            overlay: false,
            accessibility_available: false,
            overlay_bounds: Rc::new(Cell::new(None)),
            device,
            details: Details::default(),
            url: cx.new(|cx| TextInput::new("https://… or myapp://", cx)),
            app: cx.new(|cx| {
                TextInput::new(
                    if ios {
                        "Bundle ID to launch"
                    } else {
                        "Package name to launch"
                    },
                    cx,
                )
            }),
            lat: cx.new(|cx| TextInput::new("Latitude", cx)),
            lon: cx.new(|cx| TextInput::new("Longitude", cx)),
            permission_app: cx
                .new(|cx| TextInput::new(if ios { "Bundle ID" } else { "Package name" }, cx)),
            permission: "camera",
            alert: cx.new(|cx| TextInput::new("Alert text", cx)),
            menu: None,
            error: None,
            pending: None,
            events_open: false,
            events,
        };
        for input in [
            &tools.url,
            &tools.app,
            &tools.lat,
            &tools.lon,
            &tools.permission_app,
            &tools.alert,
        ] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(&tools.events, |_, _, cx| cx.notify()).detach();
        let selected = tools.device.clone();
        let check = cx
            .background_executor()
            .spawn(async move { micro_device::device::accessibility_tree_available(&selected) });
        cx.spawn(async move |entity, cx| {
            let available = check.await;
            let _ = entity.update(cx, |tools, cx| {
                tools.accessibility_available = available;
                cx.notify();
            });
        })
        .detach();
        tools.run(None, cx);
        tools
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug_overlay_bounds(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.overlay_bounds.get()
    }

    pub(super) fn set_overlay(&mut self, on: bool, cx: &mut Context<Self>) {
        self.overlay = on;
        cx.notify();
    }
    fn run(&mut self, action: Option<Action>, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.menu = None;
        self.error = None;
        let label = action.as_ref().map(action_label);
        let device = self.device.clone();
        let job = cx.background_executor().spawn(async move {
            let action_error = action.and_then(|action| tools::perform(&device, &action).err());
            (tools::inspect(&device), action_error)
        });
        self.pending = Some(cx.spawn(async move |entity, cx| {
            let (result, error) = job.await;
            let _ = entity.update(cx, |panel, cx| {
                panel.pending = None;
                if let Some(label) = label {
                    let status = if error.is_some() {
                        "failed"
                    } else {
                        "completed"
                    };
                    panel.events.update(cx, |events, cx| {
                        events.record(&format!("{label} {status}"), cx)
                    });
                }
                match result {
                    Ok(details) => {
                        if panel.permission_app.read(cx).text().is_empty()
                            && let Some(app) = &details.foreground
                        {
                            panel
                                .permission_app
                                .update(cx, |field, cx| field.set_text(app, cx));
                        }
                        panel.details = details;
                        panel.error = error;
                    }
                    Err(reason) => panel.error = Some(error.unwrap_or(reason)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn action(
        &self,
        label: &'static str,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        button(label, None, label, theme)
            .when(self.pending.is_none(), |btn| {
                btn.on_click(
                    cx.listener(move |panel, _, _, cx| panel.run(Some(action.clone()), cx)),
                )
            })
            .when(self.pending.is_some(), |btn| btn.opacity(0.5))
            .into_any_element()
    }

    fn choice(
        &self,
        label: &'static str,
        current: &str,
        options: &'static [&'static str],
        setting: Option<Setting>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected = self.menu == Some(label);
        let button = button(label, None, SharedString::from(current.to_string()), theme)
            .child(icon(
                "chevron-down",
                IconSize::XSmall.px(theme),
                theme.text_muted,
            ))
            .when(self.pending.is_none(), |button| {
                button.on_click(cx.listener(move |panel, _, _, cx| {
                    panel.menu = (!selected).then_some(label);
                    cx.notify();
                }))
            });
        div()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .child(row(label, button, theme))
            .when(selected, |menu| {
                menu.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.spacing(DynamicSpacing::Base02))
                        .p(theme.spacing(DynamicSpacing::Base04))
                        .rounded(theme::sizes::RADIUS_LG)
                        .border_1()
                        .border_color(theme.hairline())
                        .bg(theme.card_surface())
                        .children(options.iter().map(|&option| {
                            muted_button(
                                SharedString::from(format!("{label}-{option}")),
                                None,
                                option,
                                theme,
                            )
                            .justify_start()
                            .on_click(cx.listener(
                                move |panel, _, _, cx| {
                                    if let Some(setting) = setting {
                                        panel.run(Some(Action::Configure(setting, option)), cx)
                                    } else {
                                        panel.permission = option;
                                        panel.menu = None;
                                        cx.notify()
                                    }
                                },
                            ))
                        })),
                )
            })
    }

    fn toggle(
        &self,
        label: &'static str,
        value: Option<bool>,
        setting: Setting,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let checked = value.unwrap_or(false);
        let enabled = value.is_some() && self.pending.is_none();
        let toggle = Switch {
            id: label.into(),
            checked,
            enabled,
            animate: false,
        }
        .render(theme)
        .when(enabled, |toggle| {
            toggle.on_click(cx.listener(move |panel, _, _, cx| {
                panel.run(
                    Some(Action::Configure(
                        setting,
                        if checked { "off" } else { "on" },
                    )),
                    cx,
                )
            }))
        });
        row(label, toggle, theme)
    }
}

fn section(label: &'static str, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .px(theme.spacing(DynamicSpacing::Base12))
        .py(theme.spacing(DynamicSpacing::Base08))
        .border_b_1()
        .border_color(theme.hairline())
        .child(
            div()
                .text_size(LabelSize::Small.rems())
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
}

fn row(label: &'static str, control: impl IntoElement, theme: &Theme) -> Div {
    div()
        .min_h(ButtonSize::Medium.rems())
        .flex()
        .items_center()
        .justify_between()
        .gap(theme.spacing(DynamicSpacing::Base12))
        .child(
            div()
                .text_size(LabelSize::Small.rems())
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(control)
}

fn controls(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base06))
}

fn input_box(input: &Entity<TextInput>, window: &Window, theme: &Theme, cx: &App) -> Div {
    let focused = input.focus_handle(cx).is_focused(window);
    let hover = theme.control_hover();
    let target = input.clone();
    crate::components::input_frame(focused, theme)
        .min_w_0()
        .when(!focused, |el| el.hover(move |s| s.bg(hover)))
        .cursor_text()
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            window.focus(&target.focus_handle(cx), cx);
        })
        .child(input.clone())
}

fn field(input: &Entity<TextInput>, window: &Window, theme: &Theme, cx: &App) -> Div {
    input_box(input, window, theme, cx).flex_1()
}

impl Render for DeviceTools {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let overlay_bounds = self.overlay_bounds.clone();
        let ios = self.device.platform == Platform::Ios;
        let open = self.url.read(cx).text().to_owned();
        let launch = self.app.read(cx).text().to_owned();
        let lat = self.lat.read(cx).text().to_owned();
        let lon = self.lon.read(cx).text().to_owned();
        let app = self.permission_app.read(cx).text().to_owned();
        let alert = self.alert.read(cx).text().to_owned();
        let mut application = section("App", &theme).child(row(
            "Foreground",
            div().truncate_text().child(
                self.details
                    .foreground
                    .clone()
                    .unwrap_or_else(|| "–".into()),
            ),
            &theme,
        ));
        if let Some(foreground) = &self.details.foreground {
            application = application.child(
                controls(&theme)
                    .child(self.action(
                        "Terminate",
                        Action::Terminate(foreground.clone()),
                        &theme,
                        cx,
                    ))
                    .child(self.action("Relaunch", Action::Launch(foreground.clone()), &theme, cx)),
            );
        }
        let application = application
            .child(
                controls(&theme)
                    .child(field(&self.url, window, &theme, cx))
                    .child(self.action("Open", Action::Open(open), &theme, cx)),
            )
            .child(
                controls(&theme)
                    .child(field(&self.app, window, &theme, cx))
                    .child(self.action("Launch", Action::Launch(launch), &theme, cx)),
            );
        let mut simulator = section(if ios { "Simulator" } else { "Emulator" }, &theme)
            .child(self.choice(
                "Appearance",
                self.details.appearance.as_deref().unwrap_or("Choose…"),
                &["light", "dark"],
                Some(Setting::Appearance),
                &theme,
                cx,
            ))
            .child(self.choice(
                "Text size",
                self.details.text_size.as_deref().unwrap_or("Choose…"),
                &["Small", "Default", "Large", "Extra large"],
                Some(Setting::TextSize),
                &theme,
                cx,
            ));
        if ios {
            simulator = simulator
                .child(self.choice(
                    "Liquid Glass",
                    self.details.liquid_glass.as_deref().unwrap_or("Choose…"),
                    &["clear", "tinted"],
                    Some(Setting::LiquidGlass),
                    &theme,
                    cx,
                ))
                .child(self.choice(
                    "Color filter",
                    self.details.color_filter.as_deref().unwrap_or("Choose…"),
                    &["none", "grayscale", "red-green", "green-red", "blue-yellow"],
                    Some(Setting::ColorFilter),
                    &theme,
                    cx,
                ))
                .child(self.toggle(
                    "Reduce Motion",
                    self.details.reduce_motion,
                    Setting::ReduceMotion,
                    &theme,
                    cx,
                ))
                .child(self.toggle(
                    "Increase Contrast",
                    self.details.contrast,
                    Setting::IncreaseContrast,
                    &theme,
                    cx,
                ))
                .child(self.toggle(
                    "Reduce Transparency",
                    self.details.reduce_transparency,
                    Setting::ReduceTransparency,
                    &theme,
                    cx,
                ))
                .child(self.toggle(
                    "Show Borders",
                    self.details.show_borders,
                    Setting::ShowBorders,
                    &theme,
                    cx,
                ))
                .child(self.toggle(
                    "VoiceOver",
                    self.details.voice_over,
                    Setting::VoiceOver,
                    &theme,
                    cx,
                ));
        } else {
            simulator = simulator
                .when(!self.device.is_android_hardware(), |section| {
                    section.child(self.choice(
                        "Orientation",
                        "Rotate to…",
                        &[
                            "Portrait",
                            "Landscape left",
                            "Upside down",
                            "Landscape right",
                        ],
                        Some(Setting::Orientation),
                        &theme,
                        cx,
                    ))
                })
                .child(self.toggle(
                    "Reduce Motion",
                    self.details.reduce_motion,
                    Setting::ReduceMotion,
                    &theme,
                    cx,
                ))
                .child(self.toggle(
                    "Network",
                    self.details.network,
                    Setting::Network,
                    &theme,
                    cx,
                ));
        }
        let permission_options: &'static [&'static str] = if ios {
            &[
                "camera",
                "microphone",
                "photos",
                "contacts",
                "calendar",
                "reminders",
                "motion",
                "media-library",
                "faceid",
                "location",
            ]
        } else {
            &[
                "camera",
                "microphone",
                "photos",
                "contacts",
                "calendar",
                "location",
                "notifications",
                "motion",
            ]
        };
        let permission = |decision| Action::Permission {
            app: app.clone(),
            service: self.permission,
            decision,
        };
        let location = section("Location", &theme)
            .child(
                controls(&theme)
                    .child(field(&self.lat, window, &theme, cx))
                    .child(field(&self.lon, window, &theme, cx)),
            )
            .child(
                button("location-preset", None, "Preset…", &theme)
                    .child(icon(
                        "chevron-down",
                        IconSize::XSmall.px(&theme),
                        theme.text_muted,
                    ))
                    .when(self.pending.is_none(), |button| {
                        button.on_click(cx.listener(|panel, _, _, cx| {
                            panel.menu = if panel.menu == Some("Location preset") {
                                None
                            } else {
                                Some("Location preset")
                            };
                            cx.notify();
                        }))
                    }),
            )
            .when(self.menu == Some("Location preset"), |section| {
                section.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.spacing(DynamicSpacing::Base02))
                        .p(theme.spacing(DynamicSpacing::Base04))
                        .rounded(theme::sizes::RADIUS_LG)
                        .border_1()
                        .border_color(theme.hairline())
                        .bg(theme.card_surface())
                        .children(LOCATION_PRESETS.into_iter().map(|(name, lat, lon)| {
                            muted_button(name, None, name, &theme)
                                .justify_start()
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    panel.lat.update(cx, |field, cx| field.set_text(lat, cx));
                                    panel.lon.update(cx, |field, cx| field.set_text(lon, cx));
                                    panel.run(Some(Action::Location(lat.into(), lon.into())), cx);
                                }))
                        })),
                )
            })
            .child(
                controls(&theme)
                    .child(self.action("Set location", Action::Location(lat, lon), &theme, cx))
                    .when(ios, |group| {
                        group.child(self.action("Clear", Action::ClearLocation, &theme, cx))
                    }),
            );
        let permissions = section("Permissions", &theme)
            .child(input_box(&self.permission_app, window, &theme, cx).w_full())
            .child(self.choice(
                "Permission",
                self.permission,
                permission_options,
                None,
                &theme,
                cx,
            ))
            .child(
                controls(&theme)
                    .child(self.action("Grant", permission("grant"), &theme, cx))
                    .child(self.action("Revoke", permission("revoke"), &theme, cx))
                    .when(ios, |group| {
                        group.child(self.action("Reset", permission("reset"), &theme, cx))
                    }),
            );
        div()
            .id("device-tools-inspector")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .bg(theme.surface)
            .child(application)
            .child(simulator)
            .when(self.accessibility_available, |panel| {
                panel.child(
                    section("Accessibility", &theme).child(row(
                        "Overlay element frames",
                        div()
                            .on_children_prepainted(move |children, _, _| {
                                overlay_bounds.set(children.first().copied())
                            })
                            .child(
                                Switch {
                                    id: "device-element-frames".into(),
                                    checked: self.overlay,
                                    enabled: true,
                                    animate: false,
                                }
                                .render(&theme)
                                .on_click(cx.listener(
                                    |tools, _, _, cx| {
                                        tools.overlay = !tools.overlay;
                                        cx.emit(DeviceToolsEvent::AccessibilityFrames(
                                            tools.overlay,
                                        ));
                                        cx.notify();
                                    },
                                )),
                            ),
                        &theme,
                    )),
                )
            })
            .when(!self.device.is_android_hardware(), |view| {
                view.child(location)
            })
            .child(permissions)
            .when(ios, |panel| {
                panel.child(
                    section("Push notification", &theme).child(
                        controls(&theme)
                            .child(field(&self.alert, window, &theme, cx))
                            .child(self.action("Send", Action::Push { app, alert }, &theme, cx)),
                    ),
                )
            })
            .when(ios, |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .px(theme.spacing(DynamicSpacing::Base12))
                        .py(theme.spacing(DynamicSpacing::Base08))
                        .border_b_1()
                        .border_color(theme.hairline())
                        .child(
                            button("device-event-log", None, "Event log", &theme).on_click(
                                cx.listener(|panel, _, _, cx| {
                                    panel.events_open = !panel.events_open;
                                    cx.notify();
                                }),
                            ),
                        )
                        .when(self.events_open, |section| {
                            let entries = &self.events.read(cx).entries;
                            section.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(theme.spacing(DynamicSpacing::Base04))
                                    .p(theme.spacing(DynamicSpacing::Base08))
                                    .rounded(theme::sizes::RADIUS_LG)
                                    .border_1()
                                    .border_color(theme.hairline())
                                    .bg(theme.card_surface())
                                    .map(|card| {
                                        if entries.is_empty() {
                                            card.child(
                                                div()
                                                    .text_size(LabelSize::Small.rems())
                                                    .text_color(theme.text_muted)
                                                    .child("No events yet."),
                                            )
                                        } else {
                                            card.children(entries.iter().map(|event| {
                                                div()
                                                    .text_size(LabelSize::Small.rems())
                                                    .child(event.clone())
                                            }))
                                        }
                                    }),
                            )
                        }),
                )
            })
            .when_some(self.error.clone(), |panel, error| {
                panel.child(
                    div()
                        .p(theme.spacing(DynamicSpacing::Base12))
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.error())
                        .child(error),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_log_retains_the_latest_hundred_entries() {
        let app = gpui::TestAppContext::single();
        app.update(|cx| {
            let log = cx.new(|_| DeviceEventLog::default());
            log.update(cx, |log, cx| {
                for index in 0..105 {
                    log.record(&format!("Tap {index}"), cx);
                }
                assert_eq!(log.entries.len(), 100);
                assert!(log.entries[0].ends_with("Tap 5"));
                assert!(log.entries[99].ends_with("Tap 104"));
                log.clear(cx);
                assert!(log.entries.is_empty());
            });
        });
    }
}
