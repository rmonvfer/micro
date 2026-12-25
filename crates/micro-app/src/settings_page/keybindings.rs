use super::*;
use crate::keymap::{KeymapStore, ShortcutBinding};

/// One shortcut on the Keyboard page: its keys and what it does.
pub(super) struct Shortcut {
    pub(super) keys: &'static [&'static str],
    pub(super) action: &'static str,
}

pub(super) const SHORTCUT_GROUPS: [(&str, &[Shortcut]); 6] = [
    (
        "Threads",
        &[
            Shortcut {
                keys: &["⌘", "N"],
                action: "New thread",
            },
            Shortcut {
                keys: &["⇧", "⌘", "N"],
                action: "New thread in worktree",
            },
            Shortcut {
                keys: &["⌘", "}"],
                action: "Next thread",
            },
            Shortcut {
                keys: &["⌘", "{"],
                action: "Previous thread",
            },
            Shortcut {
                keys: &["⇧", "⌘", "O"],
                action: "Browse earlier sessions",
            },
        ],
    ),
    (
        "Window",
        &[
            Shortcut {
                keys: &["⌘", "O"],
                action: "Add project",
            },
            Shortcut {
                keys: &["⇧", "⌘", "P"],
                action: "Command palette",
            },
            Shortcut {
                keys: &["⌥", "⌘", "F"],
                action: "Toggle focus mode",
            },
            Shortcut {
                keys: &["⇧", "⌘", r"\"],
                action: "Toggle conversation split",
            },
            Shortcut {
                keys: &["⌘", "B"],
                action: "Toggle sidebar",
            },
            Shortcut {
                keys: &["⇧", "⌘", "F"],
                action: "Filter threads",
            },
            Shortcut {
                keys: &["⇧", "⌘", "D"],
                action: "Toggle diff",
            },
            Shortcut {
                keys: &["⇧", "⌘", "B"],
                action: "Toggle thread details",
            },
            Shortcut {
                keys: &["⌘", "J"],
                action: "Toggle terminal",
            },
            Shortcut {
                keys: &["⌘", ","],
                action: "Settings",
            },
        ],
    ),
    (
        "Composer",
        &[
            Shortcut {
                keys: &["Enter"],
                action: "Send message",
            },
            Shortcut {
                keys: &["⇧", "Enter"],
                action: "New line",
            },
            Shortcut {
                keys: &["Esc"],
                action: "Stop the agent",
            },
            Shortcut {
                keys: &["⇧", "⌘", "M"],
                action: "Choose model",
            },
            Shortcut {
                keys: &["⇧", "⌘", "E"],
                action: "Choose effort",
            },
        ],
    ),
    (
        "Model picker",
        &[
            Shortcut {
                keys: &["⌘", "1–9"],
                action: "Choose model by position",
            },
            Shortcut {
                keys: &["↑"],
                action: "Move model highlight",
            },
            Shortcut {
                keys: &["Enter"],
                action: "Choose highlighted model",
            },
            Shortcut {
                keys: &["⇧", "⌘", "↑"],
                action: "Previous provider",
            },
            Shortcut {
                keys: &["⇧", "⌘", "↓"],
                action: "Next provider",
            },
            Shortcut {
                keys: &["←"],
                action: "Focus providers from empty search",
            },
            Shortcut {
                keys: &["→"],
                action: "Focus search from providers",
            },
            Shortcut {
                keys: &["→"],
                action: "Choose highlighted model and focus effort",
            },
            Shortcut {
                keys: &["←"],
                action: "Return to model search from effort",
            },
            Shortcut {
                keys: &["Esc"],
                action: "Close model picker",
            },
        ],
    ),
    (
        "Side panel",
        &[
            Shortcut {
                keys: &["⌥", "⌘", "B"],
                action: "Toggle right panel",
            },
            Shortcut {
                keys: &["⌥", "⌘", "E"],
                action: "Maximize or restore right panel",
            },
            Shortcut {
                keys: &["⌃", "Tab"],
                action: "Next panel tab",
            },
            Shortcut {
                keys: &["⌃", "⇧", "Tab"],
                action: "Previous panel tab",
            },
            Shortcut {
                keys: &["⌘", "T"],
                action: "Add panel tab",
            },
            Shortcut {
                keys: &["⌘", "W"],
                action: "Close panel tab",
            },
        ],
    ),
    (
        "Terminal",
        &[
            Shortcut {
                keys: &["⌘", "D"],
                action: "Split right",
            },
            Shortcut {
                keys: &["⇧", "⌘", "D"],
                action: "Split down",
            },
            Shortcut {
                keys: &["⌘", "W"],
                action: "Close pane",
            },
            Shortcut {
                keys: &["⇧", "⌘", "Enter"],
                action: "Toggle pane zoom",
            },
            Shortcut {
                keys: &["⌘", "F"],
                action: "Find in terminal",
            },
            Shortcut {
                keys: &["⌘", "↑"],
                action: "Previous shell prompt",
            },
            Shortcut {
                keys: &["⌘", "↓"],
                action: "Next shell prompt",
            },
        ],
    ),
];

pub(super) struct ShortcutEditor {
    command: &'static str,
    index: Option<usize>,
    keys: Entity<TextInput>,
    when: Entity<TextInput>,
    record_focus: FocusHandle,
    _subscriptions: Vec<gpui::Subscription>,
}

impl SettingsPage {
    fn edit_shortcut(
        &mut self,
        command: &'static str,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let binding = index.and_then(|index| KeymapStore::active(cx, command).get(index).cloned());
        let keys = cx.new(|cx| {
            let mut input = TextInput::new("e.g. cmd-shift-k", cx);
            if let Some(binding) = &binding {
                input.set_text(binding.keys.clone(), cx);
            }
            input
        });
        let when = cx.new(|cx| {
            let mut input = TextInput::new("When expression", cx);
            let expression = binding
                .as_ref()
                .and_then(|binding| binding.when.clone())
                .or_else(|| {
                    index
                        .is_none()
                        .then(|| {
                            KeymapStore::defaults(command, cx.platform_info().os)
                                .into_iter()
                                .next()?
                                .when
                        })
                        .flatten()
                });
            if let Some(expression) = expression {
                input.set_text(expression, cx);
            }
            input
        });
        let record_focus = cx.focus_handle();
        let recorder_focus = record_focus.clone();
        let keys_input = keys.clone();
        let intercept = cx.intercept_keystrokes(move |event, window, cx| {
            if !recorder_focus.is_focused(window) {
                return;
            }
            if event.keystroke.key != "escape"
                || event.keystroke.modifiers != gpui::Modifiers::default()
            {
                keys_input.update(cx, |input, cx| {
                    input.set_text(event.keystroke.unparse(cx.platform_info().os), cx)
                });
            }
            window.focus(&keys_input.focus_handle(cx), cx);
            cx.stop_propagation();
        });
        let subscriptions = vec![
            intercept,
            cx.observe(&keys, |_, _, cx| cx.notify()),
            cx.observe(&when, |_, _, cx| cx.notify()),
        ];
        window.focus(&keys.focus_handle(cx), cx);
        self.keybinding_editor = Some(ShortcutEditor {
            command,
            index,
            keys,
            when,
            record_focus,
            _subscriptions: subscriptions,
        });
        self.keybinding_error = None;
        cx.notify();
    }

    fn apply_shortcuts(
        &mut self,
        command: &'static str,
        bindings: Option<Vec<ShortcutBinding>>,
        cx: &mut Context<Self>,
    ) {
        match KeymapStore::save(cx, command, bindings) {
            Ok(()) => {
                self.keybinding_editor = None;
                self.keybinding_error = None;
            }
            Err(error) => self.keybinding_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    fn save_shortcut(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.keybinding_editor else {
            return;
        };
        let (command, index, binding) = (editor.command, editor.index, editor.value(cx));
        let mut active = KeymapStore::active(cx, command);
        if let Some(index) = index {
            let Some(previous) = active.get_mut(index) else {
                return;
            };
            *previous = binding;
        } else if !active.contains(&binding) {
            active.push(binding);
        }
        self.apply_shortcuts(command, Some(active), cx);
    }
}

impl ShortcutEditor {
    fn value(&self, cx: &App) -> ShortcutBinding {
        let keys = self.keys.read(cx).text().trim().to_owned();
        let when = self.when.read(cx).text().trim();
        ShortcutBinding {
            keys,
            when: (!when.is_empty()).then(|| when.to_owned()),
        }
    }

    fn render(&self, theme: &Theme, window: &Window, cx: &mut Context<SettingsPage>) -> AnyElement {
        let validation = KeymapStore::conflicts(cx, self.command, &self.value(cx));
        let can_save = validation.is_ok();
        let conflicts = validation
            .as_ref()
            .is_ok_and(|commands| !commands.is_empty());
        let notice = match validation {
            Ok(commands) if !commands.is_empty() => {
                let labels = commands
                    .iter()
                    .map(|command| {
                        SHORTCUT_GROUPS
                            .iter()
                            .flat_map(|(_, shortcuts)| shortcuts.iter())
                            .find(|shortcut| shortcut.command() == Some(command.as_str()))
                            .map_or_else(
                                || command.rsplit("::").next().unwrap_or(command),
                                |shortcut| shortcut.action,
                            )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(format!("This shortcut overlaps with {labels}."))
            }
            Err(error) if !self.keys.read(cx).text().trim().is_empty() => {
                Some(format!("{error:#}"))
            }
            _ => None,
        };
        let focus = self.record_focus.clone();
        let recording = focus.is_focused(window);
        div().flex().flex_col().gap(theme.spacing(DynamicSpacing::Base08)).p(theme.spacing(DynamicSpacing::Base12)).rounded(RADIUS_LG).border_1().border_color(theme.hairline()).bg(theme.surface)
            .child(div().text_size(LabelSize::Default.rems()).text_color(theme.text).child("Shortcut"))
            .child(
                div().flex().gap(theme.spacing(DynamicSpacing::Base06)).items_center()
                    .child(field_frame(self.keys.focus_handle(cx).is_focused(window), theme)
                        .flex_1().min_w_0().child(self.keys.clone()))
                    .child(button("record-shortcut", None, if recording { "Press a key" } else { "Record" }, theme)
                        .when(recording, |b| b.border_color(theme.text_accent).bg(theme.control_active()))
                        .track_focus(&self.record_focus)
                        .on_click(move |_: &ClickEvent, window, cx| window.focus(&focus, cx))),
            )
            .child(div().text_size(LabelSize::Default.rems()).text_color(theme.text).child("When"))
            .child(field_frame(self.when.focus_handle(cx).is_focused(window), theme).child(self.when.clone()))
            .child(div().text_size(LabelSize::Small.rems()).text_color(theme.text_muted)
                .child("Use contexts such as Workspace, Chat, Composer, or Terminal. Combine them with &&, ||, or !."))
            .children(notice.map(|message| div().text_size(LabelSize::Small.rems()).text_color(theme.error_foreground()).child(message)))
            .child(
                div().flex().gap(theme.spacing(DynamicSpacing::Base06)).justify_end()
                    .child(button("cancel-shortcut", None, "Cancel", theme).on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                        page.keybinding_editor = None;
                        cx.notify();
                    })))
                    .child(button("save-shortcut", None, if conflicts { "Save anyway" } else { "Save" }, theme)
                        .when(!can_save, |button| button.opacity(0.45))
                        .when(can_save, |button| button.on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.save_shortcut(cx))))),
            )
            .into_any_element()
    }
}

