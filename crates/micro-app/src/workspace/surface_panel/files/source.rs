use std::{
    collections::HashMap,
    fs::{File, Metadata, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{ensure, Context as _, Result};
use gpui::Global;

use super::MAX_TEXT_BYTES;

#[derive(Clone)]
pub(super) struct Snapshot {
    root: PathBuf,
    path: PathBuf,
    canonical: PathBuf,
    metadata: Metadata,
    pub(super) text: String,
}

impl Snapshot {
    pub(super) fn from_read(
        root: PathBuf,
        path: PathBuf,
        canonical: PathBuf,
        metadata: Metadata,
        text: String,
    ) -> Self {
        Self {
            root,
            path,
            canonical,
            metadata,
            text,
        }
    }

    fn read_current(&self) -> Result<(File, Metadata)> {
        let root = self.root.canonicalize()?;
        let path = self.path.canonicalize()?;
        ensure!(
            path == self.canonical && path.starts_with(root),
            "The file moved outside its original workspace path."
        );
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(&path)?;
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "The file is no longer a regular file.");
        Ok((file, metadata))
    }

    fn unchanged(&self) -> Result<()> {
        let (file, metadata) = self.read_current()?;
        ensure!(
            metadata.dev() == self.metadata.dev()
                && metadata.ino() == self.metadata.ino()
                && metadata.permissions() == self.metadata.permissions(),
            "The backing file was replaced or its permissions changed.",
        );
        let mut current = Vec::new();
        file.take(MAX_TEXT_BYTES + 1).read_to_end(&mut current)?;
        ensure!(current == self.text.as_bytes(), "The file changed on disk.");
        Ok(())
    }

    fn save(&self, edited: &str) -> Result<Self> {
        ensure!(
            !self.metadata.permissions().readonly(),
            "The file is read-only."
        );
        ensure!(
            !edited.as_bytes().contains(&0),
            "Text files cannot contain a null byte."
        );
        let rendered = restore_line_endings(&self.text, edited);
        ensure!(
            rendered.len() as u64 <= MAX_TEXT_BYTES,
            "The edited file is too large."
        );
        self.unchanged()?;
        let parent = self
            .canonical
            .parent()
            .context("The file has no parent directory")?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(rendered.as_bytes())?;
        temporary
            .as_file()
            .set_permissions(self.metadata.permissions())?;
        temporary.as_file().sync_all()?;
        self.unchanged()?;
        let metadata = temporary.persist(&self.canonical)?.metadata()?;
        Ok(Self {
            metadata,
            text: rendered,
            ..self.clone()
        })
    }

    pub(super) fn normalized_text(&self) -> String {
        self.text.replace("\r\n", "\n").replace('\r', "\n")
    }

    pub(super) fn writable(&self) -> bool {
        !self.metadata.permissions().readonly()
    }
}

// Use the original ending for unchanged prefix and suffix lines. Edited lines use the
// file's predominant ending, and the editor's last line controls any trailing newline.
fn restore_line_endings(original: &str, edited: &str) -> String {
    let source = original.as_bytes();
    let mut baseline = Vec::new();
    let (mut start, mut index) = (0, 0);
    while index < source.len() {
        let end = match source[index] {
            b'\r' if source.get(index + 1) == Some(&b'\n') => index + 2,
            b'\r' | b'\n' => index + 1,
            _ => {
                index += 1;
                continue;
            }
        };
        baseline.push((&original[start..index], &original[index..end]));
        start = end;
        index = end;
    }
    baseline.push((&original[start..], ""));
    let lf = baseline
        .iter()
        .filter(|(_, ending)| *ending == "\n")
        .count();
    let crlf = baseline
        .iter()
        .filter(|(_, ending)| *ending == "\r\n")
        .count();
    let cr = baseline
        .iter()
        .filter(|(_, ending)| *ending == "\r")
        .count();
    let preferred = if crlf > lf && crlf >= cr {
        "\r\n"
    } else if cr > lf {
        "\r"
    } else {
        "\n"
    };
    let lines: Vec<_> = edited.split('\n').collect();
    let prefix = lines
        .iter()
        .zip(&baseline)
        .take_while(|(line, (original, _))| **line == *original)
        .count();
    let suffix = lines[prefix..]
        .iter()
        .rev()
        .zip(baseline[prefix..].iter().rev())
        .take_while(|(line, (original, _))| **line == *original)
        .count();
    let mut output = String::new();
    for (index, line) in lines.iter().enumerate() {
        output.push_str(line);
        if index + 1 < lines.len() {
            let from_original = if baseline.len() == lines.len() || index < prefix {
                baseline[index].1
            } else if index >= lines.len() - suffix {
                baseline[baseline.len() - (lines.len() - index)].1
            } else {
                ""
            };
            output.push_str(if from_original.is_empty() {
                preferred
            } else {
                from_original
            });
        }
    }
    output
}

#[derive(Default)]
pub(super) struct DraftRegistry {
    pub(super) entries: HashMap<(PathBuf, PathBuf), Arc<Draft>>,
}

impl Global for DraftRegistry {}

pub(super) struct Draft {
    state: Mutex<DraftState>,
    saving: Mutex<()>,
}

#[derive(Clone)]
pub(super) struct DraftState {
    pub(super) snapshot: Snapshot,
    pub(super) text: String,
    pub(super) revision: u64,
    pub(super) error: Option<String>,
}

impl Draft {
    pub(super) fn new(snapshot: Snapshot) -> Self {
        let text = snapshot.normalized_text();
        Self {
            state: Mutex::new(DraftState {
                snapshot,
                text,
                revision: 0,
                error: None,
            }),
            saving: Mutex::new(()),
        }
    }

    pub(super) fn state(&self) -> DraftState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(super) fn edit(&self, text: String) -> u64 {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.text = text;
        state.revision += 1;
        state.error = None;
        state.revision
    }

    pub(super) fn retry(&self) -> u64 {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.revision += 1;
        state.error = None;
        state.revision
    }

    pub(super) fn save(&self, revision: u64) {
        let _saving = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        let write = self.state();
        if write.revision != revision || write.snapshot.normalized_text() == write.text {
            return;
        }
        let result = write.snapshot.save(&write.text);
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(snapshot) => state.snapshot = snapshot,
            Err(error) if state.revision == revision => {
                state.error = Some(format!("{error:#} Your draft is still available."))
            }
            Err(_) => {}
        }
    }
}

