use super::*;

/// each tool is reached.
pub fn all_tools(
    registered: &[micro_extensions::Registered],
    builtin: &[micro_tools::CallableTool],
    names: &[String],
) -> Value {
    let described: Vec<Value> = names
        .iter()
        .map(|name| {
            let own = builtin.iter().find(|tool| &tool.definition.name == name);

            let owner = registered
                .iter()
                .find(|extension| extension.tools.iter().any(|tool| &tool.name == name));
            let found =
                owner.and_then(|extension| extension.tools.iter().find(|tool| &tool.name == name));
            let source = owner
                .map(|extension| extension.path.clone())
                .unwrap_or_default();
            json!({
                "name": name,
                "description": found
                    .map(|tool| tool.description.clone())
                    .or_else(|| own.map(|tool| tool.definition.description.clone()))
                    .unwrap_or_default(),
                "parameters": found
                    .map(|tool| tool.parameters.clone())
                    .or_else(|| own.map(|tool| tool.definition.parameters.clone()))
                    .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
                "exposure": own
                    .map(|tool| tool.exposure)
                    .unwrap_or_default()
                    .name(),
                "namespace": own.and_then(|tool| tool.namespace.clone()),
                "annotations": own.and_then(|tool| tool.annotations),
                "promptGuidelines": found
                    .map(|tool| tool.prompt_guidelines.clone())
                    .unwrap_or_default(),
                "sourceInfo": {
                    "path": source,
                    "source": match found {
                        Some(_) => "extension",
                        None => "builtin",
                    },
                    "scope": "user",
                    "origin": "top-level",
                },
            })
        })
        .collect();
    Value::Array(described)
}

/// Every command that can be typed, as `getCommands()` describes one.
pub fn all_commands(registered: &[micro_extensions::Registered]) -> Value {
    let mut described: Vec<Value> = micro_commands::commands()
        .iter()
        .map(|command| {
            json!({
                "name": command.name,
                "description": command.description,

                "source": "builtin",
                "sourceInfo": {
                    "path": "",
                    "source": "builtin",
                    "scope": "user",
                    "origin": "top-level",
                },
            })
        })
        .collect();
    described.extend(registered.iter().flat_map(|extension| {
        extension.commands.iter().map(|command| {
            json!({
                "name": command.name,
                "description": command.description,
                "source": "extension",
                "sourceInfo": {
                    "path": extension.path,
                    "source": "extension",
                    "scope": "user",
                    "origin": "top-level",
                },
            })
        })
    }));
    Value::Array(described)
}

pub fn tool_prompt_options(
    tools: &[micro_extensions::RegisteredTool],
    active: &[String],
) -> (Value, Vec<String>) {
    let active: std::collections::HashSet<&str> = active.iter().map(String::as_str).collect();
    let mut snippets = serde_json::Map::new();
    let mut guidelines = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for tool in tools
        .iter()
        .filter(|tool| active.contains(tool.name.as_str()))
    {
        if let Some(snippet) = tool
            .prompt_snippet
            .as_deref()
            .map(str::trim)
            .filter(|snippet| !snippet.is_empty())
        {
            snippets.insert(tool.name.clone(), json!(snippet));
        }
        for guideline in &tool.prompt_guidelines {
            let normalized = guideline.trim();
            if !normalized.is_empty() && seen.insert(normalized.to_string()) {
                guidelines.push(normalized.to_string());
            }
        }
    }
    (Value::Object(snippets), guidelines)
}

pub(super) fn system_prompt_options(state: &State) -> Value {
    json!({
        "customPrompt": state.custom_prompt,
        "selectedTools": state.tools,
        "toolSnippets": state.tool_snippets,
        "promptGuidelines": state.prompt_guidelines,
        "appendSystemPrompt": state.appended_prompt,
        "contextFiles": state.context_files.iter().map(|(path, content)| json!({
            "path": path.display().to_string(),
            "content": content,
        })).collect::<Vec<_>>(),
        "skills": state.skills.iter().map(|skill| {
            let base_dir = skill.base_dir.display().to_string();
            let path = skill.path.display().to_string();

            let scope = match skill.source.as_str() {
                "project" => "project",
                "user" => "user",
                _ => "temporary",
            };
            json!({
                "name": skill.name,
                "description": skill.description,
                "filePath": path,
                "baseDir": base_dir,
                "sourceInfo": {
                    "path": path,
                    "source": skill.source,
                    "scope": scope,
                    "origin": "top-level",
                    "baseDir": base_dir,
                },
                "disableModelInvocation": !skill.model_invocable,
            })
        }).collect::<Vec<_>>(),
    })
}

