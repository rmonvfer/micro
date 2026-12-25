use gpui::{div, prelude::*, px, App, Context, Entity, Focusable, KeyDownEvent, Window};

use super::{
    is_target, ModelPickerDelegate, ModelPickerEvent, ModelPickerSidebar, ProviderModelPicker,
    LIST_MAX_HEIGHT, MENU_RADIUS, WIDTH,
};
use crate::{
    picker::{Picker, PickerDelegate},
    text_input,
    theme::ActiveThemeExt,
};

pub(super) struct ModelPickerContent;

impl ModelPickerContent {
    pub fn render(
        picker: &Entity<Picker<ModelPickerDelegate>>,
        docked: bool,
        window: &Window,
        cx: &Context<ProviderModelPicker>,
    ) -> gpui::AnyElement {
        let viewport = window.viewport_size();
        let stacked = docked && viewport.width < px(640.);
        let height = if stacked {
            px(224.)
        } else {
            px(LIST_MAX_HEIGHT)
        };
        let left_picker = picker.clone();
        let right_picker = picker.clone();
        let tab_picker = picker.clone();
        div()
            .id("model-picker-content")
            .flex()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .w(px(WIDTH).min((viewport.width - px(16.)).max(px(0.))))
            .h(height.min((viewport.height - px(100.)).max(px(0.))))
            .rounded(px(MENU_RADIUS - 1.))
            .bg(cx.theme().menu_surface())
            .capture_action(move |_: &text_input::Left, window, cx| {
                Self::focus_sidebar(&left_picker, true, window, cx);
            })
            .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                if Self::shortcut(&tab_picker, event, window, cx) {
                    return;
                }
                let key = &event.keystroke;
                if key.key == "tab"
                    && key.modifiers.shift
                    && !key.modifiers.alt
                    && !key.modifiers.control
                    && !key.modifiers.platform
                {
                    Self::focus_sidebar(&tab_picker, false, window, cx);
                }
            })
            .capture_action(move |_: &text_input::Right, window, cx| {
                if !docked || !right_picker.focus_handle(cx).is_focused(window) {
                    return;
                }
                right_picker.update(cx, |picker, cx| {
                    if !picker.query_caret_at_end(cx) {
                        return;
                    }
                    if picker
                        .delegate
                        .selected_model()
                        .is_some_and(|model| !is_target(model, picker.delegate.current.as_ref()))
                    {
                        picker.delegate.confirm(window, cx);
                    } else {
                        let _ = picker
                            .delegate
                            .owner
                            .update(cx, |_, cx| cx.emit(ModelPickerEvent::FocusEffort));
                    }
                    cx.stop_propagation();
                });
            })
            .child(picker.clone())
            .into_any_element()
    }

    pub fn shortcut(
        picker: &Entity<Picker<ModelPickerDelegate>>,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let key = &event.keystroke;
        if !key.modifiers.platform
            || key.modifiers.alt
            || key.modifiers.control
            || key.modifiers.function
        {
            return false;
        }
        match key.key.as_str() {
            "up" | "down" if key.modifiers.shift => picker.update(cx, |picker, cx| {
                ModelPickerSidebar::adjacent(picker, key.key == "down", window, cx);
            }),
            digit
                if !key.modifiers.shift
                    && matches!(digit, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") =>
            {
                let index = usize::from(digit.as_bytes()[0] - b'1');
                picker.update(cx, |picker, cx| {
                    if index < picker.delegate.match_count() {
                        picker.set_selected_index(index, None, true, window, cx);
                        picker.delegate.confirm(window, cx);
                    }
                });
            }
            _ => return false,
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    fn focus_sidebar(
        picker: &Entity<Picker<ModelPickerDelegate>>,
        empty_query_only: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !picker.focus_handle(cx).is_focused(window) {
            return;
        }
        picker.update(cx, |picker, cx| {
            if !picker.delegate.has_sidebar() || (empty_query_only && !picker.query(cx).is_empty())
            {
                return;
            }
            picker
                .delegate
                .sidebar
                .focus_selected(&picker.delegate.tab, window, cx);
            cx.stop_propagation();
            window.prevent_default();
        });
    }
}
