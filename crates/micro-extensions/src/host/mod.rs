//! The extension host process, and the protocol micro speaks to it.

mod process;
mod rpc;
mod types;

#[cfg(test)]
mod tests;

pub use process::install_host;
pub use process::which_bun;
pub use types::ContentJson;
pub use types::FromHost;
pub use types::LoadFailure;
pub use types::Loaded;
pub use types::Registered;
pub use types::RegisteredCommand;
pub use types::RegisteredFlag;
pub use types::RegisteredMcpServer;
pub use types::RegisteredProvider;
pub use types::RegisteredShortcut;
pub use types::RegisteredTool;
pub use types::RegisteredVirtualModel;
pub use types::RenderedTool;
pub use types::ToolRenderFields;

use process::extension_package_root;
use process::extension_read_roots;
use process::host_arguments;
use process::read_complaint;
use process::read_host;
use process::resolved;
use process::stop_child;
use process::with_complaint;
use process::write_line;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::process::Child;
use tokio::process::ChildStdin;
use tokio::sync::oneshot;
use tokio::sync::Mutex;
use types::NestedRequests;
use types::PendingMap;
use types::Routes;

/// How long a tool call may run before micro stops waiting for it.
const TOOL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// How long a live component may take to answer before it is treated as unreachable.
const COMPONENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a mention provider may take to answer a search or a resolve.
const GUI_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a host is given to finish its shutdown callback before it is stopped.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// A blocked protocol writer must not prevent the host from being reaped.
const SHUTDOWN_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);

/// What every handle on one running host shares: the process and everything waiting on it.
#[doc(hidden)]
pub struct Shared {
    child: Mutex<Child>,
    /// Behind its own lock, held only while a line is written.
    stdin: Arc<Mutex<ChildStdin>>,
    /// Answers waiting to be matched to the request that asked for them.
    pending: PendingMap,
    updates: Arc<Mutex<HashMap<String, micro_tools::Progress>>>,
    nested: NestedRequests,
    /// Tells a call still in flight to stop: a turn that was abandoned, or one that ran past
    /// `TOOL_TIMEOUT`.
    cancel: tokio::sync::mpsc::UnboundedSender<String>,
    _compatibility_links: crate::compat::CompatibilityLinks,
    next_id: std::sync::atomic::AtomicU64,
    routes: Routes,
}

/// A running host, or one session's view of a host that serves several.
///
/// A host started for one session is its own only handle. A host that serves many hands out one
/// handle per session with [`Host::attach`]: what a handle sends names its session, and what the
/// host asks on that session's behalf comes back to that handle alone. The handle returned by
/// `start` is the host's own: it hears what no session owns, such as views.
pub struct Host {
    shared: Arc<Shared>,
    /// Loaded extension registrations for this handle (copy-on-write via `Arc::make_mut`).
    loaded: Arc<Loaded>,
    /// The name this handle's session was attached under, when it is one.
    session: Option<String>,
    /// What the host said that micro has to act on, until somebody takes it.
    incoming: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<FromHost>>>,
}

impl std::ops::Deref for Host {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.shared
    }
}

impl Host {
    /// Start the host and load these extensions.
    pub async fn start(
        home: &Path,
        paths: &[PathBuf],
        workspace: &Path,
        has_ui: bool,
        trusted: bool,
        mode: &str,
    ) -> Result<Host, String> {
        if paths.is_empty() {
            return Err("no extensions to load".to_string());
        }
        let runtime = which_bun().ok_or_else(|| {
            "bun is not on the path, so extensions cannot run. Install it from https://bun.sh"
                .to_string()
        })?;

        let script = install_host(home)?;

        let home = &std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
        let script = std::fs::canonicalize(&script).unwrap_or(script);

        let compat_node_modules = crate::compat::install(home)?;
        let node_path = crate::compat::node_path(home, &compat_node_modules)?;
        let workspace_compat = crate::compat::install(&workspace.join(".micro"))?;
        let mut readable_roots = extension_read_roots(home, paths, workspace);
        readable_roots.push(compat_node_modules.clone());
        readable_roots.push(workspace_compat);
        readable_roots.push(workspace.to_path_buf());
        let sandbox = micro_sandbox::Sandbox::extension_host(&runtime, readable_roots);
        if !sandbox.is_enforced() {
            return Err(
                "extensions are disabled because this platform cannot confine the Bun host"
                    .to_string(),
            );
        }
        let package_roots: Vec<PathBuf> = paths
            .iter()
            .filter_map(|path| extension_package_root(path, workspace))
            .collect();
        let compatibility_links =
            crate::compat::link_into(&compat_node_modules, package_roots.iter())?;
        let runtime_name = runtime.to_string_lossy().into_owned();
        let wrapped = sandbox.wrap(&runtime_name, host_arguments(&script, home), home);
        if !wrapped.enforced {
            return Err(
                "extensions are disabled because the Bun host would be unconfined".to_string(),
            );
        }
        let mut command = tokio::process::Command::new(&wrapped.program);
        command
            .args(&wrapped.args)
            .current_dir(&wrapped.cwd)
            .kill_on_drop(true)
            .env_clear();
        for (name, value) in &wrapped.env {
            command.env(name, value);
        }
        let mut child = command
            .env("NODE_PATH", node_path)
            .env("HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot start the extension host: {error}"))?;

