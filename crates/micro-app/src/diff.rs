//! Working-tree diffs through the `git` CLI: parsing unified diffs, loading
//! the changes in a checkout, and throwing them away file by file.

use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{bail, Context as _, Result};

/// Untracked files larger than this are listed without their content.
const MAX_UNTRACKED_BYTES: u64 = 1024 * 1024;
/// How much of a file git inspects for NUL bytes to call it binary.
const BINARY_SNIFF_BYTES: usize = 8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Deleted,
    Modified,
    Renamed,
    Untracked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// The full `@@ -a,b +c,d @@ context` line.
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    /// Path relative to the repository root, after any rename.
    pub path: String,
    /// The path before a rename.
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

impl FileDiff {
    fn new(path: String) -> Self {
        Self {
            path,
            old_path: None,
            status: FileStatus::Modified,
            binary: false,
            hunks: Vec::new(),
        }
    }

    pub fn additions(&self) -> usize {
        self.count(LineKind::Added)
    }

    pub fn deletions(&self) -> usize {
        self.count(LineKind::Removed)
    }

    fn count(&self, kind: LineKind) -> usize {
        self.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == kind)
            .count()
    }
}

/// Lines still expected in the hunk being parsed, per side.
struct HunkCursor {
    old_line: u32,
    new_line: u32,
    old_remaining: u32,
    new_remaining: u32,
}

impl HunkCursor {
    fn is_open(&self) -> bool {
        self.old_remaining > 0 || self.new_remaining > 0
    }
}

/// Parse `git diff` output into one entry per file.
pub fn parse(unified: &str) -> Vec<FileDiff> {
    let mut files = Vec::new();
    let mut file: Option<FileDiff> = None;
    let mut cursor: Option<HunkCursor> = None;

    for raw in unified.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if let (Some(current), Some(hunk_cursor)) = (file.as_mut(), cursor.as_mut())
            && hunk_cursor.is_open()
            && let Some(hunk) = current.hunks.last_mut()
            && let Some(diff_line) = parse_hunk_line(raw, hunk_cursor)
        {
            hunk.lines.push(diff_line);
            continue;
        }

        if line.starts_with('\\') {
            // "\ No newline at end of file" annotates the previous line.
            continue;
        }

        if let Some(rest) = line.strip_prefix("diff --git ") {
            files.extend(file.take());
            cursor = None;
            let (old_path, new_path) = parse_header_paths(rest);
            let mut next = FileDiff::new(new_path.clone());
            if old_path != new_path {
                next.old_path = Some(old_path);
                next.status = FileStatus::Renamed;
            }
            file = Some(next);
            continue;
        }

        let Some(current) = file.as_mut() else {
            continue;
        };

        if line.starts_with("@@") {
            if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
                current.hunks.push(Hunk {
                    header: line.to_string(),
                    lines: Vec::new(),
                });
                cursor = Some(HunkCursor {
                    old_line: old_start,
                    new_line: new_start,
                    old_remaining: old_count,
                    new_remaining: new_count,
                });
            }
        } else if line.starts_with("new file mode") {
            current.status = FileStatus::Added;
        } else if line.starts_with("deleted file mode") {
            current.status = FileStatus::Deleted;
        } else if let Some(path) = line.strip_prefix("rename from ") {
            current.old_path = Some(unquote(path));
            current.status = FileStatus::Renamed;
        } else if let Some(path) = line.strip_prefix("rename to ") {
            current.path = unquote(path);
            current.status = FileStatus::Renamed;
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            current.binary = true;
        } else if let Some(path) = line.strip_prefix("--- ") {
            if let Some(path) = strip_side_prefix(path, "a/")
                && current.status != FileStatus::Renamed
            {
                current.path = path;
            }
        } else if let Some(path) = line.strip_prefix("+++ ")
            && let Some(path) = strip_side_prefix(path, "b/")
        {
            current.path = path;
        }
    }
    files.extend(file);
    files
}

/// One line inside a hunk, or `None` when the line does not belong to it.
fn parse_hunk_line(raw: &str, cursor: &mut HunkCursor) -> Option<DiffLine> {
    let line = raw.strip_suffix('\r').unwrap_or(raw);
    let (marker, text) = match line.chars().next() {
        Some(marker) => (marker, &line[marker.len_utf8()..]),
        // Some tools strip the trailing space of empty context lines.
        None => (' ', ""),
    };
    let text = text.to_string();
    match marker {
        ' ' if cursor.old_remaining > 0 && cursor.new_remaining > 0 => {
            let diff_line = DiffLine {
                kind: LineKind::Context,
                old_line: Some(cursor.old_line),
                new_line: Some(cursor.new_line),
                text,
            };
            cursor.old_line += 1;
            cursor.new_line += 1;
            cursor.old_remaining -= 1;
            cursor.new_remaining -= 1;
            Some(diff_line)
        }
        '-' if cursor.old_remaining > 0 => {
            let diff_line = DiffLine {
                kind: LineKind::Removed,
                old_line: Some(cursor.old_line),
                new_line: None,
                text,
            };
            cursor.old_line += 1;
            cursor.old_remaining -= 1;
            Some(diff_line)
        }
        '+' if cursor.new_remaining > 0 => {
            let diff_line = DiffLine {
                kind: LineKind::Added,
                old_line: None,
                new_line: Some(cursor.new_line),
                text,
            };
            cursor.new_line += 1;
            cursor.new_remaining -= 1;
            Some(diff_line)
        }
        _ => None,
    }
}

