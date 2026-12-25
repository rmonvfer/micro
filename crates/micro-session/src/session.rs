//! Open session handle and session-level operations.

use crate::error::Result;
use crate::error::SessionError;
use crate::html::render as render_html;
use crate::meta::SessionMeta;
use crate::storage::checked_tree;
use crate::storage::create_private_dir;
use crate::storage::open_private_file;
use crate::storage::parse_log;
use crate::storage::write_meta;
use crate::storage::write_private_atomic;
use crate::storage::write_private_file;
use crate::storage::PromisedLogGuard;
use crate::tree;
use crate::tree::LedgerLine;
use crate::tree::Tree;
use micro_types::content_hash;
use micro_types::CompactionCost;
use micro_types::LedgerEvent;
use micro_types::Message;
use micro_types::Model;
use micro_types::PrefixSpan;
use micro_types::StopReason;
use micro_types::ToolDefinition;
use micro_types::Usage;
use micro_types::SCHEMA_VERSION;
use std::path::Path;
use std::path::PathBuf;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;

/// What the model was shown at one turn, and what came back.
#[derive(Debug, Clone, PartialEq)]
pub struct ReconstructedTurn {
    pub turn: u64,
    /// Which try produced this record.
    pub attempt: u32,
    pub provider: String,
    pub model_id: String,

    pub model: Model,
    pub prefix_hash: String,
    pub request_hash: String,
    /// Exact serialized provider body for ledgers written by versions that retain it.
    pub recorded_request_body: Option<Vec<u8>>,

    pub prefix_spans: Vec<PrefixSpan>,
    pub system_prompt: Option<String>,
    pub tools: Vec<ToolDefinition>,
    /// The conversation as it stood when the request went out.
    pub messages: Vec<Message>,
    pub message_entry_ids: Vec<String>,
    /// What the provider said the turn cost, once it answered.
    pub usage: Option<Usage>,
    pub stop_reason: Option<StopReason>,
}

/// A session brought in from a log written elsewhere.
#[derive(Debug)]
pub struct Imported {
    pub session: Session,
    pub messages: Vec<Message>,
    /// Lines the imported file held that could not be read.
    pub skipped_lines: usize,
}

/// A session reopened from disk.
#[derive(Debug)]
pub struct LoadedSession {
    /// A handle ready to append the rest of the conversation.
    pub session: Session,
    /// The full history, in order, ready to hand to the agent.
    pub messages: Vec<Message>,
    /// Lines the log held that could not be parsed, such as a write cut short by a crash.
    pub skipped_lines: usize,
}

/// An open session.
#[derive(Debug)]
pub struct Session {
    /// The open log, once the session has been written to the store.
    pub(crate) log: Option<File>,
    pub(crate) in_memory: bool,
    /// RAII guard for an unwritten session's promised log path.
    pub(crate) promised: Option<PromisedLogGuard>,
    /// Lines recorded before the log was written, kept until the first message writes them.
    pub(crate) unwritten_lines: Vec<u8>,
    pub(crate) log_path: PathBuf,
    pub(crate) meta_path: PathBuf,
    /// Where content a ledger event names by hash is kept.
    pub(crate) blobs_path: PathBuf,
    pub(crate) meta: SessionMeta,
    /// The shape of the conversation, so an appended message knows what it followed and a branch
    /// can be taken from anywhere in it.
    pub(crate) tree: Tree,
    /// The number the next fact recorded here is given.
    pub(crate) next_seq: u64,
}

impl Session {
    pub fn id(&self) -> &str {
        &self.meta.id
    }

    /// The conversation's shape, for a caller showing or navigating its branches.
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The latest lifecycle record for a session created by a parent tool call.
    pub fn child_activity(&self) -> Option<micro_types::ChildAgentActivity> {
        self.tree.child_activity(self.id())
    }

