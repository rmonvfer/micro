//! `@` mentions of the files and folders in a thread's working directory:
//! the token being typed, an index of the directory, and how its entries
//! rank against a query.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    ops::Range,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::Global;

use crate::fuzzy::{match_strings, StringMatchCandidate};

/// Most entries an index keeps; the shallowest are kept.
const MAX_ENTRIES: usize = 30_000;
/// Deepest a directory walk goes outside a git repository.
const WALK_DEPTH: usize = 8;
/// Folders a directory walk never enters.
const SKIPPED_DIRS: &[&str] = &["node_modules", "target", "dist", "build", "__pycache__"];
/// Rows a mention palette lists.
pub const MAX_RESULTS: usize = 50;
/// How long an index serves before it is built again.
const REFRESH_AFTER: Duration = Duration::from_secs(10);

/// An `@` being typed: where it sits in the text and what follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionToken {
    /// Byte range of the whole token, `@` included, up to the next
    /// whitespace.
    pub range: Range<usize>,
    /// What was typed between the `@` and the cursor.
    pub query: String,
}

/// The mention the cursor is in: an `@` at the start of the text or after
/// whitespace, with no whitespace between it and the cursor.
pub fn mention_at(text: &str, cursor: usize) -> Option<MentionToken> {
    if cursor > text.len() || !text.is_char_boundary(cursor) {
        return None;
    }
    let start = text[..cursor]
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let query = text[start..cursor].strip_prefix('@')?;
    if query.contains(['@', '"']) {
        return None;
    }
    let end = text[cursor..]
        .find(char::is_whitespace)
        .map_or(text.len(), |index| cursor + index);
    Some(MentionToken {
        range: start..end,
        query: query.to_string(),
    })
}

/// How a mention of a path relative to the working directory reads:
/// folders end in `/`, and paths holding whitespace are quoted.
pub fn mention_text(path: &str, is_dir: bool) -> String {
    let shown = match is_dir {
        true => format!("{path}/"),
        false => path.to_string(),
    };
    match shown.contains(char::is_whitespace) {
        true => format!("@\"{shown}\""),
        false => format!("@{shown}"),
    }
}

/// Paths in standalone mention tokens, with their byte ranges in the prompt.
pub fn paths(text: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    let mut remaining = text;
    std::iter::from_fn(move || {
        while !remaining.is_empty() {
            remaining = remaining.trim_start();
            let start = text.len() - remaining.len();
            if let Some(after_at) = remaining.strip_prefix('@') {
                let mention = match after_at.strip_prefix('"') {
                    Some(quoted) => quoted.split_once('"'),
                    None => {
                        let end = after_at.find(char::is_whitespace).unwrap_or(after_at.len());
                        Some(after_at.split_at(end))
                    }
                };
                if let Some((path, rest)) = mention
                    && !path.is_empty()
                    && (rest.is_empty() || rest.starts_with(char::is_whitespace))
                {
                    remaining = rest;
                    return Some((start..text.len() - rest.len(), path));
                }
            }
            let end = remaining
                .find(char::is_whitespace)
                .unwrap_or(remaining.len());
            remaining = &remaining[end..];
        }
        None
    })
}

/// The edit that completes `token` with `mention`: the range to replace and
/// what goes there, the mention followed by one space.
pub fn completion(text: &str, token: &MentionToken, mention: &str) -> (Range<usize>, String) {
    let end = match text[token.range.end..].starts_with(' ') {
        true => token.range.end + 1,
        false => token.range.end,
    };
    (token.range.start..end, format!("{mention} "))
}

/// A file or folder of the working directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    /// Relative to the working directory, separated by `/`.
    pub path: String,
    pub is_dir: bool,
}

impl IndexEntry {
    /// The last component of the path.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The folder holding the entry, empty at the top level.
    pub fn dir(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }

    fn depth(&self) -> usize {
        self.path.matches('/').count()
    }
}

/// An entry that matched a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatch {
    /// Index of the entry in the index.
    pub index: usize,
    /// Byte ranges of the path that matched.
    pub highlights: Vec<Range<usize>>,
}

/// The files and folders of a working directory, shallowest first.
pub struct FileIndex {
    entries: Vec<IndexEntry>,
    candidates: Vec<StringMatchCandidate>,
    built_at: Instant,
}

