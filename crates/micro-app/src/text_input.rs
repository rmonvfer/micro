use crate::theme::LabelSize;
use std::ops::Range;

use crate::{
    text_buffer::{word_range_at, TextBuffer},
    theme::{self, ActiveThemeExt},
};
use gpui::{
    actions, canvas, div, fill, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context,
    CursorStyle, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ShapedLine,
    SharedString, TextRun, UTF16Selection, UnderlineStyle, Window,
};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        Confirm,
        Cancel,
    ]
);

pub const KEY_CONTEXT: &str = "TextInput";

pub enum TextInputEvent {
    Changed,
    Confirmed,
    Cancelled,
}

/// A single-line text field with selection, clipboard, and IME support.
pub struct TextInput {
    focus_handle: FocusHandle,
    buffer: TextBuffer,
    placeholder: SharedString,
    sidebar_search: bool,
    secret: bool,
    layout: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    scroll_x: Pixels,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            buffer: TextBuffer::new(),
            placeholder: placeholder.into(),
            sidebar_search: false,
            secret: false,
            layout: None,
            bounds: None,
            selecting: false,
            scroll_x: px(0.),
        }
    }

    pub(super) fn is_composing(&self) -> bool {
        self.buffer.is_composing()
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn secret(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            secret: true,
            ..Self::new(placeholder, cx)
        }
    }

    fn display_index(&self, byte: usize) -> usize {
        if self.secret {
            self.buffer.offset_to_utf16(byte) * '•'.len_utf8()
        } else {
            byte
        }
    }

    fn content_index(&self, display: usize) -> usize {
        if self.secret {
            self.buffer.offset_from_utf16(display / '•'.len_utf8())
        } else {
            display
        }
    }

    pub fn sidebar_search(cx: &mut Context<Self>) -> Self {
        Self {
            sidebar_search: true,
            ..Self::new("Filter threads", cx)
        }
    }

    pub(super) fn caret_at_end(&self) -> bool {
        !self.buffer.is_composing() && self.buffer.selected_range.start == self.buffer.content.len()
    }

    /// Replace the content and select all of it, ready to be typed over.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.buffer.set_text_selected_all(text.into());
        cx.notify();
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.selected_range.is_empty() {
            self.move_to(
                self.buffer.previous_boundary(self.buffer.cursor_offset()),
                cx,
            );
        } else {
            self.move_to(self.buffer.selected_range.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.selected_range.is_empty() {
            self.move_to(self.buffer.next_boundary(self.buffer.cursor_offset()), cx);
        } else {
            self.move_to(self.buffer.selected_range.end, cx);
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(
            self.buffer.previous_boundary(self.buffer.cursor_offset()),
            cx,
        );
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.buffer.next_boundary(self.buffer.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.select_all();
        cx.notify();
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.buffer.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.selected_range.is_empty() {
            self.select_to(
                self.buffer.previous_boundary(self.buffer.cursor_offset()),
                cx,
            );
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.selected_range.is_empty() {
            self.select_to(self.buffer.next_boundary(self.buffer.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace(['\n', '\r'], " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.secret && !self.buffer.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.buffer.content[self.buffer.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.buffer.selected_range.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Confirmed);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancelled);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let index = self.index_for_position(event.position);
        self.selecting = event.click_count == 1;
        if event.click_count >= 2 {
            self.buffer.selected_range = if event.click_count == 2 {
                word_range_at(&self.buffer.content, index)
            } else {
                0..self.buffer.content.len()
            };
            self.buffer.selection_reversed = false;
            cx.notify();
        } else if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.index_for_position(event.position), cx);
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.buffer.move_to(offset);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.buffer.select_to(offset);
        cx.notify();
    }

    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(layout)) = (self.bounds, self.layout.as_ref()) else {
            return 0;
        };
        if self.buffer.content.is_empty() {
            return 0;
        }
        self.content_index(layout.closest_index_for_x(position.x - bounds.left() + self.scroll_x))
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.buffer.range_from_utf16(&range_utf16);
        actual_range.replace(self.buffer.range_to_utf16(&range));
        Some(if self.secret {
            "•".repeat(self.buffer.content[range].encode_utf16().count())
        } else {
            self.buffer.content[range].to_string()
        })
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(self.buffer.selected_text_range_utf16())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.buffer.unmark_text();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.replace_text_in_range(range_utf16, text);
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
        self.buffer
            .replace_and_mark_text_in_range(range_utf16, text, new_selected_range_utf16);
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
        let range = self.buffer.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() - self.scroll_x + layout.x_for_index(self.display_index(range.start)),
                bounds.top(),
            ),
            point(
                bounds.left() - self.scroll_x + layout.x_for_index(self.display_index(range.end)),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.bounds?;
        let index = self
            .layout
            .as_ref()?
            .index_for_x(position.x - bounds.left() + self.scroll_x)?;
        Some(self.buffer.offset_to_utf16(self.content_index(index)))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.focus_handle.is_focused(window);
        let font_size = LabelSize::Default.rems().to_pixels(window.rem_size());
        let empty = self.buffer.content.is_empty();
        let display: SharedString = if empty {
            self.placeholder.clone()
        } else if self.secret {
            "•"
                .repeat(self.buffer.content.encode_utf16().count())
                .into()
        } else {
            self.buffer.content.clone().into()
        };
        let base_run = TextRun {
            len: display.len(),
            font: gpui::font(theme::UI_FONT_FAMILY),
            color: match (self.sidebar_search, empty) {
                (true, true) => theme.sidebar_search().placeholder,
                (true, false) => theme.sidebar_search().text,
                (false, true) => theme.text_placeholder,
                (false, false) => theme.text,
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match self
            .buffer
            .marked_range
            .as_ref()
            .filter(|_| !empty)
            .map(|range| self.display_index(range.start)..self.display_index(range.end))
        {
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
                    len: display.len() - marked.end,
                    ..base_run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![base_run],
        };
        let layout = window
            .text_system()
            .shape_line(display, font_size, &runs, None);
        let selected_range = self.display_index(self.buffer.selected_range.start)
            ..self.display_index(self.buffer.selected_range.end);
        let cursor = self.display_index(self.buffer.cursor_offset());
        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let selection_color = theme.text_accent.opacity(0.3);
        let cursor_color = theme.text_accent;
        self.layout = (!empty).then(|| layout.clone());

        let caret_x = if empty {
            px(0.)
        } else {
            layout.x_for_index(cursor)
        };
        let text_width = layout.width;
        div()
            .id("text-input")
            .role(gpui::Role::TextInput)
            .aria_label(if self.sidebar_search {
                "Search threads".into()
            } else {
                self.placeholder.clone()
            })
            .aria_value(SharedString::from(self.buffer.content.clone()))
            .tab_index(0)
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .when(self.secret, |field| field.role(gpui::Role::PasswordInput))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    crate::edit_menu::show(
                        &this.focus_handle,
                        !this.secret && !this.buffer.selected_range.is_empty(),
                        !this.buffer.content.is_empty(),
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
            .w_full()
            .h(px(20.))
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let scroll = entity.update(cx, |input, _| {
                            input.bounds = Some(bounds);
                            input.scroll_x = if focused {
                                field_scroll(input.scroll_x, caret_x, text_width, bounds.size.width)
                            } else {
                                px(0.)
                            };
                            input.scroll_x
                        });
                        (entity, scroll)
                    },
                    move |bounds, (entity, scroll), window, cx| {
                        let text_origin = point(bounds.left() - scroll, bounds.top());
                        if focused && !empty && !selected_range.is_empty() {
                            window.paint_quad(fill(
                                Bounds::from_corners(
                                    point(
                                        text_origin.x + layout.x_for_index(selected_range.start),
                                        bounds.top(),
                                    ),
                                    point(
                                        text_origin.x + layout.x_for_index(selected_range.end),
                                        bounds.bottom(),
                                    ),
                                ),
                                selection_color,
                            ));
                        }
                        let _ = layout.paint(
                            text_origin,
                            bounds.size.height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                        if focused && selected_range.is_empty() {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(text_origin.x + caret_x, bounds.top() + px(1.)),
                                    size(px(1.5), bounds.size.height - px(2.)),
                                ),
                                cursor_color,
                            ));
                        }
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, entity),
                            cx,
                        );
                    },
                )
                .size_full(),
            )
    }
}

/// Keep the caret and its leading edge visible when a value outgrows the field.
fn field_scroll(
    previous: Pixels,
    caret: Pixels,
    text_width: Pixels,
    field_width: Pixels,
) -> Pixels {
    let visible = (field_width - px(2.)).max(px(0.));
    previous
        .min(caret)
        .max(caret - visible)
        .clamp(px(0.), (text_width - visible).max(px(0.)))
}

/// Key bindings for every text input.
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("escape", Cancel, context),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_scroll_follows_the_caret_and_releases_when_the_field_grows() {
        assert_eq!(field_scroll(px(0.), px(150.), px(200.), px(102.)), px(50.));
        assert_eq!(field_scroll(px(50.), px(5.), px(200.), px(102.)), px(5.));
        assert_eq!(field_scroll(px(50.), px(150.), px(200.), px(220.)), px(0.));
    }
}
