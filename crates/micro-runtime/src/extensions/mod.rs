use crate::extension_broker::action_needs;
use crate::extension_broker::request_needs;
pub use crate::extension_broker::Broker;
use micro_agent::Hooks;
use micro_agent::ToolDecision;
use micro_extensions::message_from_json;
use micro_extensions::message_json;
use micro_extensions::Capability;
use micro_extensions::FromHost;
use micro_extensions::Host;
use micro_extensions::Translator;
use serde_json::json;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Answer whatever the extensions ask for, for as long as the host is running.
pub async fn serve(
    host: Arc<Host>,
    workspace: PathBuf,

    sandbox: micro_sandbox::Sandbox,

    broker: Broker,
    asker: Option<micro_commands::ui::UiAsker>,
    state: Arc<tokio::sync::RwLock<State>>,
    session: Arc<tokio::sync::Mutex<micro_session::Session>>,
) {
    let Some(mut asks) = host.take_asks().await else {
        return;
    };
    let mut relays = crate::host_pool::Relays::default();

    while let Some(asked) = asks.recv().await {
        match asked {
            // What a plugin subscribes to is answered here, since the subscription lives as long as
            // the session that took it out.
            FromHost::Request {
                id,
                request,
                extension,
                payload,
            } if matches!(
                request.as_str(),
                "harness_subscribe" | "harness_unsubscribe"
            ) =>
            {
                let answer = crate::host_pool::relay_request(
                    &host,
                    &broker,
                    &mut relays,
                    &request,
                    &payload,
                    extension.as_deref(),
                )
                .unwrap_or_else(|| json!({}));
                if host.answer(&id, answer).await.is_err() {
                    break;
                }
            }
            // A model call takes as long as the service does, so it is answered on its own task
            // rather than holding up every other question behind it.
            FromHost::Request {
                id,
                request,
                extension,
                payload,
            } if matches!(request.as_str(), "generate_images" | "classify") => {
                let host = Arc::clone(&host);
                let broker = broker.clone();
                let state = Arc::clone(&state);
                let session = Arc::clone(&session);
                tokio::spawn(async move {
                    let answer = model_call(
                        &request,
                        &payload,
                        extension.as_deref(),
                        &broker,
                        &state,
                        &session,
                    )
                    .await;
                    let _ = host.answer(&id, answer).await;
                });
            }
            FromHost::Request {
                id,
                request,
                extension,
                payload,
            } => {
                let answer = answer(
                    &request,
                    &payload,
                    extension.as_deref(),
                    &workspace,
                    &sandbox,
                    &broker,
                    &state,
                    &session,
                    asker.as_ref(),
                )
                .await;
                if host.answer(&id, answer).await.is_err() {
                    break;
                }
            }

            FromHost::Action {
                action,
                extension,
                payload,
            } => {
                carry_out(
                    &action,
                    &payload,
                    extension.as_deref(),
                    &broker,
                    asker.as_ref(),
                    Some(&host),
                    Some(&state),
                    Some(&session),
                )
                .await
            }

            FromHost::Ui {
                id,
                extension,
                payload,
            } => {
                let method = payload
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let waits_on_a_reader =
                    matches!(method, "select" | "confirm" | "input" | "custom" | "editor");
                if waits_on_a_reader {
                    let asker = asker.clone();
                    let host = Arc::clone(&host);
                    let broker = broker.clone();
                    tokio::spawn(async move {
                        let answer = show(
                            &payload,
                            extension.as_deref(),
                            &broker,
                            asker.as_ref(),
                            Some(&host),
                        )
                        .await;
                        if let Some(id) = id {
                            let _ = host.answer(&id, answer).await;
                        }
                    });
                } else {
                    let answer = show(
                        &payload,
                        extension.as_deref(),
                        &broker,
                        asker.as_ref(),
                        Some(&host),
                    )
                    .await;
                    if let Some(id) = id
                        && host.answer(&id, answer).await.is_err()
                    {
                        break;
                    }
                }
            }

            FromHost::ComponentChanged { component_id } => {
                if let Some(asker) = asker.as_ref() {
                    let lines = host
                        .render_component(&component_id, RENDER_WIDTH)
                        .await
                        .unwrap_or_default();
                    asker
                        .ask("component_changed", component_id, None, lines)
                        .await;
                }
            }
            FromHost::Failed { path, event, error } => {
                eprintln!("note: {path} failed handling {event}: {error}");
            }
            // Views only have somewhere to be drawn in the desktop app, which registers a sink.
            gui @ (FromHost::GuiPatch(_)
            | FromHost::GuiError { .. }
            | FromHost::GuiTitle { .. }) => {
                if let (
                    FromHost::GuiError {
                        instance_id,
                        message,
                        ..
                    },
                    false,
                ) = (&gui, crate::gui_bridge::has_sink())
                {
                    eprintln!("note: extension view {instance_id} failed: {message}");
                }
                crate::gui_bridge::dispatch(gui);
            }
        }
    }

    reclaim(&host, &broker, asker.as_ref()).await;
}

