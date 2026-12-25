//! The review pane: every change in a thread's checkout as a syntax
//! highlighted unified diff, with per-file collapse, revert and staging,
//! review progress, inline comments for the agent, and committing.
//!
//! Loading and syntax highlighting run on the background executor. The pane
//! flattens the diff into rows and hands them to a virtualized list, so each
//! frame only builds the rows on screen.

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

use gpui::{
    div, list, prelude::*, px, AnyElement, App, AsyncApp, ClickEvent, Context, Div, ElementId,
    Entity, EventEmitter, FocusHandle, Focusable, FontStyle, FontWeight, HighlightStyle, Hsla,
    ListAlignment, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PromptLevel, ScrollEvent, SharedString, Stateful, StyledText, Subscription, Task, WeakEntity,
    Window,
};

use crate::{
    components::{button, icon, icon_button, tooltip, tree_row_icon, ContextMenu},
    composer::{Composer, ComposerEvent},
    diff::{self, DiffLine, FileDiff, FileStatus, LineKind, StageState},
    highlight,
    review::{self, Comment, LineAnchor},
    settings::SettingsStore,
    text_input::{TextInput, TextInputEvent},
    theme::{self, ActiveThemeExt, Appearance, Theme},
    thread::Thread,
};

mod comparison;
mod render;
mod rows;
use comparison::ComparisonPicker;
use rows::*;

/// Lines shown per file before the "Show more" button.
const INITIAL_LINES: usize = 400;
/// Lines revealed by each click on "Show more".
const MORE_LINES_STEP: usize = 2000;
/// Lines highlighted per background batch. Batches start at the file under
/// the scroll position, so the code on screen is colored first.
const HIGHLIGHT_BATCH_LINES: usize = 1500;
const LIST_OVERDRAW: Pixels = px(600.);
const LINE_HEIGHT: gpui::Rems = gpui::rems(17. / 16.);
const GUTTER_WIDTH: Pixels = px(44.);
const MARKER_WIDTH: Pixels = px(16.);
const TAB_WIDTH: usize = 4;
/// Room left of comments so they line up with the code.
const CODE_INDENT: Pixels = px(104.);
const COMMENT_BUTTON_SIZE: Pixels = px(15.);
/// The group every diff line belongs to, for its hover-only comment button.
const LINE_GROUP: &str = "diff-line";
const COMMIT_PROMPT: &str =
    "Write a concise conventional commit message for the staged changes and commit them.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffViewEvent {
    /// The file list or its line counts changed.
    Changed,
    /// The user asked the agent working in this checkout to act on a prompt.
    SendPrompt {
        recipient: WeakEntity<Thread>,
        prompt: String,
    },
}

/// A diff line ready to draw: tabs expanded, with its syntax highlights.
#[derive(Clone, Debug, PartialEq)]
struct RenderedLine {
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileNote {
    Binary,
    NoTextChanges,
}

/// One entry of the virtualized list. A wrapped line remains a single
/// reviewable item with one line number, marker and comment anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    File {
        file: usize,
    },
    Note {
        file: usize,
        note: FileNote,
    },
    Hunk {
        file: usize,
        hunk: usize,
    },
    /// `index` counts the file's lines across all of its hunks.
    Line {
        file: usize,
        hunk: usize,
        line: usize,
        index: usize,
    },
    ShowMore {
        file: usize,
        count: usize,
    },
    /// A saved comment, under the last line it covers.
    Comment {
        file: usize,
        id: u64,
    },
    /// The comment being written, under the last line it covers.
    Draft {
        file: usize,
    },
}

/// What goes under a diff line besides the next line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inline {
    Comment(u64),
    Draft,
}

/// Rows to place under lines, by path and the anchor of the line.
type Inlines<'a> = HashMap<&'a str, HashMap<LineAnchor, Vec<Inline>>>;

/// Lines picked by dragging from a line's comment button. Each end holds the
/// line's index within its file and its anchor.
struct LineSelection {
    path: String,
    start: (usize, LineAnchor),
    end: (usize, LineAnchor),
}

/// The comment box open under a run of lines.
struct Draft {
    path: String,
    start: LineAnchor,
    end: LineAnchor,
    /// The saved comment being edited, if any.
    editing: Option<u64>,
    composer: Entity<Composer>,
    _subscription: Subscription,
}

/// The commit message box at the top of the pane.
struct CommitBox {
    input: Entity<TextInput>,
    _subscription: Subscription,
}

