use gpui::{div, prelude::*, Context, FocusHandle, TestAppContext, Window};

use super::{
    bind_keys,
    keymap::{KeymapStore, ShortcutBinding},
    pane_group::SplitDown,
    settings::SettingsStore,
    thread_view::ToggleModelPicker,
    workspace::{
        ToggleDiff, ToggleRightPanel, ToggleRightPanelMaximized, ToggleTerminal,
        ToggleThreadDetails,
    },
};

struct ShortcutProbe {
    chat: FocusHandle,
    terminal: FocusHandle,
    actions: Vec<&'static str>,
}

impl Render for ShortcutProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &ToggleRightPanel, _, _| this.actions.push("panel")))
            .on_action(cx.listener(|this, _: &ToggleRightPanelMaximized, _, _| {
                this.actions.push("maximize")
            }))
            .on_action(cx.listener(|this, _: &ToggleTerminal, _, _| this.actions.push("terminal")))
            .on_action(
                cx.listener(|this, _: &ToggleThreadDetails, _, _| this.actions.push("details")),
            )
            .on_action(cx.listener(|this, _: &ToggleDiff, _, _| this.actions.push("diff")))
            .child(div().key_context("Chat").track_focus(&self.chat).on_action(
                cx.listener(|this, _: &ToggleModelPicker, _, _| this.actions.push("model")),
            ))
            .child(
                div().key_context("SurfacePanel").child(
                    div()
                        .key_context("Panes")
                        .on_action(
                            cx.listener(|this, _: &SplitDown, _, _| this.actions.push("split")),
                        )
                        .child(div().key_context("Terminal").track_focus(&self.terminal)),
                ),
            )
    }
}

#[test]
fn dock_commands_work_in_chat_and_terminal_without_stealing_terminal_splits() {
    let mut app = TestAppContext::single();
    app.update(bind_keys);
    let (view, cx) = app.add_window_view(|window, cx| {
        let chat = cx.focus_handle();
        window.focus(&chat, cx);
        ShortcutProbe {
            chat,
            terminal: cx.focus_handle(),
            actions: Vec::new(),
        }
    });
    cx.simulate_keystrokes("cmd-j cmd-alt-b cmd-alt-e ctrl-` cmd-shift-d cmd-shift-b cmd-shift-m");
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.actions,
            ["terminal", "panel", "maximize", "terminal", "diff", "details", "model"]
        );
    });
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.actions.clear();
            window.focus(&view.terminal, cx);
        })
    });
    cx.simulate_keystrokes("cmd-j cmd-alt-b cmd-alt-e ctrl-` cmd-shift-d cmd-shift-b cmd-shift-m");
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.actions,
            ["terminal", "panel", "maximize", "terminal", "split"]
        );
    });
}

#[test]
fn edited_shortcuts_dispatch_immediately_and_reset_to_native_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = TestAppContext::single();
    app.update(|cx| {
        SettingsStore::init_at(directory.path().join("settings.json"), cx);
        KeymapStore::install(cx);
        KeymapStore::save(
            cx,
            "workspace::ToggleRightPanel",
            Some(vec![ShortcutBinding {
                keys: "cmd-alt-y".into(),
                when: Some("Chat && !Terminal".into()),
            }]),
        )
        .unwrap();
    });
    let (view, cx) = app.add_window_view(|window, cx| {
        let chat = cx.focus_handle();
        window.focus(&chat, cx);
        ShortcutProbe {
            chat,
            terminal: cx.focus_handle(),
            actions: Vec::new(),
        }
    });
    cx.simulate_keystrokes("cmd-alt-b cmd-alt-y");
    view.read_with(cx, |view, _| assert_eq!(view.actions, ["panel"]));

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.actions.clear();
            window.focus(&view.terminal, cx);
        });
    });
    cx.simulate_keystrokes("cmd-alt-y");
    view.read_with(cx, |view, _| assert!(view.actions.is_empty()));

    cx.update(|window, cx| {
        KeymapStore::reload(cx).unwrap();
        view.update(cx, |view, cx| window.focus(&view.chat, cx));
    });
    cx.simulate_keystrokes("cmd-alt-y");
    view.read_with(cx, |view, _| assert_eq!(view.actions, ["panel"]));

    cx.update(|_, cx| {
        KeymapStore::save(cx, "workspace::ToggleRightPanel", Some(Vec::new())).unwrap()
    });
    cx.simulate_keystrokes("cmd-alt-b cmd-alt-y");
    view.read_with(cx, |view, _| assert_eq!(view.actions, ["panel"]));

    cx.update(|_, cx| KeymapStore::save(cx, "workspace::ToggleRightPanel", None).unwrap());
    cx.simulate_keystrokes("cmd-alt-b cmd-alt-y");
    view.read_with(cx, |view, _| assert_eq!(view.actions, ["panel", "panel"]));
}
