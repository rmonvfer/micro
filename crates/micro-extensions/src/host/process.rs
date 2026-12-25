//! Process management, Bun host installation, stdout/stderr readers, and RAII guards.

use super::types::ContentJson;
use super::types::FromHost;
use super::types::Loaded;
use super::types::NestedRequest;
use super::types::NestedRequests;
use super::types::PendingMap;
use super::types::Routes;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::process::Child;
use tokio::process::ChildStdin;
use tokio::sync::oneshot;
use tokio::sync::Mutex;

/// The host, shipped inside the binary so there is nothing to install.
pub(super) const HOST_SOURCE: &[(&str, &str)] = &[
    ("extension-host.ts", include_str!("../../host/host.ts")),
    ("host-context.ts", include_str!("../../host/context.ts")),
    ("host-models.ts", include_str!("../../host/models.ts")),
    ("host-ui.ts", include_str!("../../host/ui.ts")),
    ("host-tools.ts", include_str!("../../host/tools.ts")),
    ("host-wire.ts", include_str!("../../host/wire.ts")),
    ("host-platform.ts", include_str!("../../host/platform.ts")),
    (
        "host-components.ts",
        include_str!("../../host/components.ts"),
    ),
    // The `@micro/ui` runtime the host itself drives views with; extensions get their own copy
    // of the importable half through the compatibility packages.
    (
        "ui-runtime/state.ts",
        include_str!("../../host/ui-runtime/state.ts"),
    ),
    (
        "ui-runtime/jsx-runtime.ts",
        include_str!("../../host/ui-runtime/jsx-runtime.ts"),
    ),
    (
        "ui-runtime/catalog.ts",
        include_str!("../../host/ui-runtime/catalog.ts"),
    ),
    (
        "ui-runtime/hooks.ts",
        include_str!("../../host/ui-runtime/hooks.ts"),
    ),
    (
        "ui-runtime/reconciler.ts",
        include_str!("../../host/ui-runtime/reconciler.ts"),
    ),
    (
        "ui-runtime/plugin.ts",
        include_str!("../../host/ui-runtime/plugin.ts"),
    ),
    (
        "ui-runtime/gui.ts",
        include_str!("../../host/ui-runtime/gui.ts"),
    ),
];

/// What the host is entered through, under micro's own directory.
pub(super) const HOST_FILE: &str = "extension-host.ts";

/// The process name shown for the Bun extension host.
const HOST_PROCESS_TITLE: &str = "micro-extension-host";

/// The most of the host's complaint worth repeating, so a runaway stack trace cannot become the
/// whole message.
const COMPLAINT_LIMIT: usize = 4_000;

/// How long a dying host is given to finish saying why.
const COMPLAINT_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// RAII guard that removes an in-flight RPC entry from `pending` when dropped (on write failure,
/// timeout, future cancellation, or normal completion).
pub(super) struct PendingGuard {
    pending: PendingMap,
    id: String,
}

impl PendingGuard {
    pub(super) fn register(
        pending: &PendingMap,
        id: String,
        sender: oneshot::Sender<Value>,
    ) -> Self {
        pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id.clone(), sender);
        Self {
            pending: Arc::clone(pending),
            id,
        }
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.id);
    }
}

/// Tells the host to stop a call this side gave up on before the call itself finished.
pub(super) struct CancelOnDrop {
    id: String,
    cancel: tokio::sync::mpsc::UnboundedSender<String>,
    armed: bool,
}

impl CancelOnDrop {
    pub(super) fn new(id: String, cancel: tokio::sync::mpsc::UnboundedSender<String>) -> Self {
        CancelOnDrop {
            id,
            cancel,
            armed: true,
        }
    }

    pub(super) fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.cancel.send(std::mem::take(&mut self.id));
        }
    }
}

/// Stop a child and wait for it so a failed host cannot outlive its owner or remain unreaped.
pub(super) async fn stop_child(child: &mut Child) {
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.start_kill();
    }
    let _ = child.wait().await;
}

/// A path as the confined host will see it.
///
/// The sandbox is written against resolved paths, and a rule for `/private/var/…` does not admit
/// the `/var/…` that reaches it through a symlink. Anything handed across that boundary — the
/// script, the directory it runs in, the extensions it is asked to load — goes in resolved form, or
/// the host is denied a file whose name it was just given.
pub(super) fn resolved(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

/// Keep what the host writes to its error stream. A host that dies on the way up says why there and
/// nowhere else, so without this its last words are lost and every failure reads the same.
pub(super) async fn read_complaint(
    stderr: tokio::process::ChildStderr,
    complaint: Arc<Mutex<String>>,
) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let mut held = complaint.lock().await;
        if held.len() >= COMPLAINT_LIMIT {
            return;
        }
        if !held.is_empty() {
            held.push('\n');
        }
        held.push_str(&line);
    }
}