/// Take back everything the extensions were granted, and say so in the ledger.
async fn reclaim(host: &Arc<Host>, broker: &Broker, asker: Option<&micro_commands::ui::UiAsker>) {
    for extension in &host.loaded().extensions {
        broker.record(
            Some(&extension.path),
            "deactivate",
            "host",
            true,
            Some(json!({ "tools": extension.tools.len() })),
        );
        let Some(asker) = asker else {
            continue;
        };
        let tools: Vec<String> = extension
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .collect();
        asker
            .ask("deactivate_extension", extension.path.clone(), None, tools)
            .await;
    }
}

/// Offer the host every key the interface reads, for as long as `ctx.ui.onTerminalInput` has
/// something registered.
pub async fn serve_terminal_input(
    host: Arc<Host>,
    mut asks: micro_commands::ui::TerminalInputAsks,
) {
    while let Some(mut ask) = asks.recv().await {
        let answers = host
            .ask_event("terminal_input", json!({ "data": ask.data }))
            .await
            .unwrap_or_default();
        let consumed = answers.iter().any(|answer| {
            answer
                .get("consume")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        });
        ask.answer(json!({ "consume": consumed }));
    }
}

pub async fn serve_host_asks(host: Arc<Host>, mut asks: micro_commands::ui::HostAsks) {
    while let Some(mut ask) = asks.recv().await {
        let answer = match ask.event.as_str() {
            "component_input" => {
                let component_id = ask
                    .payload
                    .get("componentId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let data = ask
                    .payload
                    .get("data")
                    .and_then(Value::as_str)
                    .unwrap_or_default();

                let text = ask.payload.get("text").and_then(Value::as_str);
                let consumed = host
                    .send_component_input(component_id, data, text)
                    .await
                    .unwrap_or(false);
                let lines = component_lines(Some(&host), component_id).await;
                json!({ "consume": consumed, "lines": lines })
            }

            "get_suggestions" => host
                .ask_event("get_suggestions", ask.payload.clone())
                .await
                .ok()
                .and_then(|results| results.into_iter().next())
                .unwrap_or_else(|| json!({})),

            "apply_completion" => host
                .ask_event("apply_completion", ask.payload.clone())
                .await
                .ok()
                .and_then(|results| results.into_iter().next())
                .unwrap_or_else(|| json!({})),
            other => json!({ "error": format!("micro cannot answer `{other}`") }),
        };
        ask.answer(answer);
    }
}

/// Generate images or classify for an extension that may call providers.
async fn model_call(
    request: &str,
    payload: &Value,
    extension: Option<&str>,
    broker: &Broker,
    state: &Arc<tokio::sync::RwLock<State>>,
    session: &Arc<tokio::sync::Mutex<micro_session::Session>>,
) -> Value {
    if let Some(needs) = request_needs(request)
        && !broker.allows(extension, needs, request)
    {
        return json!({ "error": broker.refusal(extension, needs) });
    }
    let models = state.read().await.models.clone();
    let requested_by = broker.grants.name_of(extension);
    match request {
        "generate_images" => {
            crate::model_registry::generate_images(models.as_ref(), payload, &requested_by, session)
                .await
        }
        _ => {
            crate::model_registry::classify(models.as_ref(), payload, &requested_by, session).await
        }
    }
}

/// What an extension gets back for a question.
#[allow(clippy::too_many_arguments)]
async fn answer(
    request: &str,
    payload: &Value,
    extension: Option<&str>,
    workspace: &Path,
    sandbox: &micro_sandbox::Sandbox,
    broker: &Broker,
    state: &Arc<tokio::sync::RwLock<State>>,
    session: &Arc<tokio::sync::Mutex<micro_session::Session>>,
    asker: Option<&micro_commands::ui::UiAsker>,
) -> Value {
    if let Some(needs) = request_needs(request) {
        let named = match request {
            "exec" => payload
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or(request),
            "run_builtin_tool" => payload
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or(request),
            other => other,
        };
        if !broker.allows(extension, needs, named) {
            return json!({ "error": broker.refusal(extension, needs) });
        }
    }

    let notice = |title: String, detail: Option<String>| {
        if let Some(asker) = asker.cloned() {
            tokio::spawn(async move {
                asker.ask("notify", title, detail, Vec::new()).await;
            });
        }
    };
    if let Some(answer) = crate::plugin_platform::Platform::shared()
        .handle(request, payload, extension, broker, &notice)
        .await
    {
        return answer;
    }

    match request {
        "exec" => exec(payload, workspace, sandbox).await,
        "run_builtin_tool" => run_builtin_tool(payload, workspace, sandbox, broker, asker).await,

        "provider_stream" => provider_stream(payload).await,
        "model_catalog" => model_catalog(payload),
        "model_registry" => crate::model_registry::catalog(state.read().await.models.as_ref()),
        "get_thinking_level" => json!({ "level": state.read().await.thinking }),
        "get_active_tools" | "get_all_tools" => json!({ "tools": state.read().await.tools }),
        "get_commands" => json!({ "commands": state.read().await.commands }),
        "get_model" => json!({ "model": state.read().await.model_json() }),
        "get_system_prompt" => json!({ "systemPrompt": state.read().await.system_prompt }),

        "get_context" => {
            let state = state.read().await;
            let scoped_models = resolve_scoped_models(&state.scoped_models);

            let session_name = {
                let title = session.lock().await.meta().title.clone();
                match title.is_empty() {
                    true => Value::Null,
                    false => Value::String(title),
                }
            };
            let mut response = json!({
                "model": state.model_json(),
                "thinkingLevel": state.thinking,
                "systemPrompt": state.system_prompt,
                "scopedModels": scoped_models,

                "activeTools": state.tools,
                "allTools": state.all_tools,
                "commands": state.all_commands,
                "sessionName": session_name,
                "session": session_snapshot(&*session.lock().await),
            });

            if payload
                .get("commandContext")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                response["systemPromptOptions"] = system_prompt_options(&state);
            }
            response
        }
        "get_session_name" => {
            let session = session.lock().await;
            let name = session.meta().title.clone();
            json!({ "name": (!name.is_empty()).then_some(name) })
        }
        "append_entry" => {
            let custom_type = payload
                .get("customType")
                .and_then(Value::as_str)
                .unwrap_or("custom");
            let data = payload.get("data").cloned().unwrap_or(Value::Null);
            match session.lock().await.append_custom(custom_type, data).await {
                Ok(()) => json!({ "ok": true }),
                Err(error) => json!({ "error": error.to_string() }),
            }
        }
        "set_label" => {
            let Some(entry_id) = payload.get("entryId").and_then(Value::as_str) else {
                return json!({ "error": "no entry to label" });
            };
            let label = payload
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_string);
            match session.lock().await.set_label(entry_id, label).await {
                Ok(true) => json!({ "ok": true }),
                Ok(false) => json!({ "error": format!("there is no entry {entry_id}") }),
                Err(error) => json!({ "error": error.to_string() }),
            }
        }
        "get_entries" => {
            let session = session.lock().await;
            let customs: Vec<Value> = session
                .tree()
                .customs()
                .iter()
                .map(|custom| {
                    json!({
                        "id": custom.id,
                        "customType": custom.custom_type,
                        "data": custom.data,
                    })
                })
                .collect();
            json!({ "entries": customs })
        }
        "set_session_name" => {
            let Some(name) = payload.get("name").and_then(Value::as_str) else {
                return json!({ "error": "no name to set" });
            };
            match session.lock().await.rename(name).await {
                Ok(()) => json!({ "ok": true }),
                Err(error) => json!({ "error": error.to_string() }),
            }
        }

        "set_model" => {
            let named = payload
                .get("model")
                .and_then(|model| model.get("id").and_then(Value::as_str))
                .or_else(|| payload.get("model").and_then(Value::as_str));
            let Some(model) = named else {
                return json!({ "ok": false, "error": "no model to switch to" });
            };
            let Some(asker) = asker else {
                return json!({ "ok": false, "error": "there is no interface to switch in" });
            };
            asker
                .ask(
                    "send_user_message",
                    format!("/model {model}"),
                    None,
                    Vec::new(),
                )
                .await;
            json!({ "ok": true })
        }

        "reload" => queued(asker, "/reload").await,
        "new_session" => queued(asker, "/new").await,
        "switch_session" => match payload.get("sessionPath").and_then(Value::as_str) {
            Some(session_path) => queued(asker, &format!("/resume {session_path}")).await,
            None => json!({ "cancelled": true, "error": "no session to switch to" }),
        },
        "navigate_tree" => match payload.get("targetId").and_then(Value::as_str) {
            Some(target_id) => queued(asker, &format!("/tree {target_id}")).await,
            None => json!({ "cancelled": true, "error": "no entry to navigate to" }),
        },
        "fork" => {
            let Some(entry_id) = payload.get("entryId").and_then(Value::as_str) else {
                return json!({ "cancelled": true, "error": "no entry to fork from" });
            };
            if session.lock().await.tree().entry(entry_id).is_none() {
                return json!({
                    "cancelled": true,
                    "error": format!("{entry_id} is not in this session"),
                });
            }

            match payload.get("position").and_then(Value::as_str) == Some("before") {
                true => queued(asker, &format!("/fork {entry_id}")).await,
                false => queued(asker, &format!("/fork {entry_id} --at")).await,
            }
        }
        other => json!({ "error": format!("micro cannot answer `{other}`") }),
    }
}