/// `@@ -a,b +c,d @@` → (a, b, c, d); a missing count means one line.
fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let mut parts = line.strip_prefix("@@ ")?.split(' ');
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let range = |spec: &str| -> Option<(u32, u32)> {
        match spec.split_once(',') {
            Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
            None => Some((spec.parse().ok()?, 1)),
        }
    };
    let (old_start, old_count) = range(old)?;
    let (new_start, new_count) = range(new)?;
    Some((old_start, old_count, new_start, new_count))
}

/// The old and new paths from the rest of a `diff --git a/x b/y` line.
fn parse_header_paths(rest: &str) -> (String, String) {
    if rest.starts_with('"') {
        let (first, remainder) = take_quoted(rest);
        let second = unquote(remainder.trim_start());
        return (
            strip_prefix_or_self(&first, "a/"),
            strip_prefix_or_self(&second, "b/"),
        );
    }
    if rest.ends_with('"')
        && let Some(split) = rest.find(" \"")
    {
        let first = &rest[..split];
        let second = unquote(&rest[split + 1..]);
        return (
            strip_prefix_or_self(first, "a/"),
            strip_prefix_or_self(&second, "b/"),
        );
    }
    // Without a rename both halves are equal, which disambiguates paths
    // that contain " b/".
    if rest.len() % 2 == 1 {
        let half = rest.len() / 2;
        if rest.is_char_boundary(half) {
            let (first, second) = (&rest[..half], &rest[half + 1..]);
            if let (Some(old), Some(new)) = (first.strip_prefix("a/"), second.strip_prefix("b/"))
                && old == new
            {
                return (old.to_string(), new.to_string());
            }
        }
    }
    match rest.find(" b/") {
        Some(split) => (
            strip_prefix_or_self(&rest[..split], "a/"),
            rest[split + 3..].to_string(),
        ),
        None => (rest.to_string(), rest.to_string()),
    }
}

/// The path on a `---`/`+++` line, or `None` for `/dev/null`.
fn strip_side_prefix(path: &str, prefix: &str) -> Option<String> {
    let path = path.split('\t').next().unwrap_or(path);
    if path == "/dev/null" {
        return None;
    }
    Some(strip_prefix_or_self(&unquote(path), prefix))
}

fn strip_prefix_or_self(path: &str, prefix: &str) -> String {
    path.strip_prefix(prefix).unwrap_or(path).to_string()
}

/// Decode a path git may have C-quoted (`"a\tb"`); plain paths pass through.
fn unquote(path: &str) -> String {
    if path.starts_with('"') {
        take_quoted(path).0
    } else {
        path.to_string()
    }
}

/// Decode the leading C-quoted string and return it with the remaining text.
fn take_quoted(input: &str) -> (String, &str) {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut index = 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                return (
                    String::from_utf8_lossy(&out).into_owned(),
                    &input[index + 1..],
                );
            }
            b'\\' if index + 1 < bytes.len() => {
                index += 1;
                match bytes[index] {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'a' => out.push(0x07),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'v' => out.push(0x0b),
                    digit @ b'0'..=b'7' => {
                        let mut value = (digit - b'0') as u32;
                        for _ in 0..2 {
                            match bytes.get(index + 1) {
                                Some(next @ b'0'..=b'7') => {
                                    value = value * 8 + (next - b'0') as u32;
                                    index += 1;
                                }
                                _ => break,
                            }
                        }
                        out.push(value as u8);
                    }
                    other => out.push(other),
                }
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    (String::from_utf8_lossy(&out).into_owned(), "")
}

/// Run git in `dir` and return its standard output.
fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotePath=false", "--literal-pathspecs"])
        .args(args)
        // Background refreshes must not contend for the index lock.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .context("failed to run git")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args.join(" "), stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The top-level directory of the checkout containing `dir`.
fn toplevel(dir: &Path) -> Result<PathBuf> {
    let root = git(dir, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(root.trim_end_matches(['\n', '\r'])))
}