/// Lines of `file` to highlight from its start, on the background executor.
struct HighlightJob {
    file: Arc<FileDiff>,
    lines: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ReviewPosition {
    file: usize,
    hunk: Option<usize>,
}

enum LoadState {
    Loading,
    Loaded,
    Failed(SharedString),
    NoRepository,
}

/// Colors that mark added and removed lines.
struct DiffColors {
    added: Hsla,
    removed: Hsla,
    renamed: Hsla,
}

impl DiffColors {
    fn new(theme: &Theme) -> Self {
        Self {
            added: theme::to_hsla(theme.terminal.ansi[2]),
            removed: theme::to_hsla(theme.terminal.ansi[1]),
            renamed: theme::to_hsla(theme.terminal.ansi[3]),
        }
    }
}

pub struct DiffView {
    dir: PathBuf,
    agent_thread: Option<WeakEntity<Thread>>,
    _agent_subscription: Option<Subscription>,
    checkpoint: Option<crate::engine::TurnCheckpoint>,
    latest_checkpoint: Option<crate::engine::TurnCheckpoint>,
    comparison: Option<diff::Comparison>,
    comparison_picker: Option<ComparisonPicker>,
    toolbar_menu: Option<Entity<ContextMenu>>,
    files: Vec<Arc<FileDiff>>,
    /// Added and removed lines per file, parallel to `files`.
    line_counts: Vec<(usize, usize)>,
    rows: Vec<Row>,
    file_tree_open: bool,
    compact_toolbar: bool,
    collapsed_folders: HashSet<PathBuf>,
    tree_rows: Vec<(PathBuf, Option<usize>)>,
    list_state: ListState,
    review_position: Option<ReviewPosition>,
    viewed_files: HashSet<String>,
    word_wrap: bool,
    scroll_left: Pixels,
    widest_line: Rc<Cell<Pixels>>,
    _settings_subscription: Subscription,
    state: LoadState,
    /// The last failed git operation, shown under the header.
    git_error: Option<SharedString>,
    incomplete_preview: bool,
    /// Serializes the git commands that write the index.
    git_lock: Arc<Mutex<()>>,
    collapsed: HashSet<String>,
    /// Lines shown for files expanded past `INITIAL_LINES`, by path.
    line_limits: HashMap<String, usize>,
    /// Highlighted leading lines per path, for `highlight_appearance`.
    highlights: HashMap<String, Vec<RenderedLine>>,
    highlight_appearance: Option<Appearance>,
    /// Bumped whenever cached highlights become stale, so that batches
    /// started earlier are discarded.
    highlight_generation: u64,
    highlighting: bool,
    highlight_task: Option<Task<()>>,
    focus_handle: FocusHandle,
    loading: bool,
    /// A refresh arrived during a load and runs once that load ends.
    reload_pending: bool,
    load_task: Option<Task<()>>,
    comments: Vec<Comment>,
    next_comment_id: u64,
    /// File line indices covered by comments, by path.
    comment_spans: HashMap<String, Vec<RangeInclusive<usize>>>,
    selection: Option<LineSelection>,
    draft: Option<Draft>,
    /// File line indices the draft covers, with its path.
    draft_span: Option<(String, RangeInclusive<usize>)>,
    stage_states: HashMap<String, StageState>,
    commit_box: Option<CommitBox>,
    committing: bool,
}

impl EventEmitter<DiffViewEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DiffView {
    pub fn new(dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let list_state = ListState::new(0, ListAlignment::Top, LIST_OVERDRAW);
        let entity = cx.weak_entity();
        list_state.set_scroll_handler(move |_, _, cx| {
            let _ = entity.update(cx, |view, cx| {
                view.review_position = None;
                cx.notify();
            });
        });
        let mut view = Self {
            dir,
            agent_thread: None,
            _agent_subscription: None,
            checkpoint: None,
            latest_checkpoint: None,
            comparison: None,
            comparison_picker: None,
            toolbar_menu: None,
            files: Vec::new(),
            line_counts: Vec::new(),
            rows: Vec::new(),
            file_tree_open: false,
            compact_toolbar: false,
            collapsed_folders: HashSet::new(),
            tree_rows: Vec::new(),
            list_state,
            review_position: None,
            viewed_files: HashSet::new(),
            word_wrap: SettingsStore::get(cx).diff_word_wrap,
            scroll_left: Pixels::ZERO,
            widest_line: Rc::default(),
            _settings_subscription: cx.observe_global::<SettingsStore>(|view, cx| {
                let word_wrap = SettingsStore::get(cx).diff_word_wrap;
                if word_wrap != view.word_wrap {
                    view.word_wrap = word_wrap;
                    view.scroll_left = Pixels::ZERO;
                    view.list_state.remeasure();
                    cx.notify();
                }
            }),
            state: LoadState::Loading,
            git_error: None,
            incomplete_preview: false,
            git_lock: Arc::new(Mutex::new(())),
            collapsed: HashSet::new(),
            line_limits: HashMap::new(),
            highlights: HashMap::new(),
            highlight_appearance: None,
            highlight_generation: 0,
            highlighting: false,
            highlight_task: None,
            focus_handle: cx.focus_handle(),
            loading: false,
            reload_pending: false,
            load_task: None,
            comments: Vec::new(),
            next_comment_id: 0,
            comment_spans: HashMap::new(),
            selection: None,
            draft: None,
            draft_span: None,
            stage_states: HashMap::new(),
            commit_box: None,
            committing: false,
        };
        view.refresh(cx);
        view
    }

    pub(crate) fn set_agent_thread(&mut self, thread: &Entity<Thread>, cx: &mut Context<Self>) {
        if self
            .agent_thread
            .as_ref()
            .is_some_and(|owner| owner == thread)
        {
            return;
        }
        let mut can_send = thread.read(cx).child_accepts_input();
        self.agent_thread = Some(thread.downgrade());
        self._agent_subscription = Some(cx.observe(thread, move |_, thread, cx| {
            let accepts_input = thread.read(cx).child_accepts_input();
            if accepts_input != can_send {
                can_send = accepts_input;
                cx.notify();
            }
        }));
        cx.notify();
    }

    fn can_send_to_agent(&self, cx: &App) -> bool {
        self.agent_thread
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .is_some_and(|thread| thread.read(cx).child_accepts_input())
    }

    fn emit_agent_prompt(&self, prompt: String, cx: &mut Context<Self>) -> bool {
        let Some(recipient) = self
            .agent_thread
            .as_ref()
            .filter(|_| self.can_send_to_agent(cx))
        else {
            return false;
        };
        cx.emit(DiffViewEvent::SendPrompt {
            recipient: recipient.clone(),
            prompt,
        });
        true
    }

    /// Show the changes of another checkout.
    pub fn set_target(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.dir == dir {
            self.refresh(cx);
            return;
        }
        self.dir = dir;
        self.checkpoint = None;
        self.comparison = None;
        self.reset_target(cx);
    }

    pub(crate) fn set_checkpoint(
        &mut self,
        checkpoint: crate::engine::TurnCheckpoint,
        cx: &mut Context<Self>,
    ) {
        self.checkpoint = Some(checkpoint);
        self.comparison = None;
        self.reset_target(cx);
    }

    pub(super) fn set_latest_checkpoint(
        &mut self,
        checkpoint: Option<crate::engine::TurnCheckpoint>,
        cx: &mut Context<Self>,
    ) {
        if self.latest_checkpoint != checkpoint {
            self.latest_checkpoint = checkpoint;
            cx.notify();
        }
    }

    pub(super) fn clear_checkpoint(&mut self, cx: &mut Context<Self>) {
        if self.checkpoint.take().is_some() {
            self.reset_target(cx);
        }
    }

    fn reset_target(&mut self, cx: &mut Context<Self>) {
        self.state = LoadState::Loading;
        self.comparison_picker = None;
        self.toolbar_menu = None;
        self.git_error = None;
        self.incomplete_preview = false;
        self.collapsed.clear();
        self.viewed_files.clear();
        self.collapsed_folders.clear();
        self.scroll_left = Pixels::ZERO;
        self.line_limits.clear();
        self.comments.clear();
        self.selection = None;
        self.draft = None;
        self.stage_states.clear();
        self.commit_box = None;
        self.set_files(Vec::new());
        self.list_state.reset(0);
        cx.emit(DiffViewEvent::Changed);
        cx.notify();
        // Starting over drops the load still running for the previous target.
        self.start_load(cx);
    }