impl FileIndex {
    /// Index the working directory: the files git does not ignore inside a
    /// repository, otherwise a bounded walk.
    pub fn build(cwd: &Path) -> Self {
        Self::try_build(cwd).unwrap_or_else(|_| Self::from_files([]))
    }

    pub(super) fn try_build(cwd: &Path) -> std::io::Result<Self> {
        let files = match git_files(cwd) {
            Some(files) => files,
            None => walk(cwd)?,
        };
        Ok(Self::from_files(files))
    }

    /// An index of `files` and every folder that holds one.
    pub fn from_files(files: impl IntoIterator<Item = String>) -> Self {
        let files: BTreeSet<String> = files
            .into_iter()
            .map(|file| file.trim_end_matches('/').to_string())
            .filter(|file| !file.is_empty())
            .collect();
        let dirs: BTreeSet<String> = files
            .iter()
            .flat_map(|file| {
                file.match_indices('/')
                    .map(|(index, _)| file[..index].to_string())
            })
            .collect();
        let mut entries: Vec<IndexEntry> = dirs
            .into_iter()
            .map(|path| IndexEntry { path, is_dir: true })
            .chain(files.into_iter().map(|path| IndexEntry {
                path,
                is_dir: false,
            }))
            .collect();
        entries.sort_by(|a, b| {
            a.depth()
                .cmp(&b.depth())
                .then_with(|| b.is_dir.cmp(&a.is_dir))
                .then_with(|| a.path.cmp(&b.path))
        });
        entries.truncate(MAX_ENTRIES);
        let candidates = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| StringMatchCandidate::new(index, &entry.path))
            .collect();
        Self {
            entries,
            candidates,
            built_at: Instant::now(),
        }
    }

    pub fn entries(&self) -> &[IndexEntry] {
        &self.entries
    }

    pub fn contains_mention(&self, path: &str) -> bool {
        let is_dir = path.ends_with('/');
        let path = path.trim_end_matches('/');
        let depth = path.matches('/').count();
        self.entries
            .binary_search_by(|entry| {
                entry
                    .depth()
                    .cmp(&depth)
                    .then_with(|| is_dir.cmp(&entry.is_dir))
                    .then_with(|| entry.path.as_str().cmp(path))
            })
            .is_ok()
    }

    fn is_fresh(&self) -> bool {
        self.built_at.elapsed() < REFRESH_AFTER
    }

    /// Entries matching `query`, best first: those whose name starts with
    /// it, then those whose path does, then the other fuzzy matches. An
    /// empty query lists the shallowest entries.
    pub fn search(&self, query: &str, limit: usize) -> Vec<FileMatch> {
        if query.is_empty() {
            return (0..self.entries.len().min(limit))
                .map(|index| FileMatch {
                    index,
                    highlights: Vec::new(),
                })
                .collect();
        }
        let query_lower = query.to_lowercase();
        let mut matches: Vec<(u8, FileMatch)> =
            match_strings(&self.candidates, query, false, true, usize::MAX)
                .into_iter()
                .map(|found| {
                    let entry = &self.entries[found.candidate_id];
                    let tier = match (
                        entry.name().to_lowercase().starts_with(&query_lower),
                        entry.path.to_lowercase().starts_with(&query_lower),
                    ) {
                        (true, _) => 0,
                        (false, true) => 1,
                        (false, false) => 2,
                    };
                    let highlights = found.ranges().collect();
                    (
                        tier,
                        FileMatch {
                            index: found.candidate_id,
                            highlights,
                        },
                    )
                })
                .collect();
        matches.sort_by_key(|(tier, _)| *tier);
        matches
            .into_iter()
            .take(limit)
            .map(|(_, found)| found)
            .collect()
    }
}

/// `highlights` of an entry's path that fall on its name, relative to the
/// name's start.
pub fn name_highlights(entry: &IndexEntry, highlights: &[Range<usize>]) -> Vec<Range<usize>> {
    let offset = entry.path.len() - entry.name().len();
    highlights
        .iter()
        .filter(|range| range.end > offset)
        .map(|range| range.start.max(offset) - offset..range.end - offset)
        .collect()
}

