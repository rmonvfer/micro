//! The git operations the app needs: libgit2 for reading and worktrees,
//! the `git` and `gh` command-line tools for committing, merging, and
//! publishing.

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context as _, Result};
use git2::{Repository, StatusOptions, WorktreeAddOptions, WorktreePruneOptions};

/// Changes in a working tree relative to `HEAD`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffStats {
    pub files: usize,
    pub insertions: usize,
    pub deletions: usize,
}

/// The main repository for `dir`, even when `dir` is inside a worktree.
fn main_repository(dir: &Path) -> Result<Repository> {
    let repo = Repository::discover(dir).context("not inside a git repository")?;
    if repo.is_worktree() {
        return Repository::open(repo.commondir()).context("cannot open the main repository");
    }
    Ok(repo)
}

/// Filesystem identity of a project folder. Linked checkouts share the main
/// checkout's directory namespace, including independently opened subfolders.
pub(super) struct ProjectDirectory {
    pub path: PathBuf,
    pub main: Option<PathBuf>,
}

pub(super) fn project_directory(directory: &Path) -> ProjectDirectory {
    let path = directory
        .canonicalize()
        .unwrap_or_else(|_| directory.to_owned());
    let linked = || {
        let repo = Repository::discover(&path).ok()?;
        if !repo.is_worktree() {
            return None;
        }
        let checkout = repo.workdir()?.canonicalize().ok()?;
        let relative = path.strip_prefix(checkout).ok()?;
        let main = Repository::open(repo.commondir())
            .ok()?
            .workdir()?
            .canonicalize()
            .ok()?;
        Some(ProjectDirectory {
            path: main.join(relative),
            main: Some(main),
        })
    };
    linked().unwrap_or(ProjectDirectory { path, main: None })
}

/// Whether `dir` is inside a git repository, so threads there can have
/// worktrees.
pub fn is_repository(dir: &Path) -> bool {
    Repository::discover(dir).is_ok()
}

/// Uncommitted changes, staged and unstaged, relative to `HEAD`.
pub fn diff_stats(dir: &Path) -> Option<DiffStats> {
    let repo = Repository::discover(dir).ok()?;
    let head = repo.head().ok()?.peel_to_tree().ok()?;
    let diff = repo
        .diff_tree_to_workdir_with_index(Some(&head), None)
        .ok()?;
    let stats = diff.stats().ok()?;
    Some(DiffStats {
        files: stats.files_changed(),
        insertions: stats.insertions(),
        deletions: stats.deletions(),
    })
}

/// A worktree made for one thread, and where its work goes back to.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
    /// The branch the worktree was made from, which merging returns to.
    pub base: String,
    /// The main repository's working directory.
    pub repository: PathBuf,
}

/// The branch checked out in `dir`, when it is on one.
pub fn current_branch(dir: &Path) -> Option<String> {
    repository_branch(dir).ok().flatten()
}

/// An unborn or detached HEAD belongs to a repository without a current branch.
pub fn repository_branch(dir: &Path) -> Result<Option<String>, git2::Error> {
    let repo = Repository::discover(dir)?;
    Ok(repo
        .head()
        .ok()
        .filter(|head| head.is_branch())
        .and_then(|head| head.shorthand().ok().map(str::to_owned)))
}

/// Placement and branch naming for worktrees created by the desktop app.
pub struct WorktreeOptions {
    prefix: String,
    directory: Option<PathBuf>,
}

impl From<&crate::settings::Settings> for WorktreeOptions {
    fn from(settings: &crate::settings::Settings) -> Self {
        Self {
            prefix: settings.worktree_prefix.trim().to_owned(),
            directory: settings
                .worktree_location
                .as_deref()
                .filter(|location| !location.trim().is_empty())
                .map(PathBuf::from),
        }
    }
}

/// A default worktree needs a project with an existing local branch.
/// Explicit worktree actions report Git's error when the checkout is unsuitable.
pub fn default_uses_worktree(mode: crate::settings::NewThreadMode, project: Option<&Path>) -> bool {
    mode == crate::settings::NewThreadMode::Worktree
        && project
            .and_then(|path| main_repository(path).ok())
            .is_some_and(|repo| {
                repo.workdir().is_some()
                    && repo
                        .head()
                        .is_ok_and(|head| head.is_branch() && head.peel_to_commit().is_ok())
            })
}

