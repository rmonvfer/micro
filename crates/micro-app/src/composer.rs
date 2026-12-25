mod height;

use std::{ops::Range, path::PathBuf, sync::Arc};

use height::HeightMotion;

use crate::{
    mentions::{self, FileIndex},
    settings::SettingsStore,
    text_buffer::{
        clamp_offset, line_end, line_start, next_grapheme_boundary, next_word_end,
        offset_from_utf16, offset_to_utf16, previous_grapheme_boundary, previous_word_start,
        word_range_at,
    },
    theme::{self, ActiveThemeExt},
};
use gpui::{
    actions, div, fill, point, prelude::*, px, relative, size, App, AvailableSpace, Bounds,
    ClipboardEntry, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Image, InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, PaintQuad, Pixels, Point, ScrollEvent, SharedString, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine,
};

actions!(
    composer,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToLineStart,
        DeleteToLineEnd,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectToHome,
        SelectToEnd,
        DocumentStart,
        DocumentEnd,
        SelectToDocumentStart,
        SelectToDocumentEnd,
        SelectAll,
        Newline,
        ModifiedSubmit,
        AlternateSubmit,
        Paste,
        PasteInline,
        Cut,
        Copy,
        Submit,
        Cancel,
        Tab,
    ]
);

pub const KEY_CONTEXT: &str = "Composer";

/// Height at which the editor starts scrolling within the card.
const MAX_TEXT_HEIGHT: Pixels = px(208.);
const MAX_EXPANDED_TEXT_HEIGHT: Pixels = px(440.);
const PROMPT_LEADING: f32 = 1.625;
const CURSOR_WIDTH: Pixels = px(1.5);
/// Width of the highlight drawn for a selected line break.
const NEWLINE_SELECTION_WIDTH: Pixels = px(4.);
const PASTED_TEXT_ATTACHMENT_THRESHOLD_BYTES: usize = 32 * 1024;

pub(crate) struct ProjectFileDrag(pub PathBuf);

pub enum ComposerEvent {
    Submit,
    AlternateSubmit,
    Cancel,
    Changed,
    HoveredMention(Option<String>),
    /// Up, while navigation is intercepted.
    MoveUp,
    /// Down, while navigation is intercepted.
    MoveDown,
    /// Tab, while navigation is intercepted.
    Tab,
    /// Up on the first row: step back to an earlier prompt.
    RecallPrevious,
    /// Down on the last row: step forward to a later prompt.
    RecallNext,
    /// Images pasted from the clipboard.
    PastedImages(Vec<Image>),
    /// Files pasted from the clipboard.
    PastedPaths(Vec<PathBuf>),
    /// A large plain-text paste to stage as a file attachment.
    PastedText(String),
}

/// A multi-line prompt editor that soft-wraps, grows with its content up to
/// [`MAX_TEXT_HEIGHT`], and scrolls beyond that.
pub struct Composer {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// Places a cursor sitting on a soft wrap at the start of the lower row
    /// instead of the end of the upper one.
    prefer_row_start: bool,
    /// Horizontal position kept across consecutive vertical moves.
    goal_x: Option<Pixels>,
    layout: Option<TextLayout>,
    bounds: Option<Bounds<Pixels>>,
    scroll_top: Pixels,
    max_scroll: Pixels,
    autoscroll: bool,
    selecting: bool,
    /// Up, down and tab go to a menu over the composer instead of the text.
    intercept_navigation: bool,
    chat_shortcuts: bool,
    source_editor: bool,
    height_motion: Option<HeightMotion>,
    expanded: bool,
    mention_index: Option<Arc<FileIndex>>,
    hovered_mention: Option<String>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Focusable for Composer {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Composer {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            prefer_row_start: false,
            goal_x: None,
            layout: None,
            bounds: None,
            scroll_top: Pixels::ZERO,
            max_scroll: Pixels::ZERO,
            autoscroll: false,
            selecting: false,
            intercept_navigation: false,
            chat_shortcuts: false,
            source_editor: false,
            height_motion: None,
            expanded: false,
            mention_index: None,
            hovered_mention: None,
        }
    }