async fn queued(asker: Option<&micro_commands::ui::UiAsker>, line: &str) -> Value {
    match asker {
        Some(asker) => {
            asker
                .ask("send_user_message", line.to_string(), None, Vec::new())
                .await;
            json!({ "cancelled": false })
        }

        None => json!({ "cancelled": true }),
    }
}

fn resolve_scoped_models(patterns: &[String]) -> Value {
    if patterns.is_empty() {
        return Value::Array(Vec::new());
    }
    let catalog =
        micro_models::Catalog::load().unwrap_or_else(|_| micro_models::Catalog::bundled());
    let matched: Vec<Value> = catalog
        .models()
        .iter()
        .filter(|model| {
            patterns.iter().any(|pattern| {
                model.qualified_id().starts_with(pattern.as_str())
                    || model.id.starts_with(pattern.as_str())
            })
        })
        .map(|model| {
            json!({
                "model": {
                    "id": model.id,
                    "name": model.name,
                    "provider": model.provider,
                    "contextWindow": model.context_window,
                    "maxOutputTokens": model.max_output_tokens,
                    "reasoning": model.reasoning,
                },

                "thinkingLevel": Value::Null,
            })
        })
        .collect();
    Value::Array(matched)
}

mod hooks;
#[cfg(test)]
mod tests;
mod tools;
mod ui;

