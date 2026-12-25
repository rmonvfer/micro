//! Modal overlay handlers (key prompt, picker, selectors, inspection, editor, and search).

use super::*;
use crate::event::Action;

impl App {
    pub(super) fn handle_key_prompt(&mut self, action: Action) -> Outcome {
        if matches!(
            action,
            Action::SelectStart { .. } | Action::SelectDrag { .. } | Action::SelectEnd { .. }
        ) {
            return Outcome::Handled;
        }
        let Some(prompt) = self.key_prompt.as_mut() else {
            return Outcome::Handled;
        };
        match action {
            Action::Insert(text) | Action::Paste(text) => {
                prompt.key.push_str(text.trim_end_matches(['\r', '\n']))
            }
            Action::Backspace => {
                prompt.key.pop();
            }
            Action::Submit => {
                prompt.done = true;
                let said = prompt.text().to_string();

                if let Some(mut question) = self.question.take() {
                    self.key_prompt = None;
                    question.answer(serde_json::json!({ "value": said }));
                }
            }
            Action::Cancel | Action::Interrupt => {
                self.key_prompt = None;
                if let Some(mut question) = self.question.take() {
                    question.cancel();
                }
            }

            Action::QuitOrDelete => return Outcome::Quit,
            _ => {}
        }
        Outcome::Handled
    }

    pub(super) fn handle_picker(&mut self, action: Action) -> Outcome {
        if matches!(
            action,
            Action::SelectStart { .. } | Action::SelectDrag { .. } | Action::SelectEnd { .. }
        ) {
            return Outcome::Handled;
        }
        let Some(picker) = self.picker.as_mut() else {
            return Outcome::Handled;
        };
        match action {
            Action::MoveUp => picker.select_previous(),
            Action::MoveDown => picker.select_next(),

            Action::Tab => picker.toggle_scope(),
            Action::SaveDefault if self.question.is_none() => {
                if let Some(line) = picker.selected_item().and_then(|item| item.save.clone()) {
                    self.picker = None;
                    self.queue_line(line);
                }
            }
            Action::Insert(text) => picker.push(&text),
            Action::Backspace => picker.backspace(),
            Action::Submit => {
                let chosen = picker.commit();
                self.picker = None;
                match self.question.take() {
                    Some(mut question) => {
                        let answer = match (question.method.as_str(), chosen.as_deref()) {
                            ("confirm", Some(said)) => {
                                serde_json::json!({ "confirmed": said == "yes" })
                            }
                            ("sandbox_access", Some(said)) => {
                                serde_json::json!({ "value": said })
                            }
                            (_, Some(said)) => serde_json::json!({ "value": said }),
                            (_, None) => serde_json::json!({ "cancelled": true }),
                        };
                        question.answer(answer);
                    }
                    None => {
                        if let Some(line) = chosen {
                            self.queue_line(line);
                        }
                    }
                }
            }
            Action::Cancel | Action::Interrupt => {
                self.picker = None;
                if let Some(mut question) = self.question.take() {
                    question.cancel();
                }
            }

            Action::QuitOrDelete => return Outcome::Quit,
            _ => {}
        }
        Outcome::Handled
    }

    pub(super) fn handle_fork_selector(&mut self, action: Action) -> Outcome {
        let Some(selector) = self.fork_selector.as_mut() else {
            return Outcome::Handled;
        };
        match action {
            Action::MoveUp => selector.select_previous(),
            Action::MoveDown => selector.select_next(),
            Action::Submit => {
                let chosen = selector.commit();
                self.fork_selector = None;
                if let Some(line) = chosen {
                    self.queue_line(line);
                }
            }
            Action::Cancel | Action::Interrupt => self.fork_selector = None,
            _ => {}
        }
        Outcome::Handled
    }