/// The tree-ish to compare against: `base`, or `HEAD`, or the empty tree in
/// a repository without commits.
fn resolve_base(root: &Path, base: Option<&str>) -> Result<String> {
    match base {
        Some(base) => {
            let spec = format!("{base}^{{commit}}");
            git(root, &["rev-parse", "--verify", "--quiet", &spec])
                .with_context(|| format!("unknown base revision {base}"))?;
            Ok(base.to_string())
        }
        None => {
            if git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).is_ok() {
                Ok("HEAD".to_string())
            } else {
                empty_tree(root)
            }
        }
    }
}

fn empty_tree(root: &Path) -> Result<String> {
    let empty_tree = git(root, &["hash-object", "-t", "tree", "/dev/null"])?;
    Ok(empty_tree.trim().to_string())
}

/// The checkout root and the tree-ish to compare against, resolved with a
/// single git call in the common case of a valid base.
fn resolve_root_and_base(dir: &Path, base: Option<&str>) -> Result<(PathBuf, String)> {
    let revision = base.unwrap_or("HEAD");
    let spec = format!("{revision}^{{commit}}");
    if let Ok(output) = git(
        dir,
        &["rev-parse", "--show-toplevel", "--verify", "--quiet", &spec],
    ) && let Some(root) = output.lines().next()
    {
        return Ok((PathBuf::from(root), revision.to_string()));
    }
    let root = toplevel(dir)?;
    let base = match base {
        Some(base) => bail!("unknown base revision {base}"),
        None => empty_tree(&root)?,
    };
    Ok((root, base))
}

pub struct ChangePreview {
    pub files: Vec<FileDiff>,
    pub untracked_error: Option<anyhow::Error>,
}

#[cfg(test)]
pub fn load(dir: &Path, base: Option<&str>) -> Result<Vec<FileDiff>> {
    let preview = preview(dir, base)?;
    match preview.untracked_error {
        Some(error) => Err(error),
        None => Ok(preview.files),
    }
}

/// Changes in `dir`'s working tree against `base` (a commit-ish; HEAD when
/// None), including staged, unstaged and untracked files (untracked shown as
/// Untracked with full content, skipping the content of files over 1 MB or
/// binary).
pub fn preview(dir: &Path, base: Option<&str>) -> Result<ChangePreview> {
    let (root, base) = resolve_root_and_base(dir, base)?;
    // Both commands only read the checkout, so they run side by side.
    let (unified, untracked) = std::thread::scope(|scope| {
        let untracked =
            scope.spawn(|| git(&root, &["ls-files", "--others", "--exclude-standard", "-z"]));
        let unified = git(
            &root,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                &base,
                "--",
            ],
        );
        let untracked = untracked
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("git ls-files panicked")));
        (unified, untracked)
    });
    Ok(collect_changes(&root, parse(&unified?), untracked))
}

#[derive(Clone, Debug)]
pub(super) enum Comparison {
    Branch(String),
    Commit(String),
}

impl Comparison {
    pub(super) fn label(&self) -> String {
        match self {
            Self::Branch(base) => format!(
                "Branch changes · {}",
                base.strip_prefix("refs/heads/")
                    .or_else(|| base.strip_prefix("refs/remotes/"))
                    .unwrap_or(base)
            ),
            Self::Commit(commit) => format!("Commit {}", &commit[..commit.len().min(8)]),
        }
    }

    pub(super) fn preview(&self, dir: &Path) -> Result<ChangePreview> {
        let root = toplevel(dir)?;
        let head = match self {
            Self::Branch(_) => resolve_base(&root, Some("HEAD"))?,
            Self::Commit(commit) => resolve_base(&root, Some(commit))?,
        };
        let base = match self {
            Self::Branch(reference) => {
                let reference = resolve_base(&root, Some(reference))?;
                git(&root, &["merge-base", &reference, &head])?
                    .trim()
                    .to_owned()
            }
            Self::Commit(_) => {
                let parent = format!("{head}^");
                resolve_base(&root, Some(&parent)).or_else(|_| empty_tree(&root))?
            }
        };
        let unified = git(
            &root,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                &base,
                &head,
                "--",
            ],
        )?;
        Ok(ChangePreview {
            files: parse(&unified),
            untracked_error: None,
        })
    }
}

pub(super) struct ComparisonChoices {
    pub branches: Vec<(String, String)>,
    pub commits: Vec<(String, String)>,
}

