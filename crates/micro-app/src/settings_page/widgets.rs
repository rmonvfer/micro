use super::*;
use crate::components::TruncateText;

impl SettingsPage {
    /// An on/off switch. `change` receives the new state.
    pub(super) fn toggle(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        enabled: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(bool, &mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let id = id.into();
        Switch {
            animate: self.toggled.as_ref() == Some(&id),
            id: id.clone(),
            checked: on,
            enabled,
        }
        .render(theme)
        .when(enabled, |track| {
            track.on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                page.toggled = Some(id.clone());
                change(!on, page, cx);
                cx.notify();
            }))
        })
    }

    /// A row of mutually exclusive choices.
    pub(super) fn segmented<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        options: &[(T, &'static str)],
        selected: T,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(T, &mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        SegmentedControl {
            id,
            options,
            selected,
        }
        .render(theme, cx, change)
    }

    /// − value + buttons for a number, kept inside `range` on the `step` grid.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stepper(
        &self,
        id: &'static str,
        value: f32,
        range: (f32, f32),
        step: f32,
        label: String,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(f32, &mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let change: Change<f32> = Rc::new(change);
        let step_button = |index: usize, icon_name: &'static str, direction: f32| {
            let next = step_value(value, step, range, direction);
            let disabled = next == value;
            let change = change.clone();
            IconButton::new((id, index), icon_name)
                .size(ButtonSize::Default)
                .icon_size(IconSize::XSmall)
                .disabled(disabled)
                .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                    change(next, page, cx);
                    cx.notify();
                }))
                .render(theme)
        };

        field_frame(false, theme)
            .flex_none()
            .gap(theme.spacing(DynamicSpacing::Base02))
            .px(theme.spacing(DynamicSpacing::Base02))
            .child(step_button(0, "minus", -1.))
            .child(
                div()
                    .w(rems(4.))
                    .flex()
                    .justify_center()
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.text)
                    .child(SharedString::from(label)),
            )
            .child(step_button(1, "plus", 1.))
    }

    /// A button showing `current` that opens a list of `items` beneath it.
    /// `change` receives the index of the picked item.
    pub(super) fn preference_dropdown(
        &self,
        id: &'static str,
        current: SharedString,
        items: Vec<DropdownItem>,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(usize, &mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let open = self.open_dropdown == Some(id);
        let change = Rc::new(change);
        let trigger = dropdown_button(id, current, open, theme).on_click(cx.listener(
            move |page, _, window, cx| {
                let page_entity = cx.entity().downgrade();
                let menu = cx.new(|cx| {
                    let weak = page_entity.clone();
                    let mut menu = ContextMenu::new(cx).on_dismiss(move |window, cx| {
                        let _ = weak.update(cx, |page, cx| {
                            if page.open_dropdown == Some(id) {
                                page.open_dropdown = None;
                                page.preference_menu = None;
                                window.focus(&page.focus_handle, cx);
                                cx.notify();
                            }
                        });
                    });
                    let mut group = None;
                    for (index, item) in items.iter().enumerate() {
                        if item.group.as_ref() != group {
                            if index > 0 {
                                menu = menu.separator();
                            }
                            if let Some(title) = &item.group {
                                menu = menu.header(title.clone());
                            }
                            group = item.group.as_ref();
                        }
                        let change = change.clone();
                        let weak = page_entity.clone();
                        menu = menu.entry(
                            MenuEntry::new(item.label.clone())
                                .toggled(item.selected)
                                .on_click(move |_, cx| {
                                    let _ = weak.update(cx, |page, cx| change(index, page, cx));
                                }),
                        );
                    }
                    menu
                });
                window.focus(&menu.focus_handle(cx), cx);
                page.open_dropdown = Some(id);
                page.preference_menu = Some(menu);
                cx.notify();
            },
        ));
        div().relative().flex_none().child(trigger).when_some(
            self.preference_menu.clone().filter(|_| open),
            |container, menu| {
                container.child(self.dropdown_backdrop(cx)).child(
                    div()
                        .absolute()
                        .top(ButtonSize::Medium.rems() + theme.spacing(DynamicSpacing::Base04))
                        .right_0()
                        .child(
                            deferred(crate::components::window_popover(
                                Anchor::TopRight,
                                None,
                                px(0.),
                                menu,
                            ))
                            .with_priority(crate::components::MODAL_MENU),
                        ),
                )
            },
        )
    }

    /// A selector whose callback may keep the list open for another choice.
    pub(super) fn checklist(
        &self,
        id: &'static str,
        current: SharedString,
        items: Vec<DropdownItem>,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(usize, &mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let open = self.open_dropdown == Some(id);
        let trigger = dropdown_button(id, current, open, theme).on_click(cx.listener(
            move |page, _: &ClickEvent, _, cx| {
                page.open_dropdown = Some(id);
                cx.notify();
            },
        ));

        div()
            .relative()
            .flex_none()
            .child(trigger)
            .when(open, |container| {
                container.child(self.dropdown_backdrop(cx)).child(
                    div()
                        .absolute()
                        .top(ButtonSize::Medium.rems() + theme.spacing(DynamicSpacing::Base04))
                        .right_0()
                        .child(
                            deferred(crate::components::window_popover(
                                Anchor::TopRight,
                                None,
                                px(0.),
                                self.dropdown_menu(id, items, true, theme, cx, change),
                            ))
                            .with_priority(crate::components::MODAL_MENU),
                        ),
                )
            })
    }

    /// A transparent layer over the window that closes the open dropdown
    /// when anything outside its menu is pressed.
    pub(super) fn dropdown_backdrop(&self, cx: &mut Context<Self>) -> impl IntoElement {
        deferred(
            anchored()
                .position(point(px(0.), px(0.)))
                .position_mode(AnchoredPositionMode::Window)
                .child(
                    div()
                        .id("dropdown-backdrop")
                        .w(self.viewport.width)
                        .h(self.viewport.height)
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|page, _, window, cx| {
                                if page.model_control.picker.is_some() {
                                    page.close_settings_model_picker(window, cx);
                                    return;
                                }
                                page.open_dropdown = None;
                                if page.preference_menu.take().is_some() {
                                    window.focus(&page.focus_handle, cx);
                                }
                                cx.notify();
                            }),
                        ),
                ),
        )
        .with_priority(crate::components::MODAL_MENU_BACKDROP)
    }

    pub(super) fn dropdown_menu(
        &self,
        id: &'static str,
        items: Vec<DropdownItem>,
        checkboxes: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(usize, &mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let change: Change<usize> = Rc::new(change);
        let mut previous_group: Option<SharedString> = None;
        let mut children: Vec<AnyElement> = Vec::new();
        for (index, item) in items.into_iter().enumerate() {
            if let Some(group) = &item.group
                && item.group != previous_group
            {
                children.push(
                    ListSubHeader::new(group.clone())
                        .render(theme)
                        .into_any_element(),
                );
                previous_group = item.group.clone();
            }
            let change = change.clone();
            children.push(
                ContextMenu::list_row((id, index))
                    .selected(item.selected)
                    .content(div().truncate_text().child(item.label.clone()))
                    .end_slot(if checkboxes && item.group.is_some() {
                        Checkbox::new("choice", item.selected)
                            .render(theme)
                            .tab_stop(false)
                            .into_any_element()
                    } else {
                        div()
                            .flex_none()
                            .size(IconSize::Small.rems())
                            .when(item.selected, |slot| {
                                slot.child(icon("check", IconSize::Small.rems(), theme.text))
                            })
                            .into_any_element()
                    })
                    .render(theme)
                    .debug_selector(move || format!("{id}-{index}"))
                    .role(if checkboxes && item.group.is_some() {
                        gpui::Role::MenuItemCheckBox
                    } else {
                        gpui::Role::MenuItem
                    })
                    .when(checkboxes && item.group.is_some(), |row| {
                        row.aria_toggled(gpui::Toggled::from(item.selected))
                    })
                    .aria_label(item.label.clone())
                    .tab_index(0)
                    .cursor_pointer()
                    .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                        page.open_dropdown = None;
                        change(index, page, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        ContextMenu::surface(theme)
            .id(SharedString::from(format!("{id}-menu")))
            .w(DROPDOWN_WIDTH + rems(3.75))
            .max_h(DROPDOWN_MENU_MAX_HEIGHT)
            .overflow_y_scroll()
            .occlude()
            .children(children)
    }
}

fn dropdown_button(
    id: &'static str,
    current: SharedString,
    open: bool,
    theme: &Theme,
) -> Stateful<Div> {
    outline_button(id, theme)
        .debug_selector(move || id.into())
        .aria_label(current.clone())
        .aria_expanded(open)
        .justify_between()
        .w(DROPDOWN_WIDTH)
        .when(open, |button| button.border_color(theme.border_focused))
        .child(div().min_w_0().flex_1().truncate_text().child(current))
        .child(icon(
            "chevron-down",
            IconSize::XSmall.rems(),
            theme.text_muted,
        ))
}

pub(super) fn keycap(key: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    KeyBinding::new(key).render(theme)
}

/// The provider's display name, falling back to its id.
pub(super) fn provider_name(id: &str) -> String {
    micro_auth::provider_entry(id)
        .map(|entry| entry.name.clone())
        .unwrap_or_else(|| id.to_string())
}

/// The second line of a provider row: how it is signed in and for how long.
pub(super) fn provider_detail(status: &ProviderStatus, now_ms: i64) -> String {
    let method = match status.method {
        AuthMethod::OAuth => "Account",
        AuthMethod::ApiKey => "API key",
    };
    match &status.source {
        CredentialSource::Missing => match status.method {
            AuthMethod::OAuth => "Not signed in · sign in with your account".to_string(),
            AuthMethod::ApiKey => "Not signed in · uses an API key".to_string(),
        },
        CredentialSource::Environment { variable } => format!("API key from ${variable}"),
        CredentialSource::Federation => "Workload identity federation".to_string(),
        CredentialSource::Stored => match status.expires {
            _ if status.needs_refresh => format!("{method} · refreshes on next use"),
            Some(expires) => format!("{method} · {}", expiry_label(expires, now_ms)),
            None => method.to_string(),
        },
    }
}

/// How long until a token expires, in its largest whole unit.
pub(super) fn expiry_label(expires_ms: i64, now_ms: i64) -> String {
    let minutes = (expires_ms - now_ms) / 60_000;
    match minutes {
        ..=0 => "expired".to_string(),
        1..60 => format!("expires in {minutes}m"),
        60..1440 => format!("expires in {}h", minutes / 60),
        _ => format!("expires in {}d", minutes / 1440),
    }
}

pub(super) fn budget_label(dollars: f64) -> String {
    if dollars <= 0. {
        "No limit".to_string()
    } else {
        format!("${dollars:.0}")
    }
}

/// The value one step from `value` in `direction` (±1), snapped to the step
/// grid so repeated presses never accumulate float error, and clamped.
pub(super) fn step_value(value: f32, step: f32, range: (f32, f32), direction: f32) -> f32 {
    let next = ((value + step * direction) / step).round() * step;
    next.clamp(range.0, range.1)
}

/// The providers with a credential, or `None` before the list is read.
pub(super) fn signed_in(providers: &Load<Vec<ProviderStatus>>) -> Option<BTreeSet<String>> {
    match providers {
        Load::Ready(statuses) => Some(
            statuses
                .iter()
                .filter(|status| status.is_authenticated())
                .map(|status| status.provider.clone())
                .collect(),
        ),
        _ => None,
    }
}

/// A titled table of names with their tokens and cost, under a header row.
pub(super) fn usage_table(
    subject: &'static str,
    rows: Vec<(SharedString, SharedString, Totals)>,
    theme: &Theme,
) -> AnyElement {
    let header = usage_columns(theme)
        .py(theme.spacing(DynamicSpacing::Base08))
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text_placeholder)
        .child(div().flex_1().min_w_0().child(subject))
        .child(
            div()
                .flex_none()
                .w(USAGE_TOKENS_COLUMN_WIDTH)
                .text_right()
                .child("Tokens"),
        )
        .child(
            div()
                .flex_none()
                .w(USAGE_COST_COLUMN_WIDTH)
                .text_right()
                .child("Cost"),
        )
        .into_any_element();
    let separator = theme.hairline();
    let rows = rows.into_iter().map(|(name, detail, totals)| {
        usage_columns(theme)
            .py(theme.spacing(DynamicSpacing::Base08))
            .border_t_1()
            .border_color(separator)
            .text_size(LabelSize::Small.rems())
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(div().truncate_text().text_color(theme.text).child(name))
                    .when(!detail.is_empty(), |cell| {
                        cell.child(div().flex_none().text_color(theme.text_muted).child(detail))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .w(USAGE_TOKENS_COLUMN_WIDTH)
                    .text_right()
                    .font_family(theme::FONT_FAMILY)
                    .text_color(theme.text_muted)
                    .child(usage::format_tokens(totals.tokens())),
            )
            .child(
                div()
                    .flex_none()
                    .w(USAGE_COST_COLUMN_WIDTH)
                    .text_right()
                    .font_family(theme::FONT_FAMILY)
                    .text_color(theme.text)
                    .child(usage::format_cost(totals.cost)),
            )
            .into_any_element()
    });
    card(theme).child(header).children(rows).into_any_element()
}

/// A table row's frame: a flexible name column, then fixed figure columns.
pub(super) fn usage_columns(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base16))
        .px(theme.spacing(DynamicSpacing::Base16))
}

/// The color of a problem with a setting.
pub(super) fn error_color(theme: &Theme) -> Hsla {
    theme.error_foreground()
}

/// A form field's label over its description, or over what is wrong with
/// the field when something is.
pub(super) fn field_label(
    label: &'static str,
    description: impl Into<SharedString>,
    error: Option<&'static str>,
    theme: &Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(theme.spacing(DynamicSpacing::Base02))
        .child(
            div()
                .text_size(LabelSize::Default.rems())
                .text_color(theme.text)
                .child(label),
        )
        .child(match error {
            Some(error) => div()
                .text_size(LabelSize::Small.rems())
                .text_color(error_color(theme))
                .child(error),
            None => div()
                .text_size(LabelSize::Small.rems())
                .text_color(theme.text_muted)
                .child(description.into()),
        })
}

/// A form field's label and description; the caller adds the control.
pub(super) fn form_row(
    label: &'static str,
    description: impl Into<SharedString>,
    error: Option<&'static str>,
    theme: &Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(theme.spacing(DynamicSpacing::Base16))
        .px(theme.spacing(DynamicSpacing::Base16))
        .py(theme.spacing(DynamicSpacing::Base12))
        .child(field_label(label, description, error, theme))
}

pub(super) fn text_field(
    input: &Entity<TextInput>,
    window: &Window,
    theme: &Theme,
    cx: &App,
) -> impl IntoElement {
    let focus = input.focus_handle(cx);
    field_frame(focus.is_focused(window), theme)
        .flex_none()
        .w(TEXT_FIELD_WIDTH)
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus, cx);
        })
        .child(div().flex_1().min_w_0().child(input.clone()))
}

