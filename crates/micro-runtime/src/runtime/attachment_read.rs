use async_trait::async_trait;
use base64::Engine as _;
use micro_tools::Tool;
use micro_types::{ContentBlock, FileAttachment, Message, ToolDefinition};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

pub const FOLDER: &str = "harness-attachments";
pub const PREFIX: &str = "file-";
const MAX_CHUNK_BYTES: u64 = 8192;

/// Read only the snapshots supplied as input on this session's active branch.
pub struct ReadAttachment {
    folder: PathBuf,
    paths: RwLock<HashSet<PathBuf>>,
}

impl ReadAttachment {
    pub fn new(session_root: &Path, history: &[Message]) -> Self {
        let tool = Self {
            folder: session_root.join(FOLDER),
            paths: RwLock::default(),
        };
        tool.reset(history);
        tool
    }

    pub fn reset(&self, history: &[Message]) {
        let mut paths = self.paths.write().expect("attachment paths lock poisoned");
        paths.clear();
        paths.extend(
            history
                .iter()
                .filter_map(|message| match message {
                    Message::User { content, .. } => Some(content),
                    _ => None,
                })
                .flatten()
                .filter_map(|block| match block {
                    ContentBlock::File { attachment } => authorized_path(attachment),
                    _ => None,
                }),
        );
    }

    pub fn authorize(&self, attachments: &[FileAttachment]) {
        self.paths
            .write()
            .expect("attachment paths lock poisoned")
            .extend(attachments.iter().filter_map(authorized_path));
    }

    fn location(&self, path: &Path) -> Result<PathBuf, String> {
        if !self
            .paths
            .read()
            .expect("attachment paths lock poisoned")
            .contains(path)
        {
            return Err("This file is not attached to the active conversation".into());
        }
        if !fs::symlink_metadata(&self.folder).is_ok_and(|metadata| metadata.is_dir()) {
            return Err("The attachment folder is unavailable".into());
        }
        let folder = self
            .folder
            .canonicalize()
            .map_err(|error| format!("The attachment folder is unavailable: {error}"))?;
        let location = path
            .canonicalize()
            .map_err(|error| format!("The attachment is unavailable: {error}"))?;
        if location != path || !snapshot_path(&folder, &location) {
            return Err("The attachment no longer points to its saved snapshot".into());
        }
        Ok(location)
    }
}

fn authorized_path(attachment: &FileAttachment) -> Option<PathBuf> {
    (attachment.published && attachment.path.is_absolute()).then(|| attachment.path.clone())
}

fn snapshot_path(folder: &Path, location: &Path) -> bool {
    location.parent().is_some_and(|directory| {
        directory.parent() == Some(folder)
            && directory
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(PREFIX))
    })
}

#[async_trait]
impl Tool for ReadAttachment {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "read_attachment".into(),
            description: "Read a file the user attached to this conversation using its exact saved path. Returns up to 8192 bytes and a byte offset for the next chunk. Binary bytes are returned as Base64.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                },
                "required": ["path"],
            }),
            constrained_sampling: None,
        }
    }

    async fn execute(&self, arguments: &Value) -> Result<String, String> {
        let path = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or("An exact attachment path is required")?;
        let offset = arguments.get("offset").and_then(Value::as_u64).unwrap_or(0);
        let location = self.location(Path::new(path))?;
        tokio::task::spawn_blocking(move || read_chunk(&location, offset))
            .await
            .map_err(|error| format!("The attachment reader did not finish: {error}"))?
            .map_err(|error| format!("Could not read the attachment: {error}"))
    }
}

fn read_chunk(location: &Path, offset: u64) -> std::io::Result<String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(location)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::other("The snapshot is not a regular file"));
    }
    file.seek(SeekFrom::Start(offset.min(metadata.len())))?;
    let mut bytes = Vec::new();
    file.take(MAX_CHUNK_BYTES).read_to_end(&mut bytes)?;
    let next_offset = offset.saturating_add(bytes.len() as u64);
    let next_offset = (next_offset < metadata.len()).then_some(next_offset);
    let (encoding, data) = match String::from_utf8(bytes) {
        Ok(text) => ("utf-8", text),
        Err(binary) => (
            "base64",
            base64::engine::general_purpose::STANDARD.encode(binary.as_bytes()),
        ),
    };
    Ok(json!({ "encoding": encoding, "data": data, "next_offset": next_offset }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn bounded_chunks_preserve_binary_bytes_and_report_the_next_offset() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bytes.dat");
        let mut content = vec![b'x'; MAX_CHUNK_BYTES as usize];
        content.extend([0xff, 0x00, 0x80]);
        fs::write(&path, content).unwrap();
        let first: Value = serde_json::from_str(&read_chunk(&path, 0).unwrap()).unwrap();
        assert_eq!(first["encoding"], "utf-8");
        assert_eq!(
            first["data"].as_str().unwrap().len(),
            MAX_CHUNK_BYTES as usize
        );
        assert_eq!(first["next_offset"], MAX_CHUNK_BYTES);
        let last: Value =
            serde_json::from_str(&read_chunk(&path, MAX_CHUNK_BYTES).unwrap()).unwrap();
        assert_eq!(
            last,
            json!({"encoding": "base64", "data": "/wCA", "next_offset": null})
        );
    }

    #[tokio::test]
    async fn only_published_attachments_on_the_active_branch_are_readable() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(FOLDER).join("file-random");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.canonicalize().unwrap().join("attachment.txt");
        let other_path = directory.join("other.txt");
        fs::write(&path, "project notes").unwrap();
        fs::write(&other_path, "another thread").unwrap();
        let attachment = FileAttachment {
            name: "notes.txt".into(),
            path: path.clone(),
            size_bytes: 13,
            published: true,
        };
        let request = json!({ "path": path });
        let empty = ReadAttachment::new(root.path(), &[]);
        assert!(empty.execute(&request).await.is_err());
        let attached = Message::User {
            content: vec![ContentBlock::File { attachment }],
            timestamp: 0,
        };
        let tool = ReadAttachment::new(root.path(), &[attached]);
        let result: Value = serde_json::from_str(&tool.execute(&request).await.unwrap()).unwrap();
        assert_eq!(
            result,
            json!({ "encoding": "utf-8", "data": "project notes", "next_offset": null })
        );
        assert!(tool.execute(&json!({"path": other_path})).await.is_err());
        fs::remove_file(&path).unwrap();
        symlink(&other_path, &path).unwrap();
        assert!(tool.execute(&request).await.is_err());
        tool.reset(&[]);
        assert!(tool.execute(&request).await.is_err());
    }
}