    pub fn for_chat(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            chat_shortcuts: true,
            ..Self::new(placeholder, cx)
        }
    }

    pub fn for_prompt(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            height_motion: Some(HeightMotion::default()),
            ..Self::for_chat(placeholder, cx)
        }
    }

    pub fn for_source(text: &str, cx: &mut Context<Self>) -> Self {
        let mut editor = Self::new("", cx);
        editor.source_editor = true;
        editor.content = normalize_newlines(text);
        editor
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Replace the content and place the cursor at its end.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.content = normalize_newlines(&text.into());
        if let Some(motion) = &mut self.height_motion {
            *motion = HeightMotion::default();
        }
        self.marked_range = None;
        self.move_to(self.content.len(), cx);
        self.edited(cx);
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    pub(crate) fn is_expanded(&self) -> bool {
        self.expanded
    }

    pub(crate) fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        self.autoscroll = true;
        cx.notify();
    }

    pub(crate) fn set_mention_index(
        &mut self,
        index: Option<Arc<FileIndex>>,
        cx: &mut Context<Self>,
    ) {
        let unchanged = match (&self.mention_index, &index) {
            (Some(current), Some(next)) => Arc::ptr_eq(current, next),
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        self.mention_index = index;
        self.hover_mention(None, cx);
        cx.notify();
    }

    fn hover_mention(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        if self.hovered_mention != path {
            self.hovered_mention = path;
            cx.emit(ComposerEvent::HoveredMention(self.hovered_mention.clone()));
        }
    }

    fn file_mentions(&self) -> impl Iterator<Item = (Range<usize>, &str)> {
        self.mention_index.iter().flat_map(|index| {
            mentions::paths(&self.content).filter(|(_, path)| index.contains_mention(path))
        })
    }

    /// Byte offset of the cursor.
    pub fn cursor(&self) -> usize {
        self.cursor_offset()
    }

    /// Replace `range` of the content with `text`, leaving the cursor after
    /// it.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let inserted = splice(&mut self.content, range, text);
        self.marked_range = None;
        self.move_to(inserted.end, cx);
        self.edited(cx);
    }

    /// Send up, down and tab out as events, for a menu that the keyboard
    /// drives while the cursor stays in the composer.
    pub fn set_intercept_navigation(&mut self, intercept: bool) {
        self.intercept_navigation = intercept;
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.autoscroll = true;
        self.hover_mention(None, cx);
        cx.emit(ComposerEvent::Changed);
        cx.notify();
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(
                previous_grapheme_boundary(&self.content, self.cursor_offset()),
                cx,
            );
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(
                next_grapheme_boundary(&self.content, self.cursor_offset()),
                cx,
            );
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.intercept_navigation {
            cx.emit(ComposerEvent::MoveUp);
            return;
        }
        let on_first_row = self.selected_range.is_empty() && self.cursor_row_is(RowEdge::First);
        self.move_vertically(false, false, cx);
        if on_first_row {
            cx.emit(ComposerEvent::RecallPrevious);
        }
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.intercept_navigation {
            cx.emit(ComposerEvent::MoveDown);
            return;
        }
        let on_last_row = self.selected_range.is_empty() && self.cursor_row_is(RowEdge::Last);
        self.move_vertically(true, false, cx);
        if on_last_row {
            cx.emit(ComposerEvent::RecallNext);
        }
    }

    /// Whether the cursor sits on the first or last visual row.
    fn cursor_row_is(&self, edge: RowEdge) -> bool {
        let cursor = self.cursor_offset();
        match self.layout.as_ref() {
            Some(layout) if !layout.rows.is_empty() => {
                let row = layout.row_ix_for_offset(cursor, self.prefer_row_start);
                match edge {
                    RowEdge::First => row == 0,
                    RowEdge::Last => row + 1 == layout.rows.len(),
                }
            }
            _ => match edge {
                RowEdge::First => line_start(&self.content, cursor) == 0,
                RowEdge::Last => line_end(&self.content, cursor) == self.content.len(),
            },
        }
    }

    fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.source_editor {
            self.replace_text_in_range(None, "\t", window, cx);
            return;
        }
        match self.intercept_navigation {
            true => cx.emit(ComposerEvent::Tab),
            false => cx.propagate(),
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(
            previous_grapheme_boundary(&self.content, self.cursor_offset()),
            cx,
        );
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(
            next_grapheme_boundary(&self.content, self.cursor_offset()),
            cx,
        );
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertically(false, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertically(true, true, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(previous_word_start(&self.content, self.cursor_offset()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(next_word_end(&self.content, self.cursor_offset()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(previous_word_start(&self.content, self.cursor_offset()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(next_word_end(&self.content, self.cursor_offset()), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let start = self.row_range(self.cursor_offset()).start;
        self.move_to(start, cx);
        self.prefer_row_start = true;
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let end = self.row_range(self.cursor_offset()).end;
        self.move_to(end, cx);
    }

    fn select_to_home(&mut self, _: &SelectToHome, _: &mut Window, cx: &mut Context<Self>) {
        let start = self.row_range(self.cursor_offset()).start;
        self.select_to(start, cx);
        self.prefer_row_start = true;
    }

    fn select_to_end(&mut self, _: &SelectToEnd, _: &mut Window, cx: &mut Context<Self>) {
        let end = self.row_range(self.cursor_offset()).end;
        self.select_to(end, cx);
    }

    fn document_start(&mut self, _: &DocumentStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn document_end(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn select_to_document_start(
        &mut self,
        _: &SelectToDocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(0, cx);
    }

    fn select_to_document_end(
        &mut self,
        _: &SelectToDocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(self.content.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(
                previous_grapheme_boundary(&self.content, self.cursor_offset()),
                cx,
            );
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(
                next_grapheme_boundary(&self.content, self.cursor_offset()),
                cx,
            );
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(previous_word_start(&self.content, self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(next_word_end(&self.content, self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    /// Delete back to the start of the visual row, or the preceding line
    /// break when the cursor already sits there.
    fn delete_to_line_start(
        &mut self,
        _: &DeleteToLineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let start = self.row_range(cursor).start;
            let target = if start == cursor {
                previous_grapheme_boundary(&self.content, cursor)
            } else {
                start
            };
            self.select_to(target, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    /// Delete forward to the end of the visual row, or the following line
    /// break when the cursor already sits there.
    fn delete_to_line_end(
        &mut self,
        _: &DeleteToLineEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let end = self.row_range(cursor).end;
            let target = if end == cursor {
                next_grapheme_boundary(&self.content, cursor)
            } else {
                end
            };
            self.select_to(target, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(false, window, cx);
    }

    fn paste_inline(&mut self, _: &PasteInline, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(true, window, cx);
    }

    /// Paste editor text or hand clipboard attachments to the chat.
    fn paste_clipboard(&mut self, inline: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let mut images = Vec::new();
        let mut paths = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => images.push(image.clone()),
                ClipboardEntry::ExternalPaths(external) => {
                    paths.extend(external.paths().iter().cloned())
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if !images.is_empty() {
            cx.emit(ComposerEvent::PastedImages(images));
        } else if !paths.is_empty() {
            cx.emit(ComposerEvent::PastedPaths(paths));
        } else if let Some(text) = item.text() {
            if self.chat_shortcuts
                && !inline
                && text.len() >= PASTED_TEXT_ATTACHMENT_THRESHOLD_BYTES
            {
                cx.emit(ComposerEvent::PastedText(text));
            } else {
                self.replace_text_in_range(None, &text, window, cx);
            }
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.source_editor
            || (self.chat_shortcuts
                && !self.intercept_navigation
                && SettingsStore::get(cx)
                    .send_shortcut
                    .requires_modifier(&self.content))
        {
            self.newline(&Newline, window, cx);
        } else {
            cx.emit(ComposerEvent::Submit);
        }
    }

    fn modified_submit(&mut self, _: &ModifiedSubmit, _: &mut Window, cx: &mut Context<Self>) {
        if !self.chat_shortcuts {
            cx.propagate();
        } else if SettingsStore::get(cx)
            .send_shortcut
            .requires_modifier(&self.content)
        {
            cx.emit(ComposerEvent::Submit);
        } else {
            cx.emit(ComposerEvent::AlternateSubmit);
        }
    }

    fn alternate_submit(&mut self, _: &AlternateSubmit, _: &mut Window, cx: &mut Context<Self>) {
        if self.chat_shortcuts
            && SettingsStore::get(cx)
                .send_shortcut
                .requires_modifier(&self.content)
        {
            cx.emit(ComposerEvent::AlternateSubmit);
        } else {
            cx.propagate();
        }
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(ComposerEvent::Cancel);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let (index, at_row_start) = self.index_for_position(event.position);
        match event.click_count {
            0 | 1 => {
                self.selecting = true;
                if event.modifiers.shift {
                    self.select_to(index, cx);
                } else {
                    self.move_to(index, cx);
                }
                self.prefer_row_start = at_row_start;
            }
            2 => self.select_range(word_range_at(&self.content, index), cx),
            _ => self.select_range(
                line_start(&self.content, index)..line_end(&self.content, index),
                cx,
            ),
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let (index, at_row_start) = self.index_for_position(event.position);
            self.select_to(index, cx);
            self.prefer_row_start = at_row_start;
        } else if self.mention_index.is_some() {
            let (index, _) = self.index_for_position(event.position);
            let path = self
                .file_mentions()
                .find(|(range, path)| range.contains(&index) && !path.ends_with('/'))
                .map(|(_, path)| path.to_owned());
            self.hover_mention(path, cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.max_scroll <= Pixels::ZERO {
            return;
        }
        let delta = event
            .delta
            .pixel_delta(SettingsStore::ui_rem_size(cx) * PROMPT_LEADING)
            .y;
        let scroll_top = (self.scroll_top - delta).clamp(Pixels::ZERO, self.max_scroll);
        if scroll_top != self.scroll_top {
            self.scroll_top = scroll_top;
            self.autoscroll = false;
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_offset(&self.content, offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.cursor_moved(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_offset(&self.content, offset);
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.cursor_moved(cx);
    }

    fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.selected_range =
            clamp_offset(&self.content, range.start)..clamp_offset(&self.content, range.end);
        self.selection_reversed = false;
        self.cursor_moved(cx);
    }

    fn cursor_moved(&mut self, cx: &mut Context<Self>) {
        self.prefer_row_start = false;
        self.goal_x = None;
        self.autoscroll = true;
        cx.notify();
    }

    /// Move to the same horizontal position on the adjacent visual row. The
    /// first row moves up to the document start and the last row moves down
    /// to the document end.
    fn move_vertically(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        let len = self.content.len();
        let (target, at_row_start, goal_x) = match self.layout.as_ref() {
            Some(layout) if !layout.rows.is_empty() => {
                let row = layout.row_ix_for_offset(cursor, self.prefer_row_start);
                let goal_x = self
                    .goal_x
                    .unwrap_or_else(|| layout.position_for_offset(cursor, self.prefer_row_start).x);
                let (target, at_row_start) = if !down && row == 0 {
                    (0, false)
                } else if down && row + 1 >= layout.rows.len() {
                    (len, false)
                } else {
                    let target_row = if down { row + 1 } else { row - 1 };
                    layout.index_for_row_x(target_row, goal_x)
                };
                (target, at_row_start, Some(goal_x))
            }
            _ => (if down { len } else { 0 }, false, None),
        };
        if select {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
        self.prefer_row_start = at_row_start;
        self.goal_x = goal_x;
    }

    /// The visual row containing `offset`, or its raw line before the first
    /// layout.
    fn row_range(&self, offset: usize) -> Range<usize> {
        let range = match self.layout.as_ref() {
            Some(layout) if !layout.rows.is_empty() => {
                let row = layout.row_ix_for_offset(offset, self.prefer_row_start);
                layout.rows[row].range.clone()
            }
            _ => line_start(&self.content, offset)..line_end(&self.content, offset),
        };
        clamp_offset(&self.content, range.start)..clamp_offset(&self.content, range.end)
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    /// The content offset under a window position, and whether it should be
    /// shown at the start of its row.
    fn index_for_position(&self, position: Point<Pixels>) -> (usize, bool) {
        let (Some(bounds), Some(layout)) = (self.bounds, self.layout.as_ref()) else {
            return (0, false);
        };
        if self.content.is_empty() {
            return (0, false);
        }
        let local = point(
            position.x - bounds.left(),
            position.y - bounds.top() + self.scroll_top,
        );
        let (index, at_row_start) = layout.index_for_point(local);
        (clamp_offset(&self.content, index), at_row_start)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        offset_to_utf16(&self.content, range.start)..offset_to_utf16(&self.content, range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        offset_from_utf16(&self.content, range.start)..offset_from_utf16(&self.content, range.end)
    }
}

impl EntityInputHandler for Composer {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let inserted = splice(&mut self.content, range, text);
        self.marked_range = None;
        self.move_to(inserted.end, cx);
        self.edited(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let inserted = splice(&mut self.content, range, text);
        let inserted_text = &self.content[inserted.clone()];
        let selected = new_selected_range_utf16
            .map(|selected| {
                inserted.start + offset_from_utf16(inserted_text, selected.start)
                    ..inserted.start + offset_from_utf16(inserted_text, selected.end)
            })
            .unwrap_or(inserted.end..inserted.end);
        self.marked_range = (!inserted.is_empty()).then_some(inserted);
        self.select_range(selected, cx);
        self.edited(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let start = layout.position_for_offset(range.start, false);
        let end = layout.position_for_offset(range.end, false);
        let end_x = if end.y == start.y { end.x } else { start.x };
        let left = bounds.left();
        let top = bounds.top() - self.scroll_top;
        Some(Bounds::from_corners(
            point(left + start.x, top + start.y),
            point(left + end_x, top + start.y + layout.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        let (index, _) = self.index_for_position(position);
        Some(offset_to_utf16(&self.content, index))
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("composer-input")
            .key_context(KEY_CONTEXT)
            .when(self.source_editor, |editor| editor.h_full())
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_line_start))
            .on_action(cx.listener(Self::delete_to_line_end))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_to_home))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::document_start))
            .on_action(cx.listener(Self::document_end))
            .on_action(cx.listener(Self::select_to_document_start))
            .on_action(cx.listener(Self::select_to_document_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::paste_inline))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::modified_submit))
            .on_action(cx.listener(Self::alternate_submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::tab))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    crate::edit_menu::show(
                        &this.focus_handle,
                        !this.selected_range.is_empty(),
                        !this.content.is_empty(),
                        [
                            Box::new(Cut),
                            Box::new(Copy),
                            Box::new(Paste),
                            Box::new(SelectAll),
                        ],
                        window,
                        cx,
                    );
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selecting = false),
            )
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.hover_mention(None, cx);
                }
            }))
            .on_scroll(cx.listener(Self::on_scroll))
            .w_full()
            .child(ComposerElement {
                composer: cx.entity(),
            })
    }
}

#[derive(Clone, Copy)]
enum RowEdge {
    First,
    Last,
}

/// Steps through earlier prompts the way a shell does: back from what is
/// being written, forward again to it, and let go of history once a
/// recalled prompt is edited.
#[derive(Debug, Default)]
pub struct PromptHistory {
    /// Index of the recalled prompt among the entries, newest first.
    position: Option<usize>,
    /// What was being written before stepping back.
    draft: String,
    /// The recalled prompt, as the composer was given it.
    shown: Option<String>,
}

impl PromptHistory {
    /// The prompt before the one shown, from `entries` ordered newest
    /// first. The first step back keeps `current` to return to.
    pub fn previous(&mut self, entries: &[String], current: &str) -> Option<String> {
        let target = self.position.map_or(0, |position| position + 1);
        let entry = entries.get(target)?.clone();
        if self.position.is_none() {
            self.draft = current.to_string();
        }
        self.position = Some(target);
        self.shown = Some(entry.clone());
        Some(entry)
    }

    /// The prompt after the one shown, or the draft past the newest.
    pub fn next(&mut self, entries: &[String]) -> Option<String> {
        match self.position? {
            0 => {
                self.position = None;
                self.shown = None;
                Some(std::mem::take(&mut self.draft))
            }
            position => {
                let entry = entries.get(position - 1)?.clone();
                self.position = Some(position - 1);
                self.shown = Some(entry.clone());
                Some(entry)
            }
        }
    }

    /// Note that the composer now holds `text`: an edit to a recalled
    /// prompt makes it the draft and leaves history.
    pub fn changed(&mut self, text: &str) {
        if self.position.is_some() && self.shown.as_deref() != Some(text) {
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.position = None;
        self.shown = None;
        self.draft.clear();
    }
}

/// Shaped text split into logical lines and the visual rows they wrap into.
struct TextLayout {
    line_height: Pixels,
    lines: Vec<LayoutLine>,
    rows: Vec<VisualRow>,
}

struct LayoutLine {
    /// Content offset of the line's first byte.
    start: usize,
    /// Index of the line's first visual row.
    first_row: usize,
    wrapped: WrappedLine,
}

struct VisualRow {
    line_ix: usize,
    /// Content offsets covered by the row; adjacent rows of a soft-wrapped
    /// line share their boundary offset.
    range: Range<usize>,
    /// Horizontal offset of the row's start within the unwrapped line.
    start_x: Pixels,
}

impl TextLayout {
    fn new(wrapped_lines: impl IntoIterator<Item = WrappedLine>, line_height: Pixels) -> Self {
        let mut lines = Vec::new();
        let mut rows = Vec::new();
        let mut start = 0;
        for (line_ix, wrapped) in wrapped_lines.into_iter().enumerate() {
            let unwrapped = &wrapped.unwrapped_layout;
            let mut row_start = 0;
            let mut row_start_x = Pixels::ZERO;
            let first_row = rows.len();
            for boundary in wrapped.wrap_boundaries() {
                let glyph = &unwrapped.runs[boundary.run_ix].glyphs[boundary.glyph_ix];
                rows.push(VisualRow {
                    line_ix,
                    range: start + row_start..start + glyph.index,
                    start_x: row_start_x,
                });
                row_start = glyph.index;
                row_start_x = glyph.position.x;
            }
            rows.push(VisualRow {
                line_ix,
                range: start + row_start..start + wrapped.len(),
                start_x: row_start_x,
            });
            let len = wrapped.len();
            lines.push(LayoutLine {
                start,
                first_row,
                wrapped,
            });
            start += len + '\n'.len_utf8();
        }
        Self {
            lines,
            rows,
            line_height,
        }
    }

    fn content_height(&self) -> Pixels {
        self.line_height * self.rows.len().max(1) as f32
    }

    fn row_ix_for_offset(&self, offset: usize, prefer_row_start: bool) -> usize {
        let mut found = None;
        for (ix, row) in self.rows.iter().enumerate() {
            if row.range.start <= offset && offset <= row.range.end {
                if prefer_row_start && row.range.start == offset {
                    return ix;
                }
                if found.is_none() {
                    found = Some(ix);
                    if !prefer_row_start {
                        break;
                    }
                }
            }
        }
        found.unwrap_or(self.rows.len().saturating_sub(1))
    }

    /// Horizontal offset of `offset` within `row`.
    fn x_in_row(&self, row: &VisualRow, offset: usize) -> Pixels {
        let line = &self.lines[row.line_ix];
        let local = offset.saturating_sub(line.start);
        line.wrapped.unwrapped_layout.x_for_index(local) - row.start_x
    }

    /// Position of `offset` relative to the top-left of the unscrolled text.
    fn position_for_offset(&self, offset: usize, prefer_row_start: bool) -> Point<Pixels> {
        if self.rows.is_empty() {
            return point(Pixels::ZERO, Pixels::ZERO);
        }
        let row_ix = self.row_ix_for_offset(offset, prefer_row_start);
        let row = &self.rows[row_ix];
        let offset = offset.clamp(row.range.start, row.range.end);
        point(self.x_in_row(row, offset), self.line_height * row_ix as f32)
    }

    /// The offset closest to `x` on `row_ix`, and whether it sits at the
    /// row's start.
    fn index_for_row_x(&self, row_ix: usize, x: Pixels) -> (usize, bool) {
        let row = &self.rows[row_ix];
        let line = &self.lines[row.line_ix];
        let local = line
            .wrapped
            .unwrapped_layout
            .closest_index_for_x(row.start_x + x.max(Pixels::ZERO));
        let index = (line.start + local).clamp(row.range.start, row.range.end);
        (index, index == row.range.start)
    }

    /// The offset closest to a point relative to the top-left of the
    /// unscrolled text.
    fn index_for_point(&self, position: Point<Pixels>) -> (usize, bool) {
        if self.rows.is_empty() {
            return (0, false);
        }
        let row = (position.y / self.line_height).floor().max(0.) as usize;
        self.index_for_row_x(row.min(self.rows.len() - 1), position.x)
    }

    /// Highlight quads for `selection`, one per visual row it touches.
    fn selection_quads(
        &self,
        selection: &Range<usize>,
        content: &str,
        origin: Point<Pixels>,
        color: gpui::Hsla,
    ) -> Vec<PaintQuad> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(row_ix, row)| {
                let start = selection.start.max(row.range.start);
                let end = selection.end.min(row.range.end);
                if start > end {
                    return None;
                }
                let ends_with_newline = content.as_bytes().get(row.range.end) == Some(&b'\n');
                let selects_newline = ends_with_newline && selection.end > row.range.end;
                let left = self.x_in_row(row, start);
                let mut right = self.x_in_row(row, end);
                if selects_newline {
                    right += NEWLINE_SELECTION_WIDTH;
                }
                if right <= left {
                    return None;
                }
                let top = origin.y + self.line_height * row_ix as f32;
                Some(fill(
                    Bounds::from_corners(
                        point(origin.x + left, top),
                        point(origin.x + right, top + self.line_height),
                    ),
                    color,
                ))
            })
            .collect()
    }
}

/// Text to shape, with the runs that style it.
struct DisplayText {
    text: SharedString,
    runs: Vec<TextRun>,
    is_placeholder: bool,
    font_size: Pixels,
}

struct ComposerPrepaint {
    layout: Option<TextLayout>,
    selections: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    scroll_top: Pixels,
}

/// Lays out and paints the composer's wrapped text, sizing itself to the
/// number of visual rows.
struct ComposerElement {
    composer: Entity<Composer>,
}

impl ComposerElement {
    fn display_text(&self, cx: &App) -> DisplayText {
        let theme = cx.theme();
        let composer = self.composer.read(cx);
        let is_placeholder = composer.content.is_empty();
        let text: SharedString = if is_placeholder {
            composer.placeholder.clone()
        } else {
            composer.content.clone().into()
        };
        let base_run = TextRun {
            len: text.len(),
            font: gpui::font(if composer.source_editor {
                theme::FONT_FAMILY
            } else {
                theme::UI_FONT_FAMILY
            }),
            color: if is_placeholder {
                theme.text_placeholder
            } else {
                theme.text
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match composer.marked_range.as_ref().filter(|_| !is_placeholder) {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..base_run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(theme.text),
                        wavy: false,
                    }),
                    ..base_run.clone()
                },
                TextRun {
                    len: text.len() - marked.end,
                    ..base_run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None if !is_placeholder && composer.mention_index.is_some() => {
                let mut runs = Vec::new();
                let mut offset = 0;
                for (range, _) in composer.file_mentions() {
                    if range.start > offset {
                        runs.push(TextRun {
                            len: range.start - offset,
                            ..base_run.clone()
                        });
                    }
                    runs.push(TextRun {
                        len: range.len(),
                        color: theme.text_accent,
                        ..base_run.clone()
                    });
                    offset = range.end;
                }
                if offset < text.len() {
                    runs.push(TextRun {
                        len: text.len() - offset,
                        ..base_run
                    });
                }
                runs
            }
            None => vec![base_run],
        };
        DisplayText {
            text,
            runs,
            is_placeholder,
            font_size: theme::sizes::CHAT_TEXT_SIZE.to_pixels(SettingsStore::ui_rem_size(cx)),
        }
    }
}

fn prompt_height(height: Pixels, expanded: bool, window: &Window, cx: &App) -> Pixels {
    let minimum = SettingsStore::ui_rem_size(cx) * 2.75;
    if expanded {
        return (window.viewport_size().height * 0.58).clamp(minimum, MAX_EXPANDED_TEXT_HEIGHT);
    }
    let maximum = (window.viewport_size().height * 0.36).clamp(minimum, MAX_TEXT_HEIGHT);
    height.clamp(minimum, maximum)
}

impl Element for ComposerElement {
    type RequestLayoutState = DisplayText;
    type PrepaintState = ComposerPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let display = self.display_text(cx);
        let text = display.text.clone();
        let runs = display.runs.clone();
        let font_size = display.font_size;
        let composer = self.composer.read(cx);
        let motion = composer.height_motion;
        let expanded = composer.expanded;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if composer.source_editor {
            style.size.height = relative(1.).into();
        }
        let layout_id =
            window.request_measured_layout(style, move |known, available, window, cx| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let rows: usize = window
                    .text_system()
                    .shape_text(text.clone(), font_size, &runs, width, None)
                    .map(|lines| {
                        lines
                            .iter()
                            .map(|line| line.wrap_boundaries().len() + 1)
                            .sum()
                    })
                    .unwrap_or(1);
                let height = font_size * PROMPT_LEADING * rows.max(1) as f32;
                let height = if let (Some(motion), Some(width)) = (&motion, width) {
                    motion.height(
                        width,
                        prompt_height(height, expanded, window, cx),
                        cx.reduce_motion(),
                        cx.background_executor().now(),
                    )
                } else {
                    height.min(MAX_TEXT_HEIGHT)
                };
                size(width.unwrap_or(Pixels::ZERO), height)
            });
        (layout_id, display)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        display: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let wrapped_lines = window
            .text_system()
            .shape_text(
                display.text.clone(),
                display.font_size,
                &display.runs,
                Some(bounds.size.width),
                None,
            )
            .unwrap_or_else(|error| {
                log::error!("failed to shape composer text: {error}");
                Default::default()
            });
        let layout = TextLayout::new(wrapped_lines, display.font_size * PROMPT_LEADING);
        let max_scroll = (layout.content_height() - bounds.size.height).max(Pixels::ZERO);
        let theme = cx.theme().clone();
        let focused = self.composer.read(cx).focus_handle.is_focused(window);
        let is_placeholder = display.is_placeholder;

        self.composer.update(cx, |composer, cx| {
            let target = prompt_height(layout.content_height(), composer.expanded, window, cx);
            let animating_height = composer.height_motion.as_mut().is_some_and(|motion| {
                motion.commit(
                    bounds.size.width,
                    target,
                    cx.reduce_motion(),
                    cx.background_executor().now(),
                )
            });
            if animating_height {
                window.request_animation_frame();
            }
            let cursor = composer.cursor_offset();
            let cursor_position = if is_placeholder {
                point(Pixels::ZERO, Pixels::ZERO)
            } else {
                layout.position_for_offset(cursor, composer.prefer_row_start)
            };
            if composer.autoscroll || (animating_height && focused) {
                if cursor_position.y < composer.scroll_top {
                    composer.scroll_top = cursor_position.y;
                } else if cursor_position.y + layout.line_height
                    > composer.scroll_top + bounds.size.height
                {
                    composer.scroll_top =
                        cursor_position.y + layout.line_height - bounds.size.height;
                }
                composer.autoscroll = false;
            }
            composer.scroll_top = composer.scroll_top.clamp(Pixels::ZERO, max_scroll);
            composer.max_scroll = max_scroll;

            let origin = point(bounds.left(), bounds.top() - composer.scroll_top);
            let selections = if focused && !is_placeholder && !composer.selected_range.is_empty() {
                layout.selection_quads(
                    &composer.selected_range,
                    &composer.content,
                    origin,
                    theme.text_accent.opacity(0.3),
                )
            } else {
                Vec::new()
            };
            let cursor = (focused && composer.selected_range.is_empty()).then(|| {
                fill(
                    Bounds::new(
                        point(
                            origin.x + cursor_position.x,
                            origin.y + cursor_position.y + px(2.),
                        ),
                        size(CURSOR_WIDTH, layout.line_height - px(4.)),
                    ),
                    theme.text_accent,
                )
            });
            ComposerPrepaint {
                layout: Some(layout),
                selections,
                cursor,
                scroll_top: composer.scroll_top,
            }
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        display: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.composer.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.composer.clone()),
            cx,
        );
        let Some(layout) = prepaint.layout.take() else {
            return;
        };
        let top = bounds.top() - prepaint.scroll_top;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for selection in prepaint.selections.drain(..) {
                window.paint_quad(selection);
            }
            for line in &layout.lines {
                let origin = point(
                    bounds.left(),
                    top + layout.line_height * line.first_row as f32,
                );
                let _ = line.wrapped.paint(
                    origin,
                    layout.line_height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            if let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        });
        let is_placeholder = display.is_placeholder;
        self.composer.update(cx, |composer, _| {
            composer.layout = (!is_placeholder).then_some(layout);
            composer.bounds = Some(bounds);
        });
    }
}

/// Convert `\r\n` and lone `\r` line endings to `\n`.
fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Replace `range` of `content` with `text`, normalizing its line endings.
/// Returns the range the inserted text occupies.
fn splice(content: &mut String, range: Range<usize>, text: &str) -> Range<usize> {
    let text = normalize_newlines(text);
    let start = clamp_offset(content, range.start);
    let end = clamp_offset(content, range.end).max(start);
    content.replace_range(start..end, &text);
    start..start + text.len()
}

/// Key bindings for every composer.
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-enter"
            } else {
                "ctrl-enter"
            },
            ModifiedSubmit,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-enter"
            } else {
                "ctrl-shift-enter"
            },
            AlternateSubmit,
            context,
        ),
        KeyBinding::new("shift-enter", Newline, context),
        KeyBinding::new("alt-enter", Newline, context),
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new("tab", Tab, context),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("shift-backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("alt-backspace", DeleteWordLeft, context),
        KeyBinding::new("alt-delete", DeleteWordRight, context),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, context),
        KeyBinding::new("cmd-delete", DeleteToLineEnd, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("alt-left", WordLeft, context),
        KeyBinding::new("alt-right", WordRight, context),
        KeyBinding::new("alt-shift-left", SelectWordLeft, context),
        KeyBinding::new("alt-shift-right", SelectWordRight, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("shift-home", SelectToHome, context),
        KeyBinding::new("cmd-shift-left", SelectToHome, context),
        KeyBinding::new("shift-end", SelectToEnd, context),
        KeyBinding::new("cmd-shift-right", SelectToEnd, context),
        KeyBinding::new("cmd-up", DocumentStart, context),
        KeyBinding::new("cmd-down", DocumentEnd, context),
        KeyBinding::new("cmd-shift-up", SelectToDocumentStart, context),
        KeyBinding::new("cmd-shift-down", SelectToDocumentEnd, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-shift-v", PasteInline, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("cmd-c", Copy, context),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grapheme_boundaries_step_over_clusters() {
        let text = "ae\u{301}b";
        assert_eq!(next_grapheme_boundary(text, 1), 4);
        assert_eq!(previous_grapheme_boundary(text, 4), 1);
        assert_eq!(previous_grapheme_boundary(text, 0), 0);
        assert_eq!(next_grapheme_boundary(text, text.len()), text.len());
    }

    #[test]
    fn previous_word_start_skips_whitespace_and_punctuation() {
        let text = "hello, world  ";
        assert_eq!(previous_word_start(text, text.len()), 7);
        assert_eq!(previous_word_start(text, 7), 0);
        assert_eq!(previous_word_start(text, 3), 0);
        assert_eq!(previous_word_start("  ", 2), 0);
    }

    #[test]
    fn next_word_end_skips_whitespace_and_punctuation() {
        let text = "hello, world\nnext";
        assert_eq!(next_word_end(text, 0), 5);
        assert_eq!(next_word_end(text, 5), 12);
        assert_eq!(next_word_end(text, 12), 17);
        assert_eq!(next_word_end(text, 2), 5);
        assert_eq!(next_word_end("end  ", 3), 5);
    }

    #[test]
    fn word_range_prefers_words() {
        let text = "foo bar_baz.";
        assert_eq!(word_range_at(text, 1), 0..3);
        assert_eq!(word_range_at(text, 3), 0..3);
        assert_eq!(word_range_at(text, 5), 4..11);
        assert_eq!(word_range_at(text, 11), 4..11);
        assert_eq!(word_range_at(text, text.len()), 11..12);
        assert_eq!(word_range_at("", 0), 0..0);
    }

    #[test]
    fn raw_line_bounds() {
        let text = "one\ntwo\n\nfour";
        assert_eq!(line_start(text, 2), 0);
        assert_eq!(line_end(text, 2), 3);
        assert_eq!(line_start(text, 4), 4);
        assert_eq!(line_end(text, 4), 7);
        assert_eq!(line_start(text, 8), 8);
        assert_eq!(line_end(text, 8), 8);
        assert_eq!(line_start(text, text.len()), 9);
        assert_eq!(line_end(text, 9), text.len());
    }

    #[test]
    fn splice_replaces_selection_and_normalizes_newlines() {
        let mut content = String::from("hello world");
        let inserted = splice(&mut content, 6..11, "there\r\nfriend\rbye");
        assert_eq!(content, "hello there\nfriend\nbye");
        assert_eq!(inserted, 6..content.len());

        let mut content = String::from("ab");
        let inserted = splice(&mut content, 1..1, "\n");
        assert_eq!(content, "a\nb");
        assert_eq!(inserted, 1..2);

        let mut content = String::from("abc");
        let inserted = splice(&mut content, 1..3, "");
        assert_eq!(content, "a");
        assert_eq!(inserted, 1..1);
    }

    #[test]
    fn splice_clamps_out_of_range_offsets() {
        let mut content = String::from("éa");
        let inserted = splice(&mut content, 1..10, "x");
        assert_eq!(content, "x");
        assert_eq!(inserted, 0..1);
    }

    fn entries() -> Vec<String> {
        vec!["third".into(), "second".into(), "first".into()]
    }

    #[test]
    fn history_steps_back_and_returns_to_the_draft() {
        let entries = entries();
        let mut history = PromptHistory::default();
        assert_eq!(history.next(&entries), None);
        assert_eq!(history.previous(&entries, "dra"), Some("third".into()));
        history.changed("third");
        assert_eq!(history.previous(&entries, "third"), Some("second".into()));
        assert_eq!(history.previous(&entries, "second"), Some("first".into()));
        assert_eq!(history.previous(&entries, "first"), None);
        assert_eq!(history.next(&entries), Some("second".into()));
        assert_eq!(history.next(&entries), Some("third".into()));
        assert_eq!(history.next(&entries), Some("dra".into()));
        assert_eq!(history.next(&entries), None);
    }

    #[test]
    fn editing_a_recalled_prompt_leaves_history() {
        let entries = entries();
        let mut history = PromptHistory::default();
        history.previous(&entries, "");
        history.previous(&entries, "third");
        history.changed("second!");
        assert_eq!(history.next(&entries), None);
        assert_eq!(history.previous(&entries, "second!"), Some("third".into()));
        assert_eq!(history.next(&entries), Some("second!".into()));
    }

    #[test]
    fn empty_history_recalls_nothing() {
        let mut history = PromptHistory::default();
        assert_eq!(history.previous(&[], "text"), None);
        assert_eq!(history.next(&[]), None);
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let text = "a😀\nb";
        assert_eq!(offset_to_utf16(text, 5), 3);
        assert_eq!(offset_from_utf16(text, 3), 5);
        assert_eq!(
            offset_from_utf16(text, offset_to_utf16(text, text.len())),
            text.len()
        );
    }
}
