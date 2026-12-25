//! Extension UI request handling (`ask_question` and extension drawing cleanup).

use super::*;
use crate::theme::Theme;

impl App {
    /// Take back everything one extension drew.
    fn drop_drawings_of(&mut self, extension: &str) {
        for key in Drawn::keys_of(&self.drawn.widgets, extension) {
            self.widgets.remove(&key);
            self.drawn.widgets.remove(&key);
            self.component_slots
                .retain(|_, slot| *slot != ComponentSlot::Widget(key.clone()));
        }
        for key in Drawn::keys_of(&self.drawn.status, extension) {
            self.extension_status.remove(&key);
            self.drawn.status.remove(&key);
        }
        if self.drawn.header.as_deref() == Some(extension) {
            self.header_override = None;
            self.drawn.header = None;
            self.component_slots
                .retain(|_, slot| *slot != ComponentSlot::Header);
            self.sync_header();
        }
        if self.drawn.footer.as_deref() == Some(extension) {
            self.footer_override = None;
            self.drawn.footer = None;
            self.component_slots
                .retain(|_, slot| *slot != ComponentSlot::Footer);
        }
        if self.drawn.editor.as_deref() == Some(extension) {
            self.editor_component = None;
            self.drawn.editor = None;
        }
    }

    /// Show a question an extension asked, in whatever suits it.
    pub fn ask_question(&mut self, request: crate::ui::UiRequest) {
        match request.method.as_str() {
            "send_user_message" => {
                let mut request = request;
                self.queue_line(request.title.clone());
                request.answer(serde_json::json!({ "queued": true }));
                return;
            }
            "set_thinking_level" => {
                let mut request = request;
                if let Some(level) = ThinkingLevel::named(&request.title) {
                    let level = micro_types::clamp_thinking_level(&self.thinking_levels, level);
                    self.queue_line(format!("/thinking {}", level.as_str()));
                }
                request.answer(serde_json::json!({}));
                return;
            }

            "custom_message" => {
                let mut request = request;
                self.transcript
                    .push_custom(request.title.clone(), request.options.clone());
                request.answer(serde_json::json!({ "shown": true }));
                return;
            }
            "notify" => {
                let mut request = request;
                self.notice(request.title.clone(), MessageKind::Info);
                request.answer(serde_json::json!({}));
                return;
            }
            "cache_warmed" => {
                let mut request = request;
                if self.settings.cache_miss_notices {
                    self.notice(request.title.clone(), MessageKind::Info);
                }
                request.answer(serde_json::json!({}));
                return;
            }

            "tool_call_rendered" => {
                let mut request = request;
                self.transcript.set_tool_call_render(
                    &request.title,
                    request.detail.clone().unwrap_or_default(),
                    request.options.clone(),
                );
                request.answer(serde_json::json!({}));
                return;
            }
            "tool_result_rendered" => {
                let mut request = request;
                self.transcript.set_tool_result_render(
                    &request.title,
                    request.detail.clone().unwrap_or_default(),
                    request.options.clone(),
                );
                request.answer(serde_json::json!({}));
                return;
            }

            "component_changed" => {
                let mut request = request;
                let handled = self
                    .transcript
                    .tool_component_changed(&request.title, request.options.clone());
                if !handled {
                    match self.component_slots.get(&request.title) {
                        Some(ComponentSlot::Header) => {
                            self.header_override = Some(request.options.clone());
                            self.sync_header();
                        }
                        Some(ComponentSlot::Footer) => {
                            self.footer_override = Some(request.options.clone());
                        }
                        Some(ComponentSlot::Widget(key)) => {
                            if let Some(widget) = self.widgets.get_mut(key) {
                                widget.lines = request.options.clone();
                            }
                        }
                        None => {}
                    }
                }
                request.answer(serde_json::json!({}));
                return;
            }

            "deactivate_extension" => {
                let mut request = request;
                self.drop_drawings_of(&request.title);
                self.retired_tools.extend(request.options.clone());
                request.answer(serde_json::json!({ "ok": true }));
                return;
            }

            "set_status" => {
                let mut request = request;
                match request.detail.clone() {
                    Some(text) if !text.trim().is_empty() => {
                        self.extension_status.insert(request.title.clone(), text);
                        Drawn::by(
                            &mut self.drawn.status,
                            &request.title,
                            request.extension.as_ref(),
                        );
                    }
                    _ => {
                        self.extension_status.remove(&request.title);
                        Drawn::by(&mut self.drawn.status, &request.title, None);
                    }
                }
                request.answer(serde_json::json!({ "ok": true }));
                return;
            }
            "select" | "sandbox_access" => {
                let items = request
                    .options
                    .iter()
                    .map(|option| {
                        micro_commands::PickerItem::new(
                            option.clone(),
                            String::new(),
                            option.clone(),
                        )
                    })
                    .collect();
                self.open_picker(
                    micro_commands::Picker::new(request.title.clone(), items).titled(),
                );
            }
            "confirm" => {
                let detail = request.detail.clone().unwrap_or_default();
                let items = vec![
                    micro_commands::PickerItem::new("Yes", detail.clone(), "yes"),
                    micro_commands::PickerItem::new("No", detail, "no"),
                ];
                self.open_picker(
                    micro_commands::Picker::new(request.title.clone(), items).titled(),
                );
            }

            "editor" => {
                let mut editor = Editor::new();
                if let Some(prefill) = request.detail.clone() {
                    editor.set_text(&prefill);
                }
                self.extension_editor = Some(ExtensionEditorOverlay {
                    title: request.title.clone(),
                    editor,
                });
            }

            "custom" => {
                let (lines, cursor) = strip_cursor_marker(request.options.clone());
                self.component_overlay = Some(ComponentOverlay {
                    component_id: request.title.clone(),
                    lines,
                    cursor,
                });
            }

            "custom_done" => {
                let mut request = request;
                self.component_overlay = None;
                if let Some(mut question) = self.question.take() {
                    let value: serde_json::Value = request
                        .detail
                        .as_deref()
                        .and_then(|raw| serde_json::from_str(raw).ok())
                        .unwrap_or(serde_json::Value::Null);
                    question.answer(serde_json::json!({ "value": value }));
                }
                request.answer(serde_json::json!({}));
                return;
            }

            "set_title" => {
                let mut request = request;
                self.title_change = Some(request.title.clone());
                request.answer(serde_json::json!({}));
                return;
            }
            "set_working_message" => {
                let mut request = request;
                self.working_message = request.detail.clone();
                request.answer(serde_json::json!({}));
                return;
            }
            "set_working_visible" => {
                let mut request = request;
                self.working_visible = request.title == "true";
                request.answer(serde_json::json!({}));
                return;
            }

            "set_working_indicator" => {
                let mut request = request;
                self.working_indicator = match request.title.as_str() {
                    "reset" => None,
                    _ => Some(WorkingIndicator {
                        frames: request.options.clone(),
                        interval_ms: request
                            .detail
                            .as_deref()
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(80),
                    }),
                };
                request.answer(serde_json::json!({}));
                return;
            }
            "set_hidden_thinking_label" => {
                let mut request = request;
                self.hidden_thinking_label = request.detail.clone();
                request.answer(serde_json::json!({}));
                return;
            }

            "set_widget" => {
                let mut request = request;
                match request.options.is_empty() {
                    true => {
                        self.widgets.remove(&request.title);
                        Drawn::by(&mut self.drawn.widgets, &request.title, None);
                    }
                    false => {
                        let placement = match request.detail.as_deref() {
                            Some("belowEditor") => WidgetPlacement::Below,
                            _ => WidgetPlacement::Above,
                        };
                        self.widgets.insert(
                            request.title.clone(),
                            Widget {
                                lines: request.options.clone(),
                                placement,
                            },
                        );
                        Drawn::by(
                            &mut self.drawn.widgets,
                            &request.title,
                            request.extension.as_ref(),
                        );
                    }
                }
                request.answer(serde_json::json!({}));
                return;
            }

            "set_header" => {
                let mut request = request;
                self.header_override =
                    (!request.options.is_empty()).then(|| request.options.clone());
                self.drawn.header = self
                    .header_override
                    .is_some()
                    .then(|| request.extension.clone())
                    .flatten();
                self.sync_header();
                request.answer(serde_json::json!({}));
                return;
            }
            "set_footer" => {
                let mut request = request;
                self.footer_override =
                    (!request.options.is_empty()).then(|| request.options.clone());
                self.drawn.footer = self
                    .footer_override
                    .is_some()
                    .then(|| request.extension.clone())
                    .flatten();
                request.answer(serde_json::json!({}));
                return;
            }

            "register_component_slot" => {
                let mut request = request;
                if let Some(slot) = component_slot_named(request.detail.as_deref()) {
                    self.component_slots.retain(|_, existing| *existing != slot);
                    self.component_slots.insert(request.title.clone(), slot);
                }
                request.answer(serde_json::json!({}));
                return;
            }
            "set_editor_text" => {
                let mut request = request;
                self.editor
                    .set_text(request.detail.as_deref().unwrap_or_default());
                request.answer(serde_json::json!({}));
                return;
            }

            "paste_to_editor" => {
                let mut request = request;
                self.editor
                    .paste(request.detail.as_deref().unwrap_or_default());
                request.answer(serde_json::json!({}));
                return;
            }

            "set_editor_component" => {
                let mut request = request;
                let (lines, cursor) = strip_cursor_marker(request.options.clone());
                self.editor_component = (!request.title.is_empty()).then(|| ComponentOverlay {
                    component_id: request.title.clone(),
                    lines,
                    cursor,
                });
                self.drawn.editor = self
                    .editor_component
                    .is_some()
                    .then(|| request.extension.clone())
                    .flatten();
                request.answer(serde_json::json!({}));
                return;
            }

            "set_theme" => {
                let mut request = request;
                let colors = request
                    .detail
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
                let resolved = match colors {
                    Some(colors) => {
                        let wrapped =
                            serde_json::json!({ "name": request.title, "colors": colors })
                                .to_string();
                        Theme::from_json(&wrapped)
                    }
                    None => Theme::named(&request.title)
                        .or_else(|| Theme::from_user_file(&request.title).ok())
                        .ok_or_else(|| format!("no theme named {}", request.title)),
                };
                match resolved {
                    Ok(theme) => {
                        self.set_theme(theme);
                        request.answer(serde_json::json!({ "ok": true }));
                    }
                    Err(error) => {
                        request.answer(serde_json::json!({ "ok": false, "error": error }))
                    }
                }
                return;
            }
            "set_tools_expanded" => {
                let mut request = request;
                self.transcript.set_all_expanded(request.title == "true");
                request.answer(serde_json::json!({}));
                return;
            }

            "abort" => {
                let mut request = request;
                let interrupted = matches!(self.interrupt(), Outcome::Interrupt);
                request.answer(serde_json::json!({ "interrupted": interrupted }));
                return;
            }

            "watch_terminal_input" => {
                let mut request = request;
                self.wants_terminal_input = true;
                request.answer(serde_json::json!({}));
                return;
            }
            "unwatch_terminal_input" => {
                let mut request = request;
                self.wants_terminal_input = false;
                request.answer(serde_json::json!({}));
                return;
            }

            "watch_autocomplete" => {
                let mut request = request;
                self.autocomplete_triggers = request
                    .options
                    .iter()
                    .filter_map(|trigger| trigger.chars().next())
                    .collect();
                request.answer(serde_json::json!({}));
                return;
            }

            _ => self.open_input(request.title.clone(), request.detail.clone()),
        }
        self.question = Some(request);
    }
}