pub(super) fn session_snapshot(session: &micro_session::Session) -> Value {
    let tree = session.tree();
    let meta = session.meta();

    let mut entries: Vec<Value> = tree
        .entries()
        .iter()
        .map(|entry| {
            json!({
                "type": "message",
                "id": entry.id,
                "parentId": entry.parent_id,
                "timestamp": entry.timestamp,

                "message": message_json(&entry.message),
            })
        })
        .collect();
    entries.extend(tree.customs().iter().map(|custom| {
        json!({
            "type": "custom",
            "id": custom.id,
            "parentId": custom.parent_id,
            "timestamp": custom.timestamp,
            "customType": custom.custom_type,
            "data": custom.data,
        })
    }));

    entries.extend(tree.compactions().iter().map(|compaction| {
        json!({
            "type": "compaction",
            "id": format!("compaction-{}", compaction.entry_id),
            "parentId": compaction.entry_id,
            "timestamp": compaction.timestamp,
            "summary": compaction.summary,
            "firstKeptEntryId": compaction.first_kept,
        })
    }));

    let labelled: Vec<&String> = tree
        .entries()
        .iter()
        .map(|entry| &entry.id)
        .chain(tree.customs().iter().map(|custom| &custom.id))
        .collect();
    let labels: serde_json::Map<String, Value> = labelled
        .into_iter()
        .filter_map(|id| tree.label(id).map(|label| (id.clone(), json!(label))))
        .collect();

    json!({
        "cwd": meta.workspace.display().to_string(),
        "dir": session.path().parent().map(|dir| dir.display().to_string()),
        "id": session.id(),
        "file": session.path().display().to_string(),
        "name": (!meta.title.is_empty()).then(|| meta.title.clone()),
        "leafId": tree.head(),
        "header": {
            "id": meta.id,

            "timestamp": meta.created_at,
            "cwd": meta.workspace.display().to_string(),
            "parentSession": meta.parent,
        },
        "entries": entries,
        "labels": labels,
    })
}

/// Run a program on the extension's behalf.
pub(super) async fn exec(
    payload: &Value,
    workspace: &Path,
    sandbox: &micro_sandbox::Sandbox,
) -> Value {
    let Some(command) = payload.get("command").and_then(Value::as_str) else {
        return json!({ "error": "exec needs a command" });
    };
    let arguments: Vec<String> = payload
        .get("args")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let wrapped = sandbox.wrap(command, arguments, workspace);
    let confined = wrapped.enforced;
    let finished = tokio::process::Command::from(wrapped.to_std_command())
        .stdin(std::process::Stdio::null())
        .output()
        .await;

    match finished {
        Ok(result) => {
            let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
            let mut answer = json!({
                "stdout": String::from_utf8_lossy(&result.stdout),
                "stderr": stderr.clone(),
                "code": result.status.code().unwrap_or(-1),
            });

            if confined && micro_sandbox::is_likely_denied(&result.status, &stderr) {
                answer["denied"] = json!(true);
                answer["policy"] = json!(sandbox.policy().name());
            }
            answer
        }
        Err(error) => json!({ "error": format!("cannot run {command}: {error}") }),
    }
}

/// Run one of micro's own built-in tools on an extension's behalf.
pub(super) async fn run_builtin_tool(
    payload: &Value,
    workspace: &Path,
    sandbox: &micro_sandbox::Sandbox,
    broker: &Broker,
    asker: Option<&micro_commands::ui::UiAsker>,
) -> Value {
    use micro_tools::Tool;

    let Some(tool_name) = payload.get("tool").and_then(Value::as_str) else {
        return json!({ "error": "run_builtin_tool needs a tool name" });
    };
    let arguments = payload
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let root = workspace.to_path_buf();

    let decisions = broker.crossings.as_ref().and_then(|weak| weak.upgrade());
    let guard = crate::sandbox::guard(sandbox, decisions);

    let result: Result<String, String> = match tool_name {
        "read" => {
            micro_tools::Read::new(root, guard)
                .execute(&arguments)
                .await
        }
        "write" => {
            micro_tools::Write::new(root, guard)
                .execute(&arguments)
                .await
        }
        "edit" => {
            micro_tools::Edit::new(root, guard)
                .execute(&arguments)
                .await
        }
        "ls" => micro_tools::Ls::new(root, guard).execute(&arguments).await,
        "find" => {
            micro_tools::Find::new(root, guard)
                .execute(&arguments)
                .await
        }
        "grep" => {
            micro_tools::Grep::new(root, guard)
                .execute(&arguments)
                .await
        }
        "bash" => {
            micro_tools::Bash::new(root, guard)
                .execute(&arguments)
                .await
        }
        "request_sandbox_access" => match asker {
            Some(asker) => {
                let approver = Arc::new(crate::access::TerminalAccessApprover::new(asker.clone()));
                micro_tools::RequestSandboxAccess::new(guard, approver)
                    .execute(&arguments)
                    .await
            }
            None => Err("sandbox access approval requires an interactive UI".into()),
        },
        other => Err(format!("unknown builtin tool: {other}")),
    };

    match result {
        Ok(text) => json!({ "result": text }),
        Err(error) => json!({ "error": error }),
    }
}