/// Create a checkout on a fresh branch from the main repository's current branch.
pub fn create_worktree(dir: &Path, label: &str, settings: &WorktreeOptions) -> Result<Worktree> {
    let repo = main_repository(dir)?;
    let root = repo
        .workdir()
        .context("repository has no working directory")?
        .to_path_buf();
    let head = repo
        .head()
        .context("the repository has no commit to branch from")?;
    let base = head
        .shorthand()
        .ok()
        .filter(|_| head.is_branch())
        .context("the repository is not on a branch to come back to")?
        .to_owned();
    let commit = head
        .peel_to_commit()
        .context("the repository has no commit to branch from")?;
    let name = format!("{}-{}", slug(label), unique_suffix());
    let branch_name = format!("{}{name}", settings.prefix);
    if branch_name.contains('\0')
        || !git2::Reference::is_valid_name(&format!("refs/heads/{branch_name}"))
    {
        bail!("invalid worktree branch prefix {:?}", settings.prefix);
    }
    let container = match &settings.directory {
        Some(directory) => root.join(directory),
        None => {
            let repo_name = root
                .file_name()
                .context("repository has no name")?
                .to_string_lossy();
            root.parent()
                .context("repository has no parent directory")?
                .join(format!("{repo_name}-worktrees"))
        }
    };
    std::fs::create_dir_all(&container)
        .with_context(|| format!("failed to create {}", container.display()))?;
    let path = container.join(&name);
    let mut branch = repo
        .branch(&branch_name, &commit, false)
        .context("failed to create the thread's branch")?;
    let result = {
        let mut options = WorktreeAddOptions::new();
        options.reference(Some(branch.get()));
        repo.worktree(&name, &path, Some(&options))
    };
    if let Err(error) = result {
        if repo.find_worktree(&name).is_err()
            && let Err(cleanup) = branch.delete()
        {
            log::warn!("failed to remove the worktree branch {branch_name}: {cleanup}");
        }
        return Err(error)
            .with_context(|| format!("failed to create worktree at {}", path.display()));
    }
    Ok(Worktree {
        path,
        branch: branch_name,
        base,
        repository: root,
    })
}

/// Remove a worktree and its directory. Unless `force` is set, refuses when
/// it has uncommitted or untracked changes, so no work is lost.
pub fn remove_worktree(path: &Path, force: bool) -> Result<()> {
    let checkout = Repository::open(path).context("not a git checkout")?;
    if !checkout.is_worktree() {
        bail!("{} is not a worktree", path.display());
    }
    let mut options = StatusOptions::new();
    options.include_untracked(true).include_ignored(false);
    if !force && !checkout.statuses(Some(&mut options))?.is_empty() {
        bail!("the worktree has uncommitted changes");
    }
    let name = path
        .file_name()
        .context("worktree has no name")?
        .to_string_lossy()
        .into_owned();
    let repo = main_repository(path)?;
    let worktree = repo
        .find_worktree(&name)
        .context("the repository does not know this worktree")?;
    worktree.prune(Some(
        WorktreePruneOptions::new().valid(true).working_tree(true),
    ))?;
    Ok(())
}

/// Commit every change in `dir`, tracked or not. Does nothing when there is
/// nothing to commit.
pub fn commit_all(dir: &Path, message: &str) -> Result<()> {
    run(dir, "git", &["add", "--all"])?;
    if run(dir, "git", &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(());
    }
    run(dir, "git", &["commit", "--quiet", "--message", message])?;
    Ok(())
}

/// Commit the worktree's changes and merge its branch into the branch it
/// came from, in the main repository.
pub fn merge_worktree(worktree: &Worktree, message: &str) -> Result<()> {
    commit_all(&worktree.path, message)?;
    let checked_out = current_branch(&worktree.repository);
    if checked_out.as_deref() != Some(worktree.base.as_str()) {
        bail!(
            "the repository has {} checked out, not {}",
            checked_out.as_deref().unwrap_or("no branch"),
            worktree.base
        );
    }
    run(
        &worktree.repository,
        "git",
        &["merge", "--no-ff", "--no-edit", &worktree.branch],
    )?;
    Ok(())
}