    pub(super) fn handle_session_selector(&mut self, action: Action) -> Outcome {
        use crate::session_selector::Mode;

        let Some(selector) = self.session_selector.as_mut() else {
            return Outcome::Handled;
        };
        let line = match (selector.mode().clone(), action) {
            (_, Action::Cancel | Action::Interrupt) => {
                if !selector.back_out() {
                    self.session_selector = None;
                }
                None
            }
            (Mode::ConfirmingDelete { .. }, Action::Submit) => selector.confirm_delete(),
            (Mode::ConfirmingDelete { .. }, _) => None,
            (Mode::Renaming { .. }, Action::Submit) => selector.commit_rename(),
            (Mode::Renaming { .. }, Action::Insert(text) | Action::Paste(text)) => {
                selector.push(&text);
                None
            }
            (Mode::Renaming { .. }, Action::Backspace) => {
                selector.backspace();
                None
            }
            (Mode::Renaming { .. }, _) => None,
            (Mode::Choosing, action) => {
                match action {
                    Action::MoveUp => selector.select_previous(),
                    Action::MoveDown => selector.select_next(),
                    Action::PageUp => selector.page_up(),
                    Action::PageDown => selector.page_down(),
                    Action::Tab => selector.toggle_scope(),
                    Action::SaveDefault => selector.cycle_sort(),
                    Action::ToggleNamed => selector.toggle_named(),
                    Action::CycleModel { forward: true } => selector.toggle_path(),
                    Action::Rename => selector.begin_rename(),
                    Action::QuitOrDelete => selector.begin_delete(),
                    Action::DeleteWordBefore if selector.query().is_empty() => {
                        selector.begin_delete()
                    }
                    Action::Insert(text) | Action::Paste(text) => selector.push(&text),
                    Action::Backspace => selector.backspace(),
                    Action::Submit => {
                        let chosen = selector.commit();
                        self.session_selector = None;
                        if let Some(line) = chosen {
                            self.queue_line(line);
                        }
                        return Outcome::Handled;
                    }
                    _ => {}
                }
                None
            }
        };
        if let Some(line) = line {
            self.queue_line(line);
        }
        Outcome::Handled
    }

    /// Back out of a `custom()` overlay.
    pub(super) fn handle_component_overlay(&mut self, action: Action) -> Outcome {
        match action {
            Action::Cancel | Action::Interrupt => {
                self.component_overlay = None;
                if let Some(mut question) = self.question.take() {
                    question.cancel();
                }
                Outcome::Handled
            }

            Action::QuitOrDelete => Outcome::Quit,
            _ => Outcome::Handled,
        }
    }

    pub(super) fn handle_inspection(&mut self, action: Action) -> Outcome {
        if matches!(
            action,
            Action::SelectStart { .. } | Action::SelectDrag { .. } | Action::SelectEnd { .. }
        ) {
            return Outcome::Handled;
        }
        if matches!(action, Action::Cancel | Action::Interrupt) {
            if self
                .inspection
                .as_ref()
                .is_some_and(|overlay| overlay.detail_open)
            {
                if let Some(overlay) = self.inspection.as_mut() {
                    overlay.detail_open = false;
                    overlay.scroll = 0;
                }
            } else {
                self.inspection = None;
            }
            self.refresh_inspection_body();
            return Outcome::Handled;
        }
        if matches!(action, Action::QuitOrDelete) {
            return Outcome::Quit;
        }
        let page = self.rows as usize / 2;
        let Some(overlay) = self.inspection.as_mut() else {
            return Outcome::Handled;
        };
        if !overlay.items.is_empty() && !overlay.detail_open {
            let mut body_changed = false;
            match action {
                Action::MoveUp | Action::ScrollUp => {
                    overlay.selected = overlay.selected.saturating_sub(1)
                }
                Action::MoveDown | Action::ScrollDown => {
                    overlay.selected = (overlay.selected + 1).min(overlay.items.len() - 1)
                }
                Action::PageUp => overlay.selected = overlay.selected.saturating_sub(page),
                Action::PageDown => {
                    overlay.selected = (overlay.selected + page).min(overlay.items.len() - 1)
                }
                Action::MoveLineStart => overlay.selected = 0,
                Action::MoveLineEnd | Action::JumpToLatest => {
                    overlay.selected = overlay.items.len() - 1
                }
                Action::Submit => {
                    overlay.detail_open = true;
                    overlay.scroll = 0;
                    body_changed = true;
                }
                _ => {}
            }
            if body_changed {
                self.refresh_inspection_body();
            }
            return Outcome::Handled;
        }
        match action {
            Action::MoveUp | Action::ScrollUp => overlay.scroll = overlay.scroll.saturating_sub(1),
            Action::MoveDown | Action::ScrollDown => {
                overlay.scroll = overlay.scroll.saturating_add(1)
            }
            Action::PageUp => overlay.scroll = overlay.scroll.saturating_sub(page),
            Action::PageDown => overlay.scroll = overlay.scroll.saturating_add(page),
            Action::MoveLineStart => overlay.scroll = 0,
            _ => {}
        }
        Outcome::Handled
    }