pub(super) fn comparison_choices(dir: &Path) -> Result<ComparisonChoices> {
    let branches = git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)%09%(refname:short)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
    )?
    .lines()
    .filter_map(|line| {
        let mut fields = line.split('\t');
        let reference = fields.next()?;
        let label = fields.next()?;
        fields
            .next()?
            .is_empty()
            .then(|| (reference.to_owned(), label.to_owned()))
    })
    .collect();
    let commits = if resolve_base(dir, Some("HEAD")).is_ok() {
        git(dir, &["log", "-200", "--format=%H%x09%s", "HEAD", "--"])?
            .lines()
            .filter_map(|line| {
                let (sha, subject) = line.split_once('\t')?;
                Some((sha.to_owned(), format!("{} · {subject}", &sha[..8])))
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(ComparisonChoices { branches, commits })
}

fn collect_changes(
    root: &Path,
    mut files: Vec<FileDiff>,
    untracked: Result<String>,
) -> ChangePreview {
    let mut untracked_error = None;
    match untracked {
        Ok(paths) => {
            for path in paths.split('\0').filter(|path| !path.is_empty()) {
                // Nested repositories are listed as directories.
                if path.ends_with('/') {
                    continue;
                }
                // A file removed since git listed it is simply no longer a change.
                match untracked_file(root, path) {
                    Ok(Some(file)) => files.push(file),
                    Ok(None) => {}
                    Err(error) => {
                        untracked_error.get_or_insert(error);
                    }
                }
            }
        }
        Err(error) => untracked_error = Some(error),
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    ChangePreview {
        files,
        untracked_error,
    }
}

/// An untracked file presented as a diff that adds every line, or `None`
/// when it no longer exists.
fn untracked_file(root: &Path, path: &str) -> Result<Option<FileDiff>> {
    let mut file = FileDiff::new(path.to_string());
    file.status = FileStatus::Untracked;
    let full = root.join(path);
    let metadata = match fs::symlink_metadata(&full) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(err).with_context(|| format!("failed to read {}", full.display()));
        }
    };

    let content = if metadata.file_type().is_symlink() {
        let target = fs::read_link(&full)
            .with_context(|| format!("failed to read link {}", full.display()))?;
        target.to_string_lossy().into_owned().into_bytes()
    } else {
        let mut handle = match fs::File::open(&full) {
            Ok(handle) => handle,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(err).with_context(|| format!("failed to read {}", full.display()));
            }
        };
        // The head alone decides binary files, which are never read in full.
        let mut head = Vec::with_capacity(BINARY_SNIFF_BYTES);
        (&mut handle)
            .take(BINARY_SNIFF_BYTES as u64)
            .read_to_end(&mut head)
            .with_context(|| format!("failed to read {}", full.display()))?;
        if is_binary(&head) {
            file.binary = true;
            return Ok(Some(file));
        }
        if metadata.len() > MAX_UNTRACKED_BYTES {
            return Ok(Some(file));
        }
        let mut content = head;
        handle
            .read_to_end(&mut content)
            .with_context(|| format!("failed to read {}", full.display()))?;
        content
    };

    if is_binary(&content) {
        file.binary = true;
        return Ok(Some(file));
    }
    let text = String::from_utf8_lossy(&content);
    let body = text.strip_suffix('\n').unwrap_or(&text);
    if text.is_empty() {
        return Ok(Some(file));
    }
    let lines: Vec<DiffLine> = body
        .split('\n')
        .enumerate()
        .map(|(index, line)| DiffLine {
            kind: LineKind::Added,
            old_line: None,
            new_line: Some(index as u32 + 1),
            text: line.strip_suffix('\r').unwrap_or(line).to_string(),
        })
        .collect();
    file.hunks.push(Hunk {
        header: format!("@@ -0,0 +1,{} @@", lines.len()),
        lines,
    });
    Ok(Some(file))
}

fn is_binary(content: &[u8]) -> bool {
    content[..content.len().min(BINARY_SNIFF_BYTES)].contains(&0)
}

/// Throw away the working-tree changes to one file, restoring it to `base`
/// (HEAD when None); untracked/added files are deleted.
pub fn revert(dir: &Path, file: &FileDiff, base: Option<&str>) -> Result<()> {
    let root = toplevel(dir)?;
    match file.status {
        FileStatus::Untracked => remove_from_disk(&root, &file.path),
        FileStatus::Added => remove_added(&root, &file.path),
        FileStatus::Renamed => {
            let base = resolve_base(&root, base)?;
            if let Some(old_path) = &file.old_path {
                restore(&root, &base, old_path)?;
            }
            remove_added(&root, &file.path)
        }
        FileStatus::Modified | FileStatus::Deleted => {
            let base = resolve_base(&root, base)?;
            restore(&root, &base, &file.path)
        }
    }
}

/// Restore `path` in both the index and the working tree from `base`.
fn restore(root: &Path, base: &str, path: &str) -> Result<()> {
    let source = format!("--source={base}");
    git(
        root,
        &["restore", &source, "--staged", "--worktree", "--", path],
    )?;
    Ok(())
}

/// Drop a path that does not exist in the base from the index and the disk.
fn remove_added(root: &Path, path: &str) -> Result<()> {
    git(
        root,
        &[
            "rm",
            "--cached",
            "--force",
            "--quiet",
            "--ignore-unmatch",
            "--",
            path,
        ],
    )?;
    remove_from_disk(root, path)
}

/// How much of a file's change is in the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageState {
    Unstaged,
    Partial,
    Staged,
}