/// `reason`, and what the host said for itself if it said anything.
///
/// A host that dies on the way up closes both its streams at once, so the reading of its error
/// stream is waited out here rather than raced: whatever it managed to say is the whole diagnosis.
pub(super) async fn with_complaint(
    reason: &str,
    complaint: &Arc<Mutex<String>>,
    complaining: Option<tokio::task::JoinHandle<()>>,
) -> String {
    if let Some(complaining) = complaining {
        let _ = tokio::time::timeout(COMPLAINT_GRACE, complaining).await;
    }
    let said = complaint.lock().await;
    match said.trim().is_empty() {
        true => reason.to_string(),
        false => format!("{reason}: {}", said.trim()),
    }
}

/// Read everything the host says: answers go to whoever is waiting, anything else goes to the
/// caller to act on.
pub(super) async fn read_host(
    stdout: tokio::process::ChildStdout,
    pending: PendingMap,
    updates: Arc<Mutex<HashMap<String, micro_tools::Progress>>>,
    nested: NestedRequests,
    host_own: tokio::sync::mpsc::UnboundedSender<FromHost>,
    routes: Routes,
    loaded: oneshot::Sender<Loaded>,
) {
    let mut lines = BufReader::new(stdout).lines();
    let mut loaded = Some(loaded);

    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let kind = message
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();

        // What a session asked comes back to that session. What names none, or a session that has
        // gone, is the host's own to hear, and so are views, which belong to no one session.
        let outgoing = match message.get("session").and_then(Value::as_str) {
            Some(session) if !kind.starts_with("gui_") => routes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(session)
                .cloned()
                .unwrap_or_else(|| host_own.clone()),
            _ => host_own.clone(),
        };

        match kind {
            "loaded" => {
                if let Some(sender) = loaded.take() {
                    let described = serde_json::from_value(message).unwrap_or_default();
                    let _ = sender.send(described);
                }
            }
            "tool_result"
            | "command_result"
            | "event_result"
            | "render_result"
            | "transform_markdown_result"
            | "component_result"
            | "render_tool_result"
            | "route_result"
            | "answer"
            | "deactivated" => {
                let Some(id) = message.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let sender = pending
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(id);
                if let Some(sender) = sender {
                    let _ = sender.send(message);
                }
            }

            "component_changed" => {
                let Some(component_id) = message.get("componentId").and_then(Value::as_str) else {
                    continue;
                };
                let _ = outgoing.send(FromHost::ComponentChanged {
                    component_id: component_id.to_string(),
                });
            }

            "tool_update" => {
                let Some(id) = message.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(progress) = updates.lock().await.get(id) {
                    let text: String = content_blocks(&message)
                        .iter()
                        .map(micro_types::ContentBlock::as_text)
                        .collect();
                    progress.report(text);
                }
            }
            "action" => {
                let action = message
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let extension = asker(&message);
                let _ = outgoing.send(FromHost::Action {
                    action,
                    extension,
                    payload: message,
                });
            }
            "request" => {
                let Some(id) = message.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let request = message
                    .get("request")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if request == "execute_tool" {
                    let call = message
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if let Some(asking) = nested.lock().await.get(call) {
                        let _ = asking.send(NestedRequest {
                            id: id.to_string(),
                            name: text(&message, "name"),
                            arguments: message
                                .get("arguments")
                                .cloned()
                                .unwrap_or_else(|| serde_json::json!({})),
                        });
                        continue;
                    }
                }
                let extension = asker(&message);
                let _ = outgoing.send(FromHost::Request {
                    id: id.to_string(),
                    request,
                    extension,
                    payload: message,
                });
            }
            "ui_request" => {
                let id = message
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let extension = asker(&message);
                let _ = outgoing.send(FromHost::Ui {
                    id,
                    extension,
                    payload: message,
                });
            }
            "gui_patch" => {
                if let Some(patch) = crate::gui::GuiPatch::from_message(&message) {
                    let _ = outgoing.send(FromHost::GuiPatch(patch));
                }
            }
            "gui_error" => {
                let _ = outgoing.send(FromHost::GuiError {
                    instance_id: text(&message, "instance_id"),
                    message: text(&message, "message"),
                    stack: optional_text(&message, "stack"),
                });
            }
            "gui_title" => {
                let _ = outgoing.send(FromHost::GuiTitle {
                    instance_id: text(&message, "instance_id"),
                    title: optional_text(&message, "title"),
                    badge: optional_text(&message, "badge"),
                });
            }
            "extension_error" => {
                let _ = outgoing.send(FromHost::Failed {
                    path: text(&message, "path"),
                    event: text(&message, "event"),
                    error: text(&message, "error"),
                });
            }
            _ => {}
        }
    }
}

