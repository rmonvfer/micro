//! Directory-backed session store.

use crate::error::Result;
use crate::error::SessionError;
use crate::meta::SessionMeta;
use crate::session::Imported;
use crate::session::LoadedSession;
use crate::session::ReconstructedTurn;
use crate::session::Session;
use crate::storage::canonical;
use crate::storage::checked_tree;
use crate::storage::open_private_file;
use crate::storage::parse_log;
use crate::storage::path_exists;
use crate::storage::promised_logs;
use crate::storage::to_millis;
use crate::storage::validate_id;
use crate::storage::write_meta;
use crate::storage::PromisedLogGuard;
use crate::tree;
use crate::tree::Annotation;
use crate::tree::Tree;
use micro_types::LedgerEvent;
use micro_types::Message;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use tokio::fs::File;

/// The directory sessions live in, under whichever directory holds micro's data.
pub const SESSIONS_DIR: &str = "sessions";

/// How many ids to try when several sessions are created within one millisecond.
const MAX_ID_ATTEMPTS: u32 = 1000;

/// Where sessions are written: the `sessions` directory under micro's data directory.
pub fn default_root() -> Result<PathBuf> {
    let data = micro_dirs::data_dir().ok_or(SessionError::NoHome {
        env: micro_dirs::MICRO_DIR_ENV,
    })?;
    Ok(data.join(SESSIONS_DIR))
}

/// A directory of sessions.
#[derive(Debug, Clone)]
pub struct SessionStore {
    root: PathBuf,
    in_memory: bool,
}

