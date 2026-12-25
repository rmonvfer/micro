#![cfg(target_os = "macos")]

mod agents;
mod assets;
mod automations;
mod browser_panel;
mod components;
mod composer;
mod composer_glass;
mod composer_menus;
mod confirm;
#[cfg(feature = "dev-control")]
mod dev_control;
mod device_bezel;
mod device_overlay;
mod device_panel;
mod device_setup;
mod device_tools;
mod diff;
mod diff_view;
mod draft;
mod edit_menu;
mod engine;
mod floating_panel;
mod fuzzy;
mod git;
mod grid;
mod highlight;
mod input;
mod keymap;
mod links;
mod markdown;
mod mentions;
mod micro_settings;
mod model_picker;
mod native_view;
mod notifications;
mod osc;
mod output;
mod pane_group;
mod pane_tree;
mod panel_motion;
mod picker;
mod process_info;
mod pty;
mod review;
mod search;
mod services;
mod session_picker;
mod settings;
mod settings_page;
mod shell_integration;
#[cfg(test)]
mod shortcut_tests;
mod sidebar;
mod store;
mod tabs;
mod task_list;
mod terminal_view;
mod text_buffer;
mod text_input;
mod theme;
mod thread;
mod thread_details;
mod thread_view;
mod toast;
mod tokio_bridge;
mod tool_label;
mod transcript;
mod transcript_blur;
mod usage;
mod workspace;

use gpui::{
    prelude::*, px, size, App, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds,
    WindowOptions,
};
use gpui_platform::application;

use crate::{
    assets::Assets,
    settings::SettingsStore,
    workspace::{
        AddProject, FocusSidebarFilter, NewThread, NewWorktreeThread, NextThread,
        OpenEarlierSession, OpenPalette, OpenSettings, PreviousThread, Quit,
        ToggleConversationSplit, ToggleDiff, ToggleFocusMode, ToggleRightPanel,
        ToggleRightPanelMaximized, ToggleSidebar, ToggleTerminal, ToggleThreadDetails, Workspace,
    },
};

/// Bundle identifier, matching the app bundle built by scripts/bundle-mac.
const APP_IDENTIFIER: &str = "es.ai-labs.harness";
const APP_NAME: &str = "Harness";

fn hidden_capture() -> bool {
    cfg!(feature = "dev-control")
        && std::env::var_os("HARNESS_CONTROL_DIR").is_some()
        && std::env::var_os("HARNESS_CONTROL_HIDDEN").is_some()
}

fn minimum_window_width() -> f32 {
    // Hidden captures also exercise compact headers below the desktop window limit.
    if hidden_capture() {
        560.
    } else {
        640.
    }
}

pub fn run(sessions: micro_session::SessionStore) {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    application().with_assets(Assets).run(move |cx: &mut App| {
        cx.set_app_identity(APP_IDENTIFIER, APP_NAME);
        panel_motion::sync_system_motion(cx);
        assets::load_fonts(cx);
        SettingsStore::init(cx);
        automations::init(cx);
        theme::init(cx);
        shell_integration::ShellIntegration::init(cx);
        engine::init(sessions, cx);
        thread_details::init_usage_limits(cx);
        keymap::KeymapStore::install(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![Menu {
            name: APP_NAME.into(),
            items: vec![
                MenuItem::action("New Thread", NewThread),
                MenuItem::action("New Thread in Worktree", NewWorktreeThread),
                MenuItem::action("Add Project…", AddProject),
                MenuItem::action("Open Earlier Session…", OpenEarlierSession),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Command Palette…", OpenPalette),
                MenuItem::action("Toggle Conversation Split", ToggleConversationSplit),
                MenuItem::action("Toggle Focus Mode", ToggleFocusMode),
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
                MenuItem::action("Filter Threads", FocusSidebarFilter),
                MenuItem::action("Toggle Thread Details", ToggleThreadDetails),
                MenuItem::action("Toggle Diff", ToggleDiff),
                MenuItem::action("Toggle Terminal", ToggleTerminal),
                MenuItem::action("Toggle Right Panel", ToggleRightPanel),
                MenuItem::action("Maximize or Restore Right Panel", ToggleRightPanelMaximized),
                MenuItem::separator(),
                MenuItem::action("Quit", Quit),
            ],
            disabled: false,
        }]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1320.), px(840.)), cx);
        let show_window = !hidden_capture();
        let opened = cx.open_window(
            WindowOptions {
                show: show_window,
                focus: show_window,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    appears_transparent: true,
                    traffic_light_position: Some(theme::sizes::traffic_light_position(
                        SettingsStore::ui_rem_size(cx),
                    )),
                }),
                app_owns_titlebar_drag: true,
                window_min_size: Some(size(px(minimum_window_width()), px(420.))),
                ..Default::default()
            },
            |window, cx| {
                window
                    .observe_window_appearance(|_, cx| theme::apply(cx))
                    .detach();
                cx.new(|cx| Workspace::new(window, cx))
            },
        );
        cx.spawn(async move |cx| {
            let handle = match opened.await {
                Ok(handle) => handle,
                Err(error) => {
                    log::error!("failed to open window: {error:#}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            cx.update(|cx| {
                #[cfg(feature = "dev-control")]
                dev_control::init(handle.into(), cx);
                if !show_window {
                    return;
                }
                assets::set_dock_icon();
                if let Ok(workspace) = handle.update(cx, |_, _, cx| cx.entity()) {
                    notifications::init(handle.into(), workspace.downgrade(), cx);
                    automations::start_scheduler(handle.into(), workspace.downgrade(), cx);
                }
                cx.activate(true);
            });
        })
        .detach();
    });
}