    /// Reload the changes in the background, keeping scroll position and
    /// per-file state for paths that are still changed. Requests made while
    /// a load runs are folded into a single reload after it.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.reload_pending = true;
            return;
        }
        self.start_load(cx);
    }

    /// Changed files, added lines, and removed lines.
    fn totals(&self) -> (usize, usize, usize) {
        let (additions, deletions) = self
            .line_counts
            .iter()
            .fold((0, 0), |(additions, deletions), (added, removed)| {
                (additions + added, deletions + removed)
            });
        (self.files.len(), additions, deletions)
    }

    fn start_load(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.reload_pending = false;
        let dir = self.dir.clone();
        let checkpoint = self.checkpoint.clone();
        let comparison = self.comparison.clone();
        self.load_task = Some(
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(checkpoint) = checkpoint {
                            return Ok(Some((checkpoint.diff()?, HashMap::new())));
                        }
                        if let Some(comparison) = comparison {
                            return Ok(Some((comparison.preview(&dir)?, HashMap::new())));
                        }
                        let preview = match diff::preview(&dir) {
                            Ok(preview) => preview,
                            Err(_)
                                if dir.is_dir()
                                    && git2::Repository::discover(&dir)
                                        .is_err_and(|e| e.code() == git2::ErrorCode::NotFound) =>
                            {
                                return Ok(None)
                            }
                            Err(error) => return Err(error),
                        };
                        let stage_states = diff::stage_states(&dir)?;
                        Ok(Some((preview, stage_states)))
                    })
                    .await;
                let _ = this.update(cx, |view, cx| view.finish_load(result, cx));
            }),
        );
    }

    fn finish_load(
        &mut self,
        result: anyhow::Result<Option<(diff::ChangePreview, HashMap<String, StageState>)>>,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        match result {
            Ok(None) => {
                self.incomplete_preview = false;
                self.set_files(Vec::new());
                self.state = LoadState::NoRepository;
                cx.emit(DiffViewEvent::Changed);
                cx.notify();
            }
            Ok(Some((preview, stage_states))) => {
                let files = preview.files;
                let incomplete = preview.untracked_error.is_some();
                if let Some(error) = preview.untracked_error {
                    log::warn!(
                        "failed to load untracked changes in {}: {error:#}",
                        self.dir.display()
                    );
                }
                if self.incomplete_preview != incomplete {
                    self.incomplete_preview = incomplete;
                    cx.notify();
                }
                if stage_states != self.stage_states {
                    self.stage_states = stage_states;
                    cx.notify();
                }
                let unchanged = matches!(self.state, LoadState::Loaded)
                    && files.len() == self.files.len()
                    && files
                        .iter()
                        .zip(&self.files)
                        .all(|(new, old)| new == old.as_ref());
                if !unchanged {
                    let paths: HashSet<&str> =
                        files.iter().map(|file| file.path.as_str()).collect();
                    self.collapsed.retain(|path| paths.contains(path.as_str()));
                    if SettingsStore::get(cx).diff_files_collapsed {
                        let known: HashSet<&str> =
                            self.files.iter().map(|file| file.path.as_str()).collect();
                        self.collapsed
                            .extend(paths.difference(&known).map(|path| (*path).to_owned()));
                    }
                    self.line_limits
                        .retain(|path, _| paths.contains(path.as_str()));
                    review::retain_anchored(&mut self.comments, &files);
                    if let Some(draft) = &self.draft {
                        let anchored = files.iter().any(|file| {
                            file.path == draft.path
                                && review::span(file, draft.start, draft.end).is_some()
                        });
                        if !anchored {
                            self.draft = None;
                        }
                    }
                    self.selection = None;
                    self.set_files(files);
                    self.state = LoadState::Loaded;
                    cx.emit(DiffViewEvent::Changed);
                    cx.notify();
                    self.schedule_highlights(cx);
                }
            }
            Err(err) => {
                log::warn!("failed to load diff for {}: {err:#}", self.dir.display());
                self.set_files(Vec::new());
                self.incomplete_preview = false;
                self.state = LoadState::Failed(format!("{err:#}").into());
                cx.emit(DiffViewEvent::Changed);
                cx.notify();
            }
        }
        if self.reload_pending {
            self.start_load(cx);
        }
    }

    /// Replace the file list, keeping the highlights of files whose diff is
    /// unchanged, and update the rows.
    fn set_files(&mut self, files: Vec<FileDiff>) {
        let previous: HashMap<&str, &FileDiff> = self
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.as_ref()))
            .collect();
        let unchanged: HashSet<String> = files
            .iter()
            .filter(|file| previous.get(file.path.as_str()) == Some(file))
            .map(|file| file.path.clone())
            .collect();
        self.highlights.retain(|path, _| unchanged.contains(path));
        self.viewed_files.retain(|path| unchanged.contains(path));
        self.review_position = None;
        self.highlight_generation += 1;
        self.line_counts = files
            .iter()
            .map(|file| (file.additions(), file.deletions()))
            .collect();
        self.files = files.into_iter().map(Arc::new).collect();
        self.sync_tree();
        self.sync_rows();
        self.scroll_left = Pixels::ZERO;
        self.widest_line.set(Pixels::ZERO);
        if self.word_wrap {
            self.list_state.remeasure();
        }
    }

    /// Rebuild the rows and tell the list which ones changed. Rows before
    /// the first and after the last difference keep their measurements, so
    /// the scroll position survives reloads and toggles.
    fn sync_rows(&mut self) {
        self.sync_spans();
        let inlines = self.inlines();
        let rows = flatten_rows(&self.files, &self.collapsed, &self.line_limits, &inlines);
        let prefix = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(old, new)| old == new)
            .count();
        let suffix = self
            .rows
            .iter()
            .rev()
            .zip(rows.iter().rev())
            .take(self.rows.len().min(rows.len()) - prefix)
            .take_while(|(old, new)| old == new)
            .count();
        self.list_state.splice(
            prefix..self.rows.len() - suffix,
            rows.len() - prefix - suffix,
        );
        self.rows = rows;
    }

    /// Drop highlights made for another light/dark appearance and color the
    /// diff again for `appearance`.
    fn sync_highlight_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        if self.highlight_appearance == Some(appearance) {
            return;
        }
        self.highlight_appearance = Some(appearance);
        self.highlights.clear();
        self.highlight_generation += 1;
        self.schedule_highlights(cx);
    }

    /// Highlight every shown line that has no highlights yet, one batch at a
    /// time on the background executor, until none is left.
    fn schedule_highlights(&mut self, cx: &mut Context<Self>) {
        if self.highlighting {
            return;
        }
        self.highlighting = true;
        self.highlight_task = Some(cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                while let Ok(Some((generation, theme, jobs))) =
                    this.update(cx, |view, cx| view.next_highlight_batch(cx))
                {
                    let tasks: Vec<Task<(String, Vec<RenderedLine>)>> = jobs
                        .into_iter()
                        .map(|job| {
                            let theme = theme.clone();
                            cx.background_executor().spawn(async move {
                                let lines = highlight_file(&job.file, job.lines, &theme);
                                (job.file.path.clone(), lines)
                            })
                        })
                        .collect();
                    let mut results = Vec::with_capacity(tasks.len());
                    for task in tasks {
                        results.push(task.await);
                    }
                    if this
                        .update(cx, |view, cx| {
                            view.apply_highlights(generation, results, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            },
        ));
    }

    /// The next files to highlight, starting at the one under the scroll
    /// position, or `None` once every shown line is highlighted.
    fn next_highlight_batch(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Arc<Theme>, Vec<HighlightJob>)> {
        let theme = cx.theme().clone();
        let mut jobs = Vec::new();
        if self.highlight_appearance == Some(theme.appearance) && !self.files.is_empty() {
            let anchor = self
                .rows
                .get(self.list_state.logical_scroll_top().item_ix)
                .map_or(0, Row::file);
            let mut lines = 0;
            for offset in 0..self.files.len() {
                let file = &self.files[(anchor + offset) % self.files.len()];
                if file.binary || self.collapsed.contains(&file.path) {
                    continue;
                }
                let wanted = line_limit(&self.line_limits, &file.path).min(total_lines(file));
                let highlighted = self.highlights.get(&file.path).map_or(0, Vec::len);
                if highlighted >= wanted {
                    continue;
                }
                jobs.push(HighlightJob {
                    file: file.clone(),
                    lines: wanted,
                });
                lines += wanted;
                if lines >= HIGHLIGHT_BATCH_LINES {
                    break;
                }
            }
        }
        if jobs.is_empty() {
            self.highlighting = false;
            return None;
        }
        Some((self.highlight_generation, theme, jobs))
    }

    fn apply_highlights(
        &mut self,
        generation: u64,
        results: Vec<(String, Vec<RenderedLine>)>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.highlight_generation {
            return;
        }
        for (path, lines) in results {
            let covered = self.highlights.get(&path).map_or(0, Vec::len);
            if lines.len() > covered {
                self.highlights.insert(path, lines);
            }
        }
        cx.notify();
    }

    fn toggle_collapsed(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_string());
        }
        self.sync_rows();
        self.schedule_highlights(cx);
        cx.notify();
    }

    fn all_collapsed(&self) -> bool {
        !self.files.is_empty()
            && self
                .files
                .iter()
                .all(|file| self.collapsed.contains(&file.path))
    }

    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        if self.all_collapsed() {
            self.collapsed.clear();
        } else {
            self.collapsed = self.files.iter().map(|file| file.path.clone()).collect();
        }
        self.sync_rows();
        self.schedule_highlights(cx);
        cx.notify();
    }

    fn show_more(&mut self, path: &str, cx: &mut Context<Self>) {
        let limit = line_limit(&self.line_limits, path).saturating_add(MORE_LINES_STEP);
        self.line_limits.insert(path.to_string(), limit);
        self.sync_rows();
        self.schedule_highlights(cx);
        cx.notify();
    }

    fn current_review_position(&self) -> ReviewPosition {
        self.review_position.unwrap_or_else(|| {
            let top = self
                .list_state
                .logical_scroll_top()
                .item_ix
                .min(self.rows.len().saturating_sub(1));
            let Some(row) = self.rows.get(top) else {
                return ReviewPosition {
                    file: 0,
                    hunk: None,
                };
            };
            let file = row.file();
            let hunk = self.rows[..=top]
                .iter()
                .rev()
                .take_while(|row| row.file() == file)
                .find_map(|row| match row {
                    Row::Hunk { hunk, .. } | Row::Line { hunk, .. } => Some(*hunk),
                    _ => None,
                });
            ReviewPosition { file, hunk }
        })
    }

    fn adjacent_review_position(&self, hunks: bool, forward: bool) -> Option<ReviewPosition> {
        let current = self.current_review_position();
        if !hunks {
            let file = if forward {
                current.file.checked_add(1)?
            } else {
                current.file.checked_sub(1)?
            };
            return self
                .files
                .get(file)
                .map(|_| ReviewPosition { file, hunk: None });
        }
        let (files, start) = if forward {
            (self.files.get(current.file..)?, current.file)
        } else {
            (self.files.get(..=current.file)?, 0)
        };
        let targets = files
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.binary)
            .flat_map(|(file, diff)| {
                (0..diff.hunks.len()).map(move |hunk| (start + file, Some(hunk)))
            });
        let current = (current.file, current.hunk);
        let (file, hunk) = if forward {
            targets.into_iter().find(|&target| target > current)
        } else {
            targets.rev().find(|&target| target < current)
        }?;
        Some(ReviewPosition { file, hunk })
    }

    fn navigate_review(&mut self, target: ReviewPosition, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(target.file) else {
            return;
        };
        let changed = self.collapsed.remove(&file.path);
        let mut reveal_more = false;
        if let Some(hunk) = target.hunk {
            let lines_before: usize = file
                .hunks
                .iter()
                .take(hunk)
                .map(|hunk| hunk.lines.len())
                .sum();
            if line_limit(&self.line_limits, &file.path) <= lines_before {
                self.line_limits.insert(
                    file.path.clone(),
                    lines_before.saturating_add(MORE_LINES_STEP),
                );
                reveal_more = true;
            }
        }
        if changed || reveal_more {
            self.sync_rows();
            self.schedule_highlights(cx);
        }
        let row = self.rows.iter().position(|row| match (row, target.hunk) {
            (Row::File { file }, None) => *file == target.file,
            (Row::Hunk { file, hunk }, Some(target_hunk)) => {
                *file == target.file && *hunk == target_hunk
            }
            _ => false,
        });
        if let Some(item_ix) = row {
            self.review_position = Some(target);
            self.list_state.scroll_to(gpui::ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    fn toggle_viewed(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.viewed_files.remove(path) {
            self.viewed_files.insert(path.to_owned());
        }
        cx.notify();
    }

    fn next_unviewed_file(&self) -> Option<ReviewPosition> {
        let current = self.current_review_position().file;
        (current.saturating_add(1)..self.files.len())
            .chain(0..=current)
            .find(|&index| {
                self.files
                    .get(index)
                    .is_some_and(|file| !self.viewed_files.contains(&file.path))
            })
            .map(|file| ReviewPosition { file, hunk: None })
    }

    /// Recompute the file line indices covered by comments and the draft.
    fn sync_spans(&mut self) {
        let files: HashMap<&str, &FileDiff> = self
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.as_ref()))
            .collect();
        self.comment_spans.clear();
        for comment in &self.comments {
            if let Some(span) = files
                .get(comment.path.as_str())
                .and_then(|file| review::span(file, comment.start, comment.end))
            {
                self.comment_spans
                    .entry(comment.path.clone())
                    .or_default()
                    .push(span);
            }
        }
        self.draft_span = self.draft.as_ref().and_then(|draft| {
            let file = files.get(draft.path.as_str())?;
            let span = review::span(file, draft.start, draft.end)?;
            Some((draft.path.clone(), span))
        });
    }

    /// The comment and draft rows, keyed by the line they go under.
    fn inlines(&self) -> Inlines<'_> {
        let mut inlines: Inlines<'_> = HashMap::new();
        let editing = self.draft.as_ref().and_then(|draft| draft.editing);
        for comment in &self.comments {
            if Some(comment.id) != editing {
                inlines
                    .entry(comment.path.as_str())
                    .or_default()
                    .entry(comment.end)
                    .or_default()
                    .push(Inline::Comment(comment.id));
            }
        }
        if let Some(draft) = &self.draft {
            inlines
                .entry(draft.path.as_str())
                .or_default()
                .entry(draft.end)
                .or_default()
                .push(Inline::Draft);
        }
        inlines
    }

    /// Start picking lines from the comment button of a line. With shift
    /// held, extend the open comment box to that line instead.
    fn start_selection(
        &mut self,
        path: &str,
        index: usize,
        anchor: LineAnchor,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if event.modifiers.shift
            && let Some(draft) = self.draft.as_mut()
            && draft.path == path
            && draft.editing.is_none()
            && let Some(file) = self.files.iter().find(|file| file.path == path)
        {
            let (first, last) = review::ordered(file, draft.start, draft.end);
            let (start, end) = match review::line_index(file, first) {
                Some(first_index) if index < first_index => (anchor, last),
                _ => (first, anchor),
            };
            draft.start = start;
            draft.end = end;
            self.sync_rows();
            cx.notify();
            return;
        }
        self.selection = Some(LineSelection {
            path: path.to_string(),
            start: (index, anchor),
            end: (index, anchor),
        });
        cx.notify();
    }

    fn extend_selection(
        &mut self,
        path: &str,
        index: usize,
        anchor: LineAnchor,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(selection) = self.selection.as_mut()
            && selection.path == path
            && selection.end.0 != index
        {
            selection.end = (index, anchor);
            cx.notify();
        }
    }

    /// Open a comment box for the lines picked so far.
    fn finish_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.selection.take() else {
            return;
        };
        let (start, end) = if selection.end.0 < selection.start.0 {
            (selection.end.1, selection.start.1)
        } else {
            (selection.start.1, selection.end.1)
        };
        self.open_draft(selection.path, start, end, None, String::new(), window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn open_draft(
        &mut self,
        path: String,
        start: LineAnchor,
        end: LineAnchor,
        editing: Option<u64>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composer = cx.new(|cx| {
            let mut composer = Composer::new("Leave a comment", cx);
            composer.set_text(text, cx);
            composer
        });
        let subscription = cx.subscribe_in(
            &composer,
            window,
            |view, _, event: &ComposerEvent, window, cx| match event {
                ComposerEvent::Submit
                    if view
                        .draft
                        .as_ref()
                        .is_some_and(|draft| draft.editing.is_none()) =>
                {
                    view.send_draft(window, cx);
                }
                ComposerEvent::Submit => view.save_draft(window, cx),
                ComposerEvent::Cancel => view.close_draft(window, cx),
                ComposerEvent::Changed => cx.notify(),
                _ => {}
            },
        );
        window.focus(&composer.focus_handle(cx), cx);
        self.draft = Some(Draft {
            path,
            start,
            end,
            editing,
            composer,
            _subscription: subscription,
        });
        self.sync_rows();
        cx.notify();
    }

    fn save_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(comment) = self.draft_comment(cx) else {
            return;
        };
        if let Some(saved) = self
            .comments
            .iter_mut()
            .find(|saved| saved.id == comment.id)
        {
            *saved = comment;
        } else {
            self.next_comment_id += 1;
            self.comments.push(comment);
        }
        self.close_draft(window, cx);
    }

    fn draft_comment(&self, cx: &App) -> Option<Comment> {
        let draft = self.draft.as_ref()?;
        let text = draft.composer.read(cx).text().trim();
        if text.is_empty() {
            return None;
        }
        Some(Comment {
            id: draft.editing.unwrap_or(self.next_comment_id),
            path: draft.path.clone(),
            start: draft.start,
            end: draft.end,
            text: text.to_owned(),
        })
    }

    fn send_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(comment) = self.draft_comment(cx) else {
            return;
        };
        if self.emit_comment(&comment, cx) {
            self.comments.retain(|saved| saved.id != comment.id);
            self.close_draft(window, cx);
        }
    }

    fn send_comment(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(comment) = self.comments.iter().find(|comment| comment.id == id) else {
            return;
        };
        if self.emit_comment(comment, cx) {
            self.delete_comment(id, cx);
        }
    }

    fn emit_comment(&self, comment: &Comment, cx: &mut Context<Self>) -> bool {
        let Some(file) = self.files.iter().find(|file| file.path == comment.path) else {
            return false;
        };
        if review::span(file, comment.start, comment.end).is_none() {
            return false;
        }
        self.emit_agent_prompt(
            review::format_prompt(std::slice::from_ref(comment), [file.as_ref()]),
            cx,
        )
    }

    fn close_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = None;
        self.sync_rows();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn edit_comment(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(comment) = self
            .comments
            .iter()
            .find(|comment| comment.id == id)
            .cloned()
        else {
            return;
        };
        self.open_draft(
            comment.path,
            comment.start,
            comment.end,
            Some(id),
            comment.text,
            window,
            cx,
        );
    }

    fn delete_comment(&mut self, id: u64, cx: &mut Context<Self>) {
        self.comments.retain(|comment| comment.id != id);
        self.sync_rows();
        cx.notify();
    }

    fn clear_comments(&mut self, cx: &mut Context<Self>) {
        self.comments.clear();
        self.draft = None;
        self.selection = None;
        self.sync_rows();
        cx.notify();
    }

    /// Hand every comment to the agent as one prompt, then clear them.
    fn send_comments(&mut self, cx: &mut Context<Self>) {
        if self.comments.is_empty() || self.draft.is_some() {
            return;
        }
        let prompt =
            review::format_prompt(&self.comments, self.files.iter().map(|file| file.as_ref()));
        if self.emit_agent_prompt(prompt, cx) {
            self.clear_comments(cx);
        }
    }

    fn stage_state(&self, path: &str) -> StageState {
        self.stage_states
            .get(path)
            .copied()
            .unwrap_or(StageState::Unstaged)
    }

    fn all_staged(&self) -> bool {
        !self.files.is_empty()
            && self
                .files
                .iter()
                .all(|file| self.stage_state(&file.path) == StageState::Staged)
    }

    fn any_staged(&self) -> bool {
        self.stage_states
            .values()
            .any(|state| *state != StageState::Unstaged)
    }

    /// Stage a file, or unstage it when it is fully staged.
    fn toggle_staged(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(file) = self.files.iter().find(|file| file.path == path) else {
            return;
        };
        let mut paths = vec![file.path.clone()];
        paths.extend(file.old_path.clone());
        let staged = self.stage_state(path) == StageState::Staged;
        let next = if staged {
            StageState::Unstaged
        } else {
            StageState::Staged
        };
        self.stage_states.insert(path.to_string(), next);
        cx.notify();
        self.run_git(
            move |dir| match staged {
                true => diff::unstage(dir, &paths),
                false => diff::stage(dir, &paths),
            },
            |_, _, _| {},
            cx,
        );
    }

    /// Stage every change, or unstage everything when all is staged.
    fn toggle_staged_all(&mut self, cx: &mut Context<Self>) {
        let staged = self.all_staged();
        let next = if staged {
            StageState::Unstaged
        } else {
            StageState::Staged
        };
        for file in &self.files {
            self.stage_states.insert(file.path.clone(), next);
        }
        cx.notify();
        self.run_git(
            move |dir| match staged {
                true => diff::unstage_all(dir),
                false => diff::stage_all(dir),
            },
            |_, _, _| {},
            cx,
        );
    }

    /// Run a git command that writes the checkout on the background
    /// executor, one at a time, then report its error, call `then` with
    /// whether it succeeded, and reload.
    fn run_git(
        &mut self,
        operation: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static,
        then: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let dir = self.dir.clone();
        let lock = self.git_lock.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let target = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    operation(&dir)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.dir != target {
                    return;
                }
                let succeeded = result.is_ok();
                view.git_error = match result {
                    Ok(()) => None,
                    Err(err) => {
                        log::warn!("git failed in {}: {err:#}", view.dir.display());
                        Some(format!("{err:#}").into())
                    }
                };
                then(view, succeeded, cx);
                view.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_commit_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit_box.is_some() {
            self.close_commit_box(window, cx);
            return;
        }
        let input = cx.new(|cx| TextInput::new("Commit message", cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |view, _, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Confirmed => view.commit(window, cx),
                TextInputEvent::Cancelled => view.close_commit_box(window, cx),
                TextInputEvent::Changed => cx.notify(),
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        self.commit_box = Some(CommitBox {
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn close_commit_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_box = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn commit_message(&self, cx: &App) -> String {
        self.commit_box
            .as_ref()
            .map(|commit_box| commit_box.input.read(cx).text().trim().to_string())
            .unwrap_or_default()
    }

    fn can_commit(&self, cx: &App) -> bool {
        !self.committing && self.any_staged() && !self.commit_message(cx).is_empty()
    }

    /// Commit the staged changes with the typed message.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) {
            return;
        }
        let message = self.commit_message(cx);
        self.committing = true;
        cx.notify();
        let focus = self.focus_handle.clone();
        let window_handle = window.window_handle();
        self.run_git(
            move |dir| diff::commit(dir, &message),
            move |view, succeeded, cx| {
                view.committing = false;
                if succeeded {
                    view.commit_box = None;
                    let _ = window_handle.update(cx, |_, window, cx| window.focus(&focus, cx));
                }
            },
            cx,
        );
    }

    /// Ask the agent to write the message and commit the staged changes.
    fn ask_agent_to_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.any_staged() && self.emit_agent_prompt(COMMIT_PROMPT.to_string(), cx) {
            self.close_commit_box(window, cx);
        }
    }

    /// Ask before discarding a file's changes, then revert and reload.
    fn confirm_revert(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.iter().find(|file| file.path == path).cloned() else {
            return;
        };
        let message = format!("Revert changes to {}?", file.path);
        let detail = match file.status {
            FileStatus::Added | FileStatus::Untracked => {
                "The file will be deleted. This cannot be undone."
            }
            FileStatus::Deleted => "The file will be restored. This cannot be undone.",
            FileStatus::Modified | FileStatus::Renamed => {
                "Its changes will be discarded. This cannot be undone."
            }
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(detail),
            &["Revert", "Cancel"],
            cx,
        );
        let dir = self.dir.clone();
        let path = file.path.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            if answer.await != Ok(0) {
                return;
            }
            let target = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move { diff::revert(&dir, &file) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.dir != target {
                    return;
                }
                view.git_error = match result {
                    Ok(()) => None,
                    Err(err) => {
                        log::error!("failed to revert {path}: {err:#}");
                        Some(format!("{err:#}").into())
                    }
                };
                view.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_tree(&mut self) {
        self.tree_rows.clear();
        if !self.file_tree_open {
            return;
        }
        let mut paths = BTreeMap::new();
        for (index, file) in self.files.iter().enumerate() {
            let path = Path::new(&file.path);
            paths.insert(path.to_owned(), Some(index));
            for folder in path
                .ancestors()
                .skip(1)
                .take_while(|folder| !folder.as_os_str().is_empty())
            {
                paths.entry(folder.to_owned()).or_insert(None);
            }
        }
        self.collapsed_folders
            .retain(|folder| paths.contains_key(folder));
        self.tree_rows.extend(paths.into_iter().filter(|(path, _)| {
            !path
                .ancestors()
                .skip(1)
                .any(|folder| self.collapsed_folders.contains(folder))
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use gpui::hsla;
    use libghostty_vt::style::RgbColor;

    use super::*;
    use crate::theme::{StatusColors, TerminalColors, ThemeSource};

    fn test_theme(appearance: Appearance) -> Theme {
        let color = hsla(0., 0., 0.5, 1.);
        let black = RgbColor { r: 0, g: 0, b: 0 };
        Theme {
            name: "Test".into(),
            appearance,
            source: ThemeSource::Bundled,
            ui_density: Default::default(),
            ui_rem_size: px(16.),
            surface: color,
            elevated_surface: color,
            glass_opacity: 80,
            title_bar: color,
            status_bar: color,
            panel_background: color,
            tab_bar_background: color,
            tab_active_background: color,
            tab_inactive_background: color,
            border: color,
            border_variant: color,
            border_focused: color,
            element_background: color,
            ghost_hover: color,
            ghost_element_active: color,
            ghost_selected: color,
            scrollbar_thumb: color,
            controls: crate::theme::ControlColors::new(color, color, color, color),
            content: None,
            text: color,
            text_muted: color,
            text_placeholder: color,
            text_accent: color,
            editor_background: color,
            status: StatusColors {
                success: color,
                warning: color,
                error: color,
            },
            terminal: TerminalColors {
                background: black,
                foreground: black,
                cursor: black,
                ansi: [black; 16],
            },
        }
    }

    fn line(kind: LineKind, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old_line: None,
            new_line: None,
            text: text.to_string(),
        }
    }

    fn file(path: &str, hunk_sizes: &[usize]) -> Arc<FileDiff> {
        Arc::new(FileDiff {
            path: path.to_string(),
            old_path: None,
            status: FileStatus::Modified,
            binary: false,
            hunks: hunk_sizes
                .iter()
                .map(|&size| diff::Hunk {
                    header: format!("@@ -1,{size} +1,{size} @@"),
                    lines: (0..size)
                        .map(|index| line(LineKind::Context, &format!("line {index}")))
                        .collect(),
                })
                .collect(),
        })
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn refreshing_a_non_repository_after_git_init_shows_its_changes() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("workspace");
        std::fs::create_dir(&root).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
        });
        let (view, cx) = app.add_window_view(|_, cx| DiffView::new(root.clone(), cx));
        cx.run_until_parked();
        assert!(view.read_with(cx, |diff, _| matches!(diff.state, LoadState::NoRepository)));
        git2::Repository::init(&root).unwrap();
        std::fs::write(root.join("file"), "change").unwrap();
        view.update(cx, |diff, cx| diff.refresh(cx));
        cx.run_until_parked();
        view.read_with(cx, |diff, _| {
            assert!(matches!(diff.state, LoadState::Loaded));
            assert_eq!(diff.files[0].path, "file");
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn review_navigation_reveals_hunks_and_viewed_state_follows_patches() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
        });
        let (view, cx) = app.add_window_view(|_, cx| DiffView::new(directory.path().into(), cx));
        cx.simulate_resize(gpui::size(px(280.), px(480.)));
        cx.run_until_parked();
        let first = file("first.rs", &[INITIAL_LINES, 12]);
        let mut binary = file("image.png", &[]).as_ref().clone();
        binary.binary = true;
        let last = file("last.rs", &[4]);
        view.update(cx, |diff, cx| {
            diff.set_files(vec![
                first.as_ref().clone(),
                binary.clone(),
                last.as_ref().clone(),
            ]);
            diff.state = LoadState::Loaded;
            cx.notify();
        });
        let modifiers = gpui::Modifiers::default();
        let viewed = cx.debug_bounds("diff-file-viewed-0").unwrap();
        cx.simulate_click(viewed.center(), modifiers);
        assert!(view.read_with(cx, |diff, _| diff.viewed_files.contains("first.rs")));
        assert!(cx.debug_bounds("diff-review-progress").is_some());

        let next_hunk = cx.debug_bounds("diff-next-hunk").unwrap();
        cx.simulate_click(next_hunk.center(), modifiers);
        view.read_with(cx, |diff, _| {
            assert_eq!(diff.current_review_position().hunk, Some(0));
            assert!(!diff.rows.contains(&Row::Hunk { file: 0, hunk: 1 }));
        });
        cx.simulate_click(next_hunk.center(), modifiers);
        view.read_with(cx, |diff, _| {
            assert_eq!(diff.current_review_position().hunk, Some(1));
            assert!(diff.rows.contains(&Row::Hunk { file: 0, hunk: 1 }));
        });
        cx.simulate_click(next_hunk.center(), modifiers);
        assert_eq!(
            view.read_with(cx, |diff, _| diff.current_review_position().file),
            2
        );

        let previous_file = cx.debug_bounds("diff-previous-file").unwrap();
        cx.simulate_click(previous_file.center(), modifiers);
        assert_eq!(
            view.read_with(cx, |diff, _| diff.current_review_position().file),
            1
        );
        view.update(cx, |diff, cx| {
            diff.set_files(vec![
                first.as_ref().clone(),
                binary.clone(),
                last.as_ref().clone(),
            ]);
            assert!(diff.viewed_files.contains("first.rs"));
            let mut changed = first.as_ref().clone();
            changed.hunks[0].lines[0].text = "Changed after review".into();
            diff.set_files(vec![changed, binary, last.as_ref().clone()]);
            assert!(diff.viewed_files.is_empty());
            cx.notify();
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn inline_diff_comment_sends_directly_without_submitting_pending_review() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
        });
        let (view, cx) = app.add_window_view(|_, cx| DiffView::new(directory.path().into(), cx));
        cx.simulate_resize(gpui::size(px(280.), px(520.)));
        cx.run_until_parked();
        let owner = cx.update(|_, cx| {
            cx.new(|_| {
                Thread::new(
                    directory.path().into(),
                    crate::store::ThreadState::new("Diff review", None),
                )
            })
        });
        let prompts = Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|_, cx| {
            let prompts = prompts.clone();
            let expected = owner.downgrade();
            cx.subscribe(&view, move |_, event, _| {
                if let DiffViewEvent::SendPrompt { recipient, prompt } = event {
                    assert_eq!(*recipient, expected);
                    prompts.borrow_mut().push(prompt.clone());
                }
            })
        });
        view.update_in(cx, |diff, window, cx| {
            diff.set_agent_thread(&owner, cx);
            let mut source = file("src/lib.rs", &[2]).as_ref().clone();
            for (index, line) in source.hunks[0].lines.iter_mut().enumerate() {
                line.new_line = Some(index as u32 + 1);
            }
            let anchor = LineAnchor::of(&source.hunks[0].lines[0]).unwrap();
            diff.set_files(vec![source]);
            diff.state = LoadState::Loaded;
            diff.open_draft(
                "src/lib.rs".into(),
                anchor,
                anchor,
                None,
                "Pending review".into(),
                window,
                cx,
            );
            diff.save_draft(window, cx);
            cx.notify();
        });
        let modifiers = gpui::Modifiers::default();
        let add_comment = cx.debug_bounds("diff-comment-line-0-1").unwrap();
        cx.simulate_click(add_comment.center(), modifiers);
        view.update(cx, |diff, cx| {
            let draft = diff.draft.as_ref().unwrap();
            draft.composer.update(cx, |composer, cx| {
                composer.set_text("Explain this change", cx)
            });
            cx.notify();
        });
        let send = cx.debug_bounds("diff-draft-send").unwrap();
        owner.update(cx, |thread, cx| {
            thread.state.delegated_by = Some("parent-thread".into());
            cx.notify();
        });
        cx.simulate_click(send.center(), modifiers);
        assert!(prompts.borrow().is_empty());
        assert!(view.read_with(cx, |diff, _| diff.draft.is_some()));
        owner.update(cx, |thread, cx| {
            thread.state.delegated_by = None;
            cx.notify();
        });
        cx.simulate_click(send.center(), modifiers);
        let prompts = prompts.borrow();
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].contains("src/lib.rs:2"));
        assert!(prompts[0].contains("Explain this change"));
        assert!(!prompts[0].contains("Pending review"));
        view.read_with(cx, |diff, _| {
            assert!(diff.draft.is_none());
            assert_eq!(diff.comments.len(), 1);
        });
    }

    #[test]
    fn flattens_headers_hunks_and_lines() {
        let files = [file("a.rs", &[2, 1]), file("b.rs", &[1])];
        let rows = flatten_rows(&files, &HashSet::new(), &HashMap::new(), &Inlines::new());
        assert_eq!(
            rows,
            [
                Row::File { file: 0 },
                Row::Hunk { file: 0, hunk: 0 },
                Row::Line {
                    file: 0,
                    hunk: 0,
                    line: 0,
                    index: 0
                },
                Row::Line {
                    file: 0,
                    hunk: 0,
                    line: 1,
                    index: 1
                },
                Row::Hunk { file: 0, hunk: 1 },
                Row::Line {
                    file: 0,
                    hunk: 1,
                    line: 0,
                    index: 2
                },
                Row::File { file: 1 },
                Row::Hunk { file: 1, hunk: 0 },
                Row::Line {
                    file: 1,
                    hunk: 0,
                    line: 0,
                    index: 0
                },
            ]
        );
    }

    #[test]
    fn collapsed_files_keep_only_their_header() {
        let files = [file("a.rs", &[3]), file("b.rs", &[1])];
        let collapsed = HashSet::from(["a.rs".to_string()]);
        let rows = flatten_rows(&files, &collapsed, &HashMap::new(), &Inlines::new());
        assert_eq!(rows[0], Row::File { file: 0 });
        assert_eq!(rows[1], Row::File { file: 1 });
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn binary_and_empty_files_get_a_note() {
        let mut binary = (*file("logo.png", &[])).clone();
        binary.binary = true;
        let files = [Arc::new(binary), file("empty.txt", &[])];
        let rows = flatten_rows(&files, &HashSet::new(), &HashMap::new(), &Inlines::new());
        assert_eq!(
            rows,
            [
                Row::File { file: 0 },
                Row::Note {
                    file: 0,
                    note: FileNote::Binary
                },
                Row::File { file: 1 },
                Row::Note {
                    file: 1,
                    note: FileNote::NoTextChanges
                },
            ]
        );
    }

    #[test]
    fn long_files_stop_at_the_line_limit_with_show_more() {
        let files = [file("big.rs", &[INITIAL_LINES - 1, 5000])];
        let rows = flatten_rows(&files, &HashSet::new(), &HashMap::new(), &Inlines::new());
        let lines = rows
            .iter()
            .filter(|row| matches!(row, Row::Line { .. }))
            .count();
        assert_eq!(lines, INITIAL_LINES);
        assert_eq!(
            rows[rows.len() - 2],
            Row::Line {
                file: 0,
                hunk: 1,
                line: 0,
                index: INITIAL_LINES - 1
            }
        );
        assert_eq!(
            rows.last(),
            Some(&Row::ShowMore {
                file: 0,
                count: MORE_LINES_STEP
            })
        );

        let limits = HashMap::from([("big.rs".to_string(), INITIAL_LINES + MORE_LINES_STEP * 3)]);
        let rows = flatten_rows(&files, &HashSet::new(), &limits, &Inlines::new());
        assert!(!rows.iter().any(|row| matches!(row, Row::ShowMore { .. })));
        assert_eq!(rows.len(), 1 + 2 + INITIAL_LINES - 1 + 5000);
    }

    #[test]
    fn places_comments_and_the_draft_under_their_last_line() {
        let mut source = (*file("lib.rs", &[])).clone();
        source.hunks.push(diff::Hunk {
            header: "@@ -1,2 +1,2 @@".into(),
            lines: vec![
                DiffLine {
                    kind: LineKind::Removed,
                    old_line: Some(1),
                    new_line: None,
                    text: "old".into(),
                },
                DiffLine {
                    kind: LineKind::Added,
                    old_line: None,
                    new_line: Some(1),
                    text: "new".into(),
                },
            ],
        });
        let files = [Arc::new(source)];
        let removed = LineAnchor {
            side: review::Side::Old,
            line: 1,
        };
        let added = LineAnchor {
            side: review::Side::New,
            line: 1,
        };
        let mut inlines = Inlines::new();
        let lines = inlines.entry("lib.rs").or_default();
        lines.insert(removed, vec![Inline::Comment(7)]);
        lines.insert(added, vec![Inline::Comment(8), Inline::Draft]);
        let rows = flatten_rows(&files, &HashSet::new(), &HashMap::new(), &inlines);
        assert_eq!(
            rows[2..],
            [
                Row::Line {
                    file: 0,
                    hunk: 0,
                    line: 0,
                    index: 0
                },
                Row::Comment { file: 0, id: 7 },
                Row::Line {
                    file: 0,
                    hunk: 0,
                    line: 1,
                    index: 1
                },
                Row::Comment { file: 0, id: 8 },
                Row::Draft { file: 0 },
            ]
        );
    }

    #[test]
    fn splits_highlights_across_lines() {
        let style = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        // "ab\n\ncdef" with one range spanning the newlines.
        let ranges = [(0..1, style), (1..6, style), (7..8, style)];
        let lines = highlight::split_by_line(&ranges, [2, 0, 4].into_iter());
        assert_eq!(
            lines,
            [
                vec![(0..1, style), (1..2, style)],
                vec![],
                vec![(0..2, style), (3..4, style)],
            ]
        );
    }

    #[test]
    fn highlights_each_shown_line_with_shared_parser_state() {
        let mut source = (*file("lib.rs", &[])).clone();
        source.hunks.push(diff::Hunk {
            header: "@@ -1,3 +1,3 @@".into(),
            lines: vec![
                line(LineKind::Added, "/* open"),
                line(LineKind::Added, "\tstill comment */"),
                line(LineKind::Added, "fn main() {}"),
            ],
        });
        let theme = test_theme(Appearance::Dark);
        let lines = highlight_file(&source, 2, &theme);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].text.as_ref(), "    still comment */");
        // The second line is only a comment when the parser state carries over.
        let comment = lines[0].highlights[0].1;
        assert_eq!(
            lines[1].highlights.first().map(|(_, style)| *style),
            Some(comment)
        );
        for line in &lines {
            for (range, _) in &line.highlights {
                assert!(range.end <= line.text.len());
            }
        }
    }

    #[test]
    fn diff_preparation_preserves_long_unicode_lines_and_expands_tabs() {
        let token = "é".repeat(2048);
        let mut file = (*file("data.txt", &[1])).clone();
        file.hunks[0].lines[0].text = format!("\t{token} tail");
        let rendered = highlight_file(&file, 1, &test_theme(Appearance::Dark));
        assert_eq!(rendered[0].text.as_ref(), format!("    {token} tail"));
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn wrapped_rows_grow_and_keep_the_gutters_on_the_first_visual_line() {
        let mut app = gpui::TestAppContext::single();
        let cx = app.add_empty_window();
        let theme = test_theme(Appearance::Dark);
        let colors = DiffColors::new(&theme);
        let mut line = line(LineKind::Added, &"identifier".repeat(150));
        line.new_line = Some(42);
        let widest = Rc::new(Cell::new(Pixels::ZERO));
        let mut measure = |width: f32, wrap: bool| {
            let bounds = Rc::new(std::cell::RefCell::new(Vec::new()));
            let captured = bounds.clone();
            cx.draw(
                Default::default(),
                gpui::size(px(width), px(1000.)),
                |_, _| {
                    div().w(px(width)).flex().flex_col().child(
                        diff_row(
                            &line,
                            None,
                            &theme,
                            &colors,
                            (!wrap).then(|| (px(80.), widest.clone())),
                        )
                        .on_children_prepainted(move |children, _, _| {
                            *captured.borrow_mut() = children;
                        }),
                    )
                },
            );
            let children = bounds.take();
            assert_eq!(children.len(), 4);
            let code = children[3];
            assert_eq!(code.left(), CODE_INDENT);
            for gutter in &children[1..3] {
                assert_eq!(gutter.top(), code.top());
                assert_eq!(gutter.size.height, px(17.));
            }
            code.size.height
        };
        let narrow = measure(240., true);
        let wide = measure(600., true);
        assert!(narrow > wide && wide > px(17.));
        assert_eq!(measure(240., false), px(17.));
        assert!(widest.get() > px(1000.));
    }

    /// Times loading and highlighting a real checkout. Point
    /// `DIFF_BENCH_DIR` at a repository; it defaults to this crate.
    #[test]
    #[ignore = "timing benchmark over a real checkout"]
    fn bench_load_and_highlight() {
        let dir = std::env::var("DIFF_BENCH_DIR")
            .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
        let theme = test_theme(Appearance::Dark);

        let started = Instant::now();
        let files: Vec<Arc<FileDiff>> = diff::load(std::path::Path::new(&dir))
            .unwrap()
            .into_iter()
            .map(Arc::new)
            .collect();
        let load = started.elapsed();

        let started = Instant::now();
        let rows = flatten_rows(&files, &HashSet::new(), &HashMap::new(), &Inlines::new());
        let flatten = started.elapsed();

        let started = Instant::now();
        let mut highlighted = 0;
        for file in files.iter().filter(|file| !file.binary) {
            let wanted = INITIAL_LINES.min(total_lines(file));
            highlighted += highlight_file(file, wanted, &theme).len();
        }
        let highlight = started.elapsed();

        let lines: usize = files.iter().map(|file| total_lines(file)).sum();
        println!(
            "{dir}: {} files, {lines} lines; load {load:?}; {} rows flattened in {flatten:?}; \
             {highlighted} shown lines highlighted in {highlight:?} (one thread)",
            files.len(),
            rows.len(),
        );
    }
}
