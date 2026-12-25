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
    ) -> AnyElement {
        let trigger = dropdown_button(id, current, self.open_dropdown == Some(id), theme);
        self.choice_dropdown(id, trigger, items, false, theme, cx, change)
    }

    /// Grouped choices toggle independently. Ungrouped actions dismiss the menu.
    pub(super) fn checklist(
        &self,
        id: &'static str,
        current: SharedString,
        items: Vec<DropdownItem>,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(usize, &mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let trigger = dropdown_button(id, current, self.open_dropdown == Some(id), theme);
        self.choice_dropdown(id, trigger, items, true, theme, cx, change)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn choice_dropdown(
        &self,
        id: &'static str,
        trigger: Stateful<Div>,
        items: Vec<DropdownItem>,
        checklist: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(usize, &mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let trigger = trigger
            .role(gpui::Role::ComboBox)
            .on_click(cx.listener(move |page, _, window, cx| {
                page.open_choice_menu(id, window, cx);
            }))
            .on_key_down(
                cx.listener(move |page, event: &gpui::KeyDownEvent, window, cx| {
                    if !event.keystroke.modifiers.modified()
                        && matches!(event.keystroke.key.as_str(), "up" | "down")
                    {
                        page.open_choice_menu(id, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            );
        let menu = self
            .choice_menu
            .as_ref()
            .filter(|_| self.open_dropdown == Some(id))
            .map(|dropdown| {
                let change = Rc::new(change);
                let owner = cx.weak_entity();
                let mut entries = Vec::new();
                let mut group = None;
                for (index, item) in items.into_iter().enumerate() {
                    if item.group != group {
                        if index > 0 {
                            entries.push(MenuItem::Separator);
                        }
                        if let Some(title) = &item.group {
                            entries.push(MenuItem::Header(title.clone()));
                        }
                        group = item.group;
                    }
                    let owner = owner.clone();
                    let change = change.clone();
                    let entry = MenuEntry::new(item.label)
                        .debug_selector(format!("{id}-{index}"))
                        .on_click(move |_, cx| {
                            let _ = owner.update(cx, |page, cx| {
                                change(index, page, cx);
                                cx.notify();
                            });
                        });
                    let entry = if checklist {
                        if group.is_some() {
                            entry.toggled(item.selected).keep_open()
                        } else {
                            entry
                        }
                    } else {
                        entry.toggled(item.selected)
                    };
                    entries.push(MenuItem::Entry(entry));
                }
                dropdown.menu.update(cx, |menu, _| menu.set_items(entries));
                dropdown.menu.clone().into_any_element()
            });
        self.dropdown_popover(trigger, menu, theme, cx)
    }

    fn open_choice_menu(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_dropdown == Some(id) {
            return;
        }
        let trigger_focus = window
            .focused(cx)
            .unwrap_or_else(|| self.focus_handle.clone());
        let owner = cx.weak_entity();
        let menu = cx.new(|cx| {
            ContextMenu::new(cx)
                .size(DROPDOWN_WIDTH + rems(3.75), DROPDOWN_MENU_MAX_HEIGHT)
                .on_dismiss(move |window, cx| {
                    let _ = owner.update(cx, |page, cx| {
                        if page.open_dropdown == Some(id) {
                            page.close_dropdown(window, cx);
                        }
                    });
                })
        });
        window.focus(&menu.focus_handle(cx), cx);
        self.open_dropdown = Some(id);
        self.choice_menu = Some(SettingsDropdown {
            menu,
            trigger_focus,
        });
        cx.notify();
    }

    pub(super) fn close_dropdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_dropdown.take().is_none() {
            return;
        }
        let focus = self.choice_menu.take().map_or_else(
            || self.focus_handle.clone(),
            |dropdown| dropdown.trigger_focus,
        );
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn dropdown_popover(
        &self,
        trigger: Stateful<Div>,
        menu: Option<AnyElement>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .flex_none()
            .child(trigger)
            .when_some(menu, |container, menu| {
                container.child(self.dropdown_backdrop(cx)).child(
                    div()
                        .absolute()
                        .right_0()
                        .top(ButtonSize::Medium.rems() + theme.spacing(DynamicSpacing::Base04))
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
            })
            .into_any_element()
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
                                } else if page.choice_menu.is_some() {
                                    page.close_dropdown(window, cx);
                                } else {
                                    page.open_dropdown = None;
                                    cx.notify();
                                }
                            }),
                        ),
                ),
        )
        .with_priority(crate::components::MODAL_MENU_BACKDROP)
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
