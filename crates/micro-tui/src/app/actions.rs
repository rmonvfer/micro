//! User action dispatch, editing, completion, focus, clipboard, and scrolling.

use super::*;
use crate::clipboard;
use crate::event::Action;
use crate::menu::Menu;
use micro_commands::MessageKind;

impl App {
    /// Answer one action.
    pub fn handle(&mut self, action: Action) -> Outcome {
        if !matches!(action, Action::Cancel) {
            self.escape_pending = false;
        }

        if !matches!(action, Action::Interrupt | Action::Resize | Action::Ignored) {
            self.quitting = false;
        }

        if self.key_prompt.is_some() {
            return self.handle_key_prompt(action);
        }
        if self.picker.is_some() {
            return self.handle_picker(action);
        }
        if self.fork_selector.is_some() {
            return self.handle_fork_selector(action);
        }
        if self.session_selector.is_some() {
            return self.handle_session_selector(action);
        }
        if self.component_overlay.is_some() {
            return self.handle_component_overlay(action);
        }
        if self.inspection.is_some() {
            return self.handle_inspection(action);
        }
        if self.extension_editor.is_some() {
            return self.handle_extension_editor(action);
        }
        let action = match self.search.is_some() {
            true => match self.handle_search(action) {
                Ok(outcome) => return outcome,
                Err(action) => action,
            },
            false => action,
        };

        if let Some(forward) = self.jump {
            if let Action::Insert(text) = &action {
                self.jump = None;
                if let Some(target) = text.chars().next() {
                    self.editor.jump_to_char(target, forward);
                }
                return Outcome::Handled;
            }
            self.jump = None;
        }

        match action {
            Action::Ignored | Action::Rename | Action::ToggleNamed => Outcome::Handled,
            Action::Resize => {
                self.cache.shape = None;
                Outcome::Handled
            }

            Action::QuitOrDelete => {
                if self.editor.is_empty() {
                    Outcome::Quit
                } else {
                    self.edit(|editor| editor.delete())
                }
            }
            Action::Interrupt => self.interrupt(),

            Action::Submit => self.submit(),
            Action::QueueFollowUp => self.queue_follow_up(),
            Action::Dequeue => {
                if let Some(message) = self.pending.pop_back() {
                    self.editor.set_text(&message.text);
                    self.sync_menu();
                }
                Outcome::Handled
            }

            Action::Insert(text) => {
                self.editor.insert_str(&text);
                self.sync_menu();
                Outcome::Handled
            }
            Action::Paste(text) => {
                self.editor.paste(&text);
                self.sync_menu();
                Outcome::Handled
            }
            Action::Newline => {
                self.editor.insert_newline();
                self.sync_menu();
                Outcome::Handled
            }
            Action::Tab => self.complete_or_indent(),

            Action::Backspace => self.edit(|editor| editor.backspace()),
            Action::Delete => self.edit(|editor| editor.delete()),
            Action::DeleteWordBefore => self.edit(|editor| editor.delete_word_before()),
            Action::DeleteWordAfter => self.edit(|editor| editor.delete_word_after()),
            Action::DeleteToLineStart => self.edit(|editor| editor.delete_to_line_start()),
            Action::DeleteToLineEnd => self.edit(|editor| editor.delete_to_line_end()),
            Action::Yank => self.edit(|editor| editor.yank()),
            Action::YankPop => {
                self.editor.yank_pop();
                self.sync_menu();
                Outcome::Handled
            }
            Action::Undo => {
                self.editor.undo();
                self.sync_menu();
                Outcome::Handled
            }

            Action::MoveLeft => self.edit(|editor| editor.move_left()),
            Action::MoveRight => self.edit(|editor| editor.move_right()),
            Action::MoveWordLeft => self.edit(|editor| editor.move_word_left()),
            Action::MoveWordRight => self.edit(|editor| editor.move_word_right()),
            Action::MoveLineStart => self.edit(|editor| editor.move_line_start()),
            Action::MoveLineEnd => self.edit(|editor| editor.move_line_end()),
            Action::MoveUp => self.move_up(),
            Action::MoveDown => self.move_down(),

            Action::PageUp => {
                self.scroll_by(self.page() as isize);
                Outcome::Handled
            }
            Action::PageDown => {
                self.scroll_by(-(self.page() as isize));
                Outcome::Handled
            }
            Action::ScrollUp => {
                self.scroll_by(3);
                Outcome::Handled
            }
            Action::ScrollDown => {
                self.scroll_by(-3);
                Outcome::Handled
            }
            Action::Find => match self.tui_mode {
                crate::TuiMode::Fullscreen => {
                    self.search = Some(crate::search::Search::new(self.first_visible_row()));
                    Outcome::Handled
                }
                crate::TuiMode::Inline => self.edit(|editor| editor.move_right()),
            },
            Action::FindPrevious => Outcome::ExternalEditor,
            Action::JumpToLatest => match self.is_scrolled_up() {
                true => {
                    self.jump_to_latest();
                    Outcome::Handled
                }
                false => self.edit(|editor| editor.move_line_end()),
            },

            Action::FocusPrevious => self.move_focus(false),
            Action::FocusNext => self.move_focus(true),
            Action::ToggleFocused => self.toggle_focused(),

            Action::ToggleThinking => {
                self.show_thinking = !self.show_thinking;
                Outcome::Handled
            }
            Action::CycleThinking => match self.supports_thinking() {
                true => {
                    let level =
                        micro_types::next_thinking_level(&self.thinking_levels, self.thinking);
                    self.thinking = level;
                    Outcome::ThinkingChanged(level)
                }
                false => {
                    self.notice("Current model does not support thinking", MessageKind::Info);
                    Outcome::Handled
                }
            },

            Action::CycleModel { forward } => Outcome::CycleModel(forward),
            Action::SelectModel => {
                self.queue_line("/model");
                Outcome::Handled
            }
            Action::CopyMessage => {
                match self.selection.as_mut() {
                    Some(selection) if !selection.is_empty() => {
                        selection.copy_pending = Some(crate::render::selection::CopyRequest::Asked);
                    }
                    _ => self.copy_last_answer(),
                }
                Outcome::Handled
            }
            Action::PasteImage => self.paste_image(),
            Action::SaveDefault => Outcome::Handled,

            Action::SelectStart { col, row }
                if self.jump_label.is_some_and(|label| {
                    label.contains(ratatui::layout::Position { x: col, y: row })
                }) =>
            {
                self.jump_to_latest();
                Outcome::Handled
            }
            Action::SelectStart { col, row } => {
                let clicks = self.count_click((col, row));
                self.selection = Some(crate::render::selection::Selection::at(
                    col,
                    row,
                    crate::render::selection::Granularity::for_clicks(clicks),
                ));
                Outcome::Handled
            }
            Action::SelectDrag { col, row } => {
                if let Some(selection) = self.selection.as_mut() {
                    selection.current = (col, row);
                    selection.dragging = true;
                }
                Outcome::Handled
            }
            Action::SelectEnd { col, row } => {
                if let Some(selection) = self.selection.as_mut() {
                    selection.current = (col, row);
                    selection.dragging = false;
                    if selection.is_empty() {
                        self.selection = None;
                    } else if self.settings.copy_on_select {
                        selection.copy_pending =
                            Some(crate::render::selection::CopyRequest::Released);
                    }
                }
                Outcome::Handled
            }
            Action::ArmJump { forward } => {
                self.jump = Some(forward);
                Outcome::Handled
            }
            Action::ExternalEditor => Outcome::ExternalEditor,
            Action::Suspend => Outcome::Suspend,
            Action::Cancel => {
                if self.selection.is_some() {
                    self.selection = None;
                    Outcome::Handled
                } else {
                    self.cancel()
                }
            }
        }
    }

