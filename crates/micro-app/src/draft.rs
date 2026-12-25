use std::{fs, io::Write, path::PathBuf};

use anyhow::{Context as _, Result};
use micro_session::SessionStore;
use serde::{Deserialize, Serialize};

/// The unsent prompt belongs to the thread even before its first turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct ComposerDraft {
    pub text: String,
    pub images: Vec<DraftImage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<micro_types::FileAttachment>,
}

impl ComposerDraft {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.images.is_empty() && self.files.is_empty()
    }
}

/// Encoded image files live outside the workspace snapshot so typing does not rewrite them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DraftImage {
    name: String,
    pub mime_type: String,
}

impl DraftImage {
    pub fn save(store: &SessionStore, mime_type: &str, bytes: &[u8]) -> Result<Option<Self>> {
        if store.is_in_memory() {
            return Ok(None);
        }
        let dir = store.root().join("harness-draft-images");
        fs::create_dir_all(&dir)?;
        let mut file = tempfile::Builder::new()
            .prefix("image-")
            .tempfile_in(&dir)?;
        file.write_all(bytes)?;
        let (_, path) = file.keep()?;
        let name = path
            .file_name()
            .context("missing draft image name")?
            .to_string_lossy()
            .into_owned();
        Ok(Some(Self {
            name,
            mime_type: mime_type.to_owned(),
        }))
    }

    pub fn path(&self, store: &SessionStore) -> Option<PathBuf> {
        let suffix = self.name.strip_prefix("image-")?;
        (!store.is_in_memory()
            && !suffix.is_empty()
            && suffix.bytes().all(|c| c.is_ascii_alphanumeric()))
        .then(|| store.root().join("harness-draft-images").join(&self.name))
    }

    pub fn remove(&self, store: &SessionStore) {
        if let Some(path) = self.path(store)
            && let Err(error) = fs::remove_file(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove draft attachment: {error}");
        }
    }
}
