//! RPC request/response methods for [`Host`], with RAII [`PendingGuard`] cleanup.

use super::process::callable_json;
use super::process::content_blocks;
use super::process::outcome_json;
use super::process::resolved;
use super::process::tool_usage;
use super::process::CancelOnDrop;
use super::process::PendingGuard;
use super::types::ContentJson;
use super::types::RenderedTool;
use super::types::ToolRenderFields;
use super::Host;
use super::COMPONENT_TIMEOUT;
use super::GUI_REQUEST_TIMEOUT;
use super::TOOL_TIMEOUT;
use serde_json::Value;
use std::path::Path;
use tokio::sync::oneshot;

impl Host {
    /// Tell the extensions what a flag was set to.
    pub async fn set_flag(&self, name: &str, value: Value) -> Result<(), String> {
        self.write(&serde_json::json!({ "type": "set_flag", "name": name, "value": value }))
            .await
    }

    /// Ask whoever registered it to draw one, at this width.
    pub async fn render(
        &self,
        custom_type: &str,
        data: &Value,
        width: usize,
    ) -> Result<Vec<String>, String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        self.write(&serde_json::json!({
            "type": "render",
            "id": id,
            "customType": custom_type,
            "data": data,
            "width": width,
        }))
        .await?;

        let answer = tokio::time::timeout(TOOL_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("nothing drew {custom_type} in time"))?
            .map_err(|_| "the extension host stopped while drawing".to_string())?;

        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            return Err(error.to_string());
        }
        Ok(answer
            .get("lines")
            .and_then(Value::as_array)
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Tell the extensions every model the run knows, which `ctx.modelRegistry` answers lookups
    /// from without asking micro each time.
    pub async fn share_models(&self, models: Value) -> Result<(), String> {
        self.write(&serde_json::json!({ "type": "models", "models": models }))
            .await
    }

    /// Ask the extension that registered a virtual model where one request goes.
    ///
    /// The answer names a physical model and a thinking level, and may carry router state; an
    /// extension that cannot say is an error.
    pub async fn route(&self, provider: &str, id: &str, request: Value) -> Result<Value, String> {
        let request_id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, request_id.clone(), sender);

        self.write(&serde_json::json!({
            "type": "route",
            "id": request_id,
            "provider": provider,
            "model": id,
            "request": request,
        }))
        .await?;

        let answer = tokio::time::timeout(TOOL_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("the router of {provider}/{id} did not answer in time"))?
            .map_err(|_| format!("the extension host stopped while routing {provider}/{id}"))?;

        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(answer),
        }
    }

    /// Tell the extensions something happened.
    pub async fn notify(&self, event: &str, payload: Value) -> Result<(), String> {
        self.write(&serde_json::json!({ "type": "event", "event": event, "payload": payload }))
            .await
    }

    /// Tell the extensions something happened and wait for what they say about it.
    pub async fn ask_event(&self, event: &str, payload: Value) -> Result<Vec<Value>, String> {
        Ok(self
            .ask_event_attributed(event, payload)
            .await?
            .into_iter()
            .map(|(_, answer)| answer)
            .collect())
    }

    /// The same question, with each answer paired to the extension that gave it.
    pub async fn ask_event_attributed(
        &self,
        event: &str,
        payload: Value,
    ) -> Result<Vec<(Option<String>, Value)>, String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        self.write(&serde_json::json!({
            "type": "event",
            "id": id,
            "event": event,
            "payload": payload,
        }))
        .await?;

        let answer = tokio::time::timeout(TOOL_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("nothing answered {event} in time"))?
            .map_err(|_| format!("the extension host stopped during {event}"))?;

        let results = answer
            .get("results")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let sources = answer
            .get("sources")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(results
            .into_iter()
            .enumerate()
            .map(|(index, result)| {
                let source = sources
                    .get(index)
                    .and_then(Value::as_str)
                    .filter(|path| !path.is_empty())
                    .map(str::to_string);
                (source, result)
            })
            .collect())
    }

    /// Tell one extension it is being let go, and wait for it to say it is done.
    pub async fn deactivate(&self, path: &str) -> Result<(), String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        let path = &resolved(Path::new(path));
        self.write(&serde_json::json!({ "type": "deactivate", "id": id, "path": path }))
            .await?;

        let answer = tokio::time::timeout(TOOL_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("{path} did not finish deactivating in time"))?
            .map_err(|_| "the extension host stopped while deactivating".to_string())?;

        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(()),
        }
    }

    /// Run one of their tools, forwarding what it reports while it works, and wait for what it
    /// returns.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: &Value,
        progress: &micro_tools::Progress,
        content_json: ContentJson,
    ) -> Result<Vec<micro_types::ContentBlock>, String> {
        let output = self
            .run_tool(
                name,
                arguments,
                &micro_tools::ToolContext::new("", progress.clone()),
                content_json,
            )
            .await;
        match output.is_error {
            true => Err(output.text_content()),
            false => Ok(output.content),
        }
    }

    /// Run one of their tools with everything the run hands a tool: what it reports goes to the
    /// context's progress, and the calls it makes through `ctx.executeTool()` go to the context's
    /// tools while it runs. `content_json` writes what those calls returned.
    pub async fn run_tool(
        &self,
        name: &str,
        arguments: &Value,
        context: &micro_tools::ToolContext<'_>,
        content_json: ContentJson,
    ) -> micro_tools::ToolOutput {
        use futures::StreamExt as _;

        let id = self.claim_id();
        let (sender, mut receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);
        self.updates
            .lock()
            .await
            .insert(id.clone(), context.progress.clone());
        let (asking, mut asked) = tokio::sync::mpsc::unbounded_channel();
        self.nested.lock().await.insert(id.clone(), asking);
        let callable: Vec<Value> = context
            .tools()
            .map(|tools| tools.callable().iter().map(callable_json).collect())
            .unwrap_or_default();

        let written = self
            .write(&serde_json::json!({
                "type": "tool_call",
                "id": id,
                "name": name,
                "arguments": arguments,
                "tools": callable,
            }))
            .await;
        if let Err(error) = written {
            self.forget_call(&id).await;
            return micro_tools::ToolOutput::error(error);
        }

        let guard = CancelOnDrop::new(id.clone(), self.cancel.clone());
        let deadline = tokio::time::sleep(TOOL_TIMEOUT);
        tokio::pin!(deadline);
        let mut running = futures::stream::FuturesUnordered::new();
        let outcome = loop {
            tokio::select! {
                answer = &mut receiver => break answer.map_err(|_| {
                    format!("the extension host stopped while running {name}")
                }),
                Some(request) = asked.recv() => match context.tools() {
                    Some(tools) => running.push(async move {
                        let outcome = tools.call(&request.name, request.arguments.clone()).await;
                        (request, outcome)
                    }),
                    None => {
                        let _ = self
                            .answer(
                                &request.id,
                                serde_json::json!({
                                    "error": "this tool was not run by a session that lends it other tools",
                                }),
                            )
                            .await;
                    }
                },
                Some((request, outcome)) = running.next(), if !running.is_empty() => {
                    let _ = self
                        .answer(&request.id, serde_json::json!({
                            "outcome": outcome_json(&request.name, &request.arguments, &outcome, content_json),
                        }))
                        .await;
                }
                () = &mut deadline => {
                    let _ = self.cancel.send(id.clone());
                    break Err(format!("{name} did not answer in time"));
                }
            }
        };
        guard.disarm();
        self.forget_call(&id).await;

        let answer = match outcome {
            Ok(answer) => answer,
            Err(error) => return micro_tools::ToolOutput::error(error),
        };
        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            return micro_tools::ToolOutput::error(error);
        }
        micro_tools::ToolOutput {
            content: content_blocks(&answer),
            structured: answer
                .get("structuredContent")
                .filter(|structured| !structured.is_null())
                .cloned(),
            is_error: answer.get("isError").and_then(Value::as_bool) == Some(true),
            usage: answer.get("usage").and_then(tool_usage),
            cost: answer
                .pointer("/usage/cost/total")
                .and_then(Value::as_f64)
                .filter(|cost| cost.is_finite() && *cost > 0.0),
        }
    }

    /// Stop routing anything to a call that is over.
    async fn forget_call(&self, id: &str) {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(id);
        self.updates.lock().await.remove(id);
        self.nested.lock().await.remove(id);
    }

    /// Ask a registered markdown transformer to rewrite this text, and hand back what it produced.
    pub async fn transform_markdown(
        &self,
        markdown: &str,
        context: &Value,
    ) -> Result<String, String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        self.write(&serde_json::json!({
            "type": "transform_markdown",
            "id": id,
            "markdown": markdown,
            "context": context,
        }))
        .await?;

        let answer = tokio::time::timeout(TOOL_TIMEOUT, receiver)
            .await
            .map_err(|_| "no markdown transformer answered in time".to_string())?
            .map_err(|_| "the extension host stopped while transforming markdown".to_string())?;

        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(answer
                .get("markdown")
                .and_then(Value::as_str)
                .unwrap_or(markdown)
                .to_string()),
        }
    }

    /// Ask a registered component for its lines at this width.
    pub async fn render_component(
        &self,
        component_id: &str,
        width: usize,
    ) -> Result<Vec<String>, String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        self.write(&serde_json::json!({
            "type": "component",
            "id": id,
            "method": "render",
            "componentId": component_id,
            "width": width,
        }))
        .await?;

        let answer = tokio::time::timeout(COMPONENT_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("component {component_id} did not answer in time"))?
            .map_err(|_| "the extension host stopped while rendering a component".to_string())?;

        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            return Err(error.to_string());
        }
        Ok(answer
            .get("lines")
            .and_then(Value::as_array)
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Offer a registered component a key, and say whether it consumed it.
    pub async fn send_component_input(
        &self,
        component_id: &str,
        data: &str,
        text: Option<&str>,
    ) -> Result<bool, String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        self.write(&serde_json::json!({
            "type": "component",
            "id": id,
            "method": "input",
            "componentId": component_id,
            "data": data,
            "text": text,
        }))
        .await?;

        let answer = tokio::time::timeout(COMPONENT_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("component {component_id} did not answer in time"))?
            .map_err(|_| {
                "the extension host stopped while offering a component input".to_string()
            })?;

        Ok(answer
            .get("consume")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    /// Tell a registered component to drop any cached rendering state of its own.
    pub async fn invalidate_component(&self, component_id: &str) -> Result<(), String> {
        self.write(&serde_json::json!({
            "type": "component",
            "method": "invalidate",
            "componentId": component_id,
        }))
        .await
    }

    /// Tell the host a registered component is no longer needed.
    pub async fn dispose_component(&self, component_id: &str) -> Result<(), String> {
        self.write(&serde_json::json!({
            "type": "component",
            "method": "dispose",
            "componentId": component_id,
        }))
        .await
    }

    /// Ask the host to run this tool's renderCall with these arguments and context, and register
    /// whatever Component it returns.
    pub async fn render_tool_call(
        &self,
        name: &str,
        args: &Value,
        fields: &ToolRenderFields,
    ) -> Result<RenderedTool, String> {
        self.render_tool(name, "call", args, None, fields).await
    }

    pub async fn render_tool_result(
        &self,
        name: &str,
        args: &Value,
        result: &Value,
        fields: &ToolRenderFields,
    ) -> Result<RenderedTool, String> {
        self.render_tool(name, "result", args, Some(result), fields)
            .await
    }

    async fn render_tool(
        &self,
        name: &str,
        kind: &str,
        args: &Value,
        result: Option<&Value>,
        fields: &ToolRenderFields,
    ) -> Result<RenderedTool, String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        let mut message = serde_json::json!({
            "type": "render_tool",
            "id": id,
            "kind": kind,
            "name": name,
            "args": args,
            "toolCallId": fields.tool_call_id,
            "cwd": fields.cwd,
            "executionStarted": fields.execution_started,
            "argsComplete": fields.args_complete,
            "isPartial": fields.is_partial,
            "expanded": fields.expanded,
            "showImages": fields.show_images,
            "isError": fields.is_error,
        });
        if let Some(result) = result {
            message["result"] = result.clone();
        }

        self.write(&message).await?;

        let answer = tokio::time::timeout(COMPONENT_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("{name}'s renderer did not answer in time"))?
            .map_err(|_| "the extension host stopped while rendering a tool call".to_string())?;

        Ok(RenderedTool {
            component_id: answer
                .get("componentId")
                .and_then(Value::as_str)
                .map(str::to_string),
            supported: answer
                .get("supported")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            error: answer
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }

    /// Run one of their commands.
    pub async fn call_command(&self, name: &str, args: &str) -> Result<Value, String> {
        let id = self.claim_id();
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        self.write(&serde_json::json!({ "type": "command", "id": id, "name": name, "args": args }))
            .await?;

        let answer = tokio::time::timeout(TOOL_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("/{name} did not answer in time"))?
            .map_err(|_| format!("the extension host stopped while running /{name}"))?;

        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(answer.get("output").cloned().unwrap_or(Value::Null)),
        }
    }

    pub async fn answer(&self, id: &str, payload: Value) -> Result<(), String> {
        let mut message = serde_json::json!({ "type": "answer", "id": id });
        if let (Some(object), Some(extra)) = (message.as_object_mut(), payload.as_object()) {
            for (key, value) in extra {
                object.insert(key.clone(), value.clone());
            }
        }
        self.write(&message).await
    }

    /// Start a GUI view instance. `kind` is `page`, `surface`, `thread_details` or
    /// `tool_renderer`; the first patch for `instance_id` follows on the asks stream.
    pub async fn gui_mount(
        &self,
        instance_id: &str,
        kind: &str,
        view_id: &str,
        extension: &str,
        props: Value,
    ) -> Result<(), String> {
        self.write(&serde_json::json!({
            "type": "gui_mount",
            "instance_id": instance_id,
            "kind": kind,
            "view_id": view_id,
            "extension": extension,
            "props": props,
        }))
        .await
    }

    /// Replace the props of a mounted view instance.
    pub async fn gui_props(&self, instance_id: &str, props: Value) -> Result<(), String> {
        self.write(&serde_json::json!({
            "type": "gui_props",
            "instance_id": instance_id,
            "props": props,
        }))
        .await
    }

    /// Dispose a view instance, running its effect cleanups.
    pub async fn gui_unmount(&self, instance_id: &str) -> Result<(), String> {
        self.write(&serde_json::json!({ "type": "gui_unmount", "instance_id": instance_id }))
            .await
    }

    /// Invoke the callback a `{"$cb": n}` prop stood for.
    pub async fn gui_event(
        &self,
        instance_id: &str,
        callback: u64,
        args: Vec<Value>,
    ) -> Result<(), String> {
        self.write(&serde_json::json!({
            "type": "gui_event",
            "instance_id": instance_id,
            "callback": callback,
            "args": args,
        }))
        .await
    }

    /// Push harness state the views' hooks read: `projects`, `threads`, `links`,
    /// `tool_calls:<sessionId>`, `auth:<provider>` or `settings`.
    pub async fn gui_context(&self, scope: &str, data: Value) -> Result<(), String> {
        self.write(&serde_json::json!({ "type": "gui_context", "scope": scope, "data": data }))
            .await
    }

    /// Ask a mention provider for candidates: `{ "items": [...] }`.
    pub async fn mention_search(
        &self,
        mention_id: &str,
        query: &str,
        session_id: Option<&str>,
        project_root: Option<&str>,
    ) -> Result<Value, String> {
        let mut request = serde_json::json!({
            "type": "mention_search",
            "mention_id": mention_id,
            "query": query,
        });
        if let Some(session_id) = session_id {
            request["session_id"] = serde_json::json!(session_id);
        }
        if let Some(project_root) = project_root {
            request["project_root"] = serde_json::json!(project_root);
        }
        self.gui_request(request, "mention search").await
    }

    /// Resolve a chosen mention candidate: `{ label, promptContext, link? }`.
    pub async fn mention_resolve(&self, mention_id: &str, item: Value) -> Result<Value, String> {
        self.gui_request(
            serde_json::json!({
                "type": "mention_resolve",
                "mention_id": mention_id,
                "item": item,
            }),
            "mention resolve",
        )
        .await
    }

    /// Send a request the host answers with `{type:"answer", id, value | error}`.
    async fn gui_request(&self, mut request: Value, what: &str) -> Result<Value, String> {
        let id = self.claim_id();
        request["id"] = serde_json::json!(id);
        let (sender, receiver) = oneshot::channel();
        let _pending = PendingGuard::register(&self.pending, id.clone(), sender);

        self.write(&request).await?;

        let answer = tokio::time::timeout(GUI_REQUEST_TIMEOUT, receiver)
            .await
            .map_err(|_| format!("{what} did not answer in time"))?
            .map_err(|_| format!("the extension host stopped during {what}"))?;

        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(answer.get("value").cloned().unwrap_or(Value::Null)),
        }
    }
}