    /// Continue from an earlier entry, keeping everything that came after it.
    pub async fn branch_from(&mut self, id: &str) -> Result<bool> {
        if !id.is_empty() && self.tree.entry(id).is_none() {
            return Ok(false);
        }
        self.append_event(LedgerEvent::HeadMoved {
            entry_id: id.to_string(),
        })
        .await?;
        Ok(true)
    }

    pub fn branch(&self) -> Vec<Message> {
        self.tree.path()
    }

    pub fn meta(&self) -> &SessionMeta {
        &self.meta
    }

    /// Record the model that will serve future turns in this session.
    pub async fn set_model_id(&mut self, model_id: impl Into<String>) -> Result<()> {
        self.meta.model_id = model_id.into();
        self.meta.updated_at = micro_types::now_ms();
        self.write_meta().await
    }

    /// Give the session a title of its own, in place of the one taken from the first message.
    pub async fn rename(&mut self, title: &str) -> Result<()> {
        self.meta.name(title);
        self.write_meta().await
    }

    /// Record something beside the conversation.
    pub async fn append_custom(
        &mut self,
        custom_type: &str,
        data: serde_json::Value,
    ) -> Result<()> {
        let entry = self.tree.push_custom(custom_type, data);
        self.write_line(&entry).await
    }

    /// Record that a stretch of the conversation has been summarized.
    pub async fn compacted(
        &mut self,
        summary: &str,
        kept: usize,
        cost: CompactionCost,
    ) -> Result<()> {
        let compaction = self.tree.push_compaction(summary, kept);
        self.write_line(&compaction).await?;

        let summary_blob = self.store_blob(summary.as_bytes()).await?;
        self.append_event(LedgerEvent::Compaction {
            summary_blob,
            kept,
            message_entry_ids: Vec::new(),
            cost,
        })
        .await
        .map(|_| ())
    }

    /// Every fact recorded beside the conversation, oldest first.
    pub fn events(&self) -> &[LedgerLine] {
        self.tree.ledger()
    }

    /// Record one fact about the run, in the envelope every ledger line is written in.
    pub async fn append_event(&mut self, event: LedgerEvent) -> Result<u64> {
        let mut event = event;
        self.stamp(&mut event);

        let seq = self.next_seq;
        let recorded = LedgerLine {
            v: SCHEMA_VERSION,
            seq,
            ts: micro_types::now_ms(),
            event,
        };
        self.write_line(&recorded).await?;
        self.next_seq += 1;
        self.tree.apply(tree::Line::Ledger(recorded));
        Ok(seq)
    }

    /// Fill in what only the session can know.
    fn stamp(&self, event: &mut LedgerEvent) {
        let message_entry_ids = match event {
            LedgerEvent::TurnRequest {
                message_entry_ids, ..
            }
            | LedgerEvent::Compaction {
                message_entry_ids, ..
            } => Some(message_entry_ids),
            _ => None,
        };
        if let Some(message_entry_ids) = message_entry_ids.filter(|ids| ids.is_empty()) {
            *message_entry_ids = self.tree.path_entry_ids();
        }
    }

    /// File a piece of content under the hash of its bytes, and answer with that name.
    pub async fn store_blob(&self, content: &[u8]) -> Result<String> {
        let hash = content_hash(content);
        if self.in_memory {
            return Ok(hash);
        }
        let path = self.blobs_path.join(&hash);
        if tokio::fs::metadata(&path).await.is_ok() {
            return Ok(hash);
        }

        create_private_dir(&self.blobs_path).await?;
        write_private_atomic(&path, content).await?;
        Ok(hash)
    }

    /// Name an entry, or take its name away.
    pub async fn set_label(&mut self, entry_id: &str, label: Option<String>) -> Result<bool> {
        if !self.tree.set_label(entry_id, label.clone()) {
            return Ok(false);
        }
        let written = crate::tree::Label {
            entry_id: entry_id.to_string(),
            label,
            timestamp: micro_types::now_ms(),
        };
        self.write_line(&written).await.map(|()| true)
    }