        let stdin = child.stdin.take().ok_or("the host has no stdin")?;
        let stdin = Arc::new(Mutex::new(stdin));
        let stdout = child.stdout.take().ok_or("the host has no stdout")?;

        let complaint = Arc::new(Mutex::new(String::new()));
        let complaining = child
            .stderr
            .take()
            .map(|stderr| tokio::spawn(read_complaint(stderr, Arc::clone(&complaint))));

        let pending: PendingMap = Arc::new(std::sync::Mutex::new(HashMap::new()));
        let updates: Arc<Mutex<HashMap<String, micro_tools::Progress>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let nested: NestedRequests = Arc::new(Mutex::new(HashMap::new()));
        let (sender, incoming) = tokio::sync::mpsc::unbounded_channel();
        let (loaded_sender, loaded_receiver) = oneshot::channel();
        let routes: Routes = Arc::new(std::sync::Mutex::new(HashMap::new()));

        tokio::spawn(read_host(
            stdout,
            Arc::clone(&pending),
            Arc::clone(&updates),
            Arc::clone(&nested),
            sender,
            Arc::clone(&routes),
            loaded_sender,
        ));

        let (cancel, mut cancelled) = tokio::sync::mpsc::unbounded_channel::<String>();
        {
            let stdin = Arc::clone(&stdin);
            tokio::spawn(async move {
                while let Some(id) = cancelled.recv().await {
                    let _ = write_line(
                        &mut *stdin.lock().await,
                        &serde_json::json!({ "type": "abort_tool", "id": id }),
                    )
                    .await;
                }
            });
        }

        let listed: Vec<String> = paths.iter().map(|path| resolved(path)).collect();
        if let Err(error) = write_line(
            &mut *stdin.lock().await,
            &serde_json::json!({
                "type": "load",
                "paths": listed,
                "cwd": resolved(workspace),
                "has_ui": has_ui,
                "trusted": trusted,
                "mode": mode,
            }),
        )
        .await
        {
            stop_child(&mut child).await;
            return Err(error);
        }

        let loaded = match tokio::time::timeout(TOOL_TIMEOUT, loaded_receiver).await {
            Ok(Ok(loaded)) => loaded,
            Ok(Err(_)) => {
                let error = with_complaint(
                    "the extension host stopped while loading",
                    &complaint,
                    complaining,
                )
                .await;
                stop_child(&mut child).await;
                return Err(error);
            }
            Err(_) => {
                let error = with_complaint(
                    "the extension host did not finish loading",
                    &complaint,
                    complaining,
                )
                .await;
                stop_child(&mut child).await;
                return Err(error);
            }
        };