/// Which extension made this ask, when the host said.
fn asker(message: &Value) -> Option<String> {
    message
        .get("extension")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

fn optional_text(value: &Value, name: &str) -> Option<String> {
    value.get(name).and_then(Value::as_str).map(str::to_string)
}

fn text(value: &Value, name: &str) -> String {
    value
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The `content` array a `tool_result` or `tool_update` message carries, read as the content blocks
/// the rest of micro works with.
pub(super) fn content_blocks(message: &Value) -> Vec<micro_types::ContentBlock> {
    let Some(blocks) = message.get("content").and_then(Value::as_array) else {
        return Vec::new();
    };
    blocks
        .iter()
        .map(|block| match block.get("type").and_then(Value::as_str) {
            Some("image") => micro_types::ContentBlock::Image {
                data: text(block, "data"),
                mime_type: text(block, "mimeType"),
            },
            _ => micro_types::ContentBlock::text(text(block, "text")),
        })
        .collect()
}

/// A tool another tool may call, as `ctx.tools` lists it.
pub(super) fn callable_json(tool: &micro_tools::CallableTool) -> Value {
    let mut described = serde_json::json!({
        "name": tool.definition.name,
        "description": tool.definition.description,
        "parameters": tool.definition.parameters,
        "exposure": tool.exposure.name(),
    });
    if let Some(namespace) = &tool.namespace {
        described["namespace"] = serde_json::json!(namespace);
    }
    if let Some(annotations) = &tool.annotations {
        described["annotations"] = serde_json::json!(annotations);
    }
    if let Some(schema) = &tool.output_schema {
        described["outputSchema"] = schema.clone();
    }
    described
}

/// What a call made through `ctx.executeTool()` came to, in the shape pi hands it back.
pub(super) fn outcome_json(
    name: &str,
    arguments: &Value,
    outcome: &micro_tools::NestedOutcome,
    content_json: ContentJson,
) -> Value {
    let mut result = serde_json::json!({
        "content": outcome
            .output
            .content
            .iter()
            .map(content_json)
            .collect::<Vec<_>>(),
        "isError": outcome.output.is_error,
    });
    if let Some(structured) = &outcome.output.structured {
        result["structuredContent"] = structured.clone();
    }
    serde_json::json!({
        "toolCall": { "id": outcome.id, "name": name, "arguments": arguments },
        "result": result,
        "isError": outcome.output.is_error,
    })
}

/// The tokens a tool's result says it spent, in pi's usage shape.
pub(super) fn tool_usage(usage: &Value) -> Option<micro_types::Usage> {
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    let usage = micro_types::Usage {
        input: count("input").unwrap_or_default(),
        output: count("output").unwrap_or_default(),
        cache_read: count("cacheRead").unwrap_or_default(),
        cache_write: count("cacheWrite").unwrap_or_default(),
    };
    (usage != micro_types::Usage::default()).then_some(usage)
}

pub(super) async fn write_line(
    stdin: &mut ChildStdin,
    value: &impl Serialize,
) -> Result<(), String> {
    let encoded = serde_json::to_string(value).map_err(|error| error.to_string())?;
    stdin
        .write_all(format!("{encoded}\n").as_bytes())
        .await
        .map_err(|error| format!("cannot reach the extension host: {error}"))?;
    stdin
        .flush()
        .await
        .map_err(|error| format!("cannot reach the extension host: {error}"))
}

/// Put the host script where Bun can run it, and say where that is.
pub fn install_host(home: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(home)
        .map_err(|error| format!("cannot use {}: {error}", home.display()))?;
    for (name, source) in HOST_SOURCE {
        let path = home.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot use {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, source)
            .map_err(|error| format!("cannot write the extension host: {error}"))?;
    }
    Ok(home.join(HOST_FILE))
}

/// Where Bun is, if it is anywhere.
pub fn which_bun() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("MICRO_BUN") {
        let path = PathBuf::from(named);
        if path.is_file() {
            return Some(path);
        }
    }
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|directory| directory.join("bun"))
        .find(|candidate| candidate.is_file())
}

pub(super) fn extension_read_roots(
    home: &Path,
    paths: &[PathBuf],
    workspace: &Path,
) -> Vec<PathBuf> {
    let mut roots = vec![home.to_path_buf()];
    for path in paths {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        if path.is_dir() {
            roots.push(path);
            continue;
        }
        let parent = path.parent().unwrap_or(path.as_path());
        roots
            .push(extension_package_root(&path, workspace).unwrap_or_else(|| parent.to_path_buf()));
    }
    roots.sort();
    roots.dedup();
    roots
}

pub(super) fn host_arguments(script: &Path, home: &Path) -> Vec<String> {
    vec![
        format!("--title={HOST_PROCESS_TITLE}"),
        "run".to_string(),
        "--no-install".to_string(),
        script.display().to_string(),
        "--micro-home".to_string(),
        home.display().to_string(),
    ]
}

pub(super) fn extension_package_root(path: &Path, workspace: &Path) -> Option<PathBuf> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let workspace = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let directory = match path.is_dir() {
        true => path.as_path(),
        false => path.parent().unwrap_or(path.as_path()),
    };
    directory
        .ancestors()
        .find(|ancestor| *ancestor != workspace && ancestor.join("package.json").is_file())
        .map(Path::to_path_buf)
}