pub use hooks::ExtensionHooks;
pub use tools::{all_commands, all_tools, tool_prompt_options};
use tools::{
    exec, model_catalog, provider_stream, run_builtin_tool, session_snapshot, system_prompt_options,
};
use ui::{carry_out, component_lines, show};

const RENDER_WIDTH: usize = 80;

/// What micro is running, as an extension asking would see it.
#[derive(Debug, Default)]
pub struct State {
    pub thinking: String,
    pub model: String,
    pub model_name: String,
    pub provider: String,
    pub context_window: u32,
    pub max_output_tokens: u32,
    pub reasoning: bool,
    pub tools: Vec<String>,
    /// Which tools the model is told about, shared with the agent so `setActiveTools` reaches the
    /// next turn.
    pub offered_tools: Arc<std::sync::RwLock<Option<Vec<String>>>>,
    pub commands: Vec<String>,
    /// Every tool that exists, described the way `getAllTools()` answers.
    pub all_tools: Value,
    /// Every command that can be typed, described the way `getCommands()` answers.
    pub all_commands: Value,
    /// What the model was told before the conversation started, so an extension asking can be
    /// answered without waiting on the agent.
    pub system_prompt: String,

    pub scoped_models: Vec<String>,
    /// What went into the system prompt, kept apart from the assembled `system_prompt` above.
    pub custom_prompt: Option<String>,
    pub appended_prompt: Option<String>,
    pub context_files: Vec<(PathBuf, String)>,
    pub skills: Vec<micro_skills::Skill>,