    /// Run an edit and keep the command menu in step with what the prompt now says.
    fn edit(&mut self, change: impl FnOnce(&mut Editor)) -> Outcome {
        change(&mut self.editor);
        self.sync_menu();
        Outcome::Handled
    }

    /// Ctrl+C.
    pub(super) fn interrupt(&mut self) -> Outcome {
        if self.compacting {
            return Outcome::Interrupt;
        }
        if let Some(turn) = self.turn.as_mut() {
            turn.interrupting = true;
            return Outcome::Interrupt;
        }
        if !self.editor.is_empty() {
            self.editor.clear();
            self.menu = None;
            return Outcome::Handled;
        }
        if self.quitting {
            return Outcome::Quit;
        }
        self.quitting = true;
        self.notice("Press ctrl+c again to exit", MessageKind::Info);
        Outcome::Handled
    }

    /// Enter.
    fn submit(&mut self) -> Outcome {
        if self.queue_extension_completion() {
            return Outcome::Handled;
        }

        if self.completion_would_change_the_line() && self.commit_completion() {
            return Outcome::Handled;
        }

        if self.editor.escapes_submit() {
            self.editor.escape_newline();
            return Outcome::Handled;
        }

        let line = self.editor.take();
        self.menu = None;
        if line.trim().is_empty() {
            return Outcome::Handled;
        }
        self.pending.push_back(QueuedMessage {
            text: line,
            kind: QueueKind::Steering,
        });
        self.scroll = 0;
        Outcome::Handled
    }

