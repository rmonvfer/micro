use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use micro_session::Tree;
use serde::{Deserialize, Serialize};

const RECORD: &str = "turn_file_checkpoint";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct TurnCheckpoint {
    #[serde(skip)]
    pub entry: String,
    pub root: PathBuf,
    pub before: String,
    pub after: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct TurnRecord {
    #[serde(skip)]
    pub entry: String,
    pub span: usize,
    pub checkpoint: Option<TurnCheckpoint>,
}

impl TurnRecord {
    pub(super) fn from_tree(tree: &Tree) -> Vec<Self> {
        tree.customs_on_path()
            .into_iter()
            .filter(|item| item.custom_type == RECORD)
            .filter_map(|item| {
                let mut record: Self = serde_json::from_value(item.data.clone()).ok()?;
                let path = tree.path_to(item.parent_id.as_deref()?)?;
                let user = path.get(path.len().checked_sub(record.span)?)?;
                if !matches!(user.message, micro_types::Message::User { .. }) {
                    return None;
                }
                record.entry = user.id.clone();
                if let Some(checkpoint) = &mut record.checkpoint {
                    checkpoint.entry = user.id.clone();
                }
                Some(record)
            })
            .collect()
    }

    pub(super) fn record(&self, agent: &micro_agent::Agent) -> Result<()> {
        agent.record_custom(RECORD, serde_json::to_value(self)?);
        Ok(())
    }
}

impl TurnCheckpoint {
    pub(crate) fn diff(&self) -> Result<crate::diff::ChangePreview> {
        let patch = patch(&self.root, &self.before, &self.after)?;
        Ok(crate::diff::ChangePreview {
            files: crate::diff::parse(&String::from_utf8_lossy(&patch)),
            untracked_error: None,
        })
    }

    pub(crate) fn reject(&self, cwd: &Path) -> Result<()> {
        static WORKTREE_REVIEW: Mutex<()> = Mutex::new(());
        let _review = WORKTREE_REVIEW
            .lock()
            .map_err(|_| anyhow::anyhow!("A file review did not finish"))?;
        if checkout_root(cwd)? != self.root {
            bail!("This turn belongs to a different checkout");
        }
        let staged = output(
            git(&self.root).args([
                "diff",
                "--cached",
                "--no-renames",
                "--name-only",
                "-z",
                "--",
            ]),
            None,
        )?;
        if !staged.is_empty() {
            let before = oid(self.before.as_bytes().to_vec())?;
            let after = oid(self.after.as_bytes().to_vec())?;
            let changed = output(
                git(&self.root).args([
                    "diff",
                    "--no-renames",
                    "--name-only",
                    "-z",
                    &before,
                    &after,
                    "--",
                ]),
                None,
            )?;
            let staged: HashSet<_> = staged
                .split(|byte| *byte == 0)
                .filter(|path| !path.is_empty())
                .collect();
            if changed
                .split(|byte| *byte == 0)
                .any(|path| staged.contains(path))
            {
                bail!(
                    "Unstage the affected files before rejecting this turn. No files were changed"
                );
            }
        }
        let rollback = Rollback::prepare(std::slice::from_ref(self))?
            .context("This turn has no remaining changes to reject")?;
        rollback
            .apply()
            .context("The working files changed while preparing this review")
    }
}

fn git(root: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotePath=false"])
        .env("GIT_OPTIONAL_LOCKS", "0");
    command
}

fn output(command: &mut Command, input: Option<&[u8]>) -> Result<Vec<u8>> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().context("Could not start Git")?;
    let written = input.map(|bytes| child.stdin.take().unwrap().write_all(bytes));
    let result = child.wait_with_output()?;
    if !result.status.success() {
        bail!("{}", String::from_utf8_lossy(&result.stderr).trim());
    }
    if let Some(written) = written {
        written?;
    }
    Ok(result.stdout)
}

fn oid(bytes: Vec<u8>) -> Result<String> {
    let value = String::from_utf8(bytes)?.trim().to_owned();
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("Git returned an invalid object ID");
    }
    Ok(value)
}

