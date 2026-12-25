//! Which things each thread is working on: an issue, a pull request, a deployment.
//!
//! Plugins link a thread to an entity of their own (`kind` names the namespace, `key` the stable
//! identity), and ask in both directions: what is this thread linked to, and which threads work on
//! this entity. The index is shared by every interface, so a link made from a terminal tool shows
//! up in the desktop app.

use super::store::PluginStore;
use serde_json::json;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::broadcast;

const MAX_KEY: usize = 512;
const MAX_TEXT: usize = 2048;
const MAX_METADATA_BYTES: usize = 16 * 1024;
const CHANGES_BACKLOG: usize = 256;

/// One thread linked to one entity.
#[derive(Debug, Clone, PartialEq)]
pub struct EntityLink {
    pub session_id: String,
    /// The namespace the entity lives in, such as `issue` or `pr`.
    pub kind: String,
    /// The stable identity, such as `github:acme/app#42`.
    pub key: String,
    /// What a person calls it, such as `#42`.
    pub display_key: String,
    pub title: String,
    pub url: Option<String>,
    /// A status token a view may tint by, such as `open`, `closed` or `merged`.
    pub state: Option<String>,
    pub metadata: Value,
    pub project_root: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub linked_at: i64,
}

impl EntityLink {
    /// A link as a plugin describes it, for a session.
    pub fn from_json(
        session_id: &str,
        project_root: Option<&str>,
        value: &Value,
    ) -> Result<EntityLink, String> {
        let text = |name: &str, limit: usize| -> Result<Option<String>, String> {
            match value.get(name) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(text)) if text.len() <= limit => Ok(Some(text.clone())),
                Some(Value::String(_)) => Err(format!("`{name}` is longer than {limit} bytes")),
                Some(_) => Err(format!("`{name}` must be text")),
            }
        };
        let kind = text("kind", 64)?.filter(|kind| !kind.trim().is_empty());
        let key = text("key", MAX_KEY)?.filter(|key| !key.trim().is_empty());
        let (Some(kind), Some(key)) = (kind, key) else {
            return Err("a link needs a `kind` and a `key`".to_string());
        };
        if !kind
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | '.'))
        {
            return Err("`kind` may hold only letters, digits, `-`, `_` and `.`".to_string());
        }
        let metadata = value.get("metadata").cloned().unwrap_or(Value::Null);
        if metadata.to_string().len() > MAX_METADATA_BYTES {
            return Err(format!(
                "`metadata` is larger than {MAX_METADATA_BYTES} bytes"
            ));
        }
        Ok(EntityLink {
            session_id: session_id.to_string(),
            display_key: text("displayKey", MAX_TEXT)?.unwrap_or_else(|| key.clone()),
            title: text("title", MAX_TEXT)?.unwrap_or_default(),
            url: text("url", MAX_TEXT)?,
            state: text("state", 64)?,
            kind,
            key,
            metadata,
            project_root: project_root.map(str::to_string),
            linked_at: now_ms(),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "sessionId": self.session_id,
            "kind": self.kind,
            "key": self.key,
            "displayKey": self.display_key,
            "title": self.title,
            "url": self.url,
            "state": self.state,
            "metadata": self.metadata,
            "projectRoot": self.project_root,
            "linkedAt": self.linked_at,
        })
    }

    fn from_row(row: &Value) -> Option<EntityLink> {
        let text = |name: &str| row.get(name).and_then(Value::as_str).map(str::to_string);
        Some(EntityLink {
            session_id: text("session_id")?,
            kind: text("kind")?,
            key: text("key")?,
            display_key: text("display_key").unwrap_or_default(),
            title: text("title").unwrap_or_default(),
            url: text("url"),
            state: text("state"),
            metadata: text("metadata")
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or(Value::Null),
            project_root: text("project_root"),
            linked_at: row
                .get("linked_at")
                .and_then(Value::as_i64)
                .unwrap_or_default(),
        })
    }
}

/// Something that happened to the index.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkChange {
    Linked(EntityLink),
    Unlinked {
        session_id: String,
        kind: String,
        key: String,
    },
    /// Every link of a thread went, because the thread did.
    Forgotten {
        session_id: String,
    },
}

impl LinkChange {
    pub fn to_json(&self) -> Value {
        match self {
            LinkChange::Linked(link) => json!({ "type": "linked", "link": link.to_json() }),
            LinkChange::Unlinked {
                session_id,
                kind,
                key,
            } => {
                json!({ "type": "unlinked", "sessionId": session_id, "kind": kind, "key": key })
            }
            LinkChange::Forgotten { session_id } => {
                json!({ "type": "forgotten", "sessionId": session_id })
            }
        }
    }
}

