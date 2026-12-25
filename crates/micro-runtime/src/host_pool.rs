//! One extension host for many sessions.
//!
//! Starting a Bun process for every thread costs a process each and keeps what a plugin knows
//! apart in as many places. The pool starts hosts that serve every session that wants them:
//!
//! - the **global host** loads the plugins the user installed, and serves every session in a
//!   project that adds none of its own;
//! - a **project host** loads the global plugins and the project's own, and serves the sessions
//!   in that one project.
//!
//! A session is attached to exactly one of them and keeps a handle of its own, so what it asks
//! comes back to it alone. What belongs to no session, such as the views a plugin draws, is heard
//! by the pool.

use crate::extensions::Broker;
use micro_extensions::FromHost;
use micro_extensions::Grants;
use micro_extensions::Host;
use serde_json::json;
use serde_json::Value;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// Which host a session is served by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PoolKey {
    Global,
    Project(PathBuf),
}

/// A host the pool started.
pub struct Pooled {
    pub key: PoolKey,
    /// The host's own handle, which hears what no session owns.
    pub host: Arc<Host>,
    pub grants: Arc<Grants>,
    pub notices: Vec<String>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Pooled {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// A session's place on a pooled host.
pub struct Attachment {
    /// The session's own handle.
    pub host: Arc<Host>,
    pub grants: Arc<Grants>,
    pub notices: Vec<String>,
    pub pooled: Arc<Pooled>,
}

/// Every host the app has started.
pub struct HostPool {
    mode: String,
    hosts: Mutex<HashMap<(PoolKey, bool), Arc<Pooled>>>,
    attached: AtomicU64,
    /// Counts the hosts started, so whoever shows what plugins offer knows to look again.
    started: tokio::sync::watch::Sender<u64>,
    gui_sink: Option<Arc<dyn crate::gui_bridge::GuiSink>>,
    harness_backend: Option<Arc<dyn crate::harness::HarnessBackend>>,
}

impl std::fmt::Debug for HostPool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HostPool")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

/// Whether sessions share hosts. `MICRO_SHARED_EXTENSION_HOST=0` gives each session a host of its
/// own, as every release before the pool did, for a plugin that reads the workspace directly.
pub fn sharing_enabled() -> bool {
    !matches!(
        std::env::var("MICRO_SHARED_EXTENSION_HOST").ok().as_deref(),
        Some("0") | Some("false") | Some("off")
    )
}

fn same(left: &[PathBuf], right: &[PathBuf]) -> bool {
    left.iter().collect::<HashSet<_>>() == right.iter().collect::<HashSet<_>>()
}

impl HostPool {
    /// A pool whose hosts run in this mode, such as `gui`.
    pub fn new(mode: &str) -> Arc<HostPool> {
        Self::with_services(mode, None, None)
    }

    /// A pool with explicitly injected GUI sink and harness backend services (avoiding process globals).
    pub fn with_services(
        mode: &str,
        gui_sink: Option<Arc<dyn crate::gui_bridge::GuiSink>>,
        harness_backend: Option<Arc<dyn crate::harness::HarnessBackend>>,
    ) -> Arc<HostPool> {
        Arc::new(HostPool {
            mode: mode.to_string(),
            hosts: Mutex::new(HashMap::new()),
            attached: AtomicU64::new(0),
            started: tokio::sync::watch::channel(0).0,
            gui_sink,
            harness_backend,
        })
    }

    /// A receiver that changes each time a host starts.
    pub fn started(&self) -> tokio::sync::watch::Receiver<u64> {
        self.started.subscribe()
    }

    pub fn mode(&self) -> &str {
        &self.mode
    }

    /// Every host started so far.
    pub async fn hosts(&self) -> Vec<Arc<Pooled>> {
        self.hosts.lock().await.values().cloned().collect()
    }

    /// The host for a key, if it has been started.
    pub async fn get(&self, key: &PoolKey) -> Option<Arc<Pooled>> {
        let hosts = self.hosts.lock().await;
        hosts
            .get(&(key.clone(), true))
            .or_else(|| hosts.get(&(key.clone(), false)))
            .cloned()
    }

    /// Which host serves a project: one of its own when the project adds plugins to the global
    /// ones, otherwise the global host.
    pub fn key_for(root: &Path, project_paths: &[PathBuf], global_paths: &[PathBuf]) -> PoolKey {
        match same(project_paths, global_paths) {
            true => PoolKey::Global,
            false => PoolKey::Project(root.to_path_buf()),
        }
    }

    /// Start the global host if there is anything for it to load and it is not running yet.
    pub async fn ensure_global(
        self: &Arc<HostPool>,
        settings: &micro_config::Settings,
        global_paths: Vec<PathBuf>,
        roots: &[(PathBuf, String)],
    ) -> Option<Arc<Pooled>> {
        self.ensure(PoolKey::Global, true, global_paths, settings, roots)
            .await
    }

    /// Restart the global host after extensions are installed or removed.
    pub async fn reload_global(
        self: &Arc<HostPool>,
        settings: &micro_config::Settings,
        global_paths: Vec<PathBuf>,
        roots: &[(PathBuf, String)],
    ) -> Option<Arc<Pooled>> {
        {
            let mut hosts = self.hosts.lock().await;
            for trusted in [true, false] {
                if let Some(old) = hosts.remove(&(PoolKey::Global, trusted)) {
                    for task in &old.tasks {
                        task.abort();
                    }
                }
            }
        }
        let started = self
            .ensure(PoolKey::Global, true, global_paths, settings, roots)
            .await;
        if started.is_none() {
            self.started.send_modify(|count| *count += 1);
        }
        started
    }

    async fn ensure(
        self: &Arc<HostPool>,
        key: PoolKey,
        trusted: bool,
        paths: Vec<PathBuf>,
        settings: &micro_config::Settings,
        roots: &[(PathBuf, String)],
    ) -> Option<Arc<Pooled>> {
        let mut hosts = self.hosts.lock().await;
        let cache_key = (key.clone(), trusted);
        if let Some(running) = hosts.get(&cache_key) {
            return Some(Arc::clone(running));
        }
        if paths.is_empty() {
            return None;
        }
        let home = micro_dirs::data_dir().unwrap_or_default();
        let workspace = match &key {
            PoolKey::Global => home.clone(),
            PoolKey::Project(root) => root.clone(),
        };
        let started = crate::runtime::start_extension_host(
            &home, &paths, &workspace, false, trusted, &self.mode, settings, roots,
        )
        .await;
        let (host, grants, notices) = started?;
        let grants = Arc::new(grants);
        let host = Arc::new(host);
        let app = tokio::spawn(serve_app(
            Arc::clone(&host),
            Arc::clone(&grants),
            self.gui_sink.clone(),
            self.harness_backend.clone(),
        ));
        let pooled = Arc::new(Pooled {
            key,
            host,
            grants,
            notices,
            tasks: vec![app],
        });
        hosts.insert(cache_key, Arc::clone(&pooled));
        self.started.send_modify(|count| *count += 1);
        Some(pooled)
    }

    /// Attach a session to the host that serves its project, starting that host if needed.
    #[allow(clippy::too_many_arguments)]
    pub async fn attach(
        self: &Arc<HostPool>,
        root: &Path,
        project_paths: Vec<PathBuf>,
        global_paths: Vec<PathBuf>,
        trusted: bool,
        has_ui: bool,
        settings: &micro_config::Settings,
        roots: &[(PathBuf, String)],
    ) -> Option<Attachment> {
        let key = HostPool::key_for(root, &project_paths, &global_paths);
        let (paths, host_trusted) = match &key {
            // The global host only loads the user's own installed plugins (never project code);
            // each attached session still carries its own `trusted` flag via `host.attach(...)`.
            PoolKey::Global => (global_paths, true),
            // A project host loads the project's own extensions, so never promote `trusted = false`.
            PoolKey::Project(_) => (project_paths, trusted),
        };
        let pooled = self
            .ensure(key, host_trusted, paths, settings, roots)
            .await?;
        let name = format!("session-{}", self.attached.fetch_add(1, Ordering::Relaxed));
        match pooled.host.attach(&name, root, trusted, has_ui).await {
            Ok(handle) => Some(Attachment {
                host: Arc::new(handle),
                grants: Arc::clone(&pooled.grants),
                notices: pooled.notices.clone(),
                pooled,
            }),
            Err(error) => {
                eprintln!("note: a session could not use the extension host: {error}");
                None
            }
        }
    }
}

/// Answer what the host asks for itself: the platform's requests, the views, and the
/// subscriptions a view takes out.
async fn serve_app(
    host: Arc<Host>,
    grants: Arc<Grants>,
    gui_sink: Option<Arc<dyn crate::gui_bridge::GuiSink>>,
    harness_backend: Option<Arc<dyn crate::harness::HarnessBackend>>,
) {
    let Some(mut asks) = host.take_asks().await else {
        return;
    };
    let broker = Broker {
        grants,
        crossings: None,
    };
    let mut relays = Relays::default();
    while let Some(asked) = asks.recv().await {
        match asked {
            FromHost::Request {
                id,
                request,
                extension,
                payload,
            } => {
                let answer = answer_app(
                    &host,
                    &broker,
                    &mut relays,
                    &request,
                    &payload,
                    extension.as_deref(),
                    gui_sink.as_ref(),
                    harness_backend.as_ref(),
                )
                .await;
                if host.answer(&id, answer).await.is_err() {
                    break;
                }
            }
            FromHost::Ui { id, payload, .. } => {
                // A plugin with no session has no one to ask; say so rather than hang it.
                if let Some(id) = id {
                    let method = payload
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if method == "notify" {
                        crate::gui_bridge::notice_to(
                            gui_sink.as_ref(),
                            payload
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            None,
                        );
                    }
                    if host
                        .answer(&id, json!({ "cancelled": true }))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
            FromHost::Failed { path, event, error } => {
                eprintln!("note: {path} failed handling {event}: {error}");
            }
            gui @ (FromHost::GuiPatch(_)
            | FromHost::GuiError { .. }
            | FromHost::GuiTitle { .. }) => {
                if let (
                    FromHost::GuiError {
                        instance_id,
                        message,
                        ..
                    },
                    None,
                ) = (&gui, crate::gui_bridge::resolve_sink(gui_sink.as_ref()))
                {
                    eprintln!("note: extension view {instance_id} failed: {message}");
                }
                crate::gui_bridge::dispatch_to(gui_sink.as_ref(), gui);
            }
            FromHost::Action { .. } | FromHost::ComponentChanged { .. } => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn answer_app(
    host: &Arc<Host>,
    broker: &Broker,
    relays: &mut Relays,
    request: &str,
    payload: &Value,
    extension: Option<&str>,
    gui_sink: Option<&Arc<dyn crate::gui_bridge::GuiSink>>,
    harness_backend: Option<&Arc<dyn crate::harness::HarnessBackend>>,
) -> Value {
    if let Some(answer) = relay_request(host, broker, relays, request, payload, extension) {
        return answer;
    }
    let notice = |title: String, detail: Option<String>| {
        crate::gui_bridge::notice_to(gui_sink, title, detail);
    };
    match crate::plugin_platform::Platform::shared()
        .handle_with_backend(
            request,
            payload,
            extension,
            broker,
            &notice,
            harness_backend,
        )
        .await
    {
        Some(answer) => answer,
        None => {
            json!({ "error": format!("`{request}` needs a session, and a plugin's views have none") })
        }
    }
}

/// What a plugin subscribed to and is being told about, so it can be cancelled.
#[derive(Default)]
pub struct Relays {
    tasks: HashMap<String, JoinHandle<()>>,
}

impl Drop for Relays {
    fn drop(&mut self) {
        for task in self.tasks.values() {
            task.abort();
        }
    }
}

/// Take out or cancel a subscription to what the harness announces. `None` when the request is
/// not about subscriptions.
///
/// `topic` is `threads`, with an optional filter of `sessionId` and `projectRoot`, or `links`.
/// Each event reaches the plugin as a `harness_event` message.
pub fn relay_request(
    host: &Arc<Host>,
    broker: &Broker,
    relays: &mut Relays,
    request: &str,
    payload: &Value,
    extension: Option<&str>,
) -> Option<Value> {
    use micro_extensions::Capability;
    if !matches!(request, "harness_subscribe" | "harness_unsubscribe") {
        return None;
    }
    if !broker.allows(extension, Capability::HarnessRead, request) {
        return Some(json!({ "error": broker.refusal(extension, Capability::HarnessRead) }));
    }
    let subscription = payload
        .get("subscription")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if subscription.is_empty() {
        return Some(json!({ "error": "`subscription` is missing" }));
    }
    if request == "harness_unsubscribe" {
        if let Some(task) = relays.tasks.remove(&subscription) {
            task.abort();
        }
        return Some(json!({ "ok": true }));
    }
    let weak = Arc::downgrade(host);
    let topic = payload
        .get("topic")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let filter = payload.get("filter").cloned().unwrap_or(Value::Null);
    let id = subscription.clone();
    let task = match topic {
        "threads" => {
            let mut events = crate::harness::subscribe_thread_events();
            let session = filter
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_string);
            let project = filter
                .get("projectRoot")
                .and_then(Value::as_str)
                .map(str::to_string);
            tokio::spawn(async move {
                loop {
                    let event = match events.recv().await {
                        Ok(event) => event,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => return,
                    };
                    if session
                        .as_deref()
                        .is_some_and(|wanted| wanted != event.session_id)
                        || project
                            .as_deref()
                            .is_some_and(|wanted| wanted != event.project_root)
                    {
                        continue;
                    }
                    let Some(host) = weak.upgrade() else {
                        return;
                    };
                    let sent = host
                        .push(json!({
                            "type": "harness_event",
                            "subscription": id,
                            "topic": "threads",
                            "data": event.to_json(),
                        }))
                        .await;
                    if sent.is_err() {
                        return;
                    }
                }
            })
        }
        "links" => {
            let Some(links) = crate::plugin_platform::Platform::shared().links() else {
                return Some(json!({ "error": "micro has no data directory to keep links in" }));
            };
            let mut changes = links.subscribe();
            tokio::spawn(async move {
                loop {
                    let change = match changes.recv().await {
                        Ok(change) => change,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => return,
                    };
                    let Some(host) = weak.upgrade() else {
                        return;
                    };
                    let sent = host
                        .push(json!({
                            "type": "harness_event",
                            "subscription": id,
                            "topic": "links",
                            "data": change.to_json(),
                        }))
                        .await;
                    if sent.is_err() {
                        return;
                    }
                }
            })
        }
        "scope" => {
            let mut scopes = crate::harness::subscribe_scope();
            tokio::spawn(async move {
                loop {
                    let roots = match scopes.recv().await {
                        Ok(roots) => roots,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => return,
                    };
                    let Some(host) = weak.upgrade() else {
                        return;
                    };
                    let sent = host
                        .push(json!({
                            "type": "harness_event",
                            "subscription": id,
                            "topic": "scope",
                            "data": { "projectRoots": roots },
                        }))
                        .await;
                    if sent.is_err() {
                        return;
                    }
                }
            })
        }
        other => return Some(json!({ "error": format!("there is no topic `{other}`") })),
    };
    if let Some(previous) = relays.tasks.insert(subscription, task) {
        previous.abort();
    }
    Some(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_project_that_adds_nothing_is_served_by_the_global_host() {
        let global = paths(&["/home/ext/a.ts", "/home/ext/b.ts"]);
        let same_in_another_order = paths(&["/home/ext/b.ts", "/home/ext/a.ts"]);
        assert_eq!(
            HostPool::key_for(Path::new("/work/app"), &same_in_another_order, &global),
            PoolKey::Global
        );
    }

    #[test]
    fn a_project_with_plugins_of_its_own_gets_a_host_of_its_own() {
        let global = paths(&["/home/ext/a.ts"]);
        let project = paths(&["/work/app/.micro/extensions/local.ts", "/home/ext/a.ts"]);
        assert_eq!(
            HostPool::key_for(Path::new("/work/app"), &project, &global),
            PoolKey::Project(PathBuf::from("/work/app"))
        );
    }

    #[test]
    fn sharing_can_be_switched_off_from_the_environment() {
        // The default, with the variable unset in the test environment, is to share.
        if std::env::var_os("MICRO_SHARED_EXTENSION_HOST").is_none() {
            assert!(sharing_enabled());
        }
    }
}
