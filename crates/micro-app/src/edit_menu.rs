use gpui::{Action, App, FocusHandle, Window};

unsafe extern "C" {
    fn micro_edit_menu(selection: bool, content: bool) -> i32;
}

/// AppKit tracks the menu in a nested run loop, outside GPUI's input dispatch.
pub(super) fn show(
    focus: &FocusHandle,
    selection: bool,
    content: bool,
    actions: [Box<dyn Action>; 4],
    window: &mut Window,
    cx: &mut App,
) {
    window.focus(focus, cx);
    let focus = focus.clone();
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        // The foreground executor runs AppKit operations on the main thread.
        let choice = unsafe { micro_edit_menu(selection, content) };
        if let Some(action) = actions.get((choice - 1) as usize) {
            let _ = handle.update(cx, |_, window, cx| {
                if focus.is_focused(window) {
                    focus.dispatch_action(action.as_ref(), window, cx);
                }
            });
        }
    })
    .detach();
}