pub(super) struct KeybindingsSettings;

impl KeybindingsSettings {
    pub(super) fn render(
        page: &SettingsPage,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let query = page.keybinding_search.read(cx).text().trim().to_lowercase();
        let focus = page.keybinding_search.focus_handle(cx);
        let search = div()
            .id("keybindings-search")
            .anchor_scroll(page.search_anchor_for("Keyboard shortcuts"))
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base16))
            .py(theme.spacing(DynamicSpacing::Base12))
            .child(icon("search", IconSize::Medium.rems(), theme.text_muted))
            .child(
                field_frame(focus.is_focused(window), theme)
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.focus(&focus, cx)
                    })
                    .child(page.keybinding_search.clone()),
            );
        let mut top = vec![
            search.into_any_element(),
            SettingsRow::render(
                "Keybindings file",
                "Custom shortcuts for this device.",
                theme,
            )
            .child(
                div()
                    .flex()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .child(
                        button("reload-keybindings", None, "Reload", theme).on_click(cx.listener(
                            |page, _: &ClickEvent, _, cx| {
                                page.keybinding_error = KeymapStore::reload(cx)
                                    .err()
                                    .map(|error| format!("{error:#}"));
                                page.keybinding_editor = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("open-keybindings", None, "Open JSON", theme).on_click(cx.listener(
                            |page, _: &ClickEvent, _, cx| {
                                page.keybinding_error = KeymapStore::open(cx)
                                    .err()
                                    .map(|error| format!("{error:#}"));
                                cx.notify();
                            },
                        )),
                    ),
            )
            .into_any_element(),
        ];
        if let Some(error) = page
            .keybinding_error
            .as_deref()
            .or_else(|| KeymapStore::error(cx))
        {
            top.push(
                div()
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .py(theme.spacing(DynamicSpacing::Base08))
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.error_foreground())
                    .child(error.to_owned())
                    .into_any_element(),
            );
        }
        if let Some(notice) = KeymapStore::notice(cx) {
            top.push(
                div()
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .py(theme.spacing(DynamicSpacing::Base08))
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.warning())
                    .child(notice)
                    .into_any_element(),
            );
        }
        let mut sections =
            vec![SettingsSection::render("Keybindings", top, theme).into_any_element()];
        for (title, shortcuts) in SHORTCUT_GROUPS {
            let rows: Vec<_> = shortcuts
                .iter()
                .filter_map(|shortcut| {
                    let intent = SettingsStore::get(cx).send_shortcut;
                    let keys = shortcut.display_keys(intent);
                    if let Some(command) = shortcut.command_for(intent) {
                        let bindings = KeymapStore::active(cx, command);
                        let search_keys = bindings
                            .iter()
                            .map(|binding| binding.keys.as_str())
                            .collect::<Vec<_>>();
                        if !query.is_empty()
                            && !shortcut.matches(title, &search_keys, &query)
                            && !shortcut.matches(title, keys, &query)
                        {
                            return None;
                        }
                        return Some(Self::editable_row(
                            page, shortcut, command, bindings, theme, window, cx,
                        ));
                    }
                    let alternate: Option<&[&str]> = match shortcut.action {
                        "Move model highlight" => Some(&["↓"]),
                        "Focus providers from empty search" => Some(&["⇧", "Tab"]),
                        "Focus search from providers" | "Return to model search from effort" => {
                            Some(&["Tab"])
                        }
                        _ => None,
                    };
                    if !query.is_empty()
                        && !shortcut.matches(title, keys, &query)
                        && !alternate.is_some_and(|keys| shortcut.matches(title, keys, &query))
                    {
                        return None;
                    }
                    let row = SettingsRow::render(shortcut.action, "", theme)
                        .id(shortcut.action)
                        .anchor_scroll(page.search_anchor_for(shortcut.action))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(theme.spacing(DynamicSpacing::Base03))
                                .children(keys.iter().map(|key| keycap(*key, theme)))
                                .when_some(alternate, |keys, alternate| {
                                    keys.child(
                                        div()
                                            .px(theme.spacing(DynamicSpacing::Base04))
                                            .text_size(LabelSize::Small.rems())
                                            .text_color(theme.text_muted)
                                            .child("/"),
                                    )
                                    .children(alternate.iter().map(|key| keycap(*key, theme)))
                                }),
                        );
                    Some(row.into_any_element())
                })
                .collect();
            if !rows.is_empty() {
                sections.push(SettingsSection::render(title, rows, theme).into_any_element());
            }
        }
        if sections.len() == 1 {
            sections.push(
                div()
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.text_muted)
                    .child("No keybindings match your search.")
                    .into_any_element(),
            );
        }
        sections
    }
    fn editable_row(
        page: &SettingsPage,
        shortcut: &Shortcut,
        command: &'static str,
        bindings: Vec<ShortcutBinding>,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> AnyElement {
        let customized = KeymapStore::customized(cx, command);
        let os = cx.platform_info().os;
        let empty = bindings.is_empty();
        let mut row = div()
            .id(shortcut.action)
            .anchor_scroll(page.search_anchor_for(shortcut.action))
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base16))
            .py(theme.spacing(DynamicSpacing::Base08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(LabelSize::Default.rems())
                            .child(shortcut.action),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .child(
                                button("add-binding", None, "Add", theme).on_click(cx.listener(
                                    move |page, _: &ClickEvent, window, cx| {
                                        page.edit_shortcut(command, None, window, cx);
                                    },
                                )),
                            )
                            .when(!empty, |actions| {
                                actions.child(
                                    button("unassign-command", None, "Unassign", theme).on_click(
                                        cx.listener(move |page, _: &ClickEvent, _, cx| {
                                            page.apply_shortcuts(command, Some(Vec::new()), cx);
                                        }),
                                    ),
                                )
                            })
                            .when(customized, |actions| {
                                actions.child(
                                    button("reset-binding", None, "Reset", theme).on_click(
                                        cx.listener(move |page, _: &ClickEvent, _, cx| {
                                            page.apply_shortcuts(command, None, cx);
                                        }),
                                    ),
                                )
                            }),
                    ),
            );
        if empty {
            row = row.child(
                div()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child("Unassigned"),
            );
        }
        for (index, binding) in bindings.into_iter().enumerate() {
            row = row.child(
                div()
                    .id(index)
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .children(binding.keys.split_whitespace().map(|key| {
                                let label = gpui::Keystroke::parse_with_os(key, os).map_or_else(
                                    |_| key.to_owned(),
                                    |key| key.display(os).to_string(),
                                );
                                KeyBinding::render_labels([label], theme)
                            }))
                            .children(binding.when.map(|expression| {
                                div()
                                    .text_size(LabelSize::Small.rems())
                                    .text_color(theme.text_muted)
                                    .child(expression)
                            })),
                    )
                    .child(
                        button("edit-binding", None, "Edit", theme).on_click(cx.listener(
                            move |page, _: &ClickEvent, window, cx| {
                                page.edit_shortcut(command, Some(index), window, cx);
                            },
                        )),
                    )
                    .child(
                        button("remove-binding", None, "Remove", theme).on_click(cx.listener(
                            move |page, _: &ClickEvent, _, cx| {
                                let mut active = KeymapStore::active(cx, command);
                                if index < active.len() {
                                    active.remove(index);
                                    page.apply_shortcuts(command, Some(active), cx);
                                }
                            },
                        )),
                    ),
            );
        }
        if let Some(editor) = page
            .keybinding_editor
            .as_ref()
            .filter(|editor| editor.command == command)
        {
            row = row.child(editor.render(theme, window, cx));
        }
        row.into_any_element()
    }
}