impl SessionStore {
    /// A store rooted at an explicit directory.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        SessionStore {
            root: root.into(),
            in_memory: false,
        }
    }

    pub fn in_memory() -> Self {
        Self {
            root: PathBuf::new(),
            in_memory: true,
        }
    }

    pub fn is_in_memory(&self) -> bool {
        self.in_memory
    }

    /// A store under the `sessions` directory of micro's data directory.
    pub fn from_env() -> Result<Self> {
        Ok(SessionStore::new(default_root()?))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Starts a session under a fresh id.
    ///
    /// Nothing is written until the first message is appended or the session is saved, so a
    /// session left before anything was said leaves no file behind.
    pub async fn create(
        &self,
        workspace: impl AsRef<Path>,
        model_id: impl Into<String>,
    ) -> Result<Session> {
        let (id, promised) = self.claim_id().await?;
        Ok(self
            .unwritten(id, promised, workspace.as_ref(), model_id.into())
            .await)
    }

    /// Create an independent child transcript with its parent's session id.
    pub async fn create_child(
        &self,
        parent: &str,
        workspace: impl AsRef<Path>,
        model_id: impl Into<String>,
    ) -> Result<Session> {
        static NEXT_CHILD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let sequence = NEXT_CHILD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!(
            "{}-child-{}-{sequence}",
            micro_types::now_ms(),
            std::process::id()
        );
        let mut session = self.create_with_id(&id, workspace, model_id).await?;
        session.meta.parent = Some(parent.to_owned());
        Ok(session)
    }

    /// Starts a session under an id the caller chose, refusing one already taken.
    pub async fn create_with_id(
        &self,
        id: &str,
        workspace: impl AsRef<Path>,
        model_id: impl Into<String>,
    ) -> Result<Session> {
        validate_id(id)?;
        let Some(promised) = self.promise(id).await? else {
            return Err(SessionError::io(
                self.log_path(id),
                std::io::Error::new(
                    ErrorKind::AlreadyExists,
                    format!("a session with id {id} already exists"),
                ),
            ));
        };
        Ok(self
            .unwritten(
                id.to_string(),
                promised,
                workspace.as_ref(),
                model_id.into(),
            )
            .await)
    }

    /// Whether a session with this id has been written to the store.
    pub async fn exists(&self, id: &str) -> Result<bool> {
        validate_id(id)?;
        if self.in_memory {
            return Ok(false);
        }
        path_exists(&self.log_path(id)).await
    }

    pub async fn resolve_reference(&self, reference: &str, cwd: &Path) -> Result<(Self, String)> {
        if self.in_memory {
            return Err(SessionError::NotFound(reference.to_string()));
        }
        let path = Path::new(reference);
        if path.components().count() > 1 || path.extension().is_some_and(|ext| ext == "jsonl") {
            let path = cwd.join(path);
            let resolved = tokio::fs::canonicalize(&path)
                .await
                .map_err(|error| SessionError::io(&path, error))?;
            let id = resolved
                .file_stem()
                .and_then(|id| id.to_str())
                .filter(|_| resolved.extension().is_some_and(|ext| ext == "jsonl"))
                .ok_or_else(|| SessionError::InvalidId(reference.to_string()))?;
            validate_id(id)?;
            return Ok((Self::new(resolved.parent().unwrap_or(cwd)), id.to_string()));
        }
        if self.exists(reference).await? {
            return Ok((self.clone(), reference.to_string()));
        }
        let mut matches = self
            .list()
            .await?
            .into_iter()
            .filter(|meta| meta.id.starts_with(reference));
        let found = matches
            .next()
            .ok_or_else(|| SessionError::NotFound(reference.to_string()))?;
        if matches.next().is_some() {
            return Err(SessionError::AmbiguousId(reference.to_string()));
        }
        Ok((self.clone(), found.id))
    }

    async fn unwritten(
        &self,
        id: String,
        promised: Option<PromisedLogGuard>,
        workspace: &Path,
        model_id: String,
    ) -> Session {
        let meta = SessionMeta::new(id.clone(), canonical(workspace).await, model_id);
        Session {
            log: None,
            in_memory: self.in_memory,
            promised,
            unwritten_lines: Vec::new(),
            log_path: self.log_path(&id),
            meta_path: self.meta_path(&id),
            blobs_path: self.blobs_path(&id),
            meta,
            tree: Tree::new(),
            next_seq: 1,
        }
    }

    /// Reopens a session: its history, a handle ready for more appends, and a count of unreadable
    /// lines.
    pub async fn load(&self, id: &str) -> Result<LoadedSession> {
        validate_id(id)?;
        let raw = self.read_log(id).await?;
        let (lines, skipped_lines) = parse_log(&raw);
        let tree = checked_tree(&self.log_path(id), lines)?;

        let messages = tree.path();

        let meta = self.meta_for(id).await?;
        let log = self.open_log(id).await?;
        let mut session = Session {
            log: Some(log),
            in_memory: false,
            promised: None,
            unwritten_lines: Vec::new(),
            log_path: self.log_path(id),
            meta_path: self.meta_path(id),
            blobs_path: self.blobs_path(id),
            meta,

            next_seq: tree
                .ledger()
                .iter()
                .map(|recorded| recorded.seq)
                .max()
                .map_or(1, |highest| highest + 1),
            tree,
        };

        if !raw.is_empty() && !raw.ends_with('\n') {
            session.seal_partial_line().await?;
        }

        let entry_count = session.tree.entries().len();
        if session.meta.message_count != entry_count {
            session.meta.message_count = entry_count;
            session.write_meta().await?;
        }

        Ok(LoadedSession {
            session,
            messages,
            skipped_lines,
        })
    }

    /// Read a snapshot without opening a writer or reconciling an active session's metadata.
    pub async fn read_tree(&self, id: &str) -> Result<Tree> {
        validate_id(id)?;
        let raw = self.read_log(id).await?;
        let (lines, _) = parse_log(&raw);
        checked_tree(&self.log_path(id), lines)
    }

    /// What is recorded about one session, without reading its log.
    pub async fn meta(&self, id: &str) -> Result<SessionMeta> {
        validate_id(id)?;
        self.meta_for(id).await
    }

    pub async fn raw_log(&self, id: &str) -> Result<String> {
        validate_id(id)?;
        self.read_log(id).await
    }

    /// A piece of content a ledger event named by hash.
    pub async fn blob(&self, id: &str, hash: &str) -> Result<Vec<u8>> {
        validate_id(id)?;
        if self.in_memory {
            return Err(SessionError::NotFound(id.to_string()));
        }
        validate_id(hash)?;
        let path = self.blobs_path(id).join(hash);
        tokio::fs::read(&path)
            .await
            .map_err(|source| match source.kind() {
                ErrorKind::NotFound => SessionError::MissingBlob {
                    id: id.to_string(),
                    hash: hash.to_string(),
                },
                _ => SessionError::io(path, source),
            })
    }

    /// What the model was shown at one turn, put back together from the log.
    pub async fn reconstruct_turn(&self, id: &str, turn: u64) -> Result<ReconstructedTurn> {
        validate_id(id)?;
        let raw = self.read_log(id).await?;
        let (lines, _) = parse_log(&raw);
        checked_tree(&self.log_path(id), lines.clone())?;

        let mut tree = Tree::new();
        let mut request = None;
        let mut usage = None;
        for line in lines {
            if let tree::Line::Ledger(recorded) = &line {
                match &recorded.event {
                    LedgerEvent::TurnRequest { turn: at, .. } if *at == turn => {
                        let event = recorded.event.clone();
                        request = Some((event, tree.path(), tree.path_entry_ids()));
                    }
                    LedgerEvent::TurnUsage {
                        turn: at,
                        usage: reported,
                        stop_reason,
                        ..
                    } if *at == turn => usage = Some((*reported, *stop_reason)),
                    _ => {}
                }
            }
            tree.apply(line);
        }

        let Some((event, messages, entry_ids)) = request else {
            return Err(SessionError::NoSuchTurn {
                id: id.to_string(),
                turn,
            });
        };
        let LedgerEvent::TurnRequest {
            provider,
            model,
            prefix_hash,
            request_hash,
            request_body_blob,
            system_prompt_blob,
            tools_blob,
            model_blob,
            prefix_spans,
            attempt,
            ..
        } = event
        else {
            unreachable!("only a turn request is collected above");
        };

        let system_prompt = match &system_prompt_blob {
            Some(hash) => Some(self.text_blob(id, hash).await?),
            None => None,
        };
        let tools = self.parsed_blob(id, &tools_blob).await?;
        let described = self.parsed_blob(id, &model_blob).await?;
        let recorded_request_body = match &request_body_blob {
            Some(hash) => Some(self.blob(id, hash).await?),
            None => None,
        };

        Ok(ReconstructedTurn {
            turn,
            attempt,
            provider,
            model_id: model,
            model: described,
            prefix_hash,
            request_hash,
            recorded_request_body,
            prefix_spans,
            system_prompt,
            tools,
            messages,
            message_entry_ids: entry_ids,
            usage: usage.map(|(usage, _)| usage),
            stop_reason: usage.map(|(_, stop_reason)| stop_reason),
        })
    }

    /// A blob read as the text it was stored as.
    async fn text_blob(&self, id: &str, hash: &str) -> Result<String> {
        let raw = self.blob(id, hash).await?;
        String::from_utf8(raw).map_err(|_| SessionError::MissingBlob {
            id: id.to_string(),
            hash: hash.to_string(),
        })
    }

    async fn parsed_blob<T: serde::de::DeserializeOwned>(&self, id: &str, hash: &str) -> Result<T> {
        let raw = self.blob(id, hash).await?;
        serde_json::from_slice(&raw)
            .map_err(|source| SessionError::json(self.blobs_path(id).join(hash), source))
    }

    /// Every session in the store, newest first.
    pub async fn list(&self) -> Result<Vec<SessionMeta>> {
        self.collect(None).await
    }

    /// Sessions started in one workspace, newest first.
    pub async fn list_in(&self, workspace: impl AsRef<Path>) -> Result<Vec<SessionMeta>> {
        let workspace = canonical(workspace.as_ref()).await;
        self.collect(Some(workspace)).await
    }

    /// Give a session that is not open a title of its own.
    pub async fn rename(&self, id: &str, title: &str) -> Result<()> {
        let mut meta = self.meta(id).await?;
        meta.name(title);
        write_meta(&self.meta_path(id), &meta).await
    }

    /// Removes a session's blobs, metadata, and log.
    pub async fn delete(&self, id: &str) -> Result<()> {
        validate_id(id)?;
        if self.in_memory {
            return Err(SessionError::NotFound(id.to_string()));
        }
        let log_path = self.log_path(id);
        let meta_path = self.meta_path(id);
        let blobs_path = self.blobs_path(id);
        let exists = path_exists(&log_path).await?
            || path_exists(&meta_path).await?
            || path_exists(&blobs_path).await?;
        if !exists {
            return Err(SessionError::NotFound(id.to_string()));
        }

        match tokio::fs::remove_dir_all(&blobs_path).await {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(source) => return Err(SessionError::io(blobs_path, source)),
        }

        match tokio::fs::remove_file(&meta_path).await {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(source) => return Err(SessionError::io(meta_path, source)),
        }

        match tokio::fs::remove_file(&log_path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(source) => Err(SessionError::io(log_path, source)),
        }
    }

    /// Branches a conversation: copies the path of `id` from its root down to `leaf` into a fresh
    /// session that records `id` as its parent, or starts that session empty when there is no
    /// leaf. The copy keeps the summary the path is read through, the names given to its entries,
    /// and what was recorded beside it, so it reads exactly as the original did at `leaf`.
    pub async fn fork(&self, id: &str, leaf: Option<&str>) -> Result<Session> {
        let source = self.load(id).await?;
        self.fork_loaded(&source.session, &source.session.meta.workspace, leaf)
            .await
    }

    pub async fn fork_loaded(
        &self,
        source: &Session,
        workspace: &Path,
        leaf: Option<&str>,
    ) -> Result<Session> {
        let id = source.id();
        let tree = source.tree();
        let path = match leaf {
            Some(leaf) => tree
                .path_to(leaf)
                .ok_or_else(|| SessionError::NoSuchEntry {
                    id: id.to_string(),
                    entry: leaf.to_string(),
                })?,
            None => Vec::new(),
        };

        let mut forked = self.create(workspace, source.meta.model_id.clone()).await?;
        forked.meta.parent = Some(id.to_string());
        if path.is_empty() {
            return Ok(forked);
        }

        let messages: Vec<Message> = path.iter().map(|entry| entry.message.clone()).collect();
        forked.append_all(&messages).await?;
        let copied: HashMap<&str, String> = path
            .iter()
            .zip(forked.tree.path_entry_ids())
            .map(|(entry, copy)| (entry.id.as_str(), copy))
            .collect();

        for annotation in tree.annotations() {
            match annotation {
                Annotation::Compaction(compaction) => {
                    let Some(anchor) = copied.get(compaction.entry_id.as_str()) else {
                        continue;
                    };
                    let carried = tree::Compaction {
                        entry_id: anchor.clone(),
                        first_kept: compaction
                            .first_kept
                            .as_deref()
                            .and_then(|id| copied.get(id).cloned()),
                        summary: compaction.summary.clone(),
                        timestamp: compaction.timestamp,
                    };
                    forked.tree.apply(tree::Line::Compaction(carried.clone()));
                    forked.write_line(&carried).await?;
                }
                Annotation::Custom(custom) => {
                    let parent_id = match custom.parent_id.as_deref() {
                        Some(parent) => match copied.get(parent) {
                            Some(copy) => Some(copy.clone()),
                            None => continue,
                        },
                        None => None,
                    };
                    let carried = tree::CustomEntry {
                        id: format!("c{}", forked.tree.customs().len() + 1),
                        parent_id,
                        ..custom.clone()
                    };
                    forked.tree.apply(tree::Line::Custom(carried.clone()));
                    forked.write_line(&carried).await?;
                }
            }
        }

        for (original, copy) in &copied {
            if let Some(label) = tree.label(original) {
                forked.set_label(copy, Some(label.to_string())).await?;
            }
        }
        Ok(forked)
    }

    /// Takes a session log written elsewhere and files it here as a session of its own.
    pub async fn import(
        &self,
        source: impl AsRef<Path>,
        workspace: impl AsRef<Path>,
        model_id: impl Into<String>,
    ) -> Result<Imported> {
        let source = source.as_ref();
        let raw = tokio::fs::read_to_string(source)
            .await
            .map_err(|error| SessionError::io(source, error))?;

        let (lines, skipped_lines) = parse_log(&raw);
        let messages = checked_tree(source, lines)?.path();
        if messages.is_empty() {
            return Err(SessionError::NotFound(source.display().to_string()));
        }

        let mut session = self.create(workspace, model_id).await?;
        session.append_all(&messages).await?;
        Ok(Imported {
            session,
            messages,
            skipped_lines,
        })
    }

    async fn collect(&self, workspace: Option<PathBuf>) -> Result<Vec<SessionMeta>> {
        if self.in_memory {
            return Ok(Vec::new());
        }
        let mut dir = match tokio::fs::read_dir(&self.root).await {
            Ok(dir) => dir,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(SessionError::io(&self.root, source)),
        };

        let mut listed = Vec::new();
        loop {
            let entry = dir
                .next_entry()
                .await
                .map_err(|source| SessionError::io(&self.root, source))?;
            let Some(entry) = entry else { break };

            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if validate_id(id).is_err() {
                continue;
            }

            let meta = self.meta_for(id).await?;
            if workspace
                .as_ref()
                .is_some_and(|wanted| &meta.workspace != wanted)
            {
                continue;
            }
            listed.push(meta);
        }

        listed.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.created_at.cmp(&a.created_at))
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(listed)
    }

    async fn meta_for(&self, id: &str) -> Result<SessionMeta> {
        if self.in_memory {
            return Err(SessionError::NotFound(id.to_string()));
        }
        let path = self.meta_path(id);
        match tokio::fs::read(&path).await {
            Ok(raw) => {
                if let Ok(meta) = serde_json::from_slice::<SessionMeta>(&raw) {
                    if self.is_meta_fresh(id, &meta).await {
                        return Ok(meta);
                    }
                    return self.reconcile_meta(id, meta).await;
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(source) => return Err(SessionError::io(path, source)),
        }
        self.rebuild_meta(id).await
    }

    /// Check whether `.meta.json` is fresh relative to `.jsonl` using filesystem metadata alone,
    /// avoiding a full `.jsonl` parse during `list()` / `list_in()` / `meta()`.
    async fn is_meta_fresh(&self, id: &str, meta: &SessionMeta) -> bool {
        let log_path = self.log_path(id);
        let Ok(log_stat) = tokio::fs::metadata(&log_path).await else {
            return false;
        };
        let log_modified = log_stat.modified().ok();
        if let Some(log_ms) = log_modified.map(to_millis) {
            if log_ms > meta.updated_at {
                return false;
            }
        }
        if let Ok(meta_stat) = tokio::fs::metadata(self.meta_path(id)).await {
            if let (Some(log_t), Some(meta_t)) = (log_modified, meta_stat.modified().ok()) {
                if log_t > meta_t {
                    return false;
                }
            }
        }
        // If the log is non-empty but the sidecar claims 0 messages and no title, verify once.
        !(log_stat.len() > 0 && meta.message_count == 0 && meta.title.trim().is_empty())
    }

    /// Bring a readable log's derived title and entry count back into step with its sidecar.
    async fn reconcile_meta(&self, id: &str, mut meta: SessionMeta) -> Result<SessionMeta> {
        let raw = self.read_log(id).await?;
        let (lines, _) = parse_log(&raw);
        let tree = checked_tree(&self.log_path(id), lines)?;
        if tree.entries().is_empty() {
            return Ok(meta);
        }

        let mut derived = SessionMeta::new(
            id.to_string(),
            meta.workspace.clone(),
            meta.model_id.clone(),
        );
        for entry in tree.entries() {
            derived.record(&entry.message);
        }

        let mut changed = false;
        if meta.message_count != derived.message_count {
            meta.message_count = derived.message_count;
            changed = true;
        }
        if meta.title.trim().is_empty() && !derived.title.is_empty() {
            meta.title = derived.title;
            changed = true;
        }
        if let Ok(file_meta) = tokio::fs::metadata(self.log_path(id)).await {
            if let Some(modified) = file_meta.modified().ok().map(to_millis) {
                if modified > meta.updated_at {
                    meta.updated_at = modified;
                    changed = true;
                }
            }
        }
        if changed {
            write_meta(&self.meta_path(id), &meta).await?;
        }
        Ok(meta)
    }

    /// Reconstructs what the log and the filesystem still know: the title, the message count, and
    /// the timestamps.
    async fn rebuild_meta(&self, id: &str) -> Result<SessionMeta> {
        let raw = self.read_log(id).await?;
        let (lines, _) = parse_log(&raw);

        let messages: Vec<Message> = checked_tree(&self.log_path(id), lines)?
            .entries()
            .iter()
            .map(|entry| entry.message.clone())
            .collect();

        let mut meta = SessionMeta::new(id.to_string(), PathBuf::new(), String::new());
        for message in &messages {
            meta.record(message);
        }

        let log_path = self.log_path(id);
        if let Ok(file_meta) = tokio::fs::metadata(&log_path).await {
            let modified = file_meta.modified().ok().map(to_millis);
            let created = file_meta.created().ok().map(to_millis);
            meta.created_at = created.or(modified).unwrap_or(meta.created_at);
            meta.updated_at = modified.unwrap_or(meta.updated_at);
        }

        write_meta(&self.meta_path(id), &meta).await?;
        Ok(meta)
    }

    async fn read_log(&self, id: &str) -> Result<String> {
        if self.in_memory {
            return Err(SessionError::NotFound(id.to_string()));
        }
        let path = self.log_path(id);
        match tokio::fs::read_to_string(&path).await {
            Ok(raw) => Ok(raw),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Err(SessionError::NotFound(id.to_string()))
            }
            Err(source) => Err(SessionError::io(path, source)),
        }
    }

    async fn open_log(&self, id: &str) -> Result<File> {
        let path = self.log_path(id);
        open_private_file(&path, |options| {
            options.append(true);
        })
        .await
    }

    /// Takes the first free id at the current millisecond.
    async fn claim_id(&self) -> Result<(String, Option<PromisedLogGuard>)> {
        let stamp = micro_types::now_ms();
        if self.in_memory {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Ok((format!("{stamp}-{sequence}"), None));
        }
        for attempt in 0..MAX_ID_ATTEMPTS {
            let id = match attempt {
                0 => stamp.to_string(),
                _ => format!("{stamp}-{attempt:03}"),
            };
            if let Some(guard) = self.promise(&id).await? {
                return Ok((id, guard));
            }
        }
        Err(SessionError::io(
            &self.root,
            std::io::Error::new(
                ErrorKind::AlreadyExists,
                format!("no free session id at {stamp}"),
            ),
        ))
    }

    /// Reserve an id for a session not yet written, when neither the store nor this process has
    /// given it out. Returns `Ok(Some(guard))` on success, `Ok(None)` if already taken.
    async fn promise(&self, id: &str) -> Result<Option<Option<PromisedLogGuard>>> {
        if self.in_memory {
            return Ok(Some(None));
        }
        let log_path = self.log_path(id);
        if path_exists(&log_path).await? || path_exists(&self.meta_path(id)).await? {
            return Ok(None);
        }
        let inserted = promised_logs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(log_path.clone());
        if inserted {
            Ok(Some(Some(PromisedLogGuard::new(log_path))))
        } else {
            Ok(None)
        }
    }

    pub(crate) fn log_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.jsonl"))
    }

    pub(crate) fn meta_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.meta.json"))
    }

    pub(crate) fn blobs_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.blobs"))
    }
}