    pub tool_snippets: Value,
    pub prompt_guidelines: Vec<String>,
    /// Every model of every type, and the credentials to call them with.
    pub models: Option<micro_provider::ModelRuntime>,
    /// The session's MCP servers, which extensions may add to while it runs.
    pub mcp: Option<micro_mcp::Servers>,
}

impl State {
    /// The model in use, the way `getModel()`, `ctx.model` and `model_select` describe one.
    pub fn model_json(&self) -> Value {
        json!({
            "id": self.model,
            "name": self.model_name,
            "provider": self.provider,
            "contextWindow": self.context_window,
            "maxOutputTokens": self.max_output_tokens,
            "reasoning": self.reasoning,
        })
    }

    /// Take in what the agent was set to, answering the events that tell extensions what changed:
    /// `thinking_level_select` when the reasoning level moved, including when a model switch
    /// clamped it, then `model_select` when the model is a different one.
    pub fn select(&mut self, change: &micro_agent::SelectionChange) -> Vec<(&'static str, Value)> {
        let previous_model = self.model_json();
        let previous_level = self.thinking.clone();

        let (level, source) = match change {
            micro_agent::SelectionChange::Model {
                model,
                name,
                context_window,
                source,
            } => {
                self.model = model.id.clone();
                self.model_name = name.clone();
                self.provider = model.provider.clone();
                self.context_window = u32::try_from(*context_window).unwrap_or(u32::MAX);
                self.max_output_tokens = model.max_tokens;
                self.reasoning = model.reasoning;
                (model.thinking, Some(*source))
            }
            micro_agent::SelectionChange::Thinking { level } => (*level, None),
        };
        self.thinking = level.as_str().to_string();

        let mut events = Vec::new();
        if self.thinking != previous_level {
            events.push((
                "thinking_level_select",
                json!({ "level": self.thinking, "previousLevel": previous_level }),
            ));
        }
        let model_changed = previous_model["id"] != self.model.as_str()
            || previous_model["provider"] != self.provider.as_str();
        if let (Some(source), true) = (source, model_changed) {
            events.push((
                "model_select",
                json!({
                    "model": self.model_json(),
                    "previousModel": previous_model,
                    "source": source.as_str(),
                }),
            ));
        }
        events
    }
}

/// Keep what extensions and a paired phone are told about the model and reasoning level in step
/// with the agent, and tell the extensions each time either changes, for as long as the agent can
/// be set.
pub async fn follow_selection(
    mut changes: tokio::sync::mpsc::UnboundedReceiver<micro_agent::SelectionChange>,
    host: Option<Arc<Host>>,
    state: Option<Arc<tokio::sync::RwLock<State>>>,
    snapshot: Arc<Mutex<crate::remote::Snapshot>>,
) {
    while let Some(change) = changes.recv().await {
        snapshot.lock().await.select(&change);
        let Some(state) = state.as_ref() else {
            continue;
        };
        let events = state.write().await.select(&change);
        // Each event is waited out, so its handlers read the selection it describes rather than
        // whichever one follows it.
        if let Some(host) = host.as_ref() {
            for (event, payload) in events {
                let _ = host.ask_event(event, payload).await;
            }
        }
    }
}

/// Tell the extensions something happened somewhere other than inside a turn.
pub async fn announce(host: Option<&Arc<Host>>, event: &str, payload: Value) {
    if let Some(host) = host {
        let _ = host.notify(event, payload).await;
    }
}

/// Ask the extensions about something they are allowed to change, and hand back what they said.
pub async fn consult(host: Option<&Arc<Host>>, event: &str, payload: Value) -> Vec<Value> {
    match host {
        Some(host) => host.ask_event(event, payload).await.unwrap_or_default(),
        None => Vec::new(),
    }
}

/// Ask the extensions whether something may go ahead, before it does.
pub async fn cancelled(host: Option<&Arc<Host>>, event: &str, payload: Value) -> bool {
    consult(host, event, payload).await.iter().any(|answer| {
        answer
            .get("cancel")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    })
}
