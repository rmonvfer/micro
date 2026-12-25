//! What plugins may see and do across threads and projects.
//!
//! Reading and acting on the harness goes through a backend the interface supplies. The desktop
//! app knows its open projects and threads and can start one, show a page, or open a panel; every
//! other interface has only the sessions on disk, and says plainly when it cannot do something.

use async_trait::async_trait;
use micro_session::SessionStore;
use serde_json::json;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;
use tokio::sync::broadcast;

/// Methods that only look.
pub const READ_METHODS: &[&str] = &[
    "projects.list",
    "projects.get_scope",
    "projects.git_info",
    "threads.list",
    "threads.get",
    "threads.get_entries",
    "threads.get_usage",
];

/// Methods that change something.
pub const CONTROL_METHODS: &[&str] = &[
    "threads.create",
    "threads.prompt",
    "threads.steer",
    "threads.abort",
    "threads.focus",
    "navigation.open_page",
    "navigation.open_surface",
    "navigation.close_surface",
    "navigation.open_builtin",
];

/// Who is asking.
#[derive(Debug, Clone, Default)]
pub struct Caller {
    /// The extension's entry file.
    pub extension: Option<String>,
    /// The plugin's package name, or the file it was loaded from.
    pub plugin: String,
}

#[async_trait]
pub trait HarnessBackend: Send + Sync {
    /// Run one harness method. Every method is named as the SDK names it (`threads.create`).
    async fn call(&self, method: &str, args: &Value, caller: &Caller) -> Result<Value, String>;
}

static BACKEND: RwLock<Option<Arc<dyn HarnessBackend>>> = RwLock::new(None);

/// Supply what answers harness methods, replacing the default that reads sessions from disk.
pub fn set_backend(backend: Arc<dyn HarnessBackend>) {
    *BACKEND
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(backend);
}

/// What answers harness methods now.
pub fn backend() -> Arc<dyn HarnessBackend> {
    resolve_backend(None)
}

/// Return the injected harness backend if provided, otherwise the process-global backend or disk fallback.
pub fn resolve_backend(injected: Option<&Arc<dyn HarnessBackend>>) -> Arc<dyn HarnessBackend> {
    if let Some(backend) = injected {
        return Arc::clone(backend);
    }
    BACKEND
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .unwrap_or_else(|| Arc::new(DiskBackend::default()))
}

/// What happened in a thread, as every session reports it.
#[derive(Debug, Clone)]
pub struct ThreadEvent {
    pub session_id: String,
    pub project_root: String,
    /// The extension-facing form of an agent event: `{ "event": name, "payload": {...} }`.
    pub event: Value,
}

impl ThreadEvent {
    pub fn to_json(&self) -> Value {
        json!({
            "sessionId": self.session_id,
            "projectRoot": self.project_root,
            "event": self.event,
        })
    }
}

fn bus() -> &'static broadcast::Sender<ThreadEvent> {
    static BUS: OnceLock<broadcast::Sender<ThreadEvent>> = OnceLock::new();
    BUS.get_or_init(|| broadcast::channel(1024).0)
}

/// Tell everyone listening what a thread just did.
pub fn publish_thread_event(event: ThreadEvent) {
    let _ = bus().send(event);
}

pub fn subscribe_thread_events() -> broadcast::Receiver<ThreadEvent> {
    bus().subscribe()
}

/// Whether anyone is listening, so a session does not copy every event for no one.
pub fn thread_events_wanted() -> bool {
    bus().receiver_count() > 0
}

fn scope_bus() -> &'static broadcast::Sender<Vec<String>> {
    static BUS: OnceLock<broadcast::Sender<Vec<String>>> = OnceLock::new();
    BUS.get_or_init(|| broadcast::channel(64).0)
}

/// Tell plugins which projects the sidebar is now scoped to.
pub fn publish_scope(project_roots: Vec<String>) {
    let _ = scope_bus().send(project_roots);
}

pub fn subscribe_scope() -> broadcast::Receiver<Vec<String>> {
    scope_bus().subscribe()
}

/// The branch and remote of a repository, or nothing when the folder is not one.
pub async fn git_info(root: &Path) -> Option<Value> {
    async fn git(root: &Path, args: &[&str]) -> Option<String> {
        let output = tokio::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .await
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|text| !text.is_empty())
    }
    let top = git(root, &["rev-parse", "--show-toplevel"]).await?;
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).await;
    let remote = git(root, &["config", "--get", "remote.origin.url"]).await;
    let repo = remote.as_deref().and_then(github_repo);
    Some(json!({
        "root": top,
        "branch": branch,
        "remote": remote,
        "repo": repo,
    }))
}