impl DraftState {
    pub(super) fn dirty(&self) -> bool {
        self.snapshot.normalized_text() != self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
    };

    #[test]
    fn guarded_autosave_retains_permissions_exact_endings_and_conflicting_draft() {
        let workspace = tempfile::tempdir().unwrap();
        let source = workspace.path().join("source");
        fs::write(&source, b"one\r\ntwo\r\nthree").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o640)).unwrap();
        let metadata = fs::metadata(&source).unwrap();
        let snapshot = Snapshot::from_read(
            workspace.path().into(),
            source.clone(),
            source.canonicalize().unwrap(),
            metadata,
            fs::read_to_string(&source).unwrap(),
        );
        let draft = Draft::new(snapshot);
        let first = draft.edit("one\nchanged\nthree\n".into());
        let latest = draft.edit("one\nchanged again\nthree".into());
        draft.save(first);
        assert_eq!(fs::read(&source).unwrap(), b"one\r\ntwo\r\nthree");
        draft.save(latest);
        assert_eq!(fs::read(&source).unwrap(), b"one\r\nchanged again\r\nthree");
        assert_eq!(
            fs::metadata(&source).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(!draft.state().dirty());

        fs::write(&source, b"external").unwrap();
        let revision = draft.edit("my pending edit\n".into());
        draft.save(revision);
        assert_eq!(fs::read(&source).unwrap(), b"external");
        assert!(draft.state().error.is_some());
        assert_eq!(draft.state().text, "my pending edit\n");

        let elsewhere = tempfile::NamedTempFile::new().unwrap();
        fs::remove_file(&source).unwrap();
        symlink(elsewhere.path(), &source).unwrap();
        draft.save(draft.retry());
        assert!(fs::read(elsewhere.path()).unwrap().is_empty());
    }
}
