//! Private on-disk credential file I/O and revision tracking.

use crate::types::AuthError;
use crate::types::Credential;
use crate::types::Result;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

pub(crate) const FILE_NAME: &str = "auth.json";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub(crate) struct Cache {
    pub(crate) credentials: BTreeMap<String, Credential>,
    pub(crate) revision: Option<Revision>,
}

/// Enough of the file's state to tell one version of it from the next.
#[derive(PartialEq, Eq, Clone, Copy)]
pub(crate) struct Revision {
    modified: Option<std::time::SystemTime>,
    length: u64,
}

/// The file's current state, or nothing when there is no file yet.
pub(crate) fn revision_of(path: &Path) -> Option<Revision> {
    let metadata = fs::metadata(path).ok()?;
    Some(Revision {
        modified: metadata.modified().ok(),
        length: metadata.len(),
    })
}

/// Read the file again if another process has written it since it was last read.
pub(crate) fn refresh_cache(path: &Path, cache: &mut Cache) {
    let current = revision_of(path);
    if current == cache.revision {
        return;
    }
    if let Ok(latest) = load(path) {
        cache.credentials = latest;
        cache.revision = current;
    }
}

/// `auth.json`, under whichever directory holds micro's configuration.
pub fn default_path() -> Result<PathBuf> {
    let directory = micro_dirs::config_dir().ok_or_else(|| AuthError::Storage {
        path: "micro's configuration directory".into(),
        message: format!("no home directory; set {}", micro_dirs::MICRO_DIR_ENV),
    })?;
    Ok(directory.join(FILE_NAME))
}

/// Read the store.
pub(crate) fn load(path: &Path) -> Result<BTreeMap<String, Credential>> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(storage_error(path, error)),
    };

    let raw: BTreeMap<String, serde_json::Value> =
        serde_json::from_str(&contents).map_err(|error| AuthError::Storage {
            path: path.display().to_string(),
            message: format!("is not valid JSON: {error}"),
        })?;

    Ok(raw
        .into_iter()
        .filter_map(|(provider, value)| {
            serde_json::from_value(value)
                .ok()
                .map(|credential| (provider, credential))
        })
        .collect())
}

/// Write the store through a temporary file created owner-only.
pub(crate) fn save(path: &Path, credentials: &BTreeMap<String, Credential>) -> Result<()> {
    let contents =
        serde_json::to_string_pretty(credentials).map_err(|error| AuthError::Storage {
            path: path.display().to_string(),
            message: format!("could not be encoded: {error}"),
        })?;

    write_private(path, contents.as_bytes()).map_err(|error| storage_error(path, error))
}

/// Replace a file that holds secrets: written through a unique temporary file only its owner can
/// read, in a directory only its owner can list, then moved into place.
pub fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(directory)?;
    restrict_directory(directory);

    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| FILE_NAME.to_string());
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));

    let mut file = create_owner_only(&temporary)?;
    if let Err(error) = file.write_all(contents).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    drop(file);

    fs::rename(&temporary, path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

pub(crate) fn storage_error(path: &Path, error: std::io::Error) -> AuthError {
    AuthError::Storage {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}

#[cfg(unix)]
fn create_owner_only(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn create_owner_only(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Credentials should not sit in a directory anyone else can list.
#[cfg(unix)]
fn restrict_directory(directory: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn restrict_directory(_directory: &Path) {}
