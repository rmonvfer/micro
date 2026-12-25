use super::*;
use crate::components::{menu_item, window_popover};
use micro_device::{
    device::{self, Platform},
    device_hosts::SshDeviceHost,
};

const HOST_MENU: &str = "device-source-host-menu";

pub(super) struct HostCheck {
    host: SshDeviceHost,
    result: Option<Result<Vec<Platform>, String>>,
}

pub(super) struct DeviceHostDraft {
    id: String,
    label: Entity<TextInput>,
    target: Entity<TextInput>,
    port: Entity<TextInput>,
    identity: Entity<TextInput>,
    config: Entity<TextInput>,
    existing: bool,
    ssh_options: bool,
}

impl DeviceHostDraft {
    fn value(&self, cx: &App) -> Result<SshDeviceHost, String> {
        let port = self.port.read(cx).text().trim();
        let port = if port.is_empty() {
            None
        } else {
            Some(
                port.parse::<u16>()
                    .map_err(|_| "Enter a port between 1 and 65535.")?,
            )
        };
        let identity = self.identity.read(cx).text().trim();
        let identity_file = (!identity.is_empty()).then(|| PathBuf::from(identity));
        let config = self.config.read(cx).text().trim();
        let config_file = (!config.is_empty()).then(|| PathBuf::from(config));
        let host = SshDeviceHost {
            id: self.id.clone(),
            label: self.label.read(cx).text().trim().to_owned(),
            target: self.target.read(cx).text().trim().to_owned(),
            port,
            identity_file,
            config_file,
        };
        host.validate()?;
        Ok(host)
    }
}

impl SettingsPage {
    fn edit_device_host(
        &mut self,
        host: Option<SshDeviceHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = cx.new(|cx| {
            let mut field = TextInput::new("e.g. Mac mini", cx);
            if let Some(host) = &host {
                field.set_text(host.label.clone(), cx);
            }
            field
        });
        let target = cx.new(|cx| {
            let mut field = TextInput::new("user@host or SSH alias", cx);
            if let Some(host) = &host {
                field.set_text(host.target.clone(), cx);
            }
            field
        });
        let port = cx.new(|cx| {
            let mut field = TextInput::new("SSH config default", cx);
            if let Some(port) = host.as_ref().and_then(|host| host.port) {
                field.set_text(port.to_string(), cx);
            }
            field
        });
        let identity = cx.new(|cx| {
            let mut field = TextInput::new("SSH config default", cx);
            if let Some(path) = host.as_ref().and_then(|host| host.identity_file.as_ref()) {
                field.set_text(path.to_string_lossy().into_owned(), cx);
            }
            field
        });
        let config = cx.new(|cx| {
            let mut field = TextInput::new("Use standard SSH configuration", cx);
            if let Some(path) = host.as_ref().and_then(|host| host.config_file.as_ref()) {
                field.set_text(path.to_string_lossy().into_owned(), cx);
            }
            field
        });
        window.focus(&label.focus_handle(cx), cx);
        let existing = host.is_some();
        let ssh_options = host.as_ref().is_some_and(|host| {
            host.port.is_some() || host.identity_file.is_some() || host.config_file.is_some()
        });
        self.open_dropdown = None;
        self.device_host_menu = None;
        self.device_host_error = None;
        self.device_host_check = None;
        self.device_host_check_task = None;
        self.device_host_draft = Some(DeviceHostDraft {
            id: host.map_or_else(|| format!("ssh-{}", micro_types::now_ms()), |host| host.id),
            label,
            target,
            port,
            identity,
            config,
            existing,
            ssh_options,
        });
        cx.notify();
    }

    fn save_device_host(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.device_host_draft else {
            return;
        };
        let host = match draft.value(cx) {
            Ok(host) => host,
            Err(error) => {
                self.device_host_error = Some(error);
                cx.notify();
                return;
            }
        };
        SettingsStore::update(cx, |settings| {
            if let Some(existing) = settings
                .ssh_device_hosts
                .iter_mut()
                .find(|existing| existing.id == host.id)
            {
                *existing = host;
            } else {
                settings.ssh_device_hosts.push(host);
            }
        });
        self.device_host_draft = None;
        self.device_host_error = None;
        self.device_host_check = None;
        self.device_host_check_task = None;
        cx.notify();
    }