        Ok(Host {
            shared: Arc::new(Shared {
                child: Mutex::new(child),
                stdin,
                pending,
                updates,
                nested,
                cancel,
                _compatibility_links: compatibility_links,
                next_id: std::sync::atomic::AtomicU64::new(0),
                routes,
            }),
            loaded: Arc::new(loaded),
            session: None,
            incoming: Mutex::new(Some(incoming)),
        })
    }

    /// Write one message to the host, naming this handle's session in it when it has one.
    pub(super) async fn write(&self, message: &impl Serialize) -> Result<(), String> {
        let mut message = serde_json::to_value(message).map_err(|error| error.to_string())?;
        if let (Some(session), Some(object)) = (&self.session, message.as_object_mut()) {
            object
                .entry("session")
                .or_insert_with(|| Value::String(session.clone()));
        }
        write_line(&mut *self.stdin.lock().await, &message).await
    }

    /// Start serving another session from this host, and hand back that session's handle.
    ///
    /// `name` tells sessions apart for as long as they are attached; the real session id may not
    /// exist yet, and is given later by [`Host::bind_session`].
    pub async fn attach(
        &self,
        name: &str,
        workspace: &Path,
        trusted: bool,
        has_ui: bool,
    ) -> Result<Host, String> {
        let (sender, incoming) = tokio::sync::mpsc::unbounded_channel();
        {
            let mut routes = self
                .routes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if routes.contains_key(name) {
                return Err(format!("a session is already attached as `{name}`"));
            }
            routes.insert(name.to_string(), sender);
        }
        let attached = Host {
            shared: Arc::clone(&self.shared),
            loaded: Arc::clone(&self.loaded),
            session: Some(name.to_string()),
            incoming: Mutex::new(Some(incoming)),
        };
        if let Err(error) = attached
            .write(&serde_json::json!({
                "type": "session_open",
                "cwd": resolved(workspace),
                "trusted": trusted,
                "has_ui": has_ui,
            }))
            .await
        {
            self.forget_route(name);
            return Err(error);
        }
        Ok(attached)
    }

    fn forget_route(&self, name: &str) {
        self.routes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(name);
    }

    /// Say which real session this attachment is, once it exists.
    pub async fn bind_session(&self, session_id: &str) -> Result<(), String> {
        if self.session.is_none() {
            return Ok(());
        }
        self.write(&serde_json::json!({ "type": "session_bind", "session_id": session_id }))
            .await
    }

    /// The name this handle's session was attached under, when it is a session's handle.
    pub fn attached_as(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// How many sessions are attached to this host.
    pub fn attached_sessions(&self) -> usize {
        self.routes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Send the host a message of the app's own, such as an event no session owns.
    pub async fn push(&self, message: Value) -> Result<(), String> {
        self.write(&message).await
    }

    pub fn loaded(&self) -> &Loaded {
        &self.loaded
    }

    /// Drop every registration an extension was not granted, and say what was refused.
    pub fn retain_granted(&mut self, grants: &crate::Grants) -> Vec<String> {
        let loaded = Arc::make_mut(&mut self.loaded);
        retain_granted_in_loaded(loaded, grants)
    }

    /// Every tool the extensions registered, as the model will see them.
    pub fn tools(&self) -> Vec<RegisteredTool> {
        self.loaded
            .extensions
            .iter()
            .flat_map(|extension| extension.tools.iter().cloned())
            .collect()
    }

    /// Every MCP server the extensions added while they loaded, with the extension that added it.
    pub fn mcp_servers(&self) -> Vec<(String, RegisteredMcpServer)> {
        self.loaded
            .extensions
            .iter()
            .flat_map(|extension| {
                extension
                    .mcp_servers
                    .iter()
                    .map(|server| (extension.path.clone(), server.clone()))
            })
            .collect()
    }

    /// Every flag the extensions declared.
    pub fn flags(&self) -> Vec<RegisteredFlag> {
        self.loaded
            .extensions
            .iter()
            .flat_map(|extension| extension.flags.iter().cloned())
            .collect()
    }

    /// Whether anything registered a way to draw this kind of message.
    pub fn draws(&self, custom_type: &str) -> bool {
        self.loaded
            .extensions
            .iter()
            .any(|extension| extension.renderers.iter().any(|kind| kind == custom_type))
    }

    /// Every provider they declared.
    pub fn providers(&self) -> Vec<RegisteredProvider> {
        self.loaded
            .extensions
            .iter()
            .flat_map(|extension| extension.providers.iter().cloned())
            .collect()
    }

    /// Every virtual model they registered. A later registration of the same provider and id
    /// replaces an earlier one.
    pub fn virtual_models(&self) -> Vec<RegisteredVirtualModel> {
        let mut models: Vec<RegisteredVirtualModel> = Vec::new();
        for model in self
            .loaded
            .extensions
            .iter()
            .flat_map(|extension| extension.virtual_models.iter().cloned())
        {
            models.retain(|known| !(known.provider == model.provider && known.id == model.id));
            models.push(model);
        }
        models
    }

    /// Whether any extension handles `event`, so micro can skip the work of telling them.
    pub fn listens_to(&self, event: &str) -> bool {
        self.loaded
            .extensions
            .iter()
            .any(|extension| extension.events.iter().any(|handled| handled == event))
    }

    /// Every command they registered.
    pub fn commands(&self) -> Vec<RegisteredCommand> {
        self.loaded
            .extensions
            .iter()
            .flat_map(|extension| extension.commands.iter().cloned())
            .collect()
    }

    /// Take the stream of things the host wants micro to do.
    pub async fn take_asks(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<FromHost>> {
        self.incoming.lock().await.take()
    }

    /// Tell the extensions the session is over, and let the process go.
    pub async fn shutdown(&self, reason: &str) {
        // A session leaving a host that serves others only closes its own side.
        if let Some(name) = &self.session {
            let _ = tokio::time::timeout(
                SHUTDOWN_WRITE_TIMEOUT,
                self.write(&serde_json::json!({ "type": "session_close", "reason": reason })),
            )
            .await;
            self.forget_route(name);
            return;
        }
        let _ = tokio::time::timeout(SHUTDOWN_WRITE_TIMEOUT, async {
            self.write(&serde_json::json!({ "type": "shutdown", "reason": reason }))
                .await
        })
        .await;

        let mut child = self.child.lock().await;
        let _ = tokio::time::timeout(SHUTDOWN_GRACE, child.wait()).await;
        stop_child(&mut child).await;
    }

    pub(super) fn claim_id(&self) -> String {
        let next = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("micro-{next}")
    }
}

/// Strip every registration an extension was not granted from `loaded`, returning refusal notices.
pub(crate) fn retain_granted_in_loaded(loaded: &mut Loaded, grants: &crate::Grants) -> Vec<String> {
    let mut refused = Vec::new();
    for extension in &mut loaded.extensions {
        let Some(grant) = grants.grant(Some(&extension.path)) else {
            continue;
        };
        let mut refuse = |kind: &str, named: Vec<String>| {
            if !named.is_empty() {
                refused.push(format!(
                    "{} registered {kind} without asking for the `{kind}` capability, so {} left out: {}",
                    grant.name,
                    match named.len() {
                        1 => "it was",
                        _ => "they were",
                    },
                    named.join(", "),
                ));
            }
        };

        if !grant.allows(crate::Capability::Tools) {
            refuse(
                "tools",
                extension.tools.drain(..).map(|tool| tool.name).collect(),
            );
        }
        if !grant.allows(crate::Capability::Commands) {
            refuse(
                "commands",
                extension
                    .commands
                    .drain(..)
                    .map(|command| command.name)
                    .collect(),
            );
        }
        if !grant.allows(crate::Capability::Flags) {
            refuse(
                "flags",
                extension.flags.drain(..).map(|flag| flag.name).collect(),
            );
        }
        if !grant.allows(crate::Capability::Providers) {
            refuse(
                "providers",
                extension
                    .providers
                    .drain(..)
                    .map(|provider| provider.name)
                    .collect(),
            );
            refuse(
                "providers",
                extension
                    .virtual_models
                    .drain(..)
                    .map(|model| format!("{}/{}", model.provider, model.id))
                    .collect(),
            );
        }
        if !grant.allows(crate::Capability::McpServers) {
            refuse(
                "mcp_servers",
                extension
                    .mcp_servers
                    .drain(..)
                    .map(|server| server.name)
                    .collect(),
            );
        }
        if !grant.allows(crate::Capability::Events) {
            refuse("events", std::mem::take(&mut extension.events));
        }
        if !grant.allows(crate::Capability::Ui) {
            let mut ui_items: Vec<String> = std::mem::take(&mut extension.renderers);
            ui_items.extend(extension.shortcuts.drain(..).map(|shortcut| shortcut.key));
            refuse("ui", ui_items);
        }
        if !grant.allows(crate::Capability::Gui) {
            let mut gui_items = Vec::new();
            gui_items.append(&mut extension.gui.pages);
            gui_items.append(&mut extension.gui.surfaces);
            gui_items.append(&mut extension.gui.thread_details);
            gui_items.append(&mut extension.gui.tool_renderers);
            gui_items.append(&mut extension.gui.mentions);
            refuse("gui", gui_items);
        }
    }
    refused
}