    fn queue_follow_up(&mut self) -> Outcome {
        let line = self.editor.take();
        self.menu = None;
        if line.trim().is_empty() {
            return Outcome::Handled;
        }
        self.pending.push_back(QueuedMessage {
            text: line,
            kind: QueueKind::FollowUp,
        });

        match self.settings.follow_up_interrupts && self.is_running() && !self.compacting {
            true => self.interrupt(),
            false => Outcome::Handled,
        }
    }

    /// Tab takes the highlighted completion; with nothing offering one it indents.
    fn complete_or_indent(&mut self) -> Outcome {
        if self.queue_extension_completion() {
            return Outcome::Handled;
        }
        if self.commit_completion() {
            return Outcome::Handled;
        }
        self.editor.insert_str("\t");
        Outcome::Handled
    }

    /// Whether committing would write anything the user has not already typed.
    fn completion_would_change_the_line(&self) -> bool {
        let Some(menu) = self.menu.as_ref() else {
            return false;
        };
        match menu.commit() {
            Some(completed) => completed.trim_end() != menu.prefix(),
            None => false,
        }
    }

    /// Take the highlighted completion, replacing what was typed toward it and leaving anything
    /// past the cursor where it is.
    fn commit_completion(&mut self) -> bool {
        let Some(menu) = self.menu.as_ref() else {
            return false;
        };
        let Some(completed) = menu.commit() else {
            return false;
        };
        let typed = menu.prefix().len();
        self.editor.replace_before_cursor(typed, &completed);
        self.menu = None;
        true
    }

    fn move_up(&mut self) -> Outcome {
        if let Some(menu) = self.menu.as_mut() {
            menu.select_previous();
            return Outcome::Handled;
        }
        if self.editor.move_up(self.width) {
            return Outcome::Handled;
        }

        self.editor.history_previous();
        Outcome::Handled
    }

    fn move_down(&mut self) -> Outcome {
        if let Some(menu) = self.menu.as_mut() {
            menu.select_next();
            return Outcome::Handled;
        }
        if self.editor.move_down(self.width) {
            return Outcome::Handled;
        }
        self.editor.history_next();
        Outcome::Handled
    }

    /// Escape.
    fn cancel(&mut self) -> Outcome {
        if self.menu.take().is_some() {
            self.escape_pending = false;
            return Outcome::Handled;
        }
        if self.compacting {
            return Outcome::Interrupt;
        }
        if self.is_running() {
            self.escape_pending = false;
            return self.interrupt();
        }
        if self.focus.take().is_some() {
            self.escape_pending = false;
            return Outcome::Handled;
        }
        if self.scroll != 0 {
            self.scroll = 0;
            self.escape_pending = false;
            return Outcome::Handled;
        }
        if self.escape_pending {
            self.escape_pending = false;
            if !self.editor.is_empty() {
                self.editor.clear();
                self.menu = None;
                return Outcome::Handled;
            }
            match self.settings.double_escape {
                crate::commands::DoubleEscape::Tree => self.queue_line("/tree"),
                crate::commands::DoubleEscape::Fork => self.queue_line("/fork"),
                crate::commands::DoubleEscape::None => {}
            }
        } else {
            self.escape_pending = true;
        }
        Outcome::Handled
    }