impl Shortcut {
    fn command(&self) -> Option<&'static str> {
        self.command_for(SendShortcut::Enter)
    }

    fn command_for(&self, send: SendShortcut) -> Option<&'static str> {
        Some(match self.action {
            "New thread" => "workspace::NewThread",
            "New thread in worktree" => "workspace::NewWorktreeThread",
            "Next thread" => "workspace::NextThread",
            "Previous thread" => "workspace::PreviousThread",
            "Browse earlier sessions" => "workspace::OpenEarlierSession",
            "Add project" => "workspace::AddProject",
            "Command palette" => "workspace::OpenPalette",
            "Toggle conversation split" => "workspace::ToggleConversationSplit",
            "Toggle focus mode" => "workspace::ToggleFocusMode",
            "Toggle sidebar" => "workspace::ToggleSidebar",
            "Filter threads" => "workspace::FocusSidebarFilter",
            "Toggle diff" => "workspace::ToggleDiff",
            "Toggle thread details" => "workspace::ToggleThreadDetails",
            "Toggle terminal" => "workspace::ToggleTerminal",
            "Settings" => "workspace::OpenSettings",
            "Send message" if send == SendShortcut::ModEnter => "composer::ModifiedSubmit",
            "Send message" => "composer::Submit",
            "New line" => "composer::Newline",
            "Stop the agent" => "composer::Cancel",
            "Choose model" => "chat::ToggleModelPicker",
            "Choose effort" => "chat::ChooseEffort",
            "Toggle right panel" => "workspace::ToggleRightPanel",
            "Maximize or restore right panel" => "workspace::ToggleRightPanelMaximized",
            "Next panel tab" => "surface_panel::NextSurface",
            "Previous panel tab" => "surface_panel::PreviousSurface",
            "Add panel tab" => "surface_panel::AddSurface",
            "Close panel tab" => "surface_panel::CloseSurface",
            "Split right" => "panes::SplitRight",
            "Split down" => "panes::SplitDown",
            "Close pane" => "panes::ClosePane",
            "Toggle pane zoom" => "panes::ToggleZoom",
            "Find in terminal" => "terminal::Find",
            "Previous shell prompt" => "terminal::PreviousPrompt",
            "Next shell prompt" => "terminal::NextPrompt",
            _ => return None,
        })
    }

    fn display_keys(&self, shortcut: SendShortcut) -> &'static [&'static str] {
        if self.action == "Send message" && shortcut == SendShortcut::ModEnter {
            &[MODIFIER, "Enter"]
        } else if self.action == "New line" && shortcut == SendShortcut::ModEnter {
            &["Enter"]
        } else {
            self.keys
        }
    }

    fn matches(&self, group: &str, keys: &[&str], query: &str) -> bool {
        let mut text = format!("{group} {} {}", self.action, keys.join(""));
        for key in keys {
            text.push(' ');
            text.push_str(match *key {
                "⌘" => "cmd command meta",
                "⌥" => "alt option",
                "⇧" => "shift",
                "⌃" => "ctrl control",
                "↑" => "up arrow",
                "↓" => "down arrow",
                "←" => "left arrow",
                "→" => "right arrow",
                "1–9" => "1 2 3 4 5 6 7 8 9",
                other => other,
            });
        }
        let text = text.to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editable_rows_point_to_registered_actions() {
        for (_, shortcuts) in SHORTCUT_GROUPS {
            for shortcut in shortcuts {
                for send in [
                    SendShortcut::Enter,
                    SendShortcut::ModEnterMultiline,
                    SendShortcut::ModEnter,
                ] {
                    if let Some(command) = shortcut.command_for(send) {
                        assert!(
                            !KeymapStore::defaults(command, gpui::OperatingSystem::Mac).is_empty(),
                            "{command}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn shortcuts_match_modifier_names_and_command_words() {
        let shortcut = Shortcut {
            keys: &["⇧", "⌘", "B"],
            action: "Toggle thread details",
        };
        assert!(shortcut.matches("Window", shortcut.keys, "cmd shift details"));
        assert!(!shortcut.matches("Window", shortcut.keys, "ctrl details"));
    }
}