/// `owner/name` from a GitHub remote in either of its common spellings.
pub fn github_repo(remote: &str) -> Option<String> {
    let rest = remote
        .strip_prefix("git@github.com:")
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))
        .or_else(|| remote.strip_prefix("https://github.com/"))
        .or_else(|| remote.strip_prefix("http://github.com/"))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (parts.next().is_none() && !owner.is_empty() && !name.is_empty())
        .then(|| format!("{owner}/{name}"))
}

/// Sessions as the harness lists them.
pub fn thread_json(meta: &micro_session::SessionMeta, status: &str) -> Value {
    json!({
        "sessionId": meta.id,
        "title": meta.title,
        "projectRoot": meta.workspace,
        "model": meta.model_id,
        "createdAt": meta.created_at,
        "updatedAt": meta.updated_at,
        "messageCount": meta.message_count,
        "parent": meta.parent,
        "status": status,
    })
}

/// Tokens and dollars a session's ledger recorded.
pub fn usage_of(ledger: &[micro_session::LedgerLine]) -> Value {
    let (mut input, mut output, mut cache_read, mut cache_write, mut cost) =
        (0u64, 0u64, 0u64, 0u64, 0f64);
    for line in ledger {
        let Ok(event) = serde_json::to_value(&line.event) else {
            continue;
        };
        if let Some(usage) = event.get("usage") {
            let count = |name: &str| usage.get(name).and_then(Value::as_u64).unwrap_or_default();
            input += count("input");
            output += count("output");
            cache_read += count("cache_read");
            cache_write += count("cache_write");
        }
        if let Some(charged) = event.get("charged").and_then(Value::as_f64) {
            cost += charged;
        }
    }
    json!({
        "input": input,
        "output": output,
        "cacheRead": cache_read,
        "cacheWrite": cache_write,
        "totalTokens": input + output + cache_read + cache_write,
        "costUsd": cost,
    })
}

/// Answers what the sessions on disk can answer, and refuses the rest.
#[derive(Default)]
pub struct DiskBackend {
    store: Option<SessionStore>,
}

impl DiskBackend {
    pub fn with_store(store: SessionStore) -> DiskBackend {
        DiskBackend { store: Some(store) }
    }

    fn store(&self) -> Result<SessionStore, String> {
        match &self.store {
            Some(store) => Ok(store.clone()),
            None => SessionStore::from_env().map_err(|error| error.to_string()),
        }
    }
}