/// Commit the worktree's changes, push its branch, and open a pull request
/// against the branch it came from. Returns the pull request's address.
pub fn open_pull_request(worktree: &Worktree, title: &str) -> Result<String> {
    commit_all(&worktree.path, title)?;
    run(
        &worktree.path,
        "git",
        &["push", "--set-upstream", "origin", &worktree.branch],
    )?;
    let created = run(
        &worktree.path,
        "gh",
        &[
            "pr",
            "create",
            "--fill",
            "--title",
            title,
            "--base",
            &worktree.base,
            "--head",
            &worktree.branch,
        ],
    )?;
    created
        .lines()
        .rev()
        .find(|line| line.starts_with("https://"))
        .map(str::to_string)
        .context("gh did not report the pull request's address")
}

/// Remove a worktree whatever it holds, and delete its branch.
pub fn discard_worktree(worktree: &Worktree) -> Result<()> {
    remove_worktree(&worktree.path, true)?;
    run(
        &worktree.repository,
        "git",
        &["branch", "-D", &worktree.branch],
    )?;
    Ok(())
}

/// Run a command in `dir`, returning its standard output, or its error
/// output as the error when it fails.
fn run(dir: &Path, program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .with_context(|| format!("failed to run {program}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let said = match stderr.trim() {
            "" => stdout.trim().to_string(),
            stderr => stderr.to_string(),
        };
        bail!(
            "{program} {}: {said}",
            args.first().copied().unwrap_or_default()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Lowercase ASCII words joined by dashes: "Claude Code" → "claude-code".
fn slug(label: &str) -> String {
    let words: Vec<String> = label
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if words.is_empty() {
        "agent".to_string()
    } else {
        words.join("-")
    }
}

/// A short, time-ordered suffix that keeps worktree names distinct.
fn unique_suffix() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default();
    to_base36(millis)
}

fn to_base36(mut value: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(value % 36) as usize]);
        value /= 36;
        if value == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).expect("ascii digits")
}

#[cfg(test)]
mod tests {
    use crate::settings::{NewThreadMode, Settings};
    use git2::{IndexAddOption, Signature};

    use super::*;

    fn commit_all(repo: &Repository, message: &str) {
        let mut index = repo.index().unwrap();
        index.add_all(["*"], IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let signature = Signature::now("test", "test@example.com").unwrap();
        let parents: Vec<git2::Commit> = repo
            .head()
            .ok()
            .and_then(|head| head.peel_to_commit().ok())
            .into_iter()
            .collect();
        let parents: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            message,
            &tree,
            &parents,
        )
        .unwrap();
    }