/// The stage state of every changed path in `dir`'s checkout, keyed by path
/// relative to the repository root. Paths without changes are absent.
pub fn stage_states(dir: &Path) -> Result<HashMap<String, StageState>> {
    let root = toplevel(dir)?;
    let status = git(
        &root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?;
    Ok(parse_status(&status))
}

/// Parse `git status --porcelain=v1 -z` output into stage states.
fn parse_status(status: &str) -> HashMap<String, StageState> {
    let mut states = HashMap::new();
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        let (Some(codes), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            continue;
        };
        let mut codes = codes.chars();
        let (index, worktree) = (codes.next().unwrap_or(' '), codes.next().unwrap_or(' '));
        // Renames and copies are followed by their source path.
        if matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C') {
            entries.next();
        }
        let in_index = !matches!(index, ' ' | '?' | '!' | 'U') && worktree != 'U';
        let in_worktree = worktree != ' ';
        let state = match (in_index, in_worktree) {
            (true, false) => StageState::Staged,
            (true, true) => StageState::Partial,
            (false, _) => StageState::Unstaged,
        };
        states.insert(path.to_string(), state);
    }
    states
}

/// Add the current content of `paths`, including deletions, to the index.
pub fn stage(dir: &Path, paths: &[String]) -> Result<()> {
    let root = toplevel(dir)?;
    let mut args = vec!["add", "--all", "--"];
    args.extend(paths.iter().map(String::as_str));
    git(&root, &args)?;
    Ok(())
}

/// Add every change in the checkout to the index.
pub fn stage_all(dir: &Path) -> Result<()> {
    let root = toplevel(dir)?;
    git(&root, &["add", "--all"])?;
    Ok(())
}

/// Reset the index entries of `paths` to HEAD, keeping the working tree.
pub fn unstage(dir: &Path, paths: &[String]) -> Result<()> {
    let root = toplevel(dir)?;
    let mut args = if has_head(&root) {
        vec!["restore", "--staged", "--"]
    } else {
        vec!["rm", "--cached", "-r", "--quiet", "--ignore-unmatch", "--"]
    };
    args.extend(paths.iter().map(String::as_str));
    git(&root, &args)?;
    Ok(())
}

/// Reset the whole index to HEAD, keeping the working tree.
pub fn unstage_all(dir: &Path) -> Result<()> {
    let root = toplevel(dir)?;
    if has_head(&root) {
        git(&root, &["reset", "--quiet"])?;
    } else {
        git(
            &root,
            &[
                "rm",
                "--cached",
                "-r",
                "--quiet",
                "--ignore-unmatch",
                "--",
                ".",
            ],
        )?;
    }
    Ok(())
}

/// Commit what is staged with `message`.
pub fn commit(dir: &Path, message: &str) -> Result<()> {
    let message = message.trim();
    if message.is_empty() {
        bail!("commit message is empty");
    }
    let root = toplevel(dir)?;
    git(&root, &["commit", "--quiet", "-m", message])?;
    Ok(())
}

fn has_head(root: &Path) -> bool {
    git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).is_ok()
}