#[async_trait]
impl HarnessBackend for DiskBackend {
    async fn call(&self, method: &str, args: &Value, _caller: &Caller) -> Result<Value, String> {
        let text = |name: &str| args.get(name).and_then(Value::as_str);
        match method {
            "projects.list" => {
                let metas = self.store()?.list().await.map_err(|error| error.to_string())?;
                let mut projects: Vec<(String, i64, usize)> = Vec::new();
                for meta in metas {
                    let root = meta.workspace.display().to_string();
                    match projects.iter_mut().find(|(known, _, _)| *known == root) {
                        Some((_, last, count)) => {
                            *last = (*last).max(meta.updated_at);
                            *count += 1;
                        }
                        None => projects.push((root, meta.updated_at, 1)),
                    }
                }
                projects.sort_by_key(|item| std::cmp::Reverse(item.1));
                Ok(json!(projects
                    .into_iter()
                    .map(|(root, last, count)| json!({
                        "root": root,
                        "name": Path::new(&root).file_name().map(|name| name.to_string_lossy().into_owned()),
                        "threadCount": count,
                        "lastActive": last,
                    }))
                    .collect::<Vec<_>>()))
            }
            "projects.get_scope" => Ok(json!([])),
            "projects.git_info" => {
                let root = text("projectRoot").ok_or("`projectRoot` is missing")?;
                Ok(git_info(Path::new(root)).await.unwrap_or(Value::Null))
            }
            "threads.list" => {
                let store = self.store()?;
                let metas = match text("projectRoot") {
                    Some(root) => store.list_in(root).await,
                    None => store.list().await,
                }
                .map_err(|error| error.to_string())?;
                Ok(json!(metas.iter().map(|meta| thread_json(meta, "idle")).collect::<Vec<_>>()))
            }
            "threads.get" => {
                let id = text("sessionId").ok_or("`sessionId` is missing")?;
                match self.store()?.meta(id).await {
                    Ok(meta) => Ok(thread_json(&meta, "idle")),
                    Err(_) => Ok(Value::Null),
                }
            }
            "threads.get_entries" => {
                let id = text("sessionId").ok_or("`sessionId` is missing")?;
                let tree = self.store()?.read_tree(id).await.map_err(|error| error.to_string())?;
                let since = text("sinceEntryId");
                let mut entries: Vec<Value> = tree
                    .entries()
                    .iter()
                    .filter_map(|entry| serde_json::to_value(entry).ok())
                    .collect();
                if let Some(since) = since {
                    match entries.iter().position(|entry| entry["id"] == since) {
                        Some(index) => entries.drain(..=index).for_each(drop),
                        None => entries.clear(),
                    }
                }
                Ok(json!(entries))
            }
            "threads.get_usage" => {
                let id = text("sessionId").ok_or("`sessionId` is missing")?;
                let tree = self.store()?.read_tree(id).await.map_err(|error| error.to_string())?;
                Ok(usage_of(tree.ledger()))
            }
            other if CONTROL_METHODS.contains(&other) => Err(format!(
                "`{other}` needs the desktop app; this interface cannot start or steer threads or open views"
            )),
            other => Err(format!("micro has no harness method `{other}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_remotes_in_every_spelling_name_the_same_repository() {
        for remote in [
            "git@github.com:acme/app.git",
            "https://github.com/acme/app",
            "https://github.com/acme/app.git",
            "ssh://git@github.com/acme/app.git",
            "http://github.com/acme/app/",
        ] {
            assert_eq!(github_repo(remote).as_deref(), Some("acme/app"), "{remote}");
        }
        assert_eq!(github_repo("https://gitlab.com/acme/app.git"), None);
        assert_eq!(github_repo("https://github.com/acme"), None);
        assert_eq!(github_repo("https://github.com/acme/app/extra"), None);
    }

    #[tokio::test]
    async fn the_disk_backend_lists_projects_and_threads_from_saved_sessions() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("sessions"));
        let workspace = directory.path().join("app");
        std::fs::create_dir_all(&workspace).unwrap();
        let mut session = store.create(&workspace, "model").await.unwrap();
        session
            .append(&micro_types::Message::user("fix the cache"))
            .await
            .unwrap();
        let id = session.id().to_string();

        let backend = DiskBackend::with_store(store);
        let caller = Caller::default();
        let projects = backend
            .call("projects.list", &json!({}), &caller)
            .await
            .unwrap();
        assert_eq!(projects[0]["name"], "app");
        assert_eq!(projects[0]["threadCount"], 1);

        let threads = backend
            .call(
                "threads.list",
                &json!({ "projectRoot": workspace }),
                &caller,
            )
            .await
            .unwrap();
        assert_eq!(threads[0]["sessionId"], id);
        assert_eq!(threads[0]["title"], "fix the cache");

        let thread = backend
            .call("threads.get", &json!({ "sessionId": id }), &caller)
            .await
            .unwrap();
        assert_eq!(thread["messageCount"], 1);
        let missing = backend
            .call("threads.get", &json!({ "sessionId": "nope" }), &caller)
            .await
            .unwrap();
        assert_eq!(missing, Value::Null);

        let entries = backend
            .call("threads.get_entries", &json!({ "sessionId": id }), &caller)
            .await
            .unwrap();
        assert_eq!(entries.as_array().unwrap().len(), 1);
        let after = backend
            .call(
                "threads.get_entries",
                &json!({ "sessionId": id, "sinceEntryId": entries[0]["id"] }),
                &caller,
            )
            .await
            .unwrap();
        assert!(after.as_array().unwrap().is_empty());
        let usage = backend
            .call("threads.get_usage", &json!({ "sessionId": id }), &caller)
            .await
            .unwrap();
        assert_eq!(usage["totalTokens"], 0);
    }

    #[tokio::test]
    async fn acting_needs_the_desktop_app_and_unknown_methods_are_named() {
        let backend = DiskBackend::default();
        let caller = Caller::default();
        let refused = backend
            .call("threads.create", &json!({}), &caller)
            .await
            .unwrap_err();
        assert!(refused.contains("desktop app"), "{refused}");
        let unknown = backend
            .call("threads.teleport", &json!({}), &caller)
            .await
            .unwrap_err();
        assert!(unknown.contains("no harness method"), "{unknown}");
    }

    #[tokio::test]
    async fn thread_events_reach_every_subscriber() {
        let mut first = subscribe_thread_events();
        let mut second = subscribe_thread_events();
        publish_thread_event(ThreadEvent {
            session_id: "s1".into(),
            project_root: "/app".into(),
            event: json!({ "event": "turn_end" }),
        });
        assert_eq!(first.recv().await.unwrap().session_id, "s1");
        assert_eq!(
            second.recv().await.unwrap().to_json()["event"]["event"],
            "turn_end"
        );
    }

    #[test]
    fn a_ledger_is_summed_by_what_each_event_says_it_used() {
        assert_eq!(usage_of(&[])["totalTokens"], 0);
    }
}