fn patch(root: &Path, before: &str, after: &str) -> Result<Vec<u8>> {
    let before = oid(before.as_bytes().to_vec())?;
    let after = oid(after.as_bytes().to_vec())?;
    output(
        git(root).args([
            "diff",
            "--binary",
            "--full-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &before,
            &after,
            "--",
        ]),
        None,
    )
}

struct Index {
    root: PathBuf,
    scratch: tempfile::TempDir,
}

impl Index {
    fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            root: root.to_owned(),
            scratch: tempfile::tempdir()?,
        })
    }

    fn git(&self) -> Command {
        let mut command = git(&self.root);
        command.env("GIT_INDEX_FILE", self.scratch.path().join("index"));
        command
    }

    fn capture(&self) -> Result<String> {
        let path = output(
            git(&self.root).args(["rev-parse", "--path-format=absolute", "--git-path", "index"]),
            None,
        )?;
        let path = PathBuf::from(String::from_utf8(path)?.trim_end_matches('\n'));
        if path.exists() {
            std::fs::copy(path, self.scratch.path().join("index"))?;
        }
        output(self.git().args(["add", "--all", "--", "."]), None)?;
        self.tree()
    }

    fn tree(&self) -> Result<String> {
        oid(output(self.git().arg("write-tree"), None)?)
    }
}

pub(super) fn checkout_root(cwd: &Path) -> Result<PathBuf> {
    let root = output(git(cwd).args(["rev-parse", "--show-toplevel"]), None)?;
    Ok(PathBuf::from(
        String::from_utf8(root)?.trim_end_matches('\n'),
    ))
}

/// Keep each captured tree reachable without moving HEAD or touching the live index.
pub(super) fn capture(cwd: &Path) -> Result<(PathBuf, String)> {
    let root = checkout_root(cwd)?;
    let tree = Index::new(&root)?.capture()?;
    output(
        git(&root).args([
            "update-ref",
            &format!("refs/micro/checkpoints/{tree}"),
            &tree,
        ]),
        None,
    )?;
    Ok((root, tree))
}

/// Compose all inverse patches against the current files in a private index.
/// Git rejects overlapping edits before any working file is changed.
pub(super) struct Rollback {
    root: PathBuf,
    reverse: Vec<u8>,
    forward: Vec<u8>,
}

impl Rollback {
    pub(super) fn prepare(checkpoints: &[TurnCheckpoint]) -> Result<Option<Self>> {
        let Some(last) = checkpoints.last() else {
            return Ok(None);
        };
        let root = &last.root;
        let index = Index::new(root)?;
        let current = index.capture()?;
        for checkpoint in checkpoints.iter().rev() {
            if &checkpoint.root != root {
                bail!("These turns used different checkouts");
            }
            let reverse = patch(root, &checkpoint.after, &checkpoint.before)?;
            if !reverse.is_empty() {
                output(
                    index
                        .git()
                        .args(["apply", "--cached", "--whitespace=nowarn", "-"]),
                    Some(&reverse),
                )
                .context("The turn overlaps later file edits. No files were changed")?;
            }
        }
        let target = index.tree()?;
        let reverse = patch(root, &current, &target)?;
        if reverse.is_empty() {
            return Ok(None);
        }
        let forward = patch(root, &target, &current)?;
        Ok(Some(Self {
            root: root.clone(),
            reverse,
            forward,
        }))
    }

    pub(super) fn apply(&self) -> Result<()> {
        apply(&self.root, &self.reverse)
    }

    pub(super) fn undo(&self) -> Result<()> {
        apply(&self.root, &self.forward)
    }
}