fn remove_from_disk(root: &Path, path: &str) -> Result<()> {
    let full = root.join(path);
    match fs::remove_file(&full) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("failed to delete {}", full.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODIFIED: &str = "\
diff --git a/src/lib.rs b/src/lib.rs
index 3b18e51..a5c1966 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn one() {}
-fn two() {}
+fn deux() {}
 fn three() {}
@@ -10,2 +10,4 @@ impl Thing {
 a
+-- not a header
+--- also not a header
 b
";

    #[test]
    fn branch_and_commit_comparisons_exclude_edits_in_the_working_tree() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        git(root, &["init", "-q"]).unwrap();
        git(root, &["config", "user.name", "Reviewer"]).unwrap();
        git(root, &["config", "user.email", "reviewer@example.test"]).unwrap();
        fs::write(root.join("base"), "base\n").unwrap();
        git(root, &["add", "--", "."]).unwrap();
        git(root, &["commit", "-qm", "base"]).unwrap();
        git(root, &["branch", "comparison-base"]).unwrap();
        let base = git(root, &["rev-parse", "HEAD"]).unwrap();
        git(
            root,
            &["update-ref", "refs/remotes/upstream/main", base.trim()],
        )
        .unwrap();

        fs::write(root.join("first"), "first\n").unwrap();
        git(root, &["add", "--", "."]).unwrap();
        git(root, &["commit", "-qm", "first"]).unwrap();
        fs::write(root.join("second"), "second\n").unwrap();
        git(root, &["add", "--", "."]).unwrap();
        git(root, &["commit", "-qm", "second"]).unwrap();
        fs::write(root.join("unstaged"), "working tree\n").unwrap();

        let choices = comparison_choices(root).unwrap();
        assert_eq!(choices.commits.len(), 3);
        assert!(choices
            .branches
            .iter()
            .any(|(reference, _)| reference == "refs/remotes/upstream/main"));
        let branch = Comparison::Branch("refs/heads/comparison-base".into())
            .preview(root)
            .unwrap();
        assert_eq!(
            branch
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
        let commit = Comparison::Commit(choices.commits[0].0.clone())
            .preview(root)
            .unwrap();
        assert_eq!(commit.files[0].path, "second");
        assert_eq!(commit.files.len(), 1);
        let first = Comparison::Commit(choices.commits[2].0.clone())
            .preview(root)
            .unwrap();
        assert_eq!(first.files[0].path, "base");
        assert_eq!(first.files.len(), 1);
        assert_eq!(preview(root, None).unwrap().files[0].path, "unstaged");
    }

    #[test]
    fn parses_modified_file_with_two_hunks() {
        let files = parse(MODIFIED);
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.path, "src/lib.rs");
        assert_eq!(file.old_path, None);
        assert_eq!(file.status, FileStatus::Modified);
        assert!(!file.binary);
        assert_eq!(file.hunks.len(), 2);
        assert_eq!(file.hunks[0].header, "@@ -1,3 +1,3 @@");
        assert_eq!(
            file.hunks[0].lines[1],
            DiffLine {
                kind: LineKind::Removed,
                old_line: Some(2),
                new_line: None,
                text: "fn two() {}".into(),
            }
        );
        assert_eq!(
            file.hunks[0].lines[2],
            DiffLine {
                kind: LineKind::Added,
                old_line: None,
                new_line: Some(2),
                text: "fn deux() {}".into(),
            }
        );
        let second = &file.hunks[1];
        assert_eq!(second.header, "@@ -10,2 +10,4 @@ impl Thing {");
        assert_eq!(second.lines.len(), 4);
        assert_eq!(second.lines[2].text, "--- also not a header");
        assert_eq!(second.lines[3].old_line, Some(11));
        assert_eq!(second.lines[3].new_line, Some(13));
        assert_eq!(file.additions(), 3);
        assert_eq!(file.deletions(), 1);
    }

    #[test]
    fn parses_new_and_deleted_files() {
        let diff = "\
diff --git a/new.txt b/new.txt
new file mode 100644
index 0000000..e69de29
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+hello
+world
diff --git a/old.txt b/old.txt
deleted file mode 100644
index e69de29..0000000
--- a/old.txt
+++ /dev/null
@@ -1 +0,0 @@
-gone
";
        let files = parse(diff);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "new.txt");
        assert_eq!(files[0].status, FileStatus::Added);
        assert_eq!(files[0].additions(), 2);
        assert_eq!(files[0].hunks[0].lines[1].new_line, Some(2));
        assert_eq!(files[1].path, "old.txt");
        assert_eq!(files[1].status, FileStatus::Deleted);
        assert_eq!(files[1].deletions(), 1);
        assert_eq!(files[1].hunks[0].lines[0].old_line, Some(1));
    }

    #[test]
    fn parses_rename_with_changes() {
        let diff = "\
diff --git a/docs/old name.md b/docs/new name.md
similarity index 80%
rename from docs/old name.md
rename to docs/new name.md
index 1111111..2222222 100644
--- a/docs/old name.md
+++ b/docs/new name.md
@@ -1,2 +1,2 @@
 title
-old
+new
";
        let files = parse(diff);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "docs/new name.md");
        assert_eq!(files[0].old_path.as_deref(), Some("docs/old name.md"));
        assert_eq!(files[0].status, FileStatus::Renamed);
        assert_eq!(files[0].additions(), 1);
        assert_eq!(files[0].deletions(), 1);
    }

    #[test]
    fn parses_binary_files() {
        let diff = "\
diff --git a/logo.png b/logo.png
index 1111111..2222222 100644
Binary files a/logo.png and b/logo.png differ
diff --git a/icon.png b/icon.png
new file mode 100644
index 0000000..3333333
Binary files /dev/null and b/icon.png differ
";
        let files = parse(diff);
        assert_eq!(files.len(), 2);
        assert!(files[0].binary);
        assert_eq!(files[0].path, "logo.png");
        assert_eq!(files[0].status, FileStatus::Modified);
        assert!(files[1].binary);
        assert_eq!(files[1].path, "icon.png");
        assert_eq!(files[1].status, FileStatus::Added);
        assert!(files[1].hunks.is_empty());
    }

    #[test]
    fn skips_no_newline_markers() {
        let diff = "\
diff --git a/a.txt b/a.txt
index 1111111..2222222 100644
--- a/a.txt
+++ b/a.txt
@@ -1 +1 @@
-old
\\ No newline at end of file
+new
\\ No newline at end of file
";
        let files = parse(diff);
        let lines = &files[0].hunks[0].lines;
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "old");
        assert_eq!(lines[1].text, "new");
        assert_eq!(lines[1].new_line, Some(1));
    }

    #[test]
    fn parses_quoted_paths() {
        let diff = "\
diff --git \"a/tab\\there.txt\" \"b/tab\\there.txt\"
new file mode 100644
--- /dev/null
+++ \"b/tab\\there.txt\"
@@ -0,0 +1 @@
+x
";
        let files = parse(diff);
        assert_eq!(files[0].path, "tab\there.txt");
    }

    fn run(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&status.stderr)
        );
    }

    fn repo_with_commit() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "--quiet"]);
        fs::write(dir.path().join("tracked.txt"), "one\ntwo\nthree\n").unwrap();
        run(dir.path(), &["add", "."]);
        run(dir.path(), &["commit", "--quiet", "-m", "init"]);
        dir
    }

    #[test]
    fn keeps_tracked_changes_when_untracked_files_cannot_be_listed() {
        let directory = tempfile::tempdir().unwrap();
        let file = FileDiff::new("tracked".into());
        let preview = collect_changes(
            directory.path(),
            vec![file.clone()],
            Err(anyhow::anyhow!("read denied")),
        );
        assert_eq!(preview.files, vec![file]);
        assert_eq!(preview.untracked_error.unwrap().to_string(), "read denied");
    }

    #[test]
    fn loads_modified_and_untracked_files() {
        let dir = repo_with_commit();
        fs::write(dir.path().join("tracked.txt"), "one\n2\nthree\nfour\n").unwrap();
        fs::write(dir.path().join("fresh.txt"), "a\nb\n").unwrap();
        fs::write(dir.path().join("blob.bin"), [0u8, 1, 2, 3]).unwrap();

        let files = load(dir.path(), None).unwrap();
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["blob.bin", "fresh.txt", "tracked.txt"]);

        assert_eq!(files[0].status, FileStatus::Untracked);
        assert!(files[0].binary);

        assert_eq!(files[1].status, FileStatus::Untracked);
        assert_eq!(files[1].additions(), 2);
        assert_eq!(files[1].hunks[0].lines[1].text, "b");

        assert_eq!(files[2].status, FileStatus::Modified);
        assert_eq!(files[2].additions(), 2);
        assert_eq!(files[2].deletions(), 1);
    }

    #[test]
    fn loads_repository_without_commits() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "--quiet"]);
        fs::write(dir.path().join("staged.txt"), "x\n").unwrap();
        run(dir.path(), &["add", "staged.txt"]);
        fs::write(dir.path().join("loose.txt"), "y\n").unwrap();

        let files = load(dir.path(), None).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "loose.txt");
        assert_eq!(files[0].status, FileStatus::Untracked);
        assert_eq!(files[1].path, "staged.txt");
        assert_eq!(files[1].status, FileStatus::Added);
        assert_eq!(files[1].additions(), 1);
    }

    #[test]
    fn resolves_explicit_and_unknown_bases() {
        let dir = repo_with_commit();
        fs::write(dir.path().join("tracked.txt"), "one\n").unwrap();
        assert_eq!(load(dir.path(), Some("HEAD")).unwrap().len(), 1);
        let error = load(dir.path(), Some("no-such-branch")).unwrap_err();
        assert!(format!("{error:#}").contains("unknown base revision no-such-branch"));
    }

    #[test]
    fn reverts_modified_file() {
        let dir = repo_with_commit();
        fs::write(dir.path().join("tracked.txt"), "changed\n").unwrap();
        run(dir.path(), &["add", "tracked.txt"]);
        fs::write(dir.path().join("tracked.txt"), "changed again\n").unwrap();

        let files = load(dir.path(), None).unwrap();
        assert_eq!(files.len(), 1);
        revert(dir.path(), &files[0], None).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join("tracked.txt")).unwrap(),
            "one\ntwo\nthree\n"
        );
        assert!(load(dir.path(), None).unwrap().is_empty());
    }

    #[test]
    fn reverts_untracked_file() {
        let dir = repo_with_commit();
        fs::write(dir.path().join("fresh.txt"), "a\n").unwrap();

        let files = load(dir.path(), None).unwrap();
        assert_eq!(files.len(), 1);
        revert(dir.path(), &files[0], None).unwrap();

        assert!(!dir.path().join("fresh.txt").exists());
        assert!(load(dir.path(), None).unwrap().is_empty());
    }

    #[test]
    fn parses_porcelain_status() {
        let status = "M  staged.rs\0MM both.rs\0 M loose.rs\0?? fresh.rs\0R  new.rs\0old.rs\0D  gone.rs\0UU conflict.rs\0";
        let states = parse_status(status);
        assert_eq!(states.len(), 7);
        assert_eq!(states["staged.rs"], StageState::Staged);
        assert_eq!(states["both.rs"], StageState::Partial);
        assert_eq!(states["loose.rs"], StageState::Unstaged);
        assert_eq!(states["fresh.rs"], StageState::Unstaged);
        assert_eq!(states["new.rs"], StageState::Staged);
        assert_eq!(states["gone.rs"], StageState::Staged);
        assert_eq!(states["conflict.rs"], StageState::Unstaged);
    }

    /// A repository whose commits work without the user's git identity.
    fn committable_repo() -> tempfile::TempDir {
        let dir = repo_with_commit();
        run(dir.path(), &["config", "user.name", "test"]);
        run(dir.path(), &["config", "user.email", "test@example.com"]);
        run(dir.path(), &["config", "commit.gpgsign", "false"]);
        dir
    }

    #[test]
    fn stages_and_unstages_files() {
        let dir = repo_with_commit();
        fs::write(dir.path().join("tracked.txt"), "changed\n").unwrap();
        fs::write(dir.path().join("fresh.txt"), "a\n").unwrap();
        let states = stage_states(dir.path()).unwrap();
        assert_eq!(states["tracked.txt"], StageState::Unstaged);
        assert_eq!(states["fresh.txt"], StageState::Unstaged);

        stage(dir.path(), &["fresh.txt".into()]).unwrap();
        let states = stage_states(dir.path()).unwrap();
        assert_eq!(states["fresh.txt"], StageState::Staged);
        assert_eq!(states["tracked.txt"], StageState::Unstaged);

        fs::write(dir.path().join("fresh.txt"), "a\nb\n").unwrap();
        assert_eq!(
            stage_states(dir.path()).unwrap()["fresh.txt"],
            StageState::Partial
        );

        stage_all(dir.path()).unwrap();
        let states = stage_states(dir.path()).unwrap();
        assert!(states.values().all(|state| *state == StageState::Staged));

        unstage(dir.path(), &["tracked.txt".into()]).unwrap();
        let states = stage_states(dir.path()).unwrap();
        assert_eq!(states["tracked.txt"], StageState::Unstaged);
        assert_eq!(states["fresh.txt"], StageState::Staged);

        unstage_all(dir.path()).unwrap();
        let states = stage_states(dir.path()).unwrap();
        assert!(states.values().all(|state| *state == StageState::Unstaged));
        // Unstaging never touches the working tree.
        assert_eq!(load(dir.path(), None).unwrap().len(), 2);
    }

    #[test]
    fn stages_deleted_files() {
        let dir = repo_with_commit();
        fs::remove_file(dir.path().join("tracked.txt")).unwrap();
        stage(dir.path(), &["tracked.txt".into()]).unwrap();
        assert_eq!(
            stage_states(dir.path()).unwrap()["tracked.txt"],
            StageState::Staged
        );
    }

    #[test]
    fn unstages_in_repository_without_commits() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "--quiet"]);
        fs::write(dir.path().join("a.txt"), "x\n").unwrap();
        stage_all(dir.path()).unwrap();
        assert_eq!(
            stage_states(dir.path()).unwrap()["a.txt"],
            StageState::Staged
        );
        unstage(dir.path(), &["a.txt".into()]).unwrap();
        assert_eq!(
            stage_states(dir.path()).unwrap()["a.txt"],
            StageState::Unstaged
        );
        stage_all(dir.path()).unwrap();
        unstage_all(dir.path()).unwrap();
        assert_eq!(
            stage_states(dir.path()).unwrap()["a.txt"],
            StageState::Unstaged
        );
    }

    #[test]
    fn commits_only_staged_changes() {
        let dir = committable_repo();
        fs::write(dir.path().join("tracked.txt"), "changed\n").unwrap();
        fs::write(dir.path().join("fresh.txt"), "a\n").unwrap();
        stage(dir.path(), &["tracked.txt".into()]).unwrap();

        commit(dir.path(), "  update tracked\n").unwrap();

        let files = load(dir.path(), None).unwrap();
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["fresh.txt"]);
        let log = git(dir.path(), &["log", "-1", "--format=%s"]).unwrap();
        assert_eq!(log.trim(), "update tracked");
    }

    #[test]
    fn reports_commit_failures() {
        let dir = committable_repo();
        assert!(commit(dir.path(), "   ").is_err());
        let error = commit(dir.path(), "nothing staged").unwrap_err();
        assert!(format!("{error:#}").contains("git commit"));
    }

    #[test]
    fn reverts_staged_new_file() {
        let dir = repo_with_commit();
        fs::write(dir.path().join("added.txt"), "a\n").unwrap();
        run(dir.path(), &["add", "added.txt"]);

        let files = load(dir.path(), None).unwrap();
        assert_eq!(files[0].status, FileStatus::Added);
        revert(dir.path(), &files[0], None).unwrap();

        assert!(!dir.path().join("added.txt").exists());
        assert!(load(dir.path(), None).unwrap().is_empty());
    }
}