    fn check_device_host(&mut self, host: SshDeviceHost, cx: &mut Context<Self>) {
        if !SettingsStore::get(cx).device_support {
            return;
        }
        self.device_host_error = None;
        self.device_host_check = Some(HostCheck {
            host: host.clone(),
            result: None,
        });
        let job = cx.background_executor().spawn(async move {
            host.check()?;
            let (devices, _) = device::discover_host(&host);
            let mut platforms = Vec::new();
            for entry in devices {
                if !platforms.contains(&entry.platform) {
                    platforms.push(entry.platform);
                }
            }
            Ok(platforms)
        });
        self.device_host_check_task = Some(cx.spawn(async move |entity, cx| {
            let result = job.await;
            let _ = entity.update(cx, |page, cx| {
                page.device_host_check_task = None;
                if let Some(check) = &mut page.device_host_check {
                    check.result = Some(result);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

fn platform_labels(platforms: &[Platform], theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base04))
        .children(
            [(Platform::Ios, "iOS"), (Platform::Android, "Android")]
                .into_iter()
                .filter(|(platform, _)| platforms.contains(platform))
                .map(|(_, label)| version_label(label, theme)),
        )
}

fn source_menu(
    page: &SettingsPage,
    content: Div,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .child(page.dropdown_backdrop(cx))
        .child(
            div()
                .absolute()
                .top(theme.spacing(DynamicSpacing::Base32))
                .right_0()
                .child(
                    deferred(window_popover(
                        Anchor::TopRight,
                        None,
                        px(0.),
                        content.occlude(),
                    ))
                    .with_priority(crate::components::MODAL_MENU),
                ),
        )
}

fn source_add_action(page: &SettingsPage, theme: &Theme, cx: &mut Context<SettingsPage>) -> Div {
    div().child(
        button(
            "add-ssh-device-host",
            Some("plus"),
            "Add SSH machine",
            theme,
        )
        .debug_selector(|| "device-source-add".into())
        .when(page.device_host_draft.is_none(), |action| {
            action.on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
                page.edit_device_host(None, window, cx);
            }))
        })
        .when(page.device_host_draft.is_some(), |action| {
            action.opacity(0.5)
        }),
    )
}

fn local_source(
    page: &SettingsPage,
    enabled: bool,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> AnyElement {
    let support = page.device_local_support.as_ref();
    let local_state = if !enabled {
        "Off"
    } else if page.device_local_probe.is_some() {
        "Checking local devices…"
    } else if support.is_some_and(|support| support.ios || support.android) {
        "Ready"
    } else {
        "Setup needed"
    };
    let local_platforms = [
        support
            .is_some_and(|support| support.ios)
            .then_some(Platform::Ios),
        support
            .is_some_and(|support| support.android)
            .then_some(Platform::Android),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    page.setting_row(
        "Local simulators",
        "Simulators and emulators installed on this machine.",
        theme,
    )
    .debug_selector(|| "device-source-local".into())
    .child(
        div()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .child(platform_labels(&local_platforms, theme))
            .child(
                div()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child(local_state),
            )
            .when(enabled && page.device_local_probe.is_none(), |actions| {
                actions.child(
                    icon_button("refresh-local-devices", "refresh-cw", theme)
                        .aria_label("Refresh local devices")
                        .tooltip(tooltip("Refresh local devices"))
                        .on_click(
                            cx.listener(|page, _, _, cx| page.refresh_local_device_support(cx)),
                        ),
                )
            }),
    )
    .into_any_element()
}

fn ssh_source(
    page: &SettingsPage,
    host: SshDeviceHost,
    enabled: bool,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> AnyElement {
    let check = page
        .device_host_check
        .as_ref()
        .filter(|check| check.host == host);
    let edit = host.clone();
    let test = host.clone();
    let id = host.id.clone();
    let remove_id = id.clone();
    let menu_open =
        page.open_dropdown == Some(HOST_MENU) && page.device_host_menu.as_ref() == Some(&id);
    let status = match check.map(|check| &check.result) {
        Some(None) => Some(("Testing connection".to_owned(), theme.text_muted)),
        Some(Some(Ok(_))) => Some(("Connected".to_owned(), theme.text_muted)),
        Some(Some(Err(reason))) => Some((reason.clone(), theme.error_foreground())),
        None => None,
    };
    let row = SettingsRow::render(host.label, host.target, theme)
        .id(SharedString::from(id.clone()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme.spacing(DynamicSpacing::Base06))
                .child(version_label("SSH", theme))
                .when_some(
                    check
                        .and_then(|check| check.result.as_ref())
                        .and_then(|result| result.as_ref().ok()),
                    |actions, platforms| actions.child(platform_labels(platforms, theme)),
                )
                .child(
                    button("edit-ssh-host", None, "Edit", theme).on_click(cx.listener(
                        move |page, _: &ClickEvent, window, cx| {
                            page.edit_device_host(Some(edit.clone()), window, cx)
                        },
                    )),
                )
                .child(
                    div()
                        .relative()
                        .child(
                            icon_button("device-host-actions", "ellipsis", theme)
                                .debug_selector(|| "device-source-host-actions".into())
                                .aria_label("More device source actions")
                                .tooltip(tooltip("More device source actions"))
                                .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                    page.device_host_menu = Some(id.clone());
                                    page.open_dropdown = Some(HOST_MENU);
                                    cx.notify();
                                })),
                        )
                        .when(menu_open, |holder| {
                            holder.child(source_menu(
                                page,
                                menu_surface(theme)
                                    .when(
                                        enabled && page.device_host_check_task.is_none(),
                                        |menu| {
                                            menu.child(
                                                menu_item(
                                                    "check-ssh-host",
                                                    "terminal",
                                                    "Test connection",
                                                    theme,
                                                )
                                                .on_click(cx.listener(
                                                    move |page, _: &ClickEvent, _, cx| {
                                                        page.open_dropdown = None;
                                                        page.check_device_host(test.clone(), cx);
                                                    },
                                                )),
                                            )
                                        },
                                    )
                                    .child(
                                        menu_item("remove-ssh-host", "trash-2", "Remove", theme)
                                            .debug_selector(|| "device-source-remove".into())
                                            .on_click(cx.listener(
                                                move |page, _: &ClickEvent, _, cx| {
                                                    page.open_dropdown = None;
                                                    page.device_host_menu = None;
                                                    SettingsStore::update(cx, |settings| {
                                                        settings
                                                            .ssh_device_hosts
                                                            .retain(|host| host.id != remove_id);
                                                    });
                                                    if page
                                                        .device_host_draft
                                                        .as_ref()
                                                        .is_some_and(|draft| draft.id == remove_id)
                                                    {
                                                        page.device_host_draft = None;
                                                    }
                                                    if page.device_host_check.as_ref().is_some_and(
                                                        |check| check.host.id == remove_id,
                                                    ) {
                                                        page.device_host_check_task = None;
                                                        page.device_host_check = None;
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    ),
                                theme,
                                cx,
                            ))
                        }),
                ),
        );
    div()
        .child(row)
        .when_some(status, |item, (text, color)| {
            item.child(
                div()
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .pb(theme.spacing(DynamicSpacing::Base08))
                    .text_size(LabelSize::Small.rems())
                    .text_color(color)
                    .child(text),
            )
        })
        .into_any_element()
}

fn host_editor(
    page: &SettingsPage,
    draft: &DeviceHostDraft,
    enabled: bool,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> AnyElement {
    div()
        .px(theme.spacing(DynamicSpacing::Base16))
        .py(theme.spacing(DynamicSpacing::Base12))
        .flex()
        .flex_col()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .child(
            div()
                .text_size(LabelSize::Default.rems())
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(if draft.existing {
                    "Edit device host"
                } else {
                    "Add device host"
                }),
        )
        .children(
            [("Name", &draft.label), ("SSH target", &draft.target)]
                .into_iter()
                .map(|(label, field)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .child(
                            div()
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted)
                                .child(label),
                        )
                        .child(field_frame(false, theme).child(field.clone()))
                }),
        )
        .child(
            div().child(
                button(
                    "device-host-ssh-options",
                    Some("chevron-down"),
                    "SSH options",
                    theme,
                )
                .aria_expanded(draft.ssh_options)
                .on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                    if let Some(draft) = &mut page.device_host_draft {
                        draft.ssh_options = !draft.ssh_options;
                    }
                    cx.notify();
                })),
            ),
        )
        .when(draft.ssh_options, |editor| {
            editor.children(
                [
                    ("Identity file", &draft.identity),
                    ("Port", &draft.port),
                    ("SSH configuration", &draft.config),
                ]
                .into_iter()
                .map(|(label, field)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .child(
                            div()
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted)
                                .child(label),
                        )
                        .child(field_frame(false, theme).child(field.clone()))
                }),
            )
        })
        .when_some(
            page.device_host_check
                .as_ref()
                .filter(|check| draft.value(cx).is_ok_and(|host| host == check.host)),
            |editor, check| {
                let message = match &check.result {
                    None => "Testing connection…".to_owned(),
                    Some(Ok(_)) => "Connected".to_owned(),
                    Some(Err(error)) => error.clone(),
                };
                editor.child(
                    div()
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(message),
                )
            },
        )
        .child(
            div()
                .flex()
                .justify_end()
                .flex_wrap()
                .gap(theme.spacing(DynamicSpacing::Base06))
                .child(
                    button("cancel-device-host", None, "Cancel", theme).on_click(cx.listener(
                        |page, _: &ClickEvent, _, cx| {
                            page.device_host_draft = None;
                            page.device_host_error = None;
                            page.device_host_check_task = None;
                            page.device_host_check = None;
                            cx.notify();
                        },
                    )),
                )
                .when(
                    enabled && page.device_host_check_task.is_none(),
                    |actions| {
                        actions.child(
                            button("check-device-host-draft", None, "Test connection", theme)
                                .on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                                    if let Some(draft) = &page.device_host_draft {
                                        match draft.value(cx) {
                                            Ok(host) => page.check_device_host(host, cx),
                                            Err(error) => page.device_host_error = Some(error),
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                    },
                )
                .child(button("save-device-host", None, "Save", theme).on_click(
                    cx.listener(|page, _: &ClickEvent, _, cx| page.save_device_host(cx)),
                )),
        )
        .into_any_element()
}

pub(super) fn render(
    page: &SettingsPage,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> AnyElement {
    let source_rows = SettingsStore::get(cx).ssh_device_hosts.clone();
    let enabled = SettingsStore::get(cx).device_support;
    let mut rows = vec![local_source(page, enabled, theme, cx)];
    rows.extend(
        source_rows
            .into_iter()
            .map(|host| ssh_source(page, host, enabled, theme, cx)),
    );
    if let Some(draft) = &page.device_host_draft {
        rows.push(host_editor(page, draft, enabled, theme, cx));
    }
    if let Some(error) = &page.device_host_error {
        rows.push(
            div()
                .px(theme.spacing(DynamicSpacing::Base16))
                .pb(theme.spacing(DynamicSpacing::Base08))
                .text_size(LabelSize::Small.rems())
                .text_color(theme.error_foreground())
                .child(error.clone())
                .into_any_element(),
        );
    }
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .id("device-sources-heading")
                .anchor_scroll(page.search_anchor_for("Device sources"))
                .flex()
                .items_center()
                .justify_between()
                .pr(theme.spacing(DynamicSpacing::Base16))
                .mb(theme.spacing(DynamicSpacing::Base06))
                .child(group_caption("Device sources", theme))
                .child(source_add_action(page, theme, cx)),
        )
        .child(SettingsGroup::render(rows, theme))
        .into_any_element()
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn device_sources_menu_adds_and_removes_ssh_host() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        page.update_in(cx, |page, _, cx| page.select_section(Section::Devices, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-source-local").is_some());
        let add = cx.debug_bounds("device-source-add").unwrap();
        cx.simulate_click(add.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        page.update(cx, |page, cx| {
            assert!(page.open_dropdown.is_none());
            let draft = page.device_host_draft.as_ref().unwrap();
            assert!(!draft.ssh_options);
            draft
                .label
                .update(cx, |field, cx| field.set_text("Test lab", cx));
            draft
                .target
                .update(cx, |field, cx| field.set_text("lab.invalid", cx));
            page.save_device_host(cx);
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let hosts = &SettingsStore::get(cx).ssh_device_hosts;
            assert_eq!(hosts.len(), 1);
            assert_eq!(hosts[0].target, "lab.invalid");
        });
        let actions = cx.debug_bounds("device-source-host-actions").unwrap();
        cx.simulate_click(actions.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let remove = cx.debug_bounds("device-source-remove").unwrap();
        cx.simulate_click(remove.center(), gpui::Modifiers::default());
        cx.update(|_, cx| assert!(SettingsStore::get(cx).ssh_device_hosts.is_empty()));
    }
}
