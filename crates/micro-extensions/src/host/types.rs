//! Protocol and registration types exchanged with the Bun extension host.

use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::sync::Mutex;

/// Writes a content block as the JSON an extension reads.
pub type ContentJson = fn(&micro_types::ContentBlock) -> Value;

/// What an extension registered, as the host describes it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Registered {
    pub path: String,
    #[serde(default)]
    pub tools: Vec<RegisteredTool>,
    #[serde(default)]
    pub commands: Vec<RegisteredCommand>,
    #[serde(default)]
    pub flags: Vec<RegisteredFlag>,
    #[serde(default)]
    pub shortcuts: Vec<RegisteredShortcut>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub providers: Vec<RegisteredProvider>,
    /// Models that route each request to a physical model the extension picks.
    #[serde(default)]
    pub virtual_models: Vec<RegisteredVirtualModel>,
    /// MCP servers the extension added while it loaded.
    #[serde(default)]
    pub mcp_servers: Vec<RegisteredMcpServer>,
    /// The custom types this extension draws itself.
    #[serde(default)]
    pub renderers: Vec<String>,
    /// What the extension itself says it may do, when it says anything: a `capabilities` export
    /// beside its default one.
    #[serde(default)]
    pub capabilities: Option<Vec<String>>,
    /// The GUI views the extension registered through `micro.gui` (desktop app only).
    #[serde(default)]
    pub gui: crate::gui::GuiRegistrations,
}

/// An MCP server an extension added.
#[derive(Debug, Clone, Deserialize)]
pub struct RegisteredMcpServer {
    pub name: String,
    /// The server in the shape of an `mcpServers` entry of `mcp.json`.
    pub config: Value,
}

/// A provider an extension declared, or one it changed.
#[derive(Debug, Clone, Deserialize)]
pub struct RegisteredProvider {
    pub name: String,
    /// The provider as pi's `registerProvider` describes it.
    pub config: Value,
}

/// A virtual model as `registerVirtualModel` describes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RegisteredVirtualModel {
    /// The provider it is listed under, which may be one with physical models or none at all.
    pub provider: String,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// The levels offered for selection, which mean whatever the router makes of them.
    #[serde(default = "only_off", rename = "thinkingLevels")]
    pub thinking_levels: Vec<String>,
    /// Shown before the first response, when the extension says.
    #[serde(default, rename = "contextWindow")]
    pub context_window: Option<u32>,
    #[serde(default, rename = "maxTokens")]
    pub max_tokens: Option<u32>,
    /// The input types offered for selection.
    #[serde(default = "text_and_images")]
    pub input: Vec<String>,
}

fn only_off() -> Vec<String> {
    vec!["off".to_string()]
}

fn text_and_images() -> Vec<String> {
    vec!["text".to_string(), "image".to_string()]
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RegisteredTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub parameters: Value,
    /// A human-readable name for a UI to show instead of `name`.
    #[serde(default)]
    pub label: Option<String>,
    /// A one-line summary for the "Available tools" section of a system prompt, and the guideline
    /// bullets that go with it.
    #[serde(default)]
    pub prompt_snippet: Option<String>,
    #[serde(default)]
    pub prompt_guidelines: Vec<String>,
    /// A provider-side sampling directive for this tool's arguments.
    #[serde(default)]
    pub constrained_sampling: Option<Value>,

    #[serde(default)]
    pub render_shell: Option<String>,
    /// `"sequential"` or `"parallel"`.
    #[serde(default)]
    pub execution_mode: Option<String>,
    /// `"direct"`, `"model-only"`, `"codemode"`, `"deferred"`, or `"hidden"`.
    #[serde(default)]
    pub exposure: Option<String>,
    /// `{ name, description?, instructions? }`.
    #[serde(default)]
    pub namespace: Option<Value>,
    /// MCP-style hints: `readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`.
    #[serde(default)]
    pub annotations: Option<Value>,
    /// The JSON Schema of the tool's `structuredContent`.
    #[serde(default)]
    pub output_schema: Option<Value>,
}

/// A call an extension's running tool asked micro to make on its behalf.
pub(crate) struct NestedRequest {
    /// The request the answer goes back to.
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: Value,
}

/// Where the nested calls of each running tool call are handed to it, by host call id.
pub(super) type NestedRequests =
    Arc<Mutex<HashMap<String, tokio::sync::mpsc::UnboundedSender<NestedRequest>>>>;

/// In-flight RPC responses indexed by request id. Uses `std::sync::Mutex` so RAII `Drop`
/// guards can deterministically clean up entries on timeout, write failure, or cancellation.
pub(super) type PendingMap = Arc<std::sync::Mutex<HashMap<String, oneshot::Sender<Value>>>>;

/// Where each session's questions go, by the name micro attached the session under.
pub(super) type Routes =
    Arc<std::sync::Mutex<HashMap<String, tokio::sync::mpsc::UnboundedSender<FromHost>>>>;

#[derive(Debug, Clone, Deserialize)]
pub struct RegisteredCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegisteredFlag {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub r#type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegisteredShortcut {
    pub key: String,
    #[serde(default)]
    pub description: String,
}

/// What loading produced: what was registered, and what would not load.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Loaded {
    #[serde(default)]
    pub extensions: Vec<Registered>,
    #[serde(default)]
    pub errors: Vec<LoadFailure>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoadFailure {
    pub path: String,
    pub error: String,
}

/// Something the host wants micro to do, or to answer.
#[derive(Debug, Clone, PartialEq)]
pub enum FromHost {
    /// An extension asked micro to do something.
    Action {
        action: String,
        extension: Option<String>,
        payload: Value,
    },
    /// An extension asked micro something and is waiting.
    Request {
        id: String,
        request: String,
        extension: Option<String>,
        payload: Value,
    },
    /// An extension wants the user asked something.
    Ui {
        id: Option<String>,
        extension: Option<String>,
        payload: Value,
    },

    ComponentChanged {
        component_id: String,
    },
    /// A GUI view instance changed.
    GuiPatch(crate::gui::GuiPatch),
    /// A GUI view threw while rendering or in an event handler.
    GuiError {
        instance_id: String,
        message: String,
        stack: Option<String>,
    },
    /// A GUI view set its tab title or badge.
    GuiTitle {
        instance_id: String,
        title: Option<String>,
        badge: Option<String>,
    },
    /// An extension's handler threw.
    Failed {
        path: String,
        event: String,
        error: String,
    },
}

/// What renderCall/renderResult are told about the tool call beyond their own first argument.
#[derive(Debug, Clone, Default)]
pub struct ToolRenderFields {
    pub tool_call_id: String,
    pub cwd: String,
    pub execution_started: bool,
    pub args_complete: bool,
    pub is_partial: bool,
    pub expanded: bool,
    pub show_images: bool,
    pub is_error: bool,
}

/// What running a tool's renderCall or renderResult answered back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTool {
    pub component_id: Option<String>,
    pub supported: bool,
    pub error: Option<String>,
}
