use crate::theme::{ButtonSize, DynamicSpacing, IconSize};
use gpui::{deferred, Anchor, AnyElement, Div, SharedString};

use crate::{
    components::{
        icon_button, menu_item, menu_separator, menu_surface, toolbar_button, tooltip,
        window_popover,
    },
    device_overlay::DeviceOverlay,
    device_tools::{DeviceTools, DeviceToolsEvent},
    theme::{self, Theme},
};
use micro_device::device::tools::{self, Action as DeviceAction, Setting};

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum RailMenu {
    More,
    TextSize,
    Rotation,
}

#[derive(Clone, Copy)]
enum Action {
    Home,
    Back,
    Recents,
    Rotate,
    Orientation(&'static str),
    Appearance,
    Tools,
    Capture,
    Show3d(bool),
    Reset,
    Keyboard,
    Hinge(f32),
    Menu(RailMenu),
    Float,
    Close,
    Power,
    TextSize(&'static str),
}

impl DevicePanel {
    pub(super) fn render_tools_panel(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.tab_active_background)
            .child(
                div()
                    .h(theme.panel_toolbar_height())
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(theme.spacing(DynamicSpacing::Base06) * 2.)
                    .pr(theme.spacing(DynamicSpacing::Base06))
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .child(div().flex_1().child("Tools"))
                    .child(
                        icon_button("close-device-tools", "x", theme)
                            .aria_label("Close tools")
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.tools_visible = false;
                                if panel.show_overlay
                                    && panel.overlay.is_none()
                                    && let Some(device) = panel
                                        .devices
                                        .iter()
                                        .find(|device| {
                                            Some(device.routing_key().as_str())
                                                == panel.selected.as_deref()
                                        })
                                        .cloned()
                                {
                                    panel.overlay =
                                        Some(cx.new(|cx| DeviceOverlay::new(device, cx)));
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().children(self.tools.clone()))
            .into_any_element()
    }

    pub(super) fn render_controls(
        &self,
        device: Device,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let android = device.platform == Platform::Android;
        let btn = |id: &'static str, glyph, label: SharedString, action, pressed| {
            let device = device.clone();
            let enabled = match action {
                Action::Home | Action::Back | Action::Recents => self.input_dimensions.is_some(),
                Action::Rotate => {
                    self.rotation_available && self.input_dimensions.is_some() && !self.keyboard
                }
                Action::Appearance => {
                    self.device_settings
                        .as_ref()
                        .and_then(|settings| settings.appearance.as_ref())
                        .is_some()
                        && self.settings_task.is_none()
                }
                Action::Menu(RailMenu::TextSize) => {
                    self.device_settings
                        .as_ref()
                        .and_then(|settings| settings.text_size.as_ref())
                        .is_some()
                        && self.settings_task.is_none()
                }
                Action::Menu(RailMenu::Rotation) => {
                    self.rotation_available && !device.is_android_hardware()
                }
                Action::Capture => self.image.is_some() && !self.capture_pending,
                Action::Show3d(false) => self.image.is_some(),
                Action::Show3d(true) => {
                    self.image.is_some() && !self.show_overlay && supports_3d(&device, self.hinge)
                }
                _ => true,
            };
            toolbar_button(
                id,
                glyph,
                ButtonSize::Medium.rems(),
                IconSize::Medium.rems(),
                pressed,
                theme,
            )
            .debug_selector(move || id.into())
            .aria_label(label.clone())
            .tooltip(tooltip(label))
            .when(!enabled, |button| button.opacity(0.35))
            .when(enabled, |button| {
                button.on_click(
                    cx.listener(move |panel, event: &gpui::ClickEvent, window, cx| {
                        panel.activate_control(action, &device, event.position(), window, cx)
                    }),
                )
            })
        };
        let group = div()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .p(theme.spacing(DynamicSpacing::Base06))
            .rounded(theme::sizes::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.card_surface())
            .child(btn(
                "device-home",
                "house",
                "Home".into(),
                Action::Home,
                None,
            ))
            .when(android, |g| {
                g.child(btn(
                    "device-back",
                    "chevron-left",
                    "Back".into(),
                    Action::Back,
                    None,
                ))
                .child(btn(
                    "device-recents",
                    "square",
                    "Recents".into(),
                    Action::Recents,
                    None,
                ))
            })
            .when(self.rotation_available, |group| {
                group.child(btn(
                    "rotate-device",
                    "rotate-ccw",
                    "Rotate device".into(),
                    if android {
                        Action::Menu(RailMenu::Rotation)
                    } else {
                        Action::Rotate
                    },
                    None,
                ))
            })
            .child(divider(theme))
            .child(btn(
                "device-appearance",
                if self
                    .device_settings
                    .as_ref()
                    .and_then(|s| s.appearance.as_deref())
                    == Some("dark")
                {
                    "sun"
                } else {
                    "moon"
                },
                if self
                    .device_settings
                    .as_ref()
                    .and_then(|s| s.appearance.as_deref())
                    == Some("dark")
                {
                    "Switch device to light mode"
                } else {
                    "Switch device to dark mode"
                }
                .into(),
                Action::Appearance,
                None,
            ))
            .child(btn(
                "device-text-size",
                "type",
                "Device text size".into(),
                Action::Menu(RailMenu::TextSize),
                None,
            ))
            .child(btn(
                "device-tools",
                "sliders-horizontal",
                "Device tools".into(),
                Action::Tools,
                Some(self.tools_visible),
            ))
            .child(btn(
                "save-device-screen",
                "camera",
                if self.capture_pending {
                    "Capturing screenshot"
                } else {
                    "Save screenshot"
                }
                .into(),
                Action::Capture,
                None,
            ))
            .child(btn(
                "device-more",
                "ellipsis",
                "More device actions".into(),
                Action::Menu(RailMenu::More),
                None,
            ))
            .child(divider(theme))
            .child(btn(
                "device-3d",
                "box",
                "3D view".into(),
                Action::Show3d(true),
                Some(self.show_3d),
            ))
            .child(btn(
                "device-flat",
                "smartphone",
                "Flat view".into(),
                Action::Show3d(false),
                Some(!self.show_3d),
            ))
            .when(self.show_3d && supports_magic_keyboard(&device), |g| {
                g.child(btn(
                    "device-keyboard",
                    "keyboard",
                    if self.keyboard {
                        "Detach Magic Keyboard"
                    } else {
                        "Attach Magic Keyboard"
                    }
                    .into(),
                    Action::Keyboard,
                    Some(self.keyboard),
                ))
            })
            .when(self.show_3d, |g| {
                g.child(btn(
                    "reset-device-pose",
                    "maximize",
                    "Restore 3D view".into(),
                    Action::Reset,
                    None,
                ))
            });
        div()
            .id("device-controls-rail")
            .debug_selector(|| "device-controls-rail".into())
            .w(
                (ButtonSize::Medium.rems() + theme.spacing(DynamicSpacing::Base06) * 3.)
                    .to_pixels(theme.ui_rem_size)
                    + px(2.),
            )
            .flex_none()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .py(theme.spacing(DynamicSpacing::Base06))
            .pr(theme.spacing(DynamicSpacing::Base06))
            .when(device.booted, |rail| rail.child(group))
            .when_some(
                self.hinge
                    .and_then(|hinge| hinge.range.map(|range| (hinge.angle, range))),
                |rail, (angle, (min, max))| {
                    rail.child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .p(theme.spacing(DynamicSpacing::Base04))
                            .rounded(theme::sizes::RADIUS_LG)
                            .border_1()
                            .border_color(theme.hairline())
                            .bg(theme.card_surface())
                            .child(btn(
                                "hinge-min",
                                "chevron-down",
                                if android { "Fold device" } else { "Closed" }.into(),
                                Action::Hinge(min),
                                Some((angle - min).abs() < 5.),
                            ))
                            .when(!android && min <= 90. && max >= 90., |group| {
                                group.child(btn(
                                    "hinge-half",
                                    "book-open",
                                    "Book".into(),
                                    Action::Hinge(90.),
                                    Some((angle - 90.).abs() < 5.),
                                ))
                            })
                            .child(btn(
                                "hinge-max",
                                "chevron-up",
                                if android { "Unfold device" } else { "Open" }.into(),
                                Action::Hinge(max),
                                Some((angle - max).abs() < 5.),
                            )),
                    )
                },
            )
            .when_some(self.rail_menu, |rail, (menu, at)| {
                rail.child(self.rail_popup(menu, at, &device, theme, cx))
            })
            .into_any_element()
    }

    fn rail_popup(
        &self,
        menu: RailMenu,
        at: Point<Pixels>,
        device: &Device,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = |id: &'static str, glyph, label: &'static str, action| {
            let device = device.clone();
            menu_item(id, glyph, label, theme).on_click(cx.listener(
                move |panel, event: &gpui::ClickEvent, window, cx| {
                    panel.activate_control(action, &device, event.position(), window, cx)
                },
            ))
        };
        let body = menu_surface(theme)
            .id("device-actions-menu")
            .w(px(226.))
            .occlude()
            .on_mouse_down_out(cx.listener(|panel, _, _, cx| {
                panel.rail_menu = None;
                cx.notify();
            }));
        let body = match menu {
            RailMenu::More => body
                .child(item(
                    "float-device",
                    "picture-in-picture-2",
                    if self.floating.is_some() {
                        "Return device to panel"
                    } else {
                        "Float device over chat"
                    },
                    Action::Float,
                ))
                .child(item(
                    "close-device-panel",
                    "x",
                    "Close device panel",
                    Action::Close,
                ))
                .child(menu_separator(theme))
                .when(!device.is_android_hardware(), |menu| {
                    menu.child(item(
                        "device-power-off",
                        "power",
                        "Power off device",
                        Action::Power,
                    ))
                }),
            RailMenu::TextSize => {
                body.children(["Small", "Default", "Large", "Extra large"].map(|size| {
                    item(
                        size,
                        if self
                            .device_settings
                            .as_ref()
                            .and_then(|settings| settings.text_size.as_deref())
                            == Some(size)
                        {
                            "check"
                        } else {
                            "type"
                        },
                        size,
                        Action::TextSize(size),
                    )
                }))
            }
            RailMenu::Rotation => body
                .child(item(
                    "device-portrait",
                    "smartphone",
                    "Portrait",
                    Action::Orientation("Portrait"),
                ))
                .child(item(
                    "device-landscape",
                    "smartphone",
                    "Landscape",
                    Action::Orientation("Landscape left"),
                )),
        };
        deferred(window_popover(Anchor::TopRight, Some(at), px(0.), body))
            .with_priority(2)
            .into_any_element()
    }

    fn activate_control(
        &mut self,
        action: Action,
        device: &Device,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.rail_menu.take();
        match action {
            Action::Home => self.press_button(
                device,
                if device.platform == Platform::Ios {
                    "HOME"
                } else {
                    "3"
                },
                cx,
            ),
            Action::Back => self.press_button(device, "4", cx),
            Action::Recents => self.press_button(device, "187", cx),
            Action::Rotate => self.action(device.clone(), device_backend::rotate, cx),
            Action::Orientation(value) => self.run_device_command(device, cx, move |d| {
                tools::perform(d, &DeviceAction::Configure(Setting::Orientation, value))
            }),
            Action::Power => self.power_off_and_close(device.clone(), window, cx),
            Action::Appearance => {
                let next = if self
                    .device_settings
                    .as_ref()
                    .and_then(|settings| settings.appearance.as_deref())
                    == Some("dark")
                {
                    "light"
                } else {
                    "dark"
                };
                self.change_device_setting(device.clone(), Setting::Appearance, next, cx);
            }
            Action::Capture => self.save_screen(device.clone(), cx),
            Action::Hinge(angle) => self.change_hinge(device.clone(), angle, cx),
            Action::Reset => self.viewport.update(cx, |v, _| v.reset_pose()),
            Action::Keyboard => {
                self.keyboard = !self.keyboard;
                self.viewport
                    .update(cx, |v, _| v.set_keyboard(self.keyboard));
            }
            Action::Show3d(on) => {
                self.show_3d = on;
                self.mode_explicit = true;
                cx.emit(DeviceStateChanged);
                self.tools_visible = false;
                self.viewport.update(cx, |v, cx| {
                    if !on {
                        v.hide()
                    } else if let (Some(image), Some(size)) = (&self.image, self.dimensions) {
                        v.set_frame(image, size, self.input_dimensions, cx)
                    }
                });
                if !on && self.show_overlay && self.overlay.is_none() {
                    self.overlay = Some(cx.new(|cx| DeviceOverlay::new(device.clone(), cx)))
                }
            }
            Action::Tools => self.toggle_tools(device, cx),
            Action::Menu(menu) => {
                if !previous.is_some_and(|(active, _)| active == menu) {
                    self.rail_menu = Some((menu, position));
                    self.viewport.update(cx, |view, _| view.hide());
                    window.focus(&self.focus, cx);
                }
            }
            Action::TextSize(size) => {
                self.change_device_setting(device.clone(), Setting::TextSize, size, cx)
            }
            Action::Float => self.open_mini_player(window, cx),
            Action::Close => {
                if self.floating_in(window) {
                    self.open_mini_player(window, cx)
                } else {
                    window.focus(&self.focus, cx);
                    window.dispatch_action(Box::new(crate::workspace::CloseSurface), cx)
                }
            }
        }
        cx.notify();
    }

    fn press_button(&self, device: &Device, key: &'static str, cx: &mut Context<Self>) {
        if device.platform == Platform::Ios {
            self.event_log
                .update(cx, |events, cx| events.record(&format!("Button {key}"), cx));
        }
        self.run_device_command(device, cx, move |d| device_backend::button(d, key));
    }

    fn power_off_and_close(&mut self, device: Device, window: &Window, cx: &mut Context<Self>) {
        let key = device.routing_key();
        let owner = self
            .floating
            .as_ref()
            .map_or_else(|| window.window_handle(), |floating| floating.owner);
        let job = cx
            .background_executor()
            .spawn(async move { device_backend::stop(&device) });
        cx.spawn(async move |panel, cx| {
            let result = job.await;
            let _ = owner.update(cx, |_, window, cx| {
                let _ = panel.update(cx, |panel, cx| {
                    if panel.selected.as_ref() != Some(&key) || !panel.visible {
                        return;
                    }
                    match result {
                        Ok(()) => {
                            panel.discard_mini_player(cx);
                            window.focus(&panel.focus, cx);
                            window.dispatch_action(Box::new(crate::workspace::CloseSurface), cx);
                        }
                        Err(error) => {
                            panel.errors = vec![error];
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn run_device_command(
        &self,
        device: &Device,
        cx: &mut Context<Self>,
        run: impl FnOnce(&Device) -> Result<(), String> + Send + 'static,
    ) {
        let device = device.clone();
        let job = cx.background_executor().spawn(async move { run(&device) });
        cx.spawn(async move |panel, cx| {
            if let Err(error) = job.await {
                let _ = panel.update(cx, |panel, cx| {
                    panel.errors = vec![error];
                    cx.notify()
                });
            }
        })
        .detach();
    }

    fn toggle_tools(&mut self, device: &Device, cx: &mut Context<Self>) {
        if self.pressed.take().is_some()
            && let Some(pointer) = &self.pointer
        {
            pointer.release();
        }
        self.tools_visible = !self.tools_visible;
        if !self.tools_visible {
            if self.show_overlay {
                self.overlay = Some(cx.new(|cx| DeviceOverlay::new(device.clone(), cx)))
            }
            return;
        }
        self.overlay = None;
        self.viewport.update(cx, |v, _| v.hide());
        if self.tools.is_none() {
            let events = self.event_log.clone();
            let tools = cx.new(|cx| DeviceTools::new(device.clone(), events, cx));
            let device = device.clone();
            cx.subscribe(&tools, move |panel, _, event, cx| {
                let DeviceToolsEvent::AccessibilityFrames(on) = event;
                panel.show_overlay = *on;
                panel.overlay = on.then(|| cx.new(|cx| DeviceOverlay::new(device.clone(), cx)));
                if *on {
                    panel.tools_visible = false;
                    panel.show_3d = false;
                    panel.mode_explicit = true;
                    cx.emit(DeviceStateChanged);
                    panel.viewport.update(cx, |v, _| v.hide());
                }
                cx.notify();
            })
            .detach();
            self.tools = Some(tools);
        }
        if let Some(tools) = &self.tools {
            tools.update(cx, |tools, cx| tools.set_overlay(self.show_overlay, cx))
        }
    }
}

fn divider(theme: &Theme) -> Div {
    div().w(px(18.)).h(px(1.)).bg(theme.hairline())
}