/// The links, kept in one plugin store and announced as they change.
pub struct LinkIndex {
    store: Arc<PluginStore>,
    changes: broadcast::Sender<LinkChange>,
}

impl LinkIndex {
    pub fn open(store: Arc<PluginStore>) -> Result<LinkIndex, String> {
        store.sql_exec(
            "CREATE TABLE IF NOT EXISTS entity_links (
                session_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                key TEXT NOT NULL,
                display_key TEXT NOT NULL,
                title TEXT NOT NULL,
                url TEXT,
                state TEXT,
                metadata TEXT,
                project_root TEXT,
                linked_at INTEGER NOT NULL,
                PRIMARY KEY (session_id, kind, key)
            ) WITHOUT ROWID",
            &[],
        )?;
        store.sql_exec(
            "CREATE INDEX IF NOT EXISTS entity_links_by_entity ON entity_links (kind, key)",
            &[],
        )?;
        let (changes, _) = broadcast::channel(CHANGES_BACKLOG);
        Ok(LinkIndex { store, changes })
    }

    /// Hear every change from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<LinkChange> {
        self.changes.subscribe()
    }

    /// Link a thread to an entity, replacing what it said of that entity before.
    pub fn link(&self, link: EntityLink) -> Result<EntityLink, String> {
        let kept = self
            .for_session(&link.session_id)?
            .into_iter()
            .find(|known| known.kind == link.kind && known.key == link.key);
        // Linking again refreshes what is known without moving when it was first linked.
        let link = EntityLink {
            linked_at: kept.map(|known| known.linked_at).unwrap_or(link.linked_at),
            ..link
        };
        self.store.sql_exec(
            "INSERT INTO entity_links
                (session_id, kind, key, display_key, title, url, state, metadata, project_root, linked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(session_id, kind, key) DO UPDATE SET
                display_key = excluded.display_key, title = excluded.title, url = excluded.url,
                state = excluded.state, metadata = excluded.metadata,
                project_root = excluded.project_root",
            &[
                json!(link.session_id),
                json!(link.kind),
                json!(link.key),
                json!(link.display_key),
                json!(link.title),
                json!(link.url),
                json!(link.state),
                json!(link.metadata.to_string()),
                json!(link.project_root),
                json!(link.linked_at),
            ],
        )?;
        let _ = self.changes.send(LinkChange::Linked(link.clone()));
        Ok(link)
    }

    pub fn unlink(&self, session_id: &str, kind: &str, key: &str) -> Result<bool, String> {
        let changed = self.store.sql_exec(
            "DELETE FROM entity_links WHERE session_id = ?1 AND kind = ?2 AND key = ?3",
            &[json!(session_id), json!(kind), json!(key)],
        )?;
        let removed = changed.changes > 0;
        if removed {
            let _ = self.changes.send(LinkChange::Unlinked {
                session_id: session_id.to_string(),
                kind: kind.to_string(),
                key: key.to_string(),
            });
        }
        Ok(removed)
    }

    /// Drop every link a thread has, when the thread is deleted.
    pub fn forget_session(&self, session_id: &str) -> Result<usize, String> {
        let changed = self.store.sql_exec(
            "DELETE FROM entity_links WHERE session_id = ?1",
            &[json!(session_id)],
        )?;
        if changed.changes > 0 {
            let _ = self.changes.send(LinkChange::Forgotten {
                session_id: session_id.to_string(),
            });
        }
        Ok(changed.changes)
    }

    fn query(&self, sql: &str, params: &[Value]) -> Result<Vec<EntityLink>, String> {
        Ok(self
            .store
            .sql_query(sql, params)?
            .iter()
            .filter_map(EntityLink::from_row)
            .collect())
    }

    /// What a thread is linked to, oldest link first.
    pub fn for_session(&self, session_id: &str) -> Result<Vec<EntityLink>, String> {
        self.query(
            "SELECT * FROM entity_links WHERE session_id = ?1 ORDER BY linked_at, kind, key",
            &[json!(session_id)],
        )
    }

    /// Every thread linked to one entity.
    pub fn for_entity(&self, kind: &str, key: &str) -> Result<Vec<EntityLink>, String> {
        self.query(
            "SELECT * FROM entity_links WHERE kind = ?1 AND key = ?2 ORDER BY linked_at, session_id",
            &[json!(kind), json!(key)],
        )
    }

    /// Every link of one kind, optionally inside one project.
    pub fn list_by_kind(
        &self,
        kind: &str,
        project_root: Option<&str>,
    ) -> Result<Vec<EntityLink>, String> {
        match project_root {
            Some(root) => self.query(
                "SELECT * FROM entity_links WHERE kind = ?1 AND project_root = ?2
                 ORDER BY linked_at, session_id, key",
                &[json!(kind), json!(root)],
            ),
            None => self.query(
                "SELECT * FROM entity_links WHERE kind = ?1 ORDER BY linked_at, session_id, key",
                &[json!(kind)],
            ),
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> LinkIndex {
        LinkIndex::open(Arc::new(PluginStore::open_in_memory().unwrap())).unwrap()
    }

    fn link(session: &str, key: &str) -> EntityLink {
        EntityLink::from_json(
            session,
            Some("/work/app"),
            &json!({
                "kind": "issue",
                "key": key,
                "displayKey": "#42",
                "title": "Fix the cache",
                "url": "https://github.com/acme/app/issues/42",
                "state": "open",
                "metadata": { "repo": "acme/app", "number": 42 },
            }),
        )
        .unwrap()
    }

    #[test]
    fn a_link_is_found_from_the_thread_and_from_the_entity() {
        let index = index();
        index.link(link("s1", "github:acme/app#42")).unwrap();
        index.link(link("s2", "github:acme/app#42")).unwrap();
        index.link(link("s1", "github:acme/app#7")).unwrap();

        let of_thread = index.for_session("s1").unwrap();
        assert_eq!(of_thread.len(), 2);
        assert_eq!(
            of_thread[0].metadata,
            json!({ "repo": "acme/app", "number": 42 })
        );
        assert_eq!(of_thread[0].project_root.as_deref(), Some("/work/app"));

        let of_entity = index.for_entity("issue", "github:acme/app#42").unwrap();
        assert_eq!(
            of_entity
                .iter()
                .map(|link| link.session_id.as_str())
                .collect::<Vec<_>>(),
            ["s1", "s2"]
        );
        assert_eq!(
            index
                .list_by_kind("issue", Some("/work/app"))
                .unwrap()
                .len(),
            3
        );
        assert!(index
            .list_by_kind("issue", Some("/elsewhere"))
            .unwrap()
            .is_empty());
        assert!(index.list_by_kind("pr", None).unwrap().is_empty());
    }

    #[test]
    fn linking_again_updates_what_is_known_and_keeps_the_original_time() {
        let index = index();
        let first = index.link(link("s1", "k")).unwrap();
        let mut again = link("s1", "k");
        again.state = Some("closed".into());
        again.linked_at = first.linked_at + 10_000;
        let updated = index.link(again).unwrap();
        assert_eq!(updated.linked_at, first.linked_at);

        let stored = index.for_session("s1").unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].state.as_deref(), Some("closed"));
        assert_eq!(stored[0].linked_at, first.linked_at);
    }

    #[test]
    fn unlinking_and_forgetting_remove_links_and_say_so() {
        let index = index();
        let mut changes = index.subscribe();
        index.link(link("s1", "a")).unwrap();
        index.link(link("s1", "b")).unwrap();

        assert!(index.unlink("s1", "issue", "a").unwrap());
        assert!(!index.unlink("s1", "issue", "a").unwrap());
        assert_eq!(index.forget_session("s1").unwrap(), 1);
        assert!(index.for_session("s1").unwrap().is_empty());

        let mut seen = Vec::new();
        while let Ok(change) = changes.try_recv() {
            seen.push(change.to_json()["type"].as_str().unwrap().to_string());
        }
        assert_eq!(seen, ["linked", "linked", "unlinked", "forgotten"]);
    }

    #[test]
    fn malformed_links_are_refused() {
        let refuse = |value: Value| EntityLink::from_json("s", None, &value).unwrap_err();
        assert!(refuse(json!({ "key": "k" })).contains("kind"));
        assert!(refuse(json!({ "kind": "issue" })).contains("key"));
        assert!(refuse(json!({ "kind": "bad kind", "key": "k" })).contains("kind"));
        assert!(refuse(json!({ "kind": "issue", "key": 5 })).contains("text"));
        let huge = "x".repeat(MAX_METADATA_BYTES + 1);
        assert!(
            refuse(json!({ "kind": "issue", "key": "k", "metadata": { "x": huge } }))
                .contains("metadata")
        );
        let ok = EntityLink::from_json("s", None, &json!({ "kind": "issue", "key": "k" })).unwrap();
        assert_eq!(ok.display_key, "k");
        assert_eq!(ok.title, "");
    }
}
