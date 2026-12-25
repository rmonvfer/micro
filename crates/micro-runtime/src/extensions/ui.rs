use super::*;

pub(super) async fn mcp_of(
    state: Option<&Arc<tokio::sync::RwLock<State>>>,
) -> Option<micro_mcp::Servers> {
    state?.read().await.mcp.clone()
}

/// Something an extension asked to have done.
#[allow(clippy::too_many_arguments)]
pub(super) async fn carry_out(
    action: &str,
    payload: &Value,
    extension: Option<&str>,
    broker: &Broker,
    asker: Option<&micro_commands::ui::UiAsker>,
    host: Option<&Arc<Host>>,
    state: Option<&Arc<tokio::sync::RwLock<State>>>,
    session: Option<&Arc<Mutex<micro_session::Session>>>,
) {
    if let Some(needs) = action_needs(action)
        && !broker.allows(extension, needs, action)
    {
        eprintln!("note: {}", broker.refusal(extension, needs));
        return;
    }

    match action {
        "send_user_message" => {
            let content = payload
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if content.trim().is_empty() {
                return;
            }
            match asker {
                Some(asker) => {
                    asker
                        .ask("send_user_message", content, None, Vec::new())
                        .await;
                }

                None => eprintln!("note: an extension tried to send a message with no session"),
            }
        }

        "send_message" => {
            let message = payload.get("message").cloned().unwrap_or(Value::Null);
            let custom_type = message
                .get("customType")
                .and_then(Value::as_str)
                .unwrap_or("message")
                .to_string();
            let content = message
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();

            let drawn = match host {
                Some(host) if host.draws(&custom_type) => Some(
                    host.render(&custom_type, &message, RENDER_WIDTH)
                        .await
                        .unwrap_or_else(|error| vec![format!("could not be drawn: {error}")]),
                ),
                _ => None,
            };
            let lines = drawn.unwrap_or_else(|| content.lines().map(str::to_string).collect());
            if lines.is_empty() {
                return;
            }
            if let Some(asker) = asker {
                asker.ask("custom_message", custom_type, None, lines).await;
            }
        }

        "append_entry" => {
            let Some(session) = session else { return };
            let custom_type = payload
                .get("customType")
                .and_then(Value::as_str)
                .unwrap_or("custom");
            let data = payload.get("data").cloned().unwrap_or(Value::Null);
            if let Err(error) = session.lock().await.append_custom(custom_type, data).await {
                eprintln!("note: an extension could not keep an entry: {error}");
            }
        }
        "set_label" => {
            let Some(session) = session else { return };
            let Some(entry_id) = payload.get("entryId").and_then(Value::as_str) else {
                return;
            };
            let label = payload
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Err(error) = session.lock().await.set_label(entry_id, label).await {
                eprintln!("note: an extension could not label an entry: {error}");
            }
        }
        "set_session_name" => {
            let Some(session) = session else { return };
            let Some(name) = payload.get("name").and_then(Value::as_str) else {
                return;
            };
            if let Err(error) = session.lock().await.rename(name).await {
                eprintln!("note: an extension could not name the session: {error}");
            }
        }

        "register_mcp_server" => {
            let Some(servers) = mcp_of(state).await else {
                return;
            };
            let (Some(name), Some(config), Some(extension)) = (
                payload.get("name").and_then(Value::as_str),
                payload.get("config"),
                extension,
            ) else {
                return;
            };
            let registered = micro_mcp::config::registered(
                name,
                config,
                std::path::Path::new(extension),
                servers.workspace(),
            )
            .and_then(|entry| servers.register(entry));
            if let Err(error) = registered {
                eprintln!("note: an extension could not add the MCP server {name}: {error}");
            }
        }
        "unregister_mcp_server" => {
            let Some(servers) = mcp_of(state).await else {
                return;
            };
            let (Some(name), Some(extension)) =
                (payload.get("name").and_then(Value::as_str), extension)
            else {
                return;
            };
            let owned = servers
                .entry(name)
                .is_some_and(|entry| entry.source == std::path::Path::new(extension));
            if owned {
                servers.unregister(name);
            }
        }

        "set_active_tools" => {
            let named: Vec<String> = payload
                .get("toolNames")
                .and_then(Value::as_array)
                .map(|names| {
                    names
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(state) = state {
                let mut state = state.write().await;
                state.tools = named.clone();
                *state
                    .offered_tools
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(named);
            }
        }

        "set_thinking_level" => {
            if let (Some(asker), Some(level)) =
                (asker, payload.get("level").and_then(Value::as_str))
            {
                asker
                    .ask("set_thinking_level", level, None, Vec::new())
                    .await;
            }
        }
        "set_model" => {
            let named = payload
                .get("model")
                .and_then(|model| model.get("id").and_then(Value::as_str))
                .or_else(|| payload.get("model").and_then(Value::as_str));
            if let (Some(asker), Some(model)) = (asker, named) {
                asker
                    .ask(
                        "send_user_message",
                        format!("/model {model}"),
                        None,
                        Vec::new(),
                    )
                    .await;
            }
        }

        "shutdown" => {
            if let Some(asker) = asker {
                asker
                    .ask("send_user_message", "/quit", None, Vec::new())
                    .await;
            }
        }

        "compact" => {
            if let Some(asker) = asker {
                asker
                    .ask("send_user_message", "/compact", None, Vec::new())
                    .await;
            }
        }

        "abort" => {
            if let Some(asker) = asker {
                asker.ask("abort", String::new(), None, Vec::new()).await;
            }
        }

        "watch_terminal_input" => {
            if let Some(asker) = asker {
                asker
                    .ask("watch_terminal_input", "", None, Vec::new())
                    .await;
            }
        }
        "unwatch_terminal_input" => {
            if let Some(asker) = asker {
                asker
                    .ask("unwatch_terminal_input", "", None, Vec::new())
                    .await;
            }
        }

        "watch_autocomplete" => {
            if let Some(asker) = asker {
                let triggers = payload
                    .get("triggers")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                asker.ask("watch_autocomplete", "", None, triggers).await;
            }
        }
        other => eprintln!("note: an extension asked for `{other}`, which micro does not know"),
    }
}

/// A registered component's lines at a guessed width.
pub(super) async fn component_lines(host: Option<&Arc<Host>>, component_id: &str) -> Vec<String> {
    match host {
        Some(host) => host
            .render_component(component_id, RENDER_WIDTH)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

/// Tell the interface a component's id now backs this slot.
pub(super) async fn component_slot(
    asker: &micro_commands::ui::UiAsker,
    component_id: &str,
    slot: &str,
) {
    asker
        .ask(
            "register_component_slot",
            component_id.to_string(),
            Some(slot.to_string()),
            Vec::new(),
        )
        .await;
}

/// Show the user what an extension wants shown, and say what came back.
pub(super) async fn show(
    payload: &Value,
    extension: Option<&str>,
    broker: &Broker,
    asker: Option<&micro_commands::ui::UiAsker>,
    host: Option<&Arc<Host>>,
) -> Value {
    let method = payload
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();

    if !broker.allows(extension, Capability::Ui, method) {
        return json!({
            "cancelled": true,
            "error": broker.refusal(extension, Capability::Ui),
        });
    }
    let text = |name: &str| {
        payload
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
    };

    let Some(asker) = asker else {
        return match method {
            "notify" => {
                if let Some(message) = text("message") {
                    eprintln!("{message}");
                }
                json!({})
            }
            _ => json!({ "cancelled": true }),
        };
    };

    match method {
        "notify" => {
            asker
                .ask(
                    "notify",
                    text("message").unwrap_or_default(),
                    None,
                    Vec::new(),
                )
                .await
        }
        "select" => {
            let options = payload
                .get("options")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            asker
                .ask("select", text("title").unwrap_or_default(), None, options)
                .await
        }
        "confirm" => {
            asker
                .ask(
                    "confirm",
                    text("title").unwrap_or_default(),
                    text("message"),
                    Vec::new(),
                )
                .await
        }
        "input" => {
            asker
                .ask(
                    "input",
                    text("title").unwrap_or_default(),
                    text("placeholder"),
                    Vec::new(),
                )
                .await
        }

        "editor" => {
            asker
                .ask(
                    "editor",
                    text("title").unwrap_or_default(),
                    text("prefill"),
                    Vec::new(),
                )
                .await
        }

        "setStatus" => {
            asker
                .ask_from(
                    extension.map(str::to_string),
                    "set_status",
                    text("statusKey").unwrap_or_default(),
                    text("statusText"),
                    Vec::new(),
                )
                .await
        }

        "setTitle" => {
            asker
                .ask(
                    "set_title",
                    text("title").unwrap_or_default(),
                    None,
                    Vec::new(),
                )
                .await
        }
        "setWorkingMessage" => {
            asker
                .ask("set_working_message", "", text("message"), Vec::new())
                .await
        }
        "setWorkingVisible" => {
            let visible = payload
                .get("visible")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            asker
                .ask("set_working_visible", visible.to_string(), None, Vec::new())
                .await
        }
        "setWorkingIndicator" => {
            let title = match payload.get("reset").and_then(Value::as_bool) {
                Some(true) => "reset",
                _ => "set",
            };
            let frames = payload
                .get("frames")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let interval = payload
                .get("intervalMs")
                .and_then(Value::as_u64)
                .map(|value| value.to_string());
            asker
                .ask("set_working_indicator", title, interval, frames)
                .await
        }
        "setHiddenThinkingLabel" => {
            asker
                .ask("set_hidden_thinking_label", "", text("label"), Vec::new())
                .await
        }

        "setWidget" => {
            let key = text("key").unwrap_or_default();
            let owner = extension.map(str::to_string);
            match text("componentId") {
                Some(component_id) => {
                    component_slot(asker, &component_id, &format!("widget:{key}")).await;
                    let lines = component_lines(host, &component_id).await;
                    asker
                        .ask_from(owner, "set_widget", key, text("placement"), lines)
                        .await
                }
                None => {
                    let lines = payload
                        .get("lines")
                        .and_then(Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    asker
                        .ask_from(owner, "set_widget", key, text("placement"), lines)
                        .await
                }
            }
        }

        "setHeader" => match text("componentId") {
            Some(component_id) => {
                component_slot(asker, &component_id, "header").await;
                let lines = component_lines(host, &component_id).await;
                asker
                    .ask_from(extension.map(str::to_string), "set_header", "", None, lines)
                    .await
            }
            None => asker.ask("set_header", "", None, Vec::new()).await,
        },
        "setFooter" => match text("componentId") {
            Some(component_id) => {
                component_slot(asker, &component_id, "footer").await;
                let lines = component_lines(host, &component_id).await;
                asker
                    .ask_from(extension.map(str::to_string), "set_footer", "", None, lines)
                    .await
            }
            None => asker.ask("set_footer", "", None, Vec::new()).await,
        },

        "tool_call_rendered" | "tool_result_rendered" => {
            let lines = payload
                .get("options")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            asker
                .ask(
                    method,
                    text("title").unwrap_or_default(),
                    text("detail"),
                    lines,
                )
                .await
        }
        "setEditorText" => {
            asker
                .ask("set_editor_text", "", text("text"), Vec::new())
                .await
        }
        "pasteToEditor" => {
            asker
                .ask("paste_to_editor", "", text("text"), Vec::new())
                .await
        }

        "setTheme" => {
            let colors = payload.get("colors").map(Value::to_string);
            asker
                .ask(
                    "set_theme",
                    text("name").unwrap_or_default(),
                    colors,
                    Vec::new(),
                )
                .await
        }
        "setToolsExpanded" => {
            let expanded = payload
                .get("expanded")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            asker
                .ask("set_tools_expanded", expanded.to_string(), None, Vec::new())
                .await
        }

        "custom" => {
            let component_id = text("componentId").unwrap_or_default();
            let lines = component_lines(host, &component_id).await;
            asker.ask("custom", component_id, None, lines).await
        }

        "customDone" => {
            let result = payload.get("result").cloned().unwrap_or(Value::Null);
            asker
                .ask("custom_done", "", Some(result.to_string()), Vec::new())
                .await
        }

        "setEditorComponent" => match text("componentId") {
            Some(component_id) => {
                let lines = component_lines(host, &component_id).await;
                asker
                    .ask_from(
                        extension.map(str::to_string),
                        "set_editor_component",
                        component_id,
                        None,
                        lines,
                    )
                    .await
            }
            None => {
                asker
                    .ask("set_editor_component", "", None, Vec::new())
                    .await
            }
        },

        other => json!({ "cancelled": true, "error": format!("micro cannot show `{other}`") }),
    }
}