    /// Append one line to the log, whatever kind of line it is.
    pub(crate) async fn write_line(&mut self, value: &impl serde::Serialize) -> Result<()> {
        let mut line = serde_json::to_vec(value)
            .map_err(|source| SessionError::json(&self.log_path, source))?;
        line.push(b'\n');
        self.write_bytes(&line).await
    }

    /// Append bytes to the log, or hold them until the log is written.
    async fn write_bytes(&mut self, bytes: &[u8]) -> Result<()> {
        let Some(log) = self.log.as_mut() else {
            self.unwritten_lines.extend_from_slice(bytes);
            return Ok(());
        };
        log.write_all(bytes)
            .await
            .map_err(|source| SessionError::io(&self.log_path, source))?;
        log.flush()
            .await
            .map_err(|source| SessionError::io(&self.log_path, source))
    }

    /// Whether the session's log has been written to the store.
    pub fn is_saved(&self) -> bool {
        self.log.is_some()
    }

    /// Write the session to the store now, with whatever it has recorded so far.
    pub async fn save(&mut self) -> Result<()> {
        if self.in_memory || self.log.is_some() {
            return Ok(());
        }
        if let Some(root) = self.log_path.parent() {
            create_private_dir(root).await?;
        }
        let log = open_private_file(&self.log_path, |options| {
            options.create_new(true).append(true);
        })
        .await?;
        self.log = Some(log);
        // Release the promised-log reservation now that the file exists on disk.
        self.promised = None;

        let held = std::mem::take(&mut self.unwritten_lines);
        if !held.is_empty() {
            self.write_bytes(&held).await?;
        }
        self.write_meta().await
    }

    pub async fn export_html(&self, target: &Path) -> Result<()> {
        let document = render_html(&self.branch());
        write_private_file(target, document.as_bytes()).await
    }

    pub async fn export_jsonl(&self, target: &Path) -> Result<()> {
        if self.log.is_none() {
            return write_private_file(target, &self.unwritten_lines).await;
        }
        let bytes = tokio::fs::read(&self.log_path)
            .await
            .map_err(|error| SessionError::io(&self.log_path, error))?;
        write_private_file(target, &bytes).await
    }

    /// The JSONL log backing this session.
    pub fn path(&self) -> &Path {
        if self.in_memory {
            Path::new("")
        } else {
            &self.log_path
        }
    }

    pub async fn append(&mut self, message: &Message) -> Result<()> {
        self.append_all(std::slice::from_ref(message)).await
    }

    /// Appends a run of messages as one write, then republishes the metadata.
    pub async fn append_all(&mut self, messages: &[Message]) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }

        self.save().await?;
        let mut lines = Vec::new();
        for message in messages {
            let entry = self.tree.push(message.clone());
            serde_json::to_writer(&mut lines, &entry)
                .map_err(|source| SessionError::json(&self.log_path, source))?;
            lines.push(b'\n');
        }
        self.write_bytes(&lines).await?;

        for message in messages {
            self.meta.record(message);
        }
        self.write_meta().await
    }

    /// Publish the metadata once the session is in the store; until then it is kept in memory and
    /// written with the log.
    pub(crate) async fn write_meta(&self) -> Result<()> {
        if self.log.is_none() {
            return Ok(());
        }
        write_meta(&self.meta_path, &self.meta).await
    }

    pub(crate) async fn seal_partial_line(&mut self) -> Result<()> {
        self.write_bytes(b"\n").await
    }
}

pub async fn export_html_file(source: &Path, target: &Path) -> Result<()> {
    let raw = tokio::fs::read_to_string(source)
        .await
        .map_err(|error| SessionError::io(source, error))?;
    let (lines, _) = parse_log(&raw);
    let tree = checked_tree(source, lines)?;
    let document = render_html(&tree.path());
    write_private_file(target, document.as_bytes()).await
}
