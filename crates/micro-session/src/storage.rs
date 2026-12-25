//! Low-level storage, atomic file writes, log parsing, and promised-id guards.

use crate::error::Result;
use crate::error::SessionError;
use crate::meta::SessionMeta;
use crate::tree;
use crate::tree::Tree;
use std::collections::HashSet;
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use tokio::fs::File;
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Logs this process has promised to sessions that have not written them yet, so two sessions
/// started within one millisecond are not handed the same id.
pub(crate) fn promised_logs() -> &'static Mutex<HashSet<PathBuf>> {
    static PROMISED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    PROMISED.get_or_init(Mutex::default)
}

/// RAII guard that releases a promised log path when an unwritten `Session` is dropped or saved.
#[derive(Debug)]
pub(crate) struct PromisedLogGuard {
    path: PathBuf,
}

impl PromisedLogGuard {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for PromisedLogGuard {
    fn drop(&mut self) {
        promised_logs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.path);
    }
}

/// Generate a non-colliding sibling temporary path for atomic writes.
pub(crate) fn unique_temp_path(path: &Path) -> PathBuf {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    directory.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()))
}

/// Build a conversation tree only after confirming that its parent links are safe to traverse.
pub(crate) fn checked_tree(path: &Path, lines: Vec<tree::Line>) -> Result<Tree> {
    let tree = Tree::from_lines(lines);
    tree.validate()
        .map_err(|reason| SessionError::InvalidGraph {
            path: path.to_path_buf(),
            reason,
        })?;
    Ok(tree)
}

/// Parses a log, returning the messages it yields and how many lines were unreadable.
pub(crate) fn parse_log(raw: &str) -> (Vec<tree::Line>, usize) {
    let mut lines = Vec::new();
    let mut skipped = 0;
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<tree::Line>(line) {
            Ok(parsed) => lines.push(parsed),
            Err(_) => skipped += 1,
        }
    }
    (lines, skipped)
}

/// Replaces the metadata sidecar through a unique temporary file, so a reader never observes a
/// half-written record and concurrent writers do not collide.
pub(crate) async fn write_meta(path: &Path, meta: &SessionMeta) -> Result<()> {
    let encoded = serde_json::to_vec(meta).map_err(|source| SessionError::json(path, source))?;
    write_private_atomic(path, &encoded).await
}

/// Atomically write `content` to `path` with private permissions via a unique sibling temp file.
pub(crate) async fn write_private_atomic(path: &Path, content: &[u8]) -> Result<()> {
    let temporary = unique_temp_path(path);
    if let Err(error) = write_private_new_file(&temporary, content).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error);
    }
    if let Err(source) = tokio::fs::rename(&temporary, path).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(SessionError::io(path, source));
    }
    Ok(())
}

pub(crate) async fn create_private_dir(path: &Path) -> Result<()> {
    tokio::fs::create_dir_all(path)
        .await
        .map_err(|source| SessionError::io(path, source))?;
    #[cfg(unix)]
    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .await
        .map_err(|source| SessionError::io(path, source))?;
    Ok(())
}

pub(crate) async fn open_private_file(
    path: &Path,
    configure: impl FnOnce(&mut OpenOptions),
) -> Result<File> {
    let mut options = OpenOptions::new();
    configure(&mut options);
    #[cfg(unix)]
    options.mode(0o600);
    let file = options
        .open(path)
        .await
        .map_err(|source| SessionError::io(path, source))?;
    #[cfg(unix)]
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .await
        .map_err(|source| SessionError::io(path, source))?;
    Ok(file)
}

async fn write_private_new_file(path: &Path, content: &[u8]) -> Result<()> {
    let mut file = open_private_file(path, |options| {
        options.create_new(true).write(true);
    })
    .await?;
    file.write_all(content)
        .await
        .map_err(|source| SessionError::io(path, source))?;
    file.flush()
        .await
        .map_err(|source| SessionError::io(path, source))
}

pub(crate) async fn write_private_file(path: &Path, content: &[u8]) -> Result<()> {
    let mut file = open_private_file(path, |options| {
        options.create(true).truncate(true).write(true);
    })
    .await?;
    file.write_all(content)
        .await
        .map_err(|source| SessionError::io(path, source))?;
    file.flush()
        .await
        .map_err(|source| SessionError::io(path, source))
}

pub(crate) async fn path_exists(path: &Path) -> Result<bool> {
    match tokio::fs::metadata(path).await {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(source) => Err(SessionError::io(path, source)),
    }
}

/// Ids become file names, so only characters that cannot leave the store are accepted.
pub(crate) fn validate_id(id: &str) -> Result<()> {
    let acceptable = !id.is_empty()
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        });
    if acceptable {
        Ok(())
    } else {
        Err(SessionError::InvalidId(id.to_string()))
    }
}

pub(crate) async fn canonical(path: &Path) -> PathBuf {
    tokio::fs::canonicalize(path)
        .await
        .unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn to_millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}
