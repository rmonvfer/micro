//! Desktop notifications that bring the user back to the thread that sent
//! them when clicked.

use gpui::{AnyWindowHandle, App, EntityId, Global, SystemNotification, WeakEntity};

use crate::workspace::Workspace;

const TAG_PREFIX: &str = "thread-";

/// The window whose threads notifications refer to.
struct NotificationTarget {
    window: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
}

impl Global for NotificationTarget {}

/// Route clicks on notifications to the workspace in `window`.
pub fn init(window: AnyWindowHandle, workspace: WeakEntity<Workspace>, cx: &mut App) {
    cx.set_global(NotificationTarget { window, workspace });
    cx.on_system_notification_response(|response, cx| {
        let Some(id) = response
            .tag
            .strip_prefix(TAG_PREFIX)
            .and_then(|id| id.parse::<u64>().ok())
        else {
            return;
        };
        let Some(target) = cx.try_global::<NotificationTarget>() else {
            return;
        };
        let workspace = target.workspace.clone();
        let window = target.window;
        cx.activate(true);
        let _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.activate_by_entity_id(id, window, cx);
            });
        });
    });
}

pub fn show(thread: EntityId, title: String, body: String, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: format!("{TAG_PREFIX}{}", thread.as_u64()).into(),
        title: title.into(),
        body: body.into(),
        actions: Vec::new(),
    });
}