pub(super) fn version_label(version: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .px(theme.spacing(DynamicSpacing::Base06))
        .py(theme.spacing(DynamicSpacing::Base02))
        .rounded(RADIUS_SM)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.badge_fill())
        .text_size(LabelSize::Small.rems())
        .font_family(theme::FONT_FAMILY)
        .text_color(theme.text_muted)
        .child(version.into())
}

pub(super) fn loading_card(message: &'static str, theme: &Theme) -> AnyElement {
    card(theme)
        .flex_row()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .p(theme.spacing(DynamicSpacing::Base16))
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text_muted)
        .child(spinner(
            message,
            IconSize::Small.px(theme),
            theme.text_muted,
        ))
        .child(message)
        .into_any_element()
}

/// A card reporting something that went wrong.
pub(super) fn notice_card(title: &'static str, message: String, theme: &Theme) -> Div {
    let red = theme.error_foreground();
    card(theme)
        .flex_row()
        .gap(theme.spacing(DynamicSpacing::Base12))
        .p(theme.spacing(DynamicSpacing::Base16))
        .bg(theme.error_surface())
        .child(
            icon("circle-alert", IconSize::Small.rems(), red)
                .mt(theme.spacing(DynamicSpacing::Base02)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(theme.spacing(DynamicSpacing::Base02))
                .child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(SharedString::from(message)),
                ),
        )
}

/// A file's location with a button that shows it in Finder.
pub(super) fn file_row(
    label: &'static str,
    id: &'static str,
    path: Option<PathBuf>,
    theme: &Theme,
) -> impl IntoElement {
    let shown = path
        .as_deref()
        .map(shorten_home)
        .unwrap_or_else(|| "Unknown location".to_string());
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(theme.spacing(DynamicSpacing::Base16))
        .px(theme.spacing(DynamicSpacing::Base16))
        .py(theme.spacing(DynamicSpacing::Base12))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(label),
                )
                .child(
                    div()
                        .truncate_text()
                        .text_size(LabelSize::Small.rems())
                        .font_family(theme::FONT_FAMILY)
                        .text_color(theme.text_placeholder)
                        .child(SharedString::from(shown)),
                ),
        )
        .children(path.map(|path| {
            button(id, Some("folder"), "Reveal", theme)
                .on_click(move |_: &ClickEvent, _, cx| cx.reveal_path(&path))
        }))
}