#[cfg(test)]
fn bind_keys(cx: &mut App) {
    cx.bind_keys(default_key_bindings());
}

fn default_key_bindings() -> Vec<KeyBinding> {
    let mut bindings = vec![
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-n", NewThread, Some("Workspace")),
        KeyBinding::new("cmd-shift-n", NewWorktreeThread, Some("Workspace")),
        KeyBinding::new("cmd-o", AddProject, Some("Workspace")),
        KeyBinding::new("cmd-,", OpenSettings, Some("Workspace")),
        KeyBinding::new(
            "escape",
            settings_page::DismissSettings,
            Some("SettingsPage"),
        ),
        KeyBinding::new("cmd-shift-o", OpenEarlierSession, Some("Workspace")),
        KeyBinding::new("cmd-shift-p", OpenPalette, Some("Workspace")),
        KeyBinding::new(r"cmd-shift-\", ToggleConversationSplit, Some("Workspace")),
        KeyBinding::new("cmd-alt-f", ToggleFocusMode, Some("Workspace")),
        KeyBinding::new("cmd-b", ToggleSidebar, Some("Workspace")),
        KeyBinding::new("cmd-shift-f", FocusSidebarFilter, Some("Workspace")),
        KeyBinding::new(
            "cmd-shift-b",
            ToggleThreadDetails,
            Some("Workspace && !Terminal"),
        ),
        KeyBinding::new("cmd-shift-d", ToggleDiff, Some("Workspace")),
        KeyBinding::new("ctrl-`", ToggleTerminal, Some("Workspace")),
        KeyBinding::new("cmd-j", ToggleTerminal, Some("Workspace")),
        KeyBinding::new("cmd-alt-b", ToggleRightPanel, Some("Workspace")),
        KeyBinding::new("cmd-alt-e", ToggleRightPanelMaximized, Some("Workspace")),
        KeyBinding::new("cmd-}", NextThread, Some("Workspace")),
        KeyBinding::new("cmd-{", PreviousThread, Some("Workspace")),
        KeyBinding::new("ctrl-tab", NextThread, Some("Workspace")),
        KeyBinding::new("ctrl-shift-tab", PreviousThread, Some("Workspace")),
    ];
    bindings.extend(text_input::key_bindings());
    bindings.extend(workspace::panel_key_bindings());
    bindings.extend(composer::key_bindings());
    bindings.extend([
        KeyBinding::new(
            "cmd-f",
            thread_view::OpenThreadFind,
            Some("ThreadTranscript && !Terminal && !SettingsPage"),
        ),
        KeyBinding::new(
            "shift-enter",
            thread_view::PreviousThreadMatch,
            Some("ThreadFind"),
        ),
        KeyBinding::new("cmd-shift-m", thread_view::ToggleModelPicker, Some("Chat")),
        KeyBinding::new("cmd-shift-e", thread_view::ChooseEffort, Some("Chat")),
    ]);
    bindings.extend(pane_group::key_bindings());
    bindings.extend(terminal_view::key_bindings());
    bindings.extend(picker::key_bindings());
    bindings
}