    /// The command menu belongs to whatever is being typed.
    pub(super) fn sync_menu(&mut self) {
        let (row, column) = self.editor.cursor();
        let line = self.editor.lines().get(row).cloned().unwrap_or_default();

        if row == 0 {
            if let Some(menu) = Menu::open_for(&line, column, &self.extension_commands) {
                self.menu = Some(menu);
                return;
            }
        }

        if wants_file_menu(&line, column) {
            self.menu = Menu::files_for(&line, column, self.workspace_files());
            return;
        }

        self.menu = Menu::extension_for(&line, column, &self.autocomplete_triggers);
        if let Some(menu) = &self.menu {
            self.pending_suggestion_request = Some(SuggestionRequest {
                lines: self.editor.lines().to_vec(),
                cursor_line: row,
                cursor_col: char_offset(&line, column),
                prefix: menu.prefix().to_string(),
            });
        }
    }

    /// The `getSuggestions` question `sync_menu` raised, if any, and only once.
    pub fn take_pending_suggestion_request(&mut self) -> Option<SuggestionRequest> {
        self.pending_suggestion_request.take()
    }

    /// Fill the open extension menu with what `getSuggestions` answered, when it still belongs to
    /// the prefix it was asked about.
    pub fn apply_extension_suggestions(&mut self, prefix: &str, items: Vec<serde_json::Value>) {
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        let items = items
            .into_iter()
            .filter_map(crate::menu::MenuItem::from_extension_item)
            .collect();
        menu.set_extension_items(prefix, items);
    }

    /// Queue the `applyCompletion` question committing an open extension menu's highlighted item
    /// raises.
    fn queue_extension_completion(&mut self) -> bool {
        let Some(menu) = self.menu.as_ref() else {
            return false;
        };
        if menu.offering() != crate::menu::Offering::Extension {
            return false;
        }
        let Some(item) = menu.selected_item().and_then(|item| item.raw.clone()) else {
            return false;
        };
        let (row, column) = self.editor.cursor();
        let line = self.editor.lines().get(row).cloned().unwrap_or_default();
        self.pending_completion_request = Some(CompletionRequest {
            lines: self.editor.lines().to_vec(),
            cursor_line: row,
            cursor_col: char_offset(&line, column),
            item,
            prefix: menu.prefix().to_string(),
        });
        true
    }

    /// The `applyCompletion` question committing an extension's menu item raised, if any, and only
    /// once.
    pub fn take_pending_completion_request(&mut self) -> Option<CompletionRequest> {
        self.pending_completion_request.take()
    }

    pub fn apply_extension_completion(
        &mut self,
        lines: Vec<String>,
        cursor_line: usize,
        cursor_col: usize,
    ) {
        self.menu = None;
        let text = lines.join("\n");
        let row = cursor_line.min(lines.len().saturating_sub(1));
        let col = lines
            .get(row)
            .map(|line| byte_offset(line, cursor_col))
            .unwrap_or(0);
        self.editor.set_text_with_cursor(&text, row, col);
        self.sync_menu();
    }

    pub(super) fn workspace_files(&mut self) -> &[String] {
        if self.file_index.is_none() {
            self.file_index = Some(walk_workspace(&self.workspace));
        }
        self.file_index.as_deref().unwrap_or_default()
    }

    /// Forget the file listing, so the next completion walks the workspace again.
    pub fn forget_workspace_files(&mut self) {
        self.file_index = None;
    }

    fn move_focus(&mut self, forward: bool) -> Outcome {
        let positions = self.transcript.tool_positions();
        if positions.is_empty() {
            return Outcome::Handled;
        }

        let next = match (self.focus, forward) {
            (None, true) => positions[0],
            (None, false) => positions[positions.len() - 1],
            (Some(current), true) => positions
                .iter()
                .find(|position| **position > current)
                .copied()
                .unwrap_or(positions[0]),
            (Some(current), false) => positions
                .iter()
                .rev()
                .find(|position| **position < current)
                .copied()
                .unwrap_or(positions[positions.len() - 1]),
        };
        self.focus = Some(next);
        self.cache.shape = None;
        Outcome::Handled
    }

    /// Open or close what is selected; with nothing selected, everything at once.
    fn toggle_focused(&mut self) -> Outcome {
        match self.focus {
            Some(index) => {
                self.transcript.toggle_expanded(index);
            }
            None => {
                let opening = self.transcript.any_collapsed() || !self.startup_expanded;
                self.transcript.set_all_expanded(opening);
                self.startup_expanded = opening;
            }
        }
        Outcome::Handled
    }