    #[test]
    fn repository_lookup_distinguishes_unborn_and_detached_heads_from_plain_directories() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        assert!(repository_branch(path).is_err());
        let repo = Repository::init(path).unwrap();
        assert_eq!(repository_branch(path).unwrap(), None);
        commit_all(&repo, "Initialize");
        let head = repo.head().unwrap();
        assert_eq!(
            repository_branch(path).unwrap().as_deref(),
            head.shorthand().ok()
        );
        repo.set_head_detached(head.target().unwrap()).unwrap();
        assert_eq!(repository_branch(path).unwrap(), None);
    }

    #[test]
    fn slugs_and_suffixes() {
        assert_eq!(slug("Claude Code"), "claude-code");
        assert_eq!(slug("  "), "agent");
        assert_eq!(to_base36(0), "0");
        assert_eq!(to_base36(36 * 36 + 1), "101");
    }

    #[test]
    fn default_thread_mode_only_uses_worktrees_for_ready_projects() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path();
        assert!(!default_uses_worktree(NewThreadMode::Worktree, None));
        assert!(!default_uses_worktree(
            NewThreadMode::Worktree,
            Some(directory)
        ));
        let repo = Repository::init(directory).unwrap();
        assert!(!default_uses_worktree(
            NewThreadMode::Worktree,
            Some(directory)
        ));
        commit_all(&repo, "init");
        assert!(!default_uses_worktree(
            NewThreadMode::Local,
            Some(directory)
        ));
        assert!(default_uses_worktree(
            NewThreadMode::Worktree,
            Some(directory)
        ));
    }

    #[test]
    fn configured_root_and_branch_prefix_apply_without_stranding_invalid_branches() {
        let temp = tempfile::tempdir().unwrap();
        let repo_dir = temp.path().join("repo");
        let repo = Repository::init(&repo_dir).unwrap();
        commit_all(&repo, "init");
        let base = temp.path().canonicalize().unwrap();
        let location = base.join("my checkouts");
        let mut settings = Settings {
            worktree_prefix: "feature/desktop/".into(),
            worktree_location: Some(location.to_str().unwrap().into()),
            ..Settings::default()
        };
        let created =
            create_worktree(&repo_dir, "Feature one", &WorktreeOptions::from(&settings)).unwrap();
        assert_eq!(created.path.parent(), Some(location.as_path()));
        assert!(created.branch.starts_with("feature/desktop/feature-one-"));
        assert_eq!(
            current_branch(&created.path).as_ref(),
            Some(&created.branch)
        );
        discard_worktree(&created).unwrap();
        settings.worktree_prefix.clear();
        let bare = create_worktree(&repo_dir, "task", &WorktreeOptions::from(&settings)).unwrap();
        assert!(bare.branch.starts_with("task-"));
        discard_worktree(&bare).unwrap();
        settings.worktree_prefix = "space is invalid/".into();
        assert!(create_worktree(&repo_dir, "failure", &WorktreeOptions::from(&settings)).is_err());
        assert_eq!(repo.branches(None).unwrap().count(), 1);
    }

    #[test]
    fn creates_reports_and_removes_worktrees() {
        let base = std::env::temp_dir().join(format!("git-test-{}", std::process::id()));
        std::fs::create_dir_all(base.join("repo")).unwrap();
        let base = base.canonicalize().unwrap();
        let repo_dir = base.join("repo");
        let repo = Repository::init(&repo_dir).unwrap();
        std::fs::write(repo_dir.join("a.txt"), "one\n").unwrap();
        commit_all(&repo, "init");

        std::fs::write(repo_dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        assert_eq!(
            diff_stats(&repo_dir),
            Some(DiffStats {
                files: 1,
                insertions: 2,
                deletions: 0
            })
        );

        let settings = WorktreeOptions::from(&Settings::default());
        let created = create_worktree(&repo_dir, "Fix the tests", &settings).unwrap();
        let worktree = created.path.clone();
        assert!(worktree.starts_with(base.join("repo-worktrees")));
        assert!(worktree.join("a.txt").exists());
        assert!(created.branch.starts_with("harness/fix-the-tests-"));
        assert_eq!(Some(created.base.clone()), current_branch(&repo_dir));
        // Creating from inside a worktree still targets the main repository.
        let nested = create_worktree(&worktree, "Codex", &settings).unwrap();
        assert!(nested.path.starts_with(base.join("repo-worktrees")));

        std::fs::write(worktree.join("new.txt"), "work").unwrap();
        assert!(remove_worktree(&worktree, false).is_err());
        std::fs::remove_file(worktree.join("new.txt")).unwrap();
        remove_worktree(&worktree, false).unwrap();
        assert!(!worktree.exists());
        std::fs::write(nested.path.join("new.txt"), "work").unwrap();
        discard_worktree(&nested).unwrap();
        assert!(!nested.path.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn merges_a_worktree_back_into_its_base() {
        let base = std::env::temp_dir().join(format!("git-merge-test-{}", std::process::id()));
        std::fs::create_dir_all(base.join("repo")).unwrap();
        let base = base.canonicalize().unwrap();
        let repo_dir = base.join("repo");
        let repo = Repository::init(&repo_dir).unwrap();
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "test").unwrap();
        config.set_str("user.email", "test@example.com").unwrap();
        std::fs::write(repo_dir.join("a.txt"), "one\n").unwrap();
        commit_all(&repo, "init");

        let created = create_worktree(
            &repo_dir,
            "feature",
            &WorktreeOptions::from(&Settings::default()),
        )
        .unwrap();
        std::fs::write(created.path.join("b.txt"), "two\n").unwrap();
        merge_worktree(&created, "Add b").unwrap();
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("b.txt")).unwrap(),
            "two\n"
        );
        discard_worktree(&created).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }
}