/// The files of a git repository that git does not ignore, tracked or not,
/// relative to `cwd`. `None` outside a repository.
fn git_files(cwd: &Path) -> Option<Vec<String>> {
    let output = Command::new("git")
        .args(["ls-files", "-co", "--exclude-standard", "-z"])
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// The files under `cwd`, breadth first, skipping hidden and build folders
/// and stopping at [`WALK_DEPTH`] or [`MAX_ENTRIES`].
fn walk(cwd: &Path) -> std::io::Result<Vec<String>> {
    let mut files = Vec::new();
    let mut level: Vec<PathBuf> = vec![PathBuf::new()];
    for _ in 0..WALK_DEPTH {
        let mut next = Vec::new();
        for relative in level {
            let read = match fs::read_dir(cwd.join(&relative)) {
                Ok(read) => read,
                Err(error) if relative.as_os_str().is_empty() => return Err(error),
                Err(_) => continue,
            };
            for entry in read.flatten() {
                if files.len() >= MAX_ENTRIES {
                    return Ok(files);
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let path = relative.join(&name);
                if file_type.is_dir() {
                    if !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_str()) {
                        next.push(path);
                    }
                } else {
                    files.push(path.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    Ok(files)
}

/// The file indexes built so far, by working directory, shared by every
/// thread.
#[derive(Default)]
pub struct FileIndexes {
    indexes: HashMap<PathBuf, Arc<FileIndex>>,
    building: HashSet<PathBuf>,
}

impl Global for FileIndexes {}

impl FileIndexes {
    /// The index of `cwd` as last built.
    pub fn get(&self, cwd: &Path) -> Option<Arc<FileIndex>> {
        self.indexes.get(cwd).cloned()
    }

    /// Whether to build the index of `cwd` now: it is missing or stale and
    /// no build is under way. A `true` marks a build as started.
    pub fn begin_build(&mut self, cwd: &Path) -> bool {
        let fresh = self.indexes.get(cwd).is_some_and(|index| index.is_fresh());
        if fresh || self.building.contains(cwd) {
            return false;
        }
        self.building.insert(cwd.to_path_buf());
        true
    }

    pub fn finish_build(&mut self, cwd: PathBuf, index: FileIndex) {
        self.building.remove(&cwd);
        self.indexes.insert(cwd, Arc::new(index));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(files: &[&str]) -> FileIndex {
        FileIndex::from_files(files.iter().map(|file| file.to_string()))
    }

    fn found_paths(index: &FileIndex, query: &str) -> Vec<String> {
        index
            .search(query, MAX_RESULTS)
            .into_iter()
            .map(|found| index.entries()[found.index].path.clone())
            .collect()
    }

    #[test]
    fn tokens_start_at_an_at_after_whitespace() {
        assert_eq!(
            mention_at("@src", 4),
            Some(MentionToken {
                range: 0..4,
                query: "src".into()
            })
        );
        assert_eq!(
            mention_at("look at @ma", 11),
            Some(MentionToken {
                range: 8..11,
                query: "ma".into()
            })
        );
        assert_eq!(
            mention_at("x\n@", 3),
            Some(MentionToken {
                range: 2..3,
                query: String::new()
            })
        );
        assert_eq!(mention_at("mail me@host", 12), None);
        assert_eq!(mention_at("@src done", 9), None);
        assert_eq!(mention_at("plain", 5), None);
        assert_eq!(mention_at("@\"My", 4), None);
    }

    #[test]
    fn tokens_run_to_the_next_whitespace_past_the_cursor() {
        let token = mention_at("see @src/ma.rs now", 7).unwrap();
        assert_eq!(token.range, 4..14);
        assert_eq!(token.query, "sr");
    }

    #[test]
    fn completions_replace_the_token_and_leave_one_space() {
        let text = "see @sr now";
        let token = mention_at(text, 7).unwrap();
        let (range, inserted) = completion(text, &token, "@src/main.rs");
        assert_eq!(range, 4..8);
        let mut result = text.to_string();
        result.replace_range(range, &inserted);
        assert_eq!(result, "see @src/main.rs now");

        let text = "@ma";
        let token = mention_at(text, 3).unwrap();
        let (range, inserted) = completion(text, &token, "@main.rs");
        assert_eq!(range, 0..3);
        assert_eq!(inserted, "@main.rs ");
    }

    #[test]
    fn mentions_mark_folders_and_quote_whitespace() {
        assert_eq!(mention_text("src/main.rs", false), "@src/main.rs");
        assert_eq!(mention_text("src", true), "@src/");
        assert_eq!(mention_text("My Notes.md", false), "@\"My Notes.md\"");
    }

    #[test]
    fn inline_mentions_resolve_quoted_files_and_distinguish_directories() {
        let index = index(&["src/main.rs", "My Notes.md"]);
        let text = "mail me@example.org @src/ @\"My Notes.md\"\n@src/main.rs @missing";
        let resolved: Vec<_> = paths(text)
            .filter(|(_, path)| index.contains_mention(path))
            .map(|(range, path)| (&text[range], path))
            .collect();
        assert_eq!(
            resolved,
            vec![
                ("@src/", "src/"),
                ("@\"My Notes.md\"", "My Notes.md"),
                ("@src/main.rs", "src/main.rs"),
            ]
        );
        assert!(!index.contains_mention("src"));
        assert!(!index.contains_mention("src/main.rs/"));
    }

    #[test]
    fn indexes_hold_folders_and_list_the_shallowest_first() {
        let index = index(&["src/main.rs", "Cargo.toml", "src/ui/view.rs"]);
        let paths: Vec<(&str, bool)> = index
            .entries()
            .iter()
            .map(|entry| (entry.path.as_str(), entry.is_dir))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("src", true),
                ("Cargo.toml", false),
                ("src/ui", true),
                ("src/main.rs", false),
                ("src/ui/view.rs", false),
            ]
        );
        assert_eq!(index.entries()[4].name(), "view.rs");
        assert_eq!(index.entries()[4].dir(), "src/ui");
        assert_eq!(index.entries()[1].dir(), "");
    }

    #[test]
    fn names_starting_with_the_query_come_first() {
        let index = index(&[
            "docs/composer-notes.md",
            "src/composer.rs",
            "src/thread_view.rs",
            "compose/run.sh",
        ]);
        let found = found_paths(&index, "comp");
        assert!(found[..3].contains(&"compose".to_string()));
        assert!(found[..3].contains(&"src/composer.rs".to_string()));
        assert!(found[..3].contains(&"docs/composer-notes.md".to_string()));
        assert_eq!(found[3], "compose/run.sh");
        assert!(!found.contains(&"src/thread_view.rs".to_string()));
        assert_eq!(found_paths(&index, "trv"), vec!["src/thread_view.rs"]);
    }

    #[test]
    fn an_empty_query_lists_entries_up_to_the_limit() {
        let index = index(&["a.rs", "b.rs", "c.rs"]);
        assert_eq!(index.search("", 2).len(), 2);
        assert_eq!(found_paths(&index, ""), vec!["a.rs", "b.rs", "c.rs"]);
    }

    #[test]
    fn highlights_on_the_name_are_relative_to_it() {
        let entry = IndexEntry {
            path: "src/main.rs".into(),
            is_dir: false,
        };
        assert_eq!(name_highlights(&entry, &[0..1, 3..6]), vec![0..2]);
        #[allow(clippy::single_range_in_vec_init)]
        let single = [4..8];
        assert_eq!(name_highlights(&entry, &single), vec![0..4]);
    }

    #[test]
    fn walks_skip_hidden_and_build_folders() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::create_dir_all(dir.path().join(".hidden")).unwrap();
        fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
        fs::write(dir.path().join("src/lib.rs"), "").unwrap();
        fs::write(dir.path().join(".hidden/secret"), "").unwrap();
        fs::write(dir.path().join("node_modules/pkg/index.js"), "").unwrap();
        fs::write(dir.path().join(".env"), "").unwrap();
        let mut files = walk(dir.path()).unwrap();
        files.sort();
        assert_eq!(files, vec![".env", "src/lib.rs"]);
    }

    #[test]
    fn builds_start_once_until_the_index_goes_stale() {
        let mut indexes = FileIndexes::default();
        let cwd = Path::new("/work");
        assert!(indexes.begin_build(cwd));
        assert!(!indexes.begin_build(cwd));
        indexes.finish_build(cwd.to_path_buf(), index(&["a.rs"]));
        assert!(!indexes.begin_build(cwd));
        assert_eq!(indexes.get(cwd).unwrap().entries().len(), 1);
    }
}