    /// Drive an extension's `editor()` overlay.
    pub(super) fn handle_extension_editor(&mut self, action: Action) -> Outcome {
        if matches!(
            action,
            Action::SelectStart { .. } | Action::SelectDrag { .. } | Action::SelectEnd { .. }
        ) {
            return Outcome::Handled;
        }
        let Some(overlay) = self.extension_editor.as_mut() else {
            return Outcome::Handled;
        };
        match action {
            Action::Insert(text) => overlay.editor.insert_str(&text),
            Action::Paste(text) => overlay.editor.paste(&text),
            Action::Newline => overlay.editor.insert_newline(),
            Action::Backspace => overlay.editor.backspace(),
            Action::Delete => overlay.editor.delete(),
            Action::DeleteWordBefore => overlay.editor.delete_word_before(),
            Action::DeleteWordAfter => overlay.editor.delete_word_after(),
            Action::DeleteToLineStart => overlay.editor.delete_to_line_start(),
            Action::DeleteToLineEnd => overlay.editor.delete_to_line_end(),
            Action::MoveLeft => overlay.editor.move_left(),
            Action::MoveRight | Action::Find => overlay.editor.move_right(),
            Action::MoveWordLeft => overlay.editor.move_word_left(),
            Action::MoveWordRight => overlay.editor.move_word_right(),
            Action::MoveLineStart => overlay.editor.move_line_start(),
            Action::MoveLineEnd | Action::JumpToLatest => overlay.editor.move_line_end(),
            Action::MoveUp => {
                overlay.editor.move_up(self.width);
            }
            Action::MoveDown => {
                overlay.editor.move_down(self.width);
            }
            Action::Undo => {
                overlay.editor.undo();
            }
            Action::Yank => overlay.editor.yank(),
            Action::YankPop => {
                overlay.editor.yank_pop();
            }
            Action::Submit => {
                let text = overlay.editor.text();
                self.extension_editor = None;
                if let Some(mut question) = self.question.take() {
                    question.answer(serde_json::json!({ "value": text }));
                }
            }
            Action::Cancel | Action::Interrupt => {
                self.extension_editor = None;
                if let Some(mut question) = self.question.take() {
                    question.cancel();
                }
            }

            Action::QuitOrDelete => return Outcome::Quit,
            _ => {}
        }
        Outcome::Handled
    }

    /// The open transcript search, if there is one.
    pub fn search(&self) -> Option<&crate::search::Search> {
        self.search.as_ref()
    }

    /// The first transcript row in view.
    pub(super) fn first_visible_row(&self) -> usize {
        self.cache
            .rendered
            .lines
            .len()
            .saturating_sub(self.viewport)
            .saturating_sub(self.scroll)
    }

    /// Answer a key while the search holds the keyboard, handing back what it leaves to the rest
    /// of the interface: scrolling, the mouse, and interrupting.
    pub(super) fn handle_search(&mut self, action: Action) -> Result<Outcome, Action> {
        let Some(search) = self.search.as_mut() else {
            return Err(action);
        };
        match action {
            Action::Insert(text) | Action::Paste(text) => search.push(&text),
            Action::Backspace => search.pop(),
            Action::DeleteToLineStart | Action::DeleteWordBefore => search.clear(),
            Action::Submit | Action::ExternalEditor | Action::MoveDown => search.next(),
            Action::Newline | Action::FindPrevious | Action::MoveUp => search.previous(),
            Action::Cancel | Action::Find => self.search = None,
            Action::PageUp
            | Action::PageDown
            | Action::ScrollUp
            | Action::ScrollDown
            | Action::JumpToLatest
            | Action::SelectStart { .. }
            | Action::SelectDrag { .. }
            | Action::SelectEnd { .. }
            | Action::Interrupt
            | Action::Resize
            | Action::Suspend => return Err(action),
            _ => {}
        }
        Ok(Outcome::Handled)
    }

    /// Bring the open search up to date with the rows just laid out, scrolling its selected match
    /// into view when it has moved.
    pub fn refresh_search(&mut self) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let Some((first, last)) = search.refresh(&self.cache.rendered.lines, self.lines_version)
        else {
            return;
        };
        let total = self.cache.rendered.lines.len();
        let viewport = self.viewport.max(1);
        let top = self.first_visible_row();
        if first >= top && last < top + viewport {
            return;
        }
        let wanted_top = first.saturating_sub(viewport / 3);
        self.scroll = total.saturating_sub(viewport).saturating_sub(wanted_top);
        self.clamp_scroll();
    }

    /// Where the jump-to-latest label was drawn on the last frame, for a click to land on.
    pub fn set_jump_label(&mut self, area: Option<ratatui::layout::Rect>) {
        self.jump_label = area;
    }
}