/// Map a pi-ai `Api` id to the wire protocol micro-provider actually speaks.
pub(super) fn wire_api_from_str(api: &str) -> Option<micro_models::WireApi> {
    use micro_models::WireApi;
    match api {
        "anthropic-messages" => Some(WireApi::AnthropicMessages),
        "openai-completions" => Some(WireApi::OpenaiCompletions),
        "openai-responses" | "azure-openai-responses" | "openai-codex-responses" => {
            Some(WireApi::OpenaiResponses)
        }
        "google-generative-ai" => Some(WireApi::GoogleGenerativeAi),
        "google-vertex" => Some(WireApi::GoogleVertex),
        "bedrock-converse-stream" => Some(WireApi::BedrockConverseStream),
        _ => None,
    }
}

pub(super) fn headers_from_json(
    value: Option<&Value>,
) -> std::collections::BTreeMap<String, String> {
    value
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(name, value)| {
                    value
                        .as_str()
                        .map(|value| (name.clone(), value.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn model_from_json(value: &Value) -> micro_types::Model {
    let field_str = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let thinking = match value.get("thinkingLevel").and_then(Value::as_str) {
        Some("minimal") => micro_types::ThinkingLevel::Minimal,
        Some("low") => micro_types::ThinkingLevel::Low,
        Some("medium") => micro_types::ThinkingLevel::Medium,
        Some("high") => micro_types::ThinkingLevel::High,
        Some("xhigh") => micro_types::ThinkingLevel::XHigh,
        Some("max") => micro_types::ThinkingLevel::Max,
        Some("ultra") => micro_types::ThinkingLevel::Ultra,
        _ => micro_types::ThinkingLevel::Off,
    };

    micro_types::Model {
        id: field_str("id"),
        provider: field_str("provider"),
        base_url: field_str("baseUrl"),
        max_tokens: value
            .get("maxTokens")
            .and_then(Value::as_u64)
            .unwrap_or(4096) as u32,
        thinking,
        reasoning: value
            .get("reasoning")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        compat: micro_types::Compat::default(),
        headers: headers_from_json(value.get("headers")),
    }
}

pub(super) fn tool_from_json(value: &Value) -> Option<micro_types::ToolDefinition> {
    Some(micro_types::ToolDefinition {
        name: value.get("name")?.as_str()?.to_string(),
        description: value
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        parameters: value
            .get("parameters")
            .cloned()
            .unwrap_or_else(|| json!({})),
        constrained_sampling: micro_types::ConstrainedSampling::from_wire(
            value.get("constrainedSampling").cloned(),
        ),
    })
}

/// pi-ai's `Context` (`systemPrompt`/`messages`/`tools`), read into micro's own shape.
pub(super) fn context_from_json(value: &Value) -> micro_types::Context {
    let messages = value
        .get("messages")
        .and_then(Value::as_array)
        .map(|entries| entries.iter().filter_map(message_from_json).collect())
        .unwrap_or_default();
    let tools = value
        .get("tools")
        .and_then(Value::as_array)
        .map(|entries| entries.iter().filter_map(tool_from_json).collect())
        .unwrap_or_default();

    micro_types::Context {
        system_prompt: value
            .get("systemPrompt")
            .and_then(Value::as_str)
            .map(str::to_string),
        messages,
        tools,
        headers: headers_from_json(value.get("headers"))
            .into_iter()
            .collect(),
        cache_key: value
            .get("cacheKey")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

/// Drain a provider's stream to completion, translating each `StreamEvent` into pi-ai's own
/// `AssistantMessageEvent` shape.
pub(super) async fn drain_provider_stream(
    mut receiver: tokio::sync::mpsc::UnboundedReceiver<micro_types::StreamEvent>,
) -> Vec<Value> {
    let mut translator = Translator::new();
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        let is_terminal = matches!(
            event,
            micro_types::StreamEvent::Done { .. } | micro_types::StreamEvent::Error { .. }
        );
        let payload = translator.payload_of(&micro_types::AgentEvent::MessageDelta { event });
        if let Some(assistant_event) = payload.get("assistantMessageEvent") {
            events.push(assistant_event.clone());
        }
        if is_terminal {
            break;
        }
    }
    events
}

pub(super) async fn provider_stream(payload: &Value) -> Value {
    let Some(api) = payload.get("api").and_then(Value::as_str) else {
        return json!({ "error": "provider_stream needs an api id" });
    };
    let Some(wire_api) = wire_api_from_str(api) else {
        return json!({
            "error": format!("micro does not support pi-ai API \"{api}\""),
        });
    };
    let Some(model_value) = payload.get("model") else {
        return json!({ "error": "provider_stream needs a model" });
    };
    let model = model_from_json(model_value);
    let context = context_from_json(payload.get("context").unwrap_or(&Value::Null));
    let Some(api_key) = payload.get("apiKey").and_then(Value::as_str) else {
        return json!({
            "error": "provider_stream needs the extension's apiKey",
        });
    };

    let client = micro_provider::client_for(wire_api, &model.provider);
    let receiver = client.stream(model, context, api_key.to_string());
    let events = drain_provider_stream(receiver).await;
    json!({ "events": events })
}

pub(super) fn model_catalog(payload: &Value) -> Value {
    let catalog = micro_models::Catalog::bundled();
    let provider_filter = payload.get("provider").and_then(Value::as_str);
    micro_models::catalog_json(&catalog, provider_filter)
}
