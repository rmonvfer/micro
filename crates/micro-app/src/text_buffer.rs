//! Shared UTF-8 / UTF-16 / grapheme text buffer and IME helpers for `TextInput` and `Composer`.

use std::ops::Range;

use gpui::UTF16Selection;
use unicode_segmentation::UnicodeSegmentation;

/// Editable text buffer with selection, IME marked range, and UTF-16 boundary conversion.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextBuffer {
    pub(crate) content: String,
    pub(crate) selected_range: Range<usize>,
    pub(crate) selection_reversed: bool,
    pub(crate) marked_range: Option<Range<usize>>,
}

impl TextBuffer {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn text(&self) -> &str {
        &self.content
    }

    pub(crate) fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub(crate) fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub(crate) fn set_text_selected_all(&mut self, text: String) {
        self.content = text;
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
    }

    pub(crate) fn move_to(&mut self, offset: usize) {
        let offset = clamp_offset(&self.content, offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
    }

    pub(crate) fn select_to(&mut self, offset: usize) {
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
    }

    pub(crate) fn select_all(&mut self) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
    }

    pub(crate) fn previous_boundary(&self, offset: usize) -> usize {
        previous_grapheme_boundary(&self.content, offset)
    }

    pub(crate) fn next_boundary(&self, offset: usize) -> usize {
        next_grapheme_boundary(&self.content, offset)
    }

    pub(crate) fn offset_from_utf16(&self, offset: usize) -> usize {
        offset_from_utf16(&self.content, offset)
    }

    pub(crate) fn offset_to_utf16(&self, offset: usize) -> usize {
        offset_to_utf16(&self.content, offset)
    }

    pub(crate) fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        range_to_utf16(&self.content, range)
    }

    pub(crate) fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        range_from_utf16(&self.content, range)
    }

    pub(crate) fn selected_text_range_utf16(&self) -> UTF16Selection {
        UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        }
    }

    pub(crate) fn marked_text_range_utf16(&self) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    pub(crate) fn unmark_text(&mut self) {
        self.marked_range = None;
    }

    /// Replace `range_utf16` (or `marked_range`, or `selected_range`) with `text` and place the
    /// cursor at the end of the inserted text.
    pub(crate) fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
    ) -> Range<usize> {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let start = clamp_offset(&self.content, range.start);
        let end = clamp_offset(&self.content, range.end).max(start);
        self.content.replace_range(start..end, text);
        let inserted = start..start + text.len();
        self.selected_range = inserted.end..inserted.end;
        self.selection_reversed = false;
        self.marked_range = None;
        inserted
    }

    /// Replace and mark IME composition text, updating `selected_range` relative to the inserted slice.
    pub(crate) fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let start = clamp_offset(&self.content, range.start);
        let end = clamp_offset(&self.content, range.end).max(start);
        self.content.replace_range(start..end, text);
        let inserted = start..start + text.len();
        let inserted_text = &self.content[inserted.clone()];
        let selected = new_selected_range_utf16
            .map(|selected| {
                inserted.start + offset_from_utf16(inserted_text, selected.start)
                    ..inserted.start + offset_from_utf16(inserted_text, selected.end)
            })
            .unwrap_or(inserted.end..inserted.end);
        self.marked_range = (!inserted.is_empty()).then_some(inserted);
        self.selected_range = selected;
        self.selection_reversed = false;
    }
}

/// Clamp `offset` to `text` and round it down to a char boundary.
pub(crate) fn clamp_offset(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

pub(crate) fn previous_grapheme_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    text.grapheme_indices(true)
        .rev()
        .find_map(|(index, _)| (index < offset).then_some(index))
        .unwrap_or(0)
}

pub(crate) fn next_grapheme_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    text.grapheme_indices(true)
        .find_map(|(index, _)| (index > offset).then_some(index))
        .unwrap_or(text.len())
}

fn is_word(segment: &str) -> bool {
    segment.chars().any(|ch| ch.is_alphanumeric() || ch == '_')
}

/// Start of the word before `offset`, skipping any whitespace and punctuation in between.
pub(crate) fn previous_word_start(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    text[..offset]
        .split_word_bound_indices()
        .rev()
        .find(|(_, segment)| is_word(segment))
        .map_or(0, |(index, _)| index)
}

/// End of the word after `offset`, skipping any whitespace and punctuation in between.
pub(crate) fn next_word_end(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    text[offset..]
        .split_word_bound_indices()
        .find(|(_, segment)| is_word(segment))
        .map_or(text.len(), |(index, segment)| {
            offset + index + segment.len()
        })
}

/// The word-boundary segment at `offset`, preferring a word that ends there over whitespace/punctuation.
pub(crate) fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let offset = clamp_offset(text, offset);
    let segments: Vec<Range<usize>> = text
        .split_word_bound_indices()
        .map(|(index, segment)| index..index + segment.len())
        .collect();
    let containing = segments
        .iter()
        .find(|segment| segment.start <= offset && offset < segment.end);
    let ending = segments.iter().find(|segment| segment.end == offset);
    let is_word_segment = |segment: &&Range<usize>| is_word(&text[(*segment).clone()]);
    containing
        .filter(is_word_segment)
        .or(ending.filter(is_word_segment))
        .or(containing)
        .or(ending)
        .cloned()
        .unwrap_or(offset..offset)
}

/// Offset of the first byte of the raw line containing `offset`.
pub(crate) fn line_start(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    text[..offset].rfind('\n').map_or(0, |index| index + 1)
}

/// Offset of the line break ending the raw line containing `offset`, or the text's end.
pub(crate) fn line_end(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index)
}

pub(crate) fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf8 = 0;
    let mut utf16 = 0;
    for ch in text.chars() {
        if utf16 >= offset {
            break;
        }
        utf16 += ch.len_utf16();
        utf8 += ch.len_utf8();
    }
    utf8
}

pub(crate) fn offset_to_utf16(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    let mut utf8 = 0;
    let mut utf16 = 0;
    for ch in text.chars() {
        if utf8 >= offset {
            break;
        }
        utf8 += ch.len_utf8();
        utf16 += ch.len_utf16();
    }
    utf16
}

pub(crate) fn range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    offset_to_utf16(text, range.start)..offset_to_utf16(text, range.end)
}

pub(crate) fn range_from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    offset_from_utf16(text, range.start)..offset_from_utf16(text, range.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_offset_rounds_down_to_char_boundary() {
        let s = "a🦀b";
        assert_eq!(clamp_offset(s, 0), 0);
        assert_eq!(clamp_offset(s, 1), 1);
        assert_eq!(clamp_offset(s, 2), 1);
        assert_eq!(clamp_offset(s, 4), 1);
        assert_eq!(clamp_offset(s, 5), 5);
        assert_eq!(clamp_offset(s, 99), 6);
    }

    #[test]
    fn utf16_round_trip_handles_surrogate_pairs() {
        let mut buf = TextBuffer::new();
        buf.replace_text_in_range(None, "hi 🦀!");
        assert_eq!(buf.offset_to_utf16(7), 5); // "hi " (3) + 🦀 (2)
        assert_eq!(buf.offset_from_utf16(5), 7);
    }
}