fn apply(root: &Path, patch: &[u8]) -> Result<()> {
    output(
        git(root).args(["apply", "--whitespace=nowarn", "-"]),
        Some(patch),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(feature = "dev-control")]
    use crate::{
        engine::{self, TurnHistory},
        settings::SettingsStore,
        store::{ThreadState, TurnReview},
        theme,
        thread::{Thread, ThreadStatus},
        thread_view::ThreadView,
        transcript::{Block, Entry},
    };
    #[cfg(feature = "dev-control")]
    use gpui::AppContext as _;

    #[cfg(feature = "dev-control")]
    #[test]
    fn transcript_expands_a_real_diff_and_records_acceptance() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        output(git(root).args(["init", "-q"]), None).unwrap();
        let (root, before) = capture(root).unwrap();
        let file = root.join("turn.txt");
        fs::write(&file, "turn output\n").unwrap();
        let (_, after) = capture(&root).unwrap();

        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let thread = app.update(|cx| {
            cx.new(|_| {
                let mut thread = Thread::new(root.clone(), ThreadState::new("Review", None));
                thread.status = ThreadStatus::Idle;
                thread.turn_history = TurnHistory {
                    users: vec!["1".into()],
                    checkpoints: vec![TurnCheckpoint {
                        entry: "1".into(),
                        root,
                        before,
                        after,
                    }],
                    ..Default::default()
                };
                thread.transcript.entries = vec![
                    Entry::User {
                        timestamp: 0,
                        text: "Write a file".into(),
                        files: vec![],
                        images: vec![],
                    },
                    Entry::Assistant {
                        blocks: vec![Block::Text("I wrote the file.".into())],
                        streaming: Default::default(),
                    },
                ];
                thread
            })
        });
        let (_, cx) = app.add_window_view(|window, cx| ThreadView::new(thread.clone(), window, cx));
        cx.run_until_parked();
        let toggle = cx
            .debug_bounds("toggle-turn-diff")
            .expect("inline turn diff");
        assert!(cx.debug_bounds("turn-diff-file-0").is_none());
        cx.simulate_click(toggle.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("turn-diff-file-0").is_some());
        let accept = cx
            .debug_bounds("accept-turn-changes")
            .expect("accept button");
        cx.simulate_click(accept.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                thread.read(cx).state.turn_reviews.get("1"),
                Some(&TurnReview::Accepted)
            )
        });
        assert_eq!(fs::read_to_string(file).unwrap(), "turn output\n");
    }

    #[tokio::test]
    async fn checkpoints_follow_the_selected_branch_and_survive_fork_entry_renumbering() {
        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path());
        let mut session = store.create(directory.path(), "model").await.unwrap();
        session
            .append(&micro_types::Message::user("root"))
            .await
            .unwrap();
        session
            .append(&micro_types::Message::user("abandoned"))
            .await
            .unwrap();
        session.branch_from("1").await.unwrap();
        session
            .append(&micro_types::Message::user("current"))
            .await
            .unwrap();
        session
            .append(&micro_types::Message::user("steering"))
            .await
            .unwrap();
        let record = TurnRecord {
            entry: "3".into(),
            span: 2,
            checkpoint: Some(TurnCheckpoint {
                entry: "3".into(),
                root: directory.path().into(),
                before: "a".repeat(40),
                after: "b".repeat(40),
            }),
        };
        session
            .append_custom(RECORD, serde_json::to_value(record).unwrap())
            .await
            .unwrap();

        let loaded = store.load(session.id()).await.unwrap();
        assert_eq!(TurnRecord::from_tree(loaded.session.tree())[0].entry, "3");
        let forked = store
            .fork_loaded(&loaded.session, directory.path(), Some("4"))
            .await
            .unwrap();
        let records = TurnRecord::from_tree(forked.tree());
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].checkpoint.as_ref().unwrap().entry, "2");
        session.branch_from("2").await.unwrap();
        assert!(TurnRecord::from_tree(session.tree()).is_empty());
    }

    #[test]
    fn compares_only_the_turn_and_rewinds_without_touching_the_index() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        output(git(root).args(["init", "-q"]), None).unwrap();
        fs::write(root.join("tracked.txt"), "staged\n").unwrap();
        output(git(root).args(["add", "--", "tracked.txt"]), None).unwrap();
        fs::write(root.join("tracked.txt"), "preexisting\n").unwrap();
        let (root, before) = capture(root).unwrap();

        fs::write(root.join("tracked.txt"), "agent\n").unwrap();
        fs::write(root.join("agent.txt"), "created in the turn\n").unwrap();
        let (_, after) = capture(&root).unwrap();

        fs::write(root.join("later.txt"), "unrelated edit\n").unwrap();
        let checkpoint = TurnCheckpoint {
            entry: "1".into(),
            root: root.clone(),
            before,
            after,
        };
        let files = checkpoint.diff().unwrap().files;
        assert_eq!(
            files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            ["agent.txt", "tracked.txt"]
        );
        Rollback::prepare(&[checkpoint])
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("tracked.txt")).unwrap(),
            "preexisting\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("later.txt")).unwrap(),
            "unrelated edit\n"
        );
        assert!(!root.join("agent.txt").exists());
        assert_eq!(
            output(git(&root).args(["show", ":tracked.txt"]), None).unwrap(),
            b"staged\n"
        );
    }

    #[test]
    fn reject_preserves_unrelated_changes_and_refuses_staged_or_overlapping_changes() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        output(git(root).args(["init", "-q"]), None).unwrap();
        let change = root.join("turn.txt");
        let unrelated = root.join("unrelated.txt");
        let (root, before) = capture(root).unwrap();
        fs::write(&change, "turn output\n").unwrap();
        let (_, after) = capture(&root).unwrap();
        let checkpoint = TurnCheckpoint {
            entry: "1".into(),
            root: root.clone(),
            before,
            after,
        };

        output(git(&root).args(["add", "--", "turn.txt"]), None).unwrap();
        assert!(checkpoint
            .reject(&root)
            .unwrap_err()
            .to_string()
            .contains("Unstage"));
        assert_eq!(fs::read_to_string(&change).unwrap(), "turn output\n");
        output(
            git(&root).args(["update-index", "--force-remove", "--", "turn.txt"]),
            None,
        )
        .unwrap();

        fs::write(&change, "later edit\n").unwrap();
        assert!(checkpoint.reject(&root).is_err());
        assert_eq!(fs::read_to_string(&change).unwrap(), "later edit\n");

        fs::write(&change, "turn output\n").unwrap();
        fs::write(&unrelated, "user work\n").unwrap();
        output(git(&root).args(["add", "--", "unrelated.txt"]), None).unwrap();
        checkpoint.reject(&root).unwrap();
        assert!(!change.exists());
        assert_eq!(fs::read_to_string(&unrelated).unwrap(), "user work\n");
        assert_eq!(
            output(git(&root).args(["show", ":unrelated.txt"]), None).unwrap(),
            b"user work\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn restores_symlinks_executable_bits_and_crlf_bytes() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        output(git(root).args(["init", "-q"]), None).unwrap();
        output(git(root).args(["config", "core.autocrlf", "false"]), None).unwrap();
        let script = root.join("script");
        fs::write(&script, b"before\r\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let link = root.join("link");
        symlink("script", &link).unwrap();
        let (root, before) = capture(root).unwrap();

        fs::write(&script, b"after\r\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_file(&link).unwrap();
        symlink("different", &link).unwrap();
        let (_, after) = capture(&root).unwrap();

        let checkpoint = TurnCheckpoint {
            entry: "1".into(),
            root,
            before,
            after,
        };
        Rollback::prepare(&[checkpoint])
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(fs::read(&script).unwrap(), b"before\r\n");
        assert_ne!(
            fs::metadata(&script).unwrap().permissions().mode() & 0o111,
            0
        );
        assert_eq!(fs::read_link(link).unwrap(), PathBuf::from("script"));
    }

    #[test]
    fn overlapping_edits_block_rewind_before_any_working_files_change() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        output(git(root).args(["init", "-q"]), None).unwrap();
        fs::write(root.join("shared.txt"), "before\n").unwrap();
        let (root, before) = capture(root).unwrap();
        fs::write(root.join("shared.txt"), "agent\n").unwrap();
        fs::write(root.join("agent.txt"), "created in the turn\n").unwrap();
        let (_, after) = capture(&root).unwrap();
        fs::write(root.join("shared.txt"), "user\n").unwrap();
        let checkpoint = TurnCheckpoint {
            entry: "1".into(),
            root: root.clone(),
            before,
            after,
        };
        assert!(Rollback::prepare(&[checkpoint]).is_err());
        assert_eq!(
            fs::read_to_string(root.join("shared.txt")).unwrap(),
            "user\n"
        );
        assert!(root.join("agent.txt").exists());
    }
}