    /// The conversation as it was drawn, as plain rows.
    pub fn plain_lines(&mut self) -> Vec<String> {
        self.refresh_lines();
        self.cache
            .rendered
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    fn paste_image(&mut self) -> Outcome {
        if self.settings.block_images {
            self.notice("Images are turned off in /settings.", MessageKind::Error);
            return Outcome::Handled;
        }
        let Some(image) = clipboard::read_image() else {
            self.notice("No image on the clipboard.", MessageKind::Error);
            return Outcome::Handled;
        };
        self.attachments.push(ContentBlock::Image {
            data: image.data,
            mime_type: image.mime_type,
        });
        self.notice("Image attached to the next message", MessageKind::Info);
        Outcome::Handled
    }

    /// Rows a page moves: what is on screen, less enough to read across the seam, or half of it when
    /// the reader asked for half pages.
    fn page(&self) -> usize {
        match self.settings.half_page_scroll {
            true => (self.viewport / 2).max(1),
            false => self.viewport.saturating_sub(PAGE_OVERLAP).max(1),
        }
    }

    /// Whether the full-screen conversation is showing something older than its latest rows, which
    /// is when it offers to jump back to them.
    pub fn is_scrolled_up(&self) -> bool {
        self.tui_mode == crate::TuiMode::Fullscreen && self.scroll > 0
    }

    /// Back to the latest message, following new output again.
    pub(super) fn jump_to_latest(&mut self) {
        self.scroll = 0;
        self.jump_label = None;
    }

    /// Move the window back through the conversation.
    fn scroll_by(&mut self, lines: isize) -> bool {
        let before = self.scroll;
        let scroll = self.scroll as isize + lines;
        self.scroll = scroll.max(0) as usize;
        self.clamp_scroll();
        self.scroll != before
    }

    /// Scrolling stops at the first line: past it there is nothing to show, and the window would
    /// drift off the top of the conversation.
    pub(super) fn clamp_scroll(&mut self) {
        let furthest = self
            .cache
            .rendered
            .lines
            .len()
            .saturating_sub(self.viewport);
        self.scroll = self.scroll.min(furthest);
    }
}

/// Whether the word under the cursor is asking for a file.
fn wants_file_menu(line: &str, cursor: usize) -> bool {
    let Some(typed) = line.get(..cursor) else {
        return false;
    };
    let start = typed
        .rfind(char::is_whitespace)
        .map(|index| index + 1)
        .unwrap_or(0);
    typed.get(start..).is_some_and(|word| word.starts_with('@'))
}

/// A byte offset into `line`, in characters instead.
fn char_offset(line: &str, byte_col: usize) -> usize {
    line.get(..byte_col)
        .map(|typed| typed.chars().count())
        .unwrap_or_else(|| line.chars().count())
}

/// The byte offset in `line` that is `char_col` characters in.
fn byte_offset(line: &str, char_col: usize) -> usize {
    line.char_indices()
        .nth(char_col)
        .map(|(index, _)| index)
        .unwrap_or(line.len())
}

/// How many files are worth offering to complete against.
const MAX_INDEXED_FILES: usize = 20_000;

/// Every file in the workspace, as paths relative to it.
pub(super) fn walk_workspace(root: &std::path::Path) -> Vec<String> {
    let mut paths = BTreeSet::new();
    collect_workspace_paths(root, true, false, &mut paths);
    // A document is useful conversational context even when its repository ignores it. Keeping
    // this pass document-only avoids turning an ignored build tree into completion candidates.
    collect_workspace_paths(root, false, true, &mut paths);

    paths.into_iter().take(MAX_INDEXED_FILES).collect()
}

fn collect_workspace_paths(
    root: &std::path::Path,
    use_git_ignores: bool,
    documents_only: bool,
    paths: &mut BTreeSet<String>,
) {
    let mut builder = ignore::WalkBuilder::new(root);
    builder
        .hidden(false)
        .git_ignore(use_git_ignores)
        .git_exclude(use_git_ignores)
        .git_global(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git");

    for entry in builder.build().flatten() {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        if documents_only && !is_document(entry.path()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else {
            continue;
        };
        if let Some(path) = relative.to_str() {
            paths.insert(path.to_string());
        }
        if paths.len() >= MAX_INDEXED_FILES {
            break;
        }
    }
}

fn is_document(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("md" | "mdx" | "txt" | "rst" | "pdf" | "doc" | "docx" | "odt")
    )
}
