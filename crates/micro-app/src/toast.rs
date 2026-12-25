use crate::theme::{DynamicSpacing, IconSize, LabelSize};
use std::time::{Duration, Instant};

use gpui::{
    deferred, div, prelude::*, px, App, ClipboardItem, Global, Role, SharedString, Task, Window,
};

use super::{
    components::{icon, icon_button, outline_button, tooltip},
    theme::{self, Theme},
};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Error,
    Pending,
    Success,
}

struct Notice {
    kind: Kind,
    id: usize,
    title: SharedString,
    description: SharedString,
    failed_message: Option<SharedString>,
    remaining: Duration,
    started: Option<Instant>,
    copied: bool,
}

#[derive(Default)]
pub(super) struct Toasts {
    notices: Vec<Notice>,
    next_id: usize,
    active: bool,
    hovered: bool,
    timer: Option<Task<()>>,
}

impl Global for Toasts {}

pub(super) fn error(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    cx: &mut App,
) {
    push(Kind::Error, title.into(), description.into(), None, cx);
}

pub(super) fn unsent_message(
    description: impl Into<SharedString>,
    prompt: impl Into<SharedString>,
    cx: &mut App,
) {
    push(
        Kind::Error,
        "Message not sent".into(),
        description.into(),
        Some(prompt.into()),
        cx,
    );
}

pub(super) fn pending(title: &'static str, cx: &mut App) -> usize {
    push(Kind::Pending, title.into(), "".into(), None, cx)
}

pub(super) fn finish(id: usize, message: Option<&'static str>, cx: &mut App) {
    dismiss(id, cx);
    if let Some(message) = message {
        push(Kind::Success, message.into(), "".into(), None, cx);
    }
}

fn push(
    kind: Kind,
    title: SharedString,
    description: SharedString,
    failed_message: Option<SharedString>,
    cx: &mut App,
) -> usize {
    let queue = cx.default_global::<Toasts>();
    let id = queue.next_id;
    queue.next_id += 1;
    queue.notices.push(Notice {
        kind,
        id,
        title,
        description,
        failed_message,
        remaining: TIMEOUT,
        started: None,
        copied: false,
    });
    schedule(cx);
    id
}

pub(super) fn set_active(active: bool, cx: &mut App) {
    cx.default_global::<Toasts>().active = active;
    schedule(cx);
}

fn dismiss(id: usize, cx: &mut App) {
    cx.global_mut::<Toasts>()
        .notices
        .retain(|notice| notice.id != id);
    schedule(cx);
}

fn schedule(cx: &mut App) {
    let now = cx.background_executor().now();
    let queue = cx.global_mut::<Toasts>();
    queue.timer = None;
    let running = queue.active && !queue.hovered;
    let mut next = None;
    queue.notices.retain_mut(|notice| {
        if notice.failed_message.is_some() || notice.kind == Kind::Pending {
            return true;
        }
        if let Some(started) = notice.started.take() {
            notice.remaining = notice.remaining.saturating_sub(now.duration_since(started));
        }
        if notice.remaining.is_zero() {
            return false;
        }
        if running {
            notice.started = Some(now);
            next = Some(notice.remaining.min(next.unwrap_or(TIMEOUT)));
        }
        true
    });
    if queue.notices.is_empty() {
        queue.hovered = false;
    }
    if let Some(delay) = next {
        let timer = cx.background_executor().timer(delay);
        let task = cx.spawn(async move |cx| {
            timer.await;
            cx.update(schedule);
        });
        cx.global_mut::<Toasts>().timer = Some(task);
    }
}

impl Notice {
    fn render(&self, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        let id = self.id;
        let copy_error = self.failed_message.is_none() && !self.description.is_empty();
        let description = self.description.clone();
        let copy_message = self
            .failed_message
            .clone()
            .filter(|text| !text.trim().is_empty());
        theme::elevated(theme::Elevation::ModalSurface, theme)
            .id(("toast", id))
            .role(if self.kind == Kind::Error {
                Role::Alert
            } else {
                Role::Status
            })
            .aria_label(self.title.clone())
            .aria_description(self.description.clone())
            .relative()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .occlude()
            .px(theme.spacing(DynamicSpacing::Base12))
            .py(theme.spacing(DynamicSpacing::Base12))
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_key_down(move |event, _, cx| {
                if event.keystroke.key == "escape" {
                    dismiss(id, cx);
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(match self.kind {
                        Kind::Error => {
                            icon("circle-alert", IconSize::Medium.px(theme), theme.error())
                                .into_any_element()
                        }
                        Kind::Pending => crate::components::spinner(
                            ("work-progress", id),
                            IconSize::Medium.px(theme),
                            theme.text_accent,
                        ),
                        Kind::Success => icon("check", IconSize::Medium.px(theme), theme.success())
                            .into_any_element(),
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_size(LabelSize::Default.rems())
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.title.clone()),
                    )
                    .when(copy_error, |row| {
                        row.child(
                            icon_button(
                                ("copy-error", id),
                                if self.copied { "check" } else { "copy" },
                                theme,
                            )
                            .aria_label("Copy error")
                            .tooltip(tooltip("Copy error"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    description.to_string(),
                                ));
                                if let Some(notice) = cx
                                    .global_mut::<Toasts>()
                                    .notices
                                    .iter_mut()
                                    .find(|notice| notice.id == id)
                                {
                                    notice.copied = true;
                                }
                                cx.stop_propagation();
                            }),
                        )
                    }),
            )
            .when(!self.description.is_empty(), |row| {
                row.child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .line_height(crate::components::UI_LABEL_LINE_HEIGHT)
                        .text_color(theme.text_muted)
                        .when(self.description.chars().count() >= 180, |text| {
                            text.line_clamp(4)
                        })
                        .child(self.description.clone()),
                )
            })
            .when_some(copy_message, |row, message| {
                row.child(
                    div().flex().justify_end().child(
                        outline_button(("copy-message", id), theme)
                            .debug_selector(|| "copy-unsent-message".into())
                            .child("Copy message")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    message.to_string(),
                                ));
                                dismiss(id, cx);
                                cx.stop_propagation();
                            }),
                    ),
                )
            })
            .child({
                let dismiss_border = theme.control_border();
                let size = theme.spacing(DynamicSpacing::Base24);
                icon_button(("dismiss-toast", id), "x", theme)
                    .absolute()
                    .top(size * -0.25)
                    .right(size * -0.25)
                    .size(size)
                    .rounded(theme::sizes::RADIUS_MD)
                    .border_1()
                    .border_color(dismiss_border)
                    .bg(theme.control_fill())
                    .debug_selector(|| "dismiss-notification".into())
                    .aria_label("Dismiss notification")
                    .tooltip(tooltip("Dismiss notification"))
                    .on_click(move |_, _, cx| {
                        dismiss(id, cx);
                        cx.stop_propagation();
                    })
            })
    }
}

pub(super) fn viewport(window: &Window, theme: &Theme, cx: &App) -> Option<gpui::AnyElement> {
    let queue = cx.try_global::<Toasts>()?;
    let latest = queue.notices.last()?;
    let inset = DynamicSpacing::Base12.px(cx);
    let width = gpui::rems(28.)
        .to_pixels(window.rem_size())
        .min((window.viewport_size().width - inset * 2.).max(px(0.)));
    let stack = div()
        .id("toast-viewport")
        .role(Role::Region)
        .aria_label("Notifications")
        .absolute()
        .bottom(inset)
        .right(if latest.failed_message.is_some() {
            inset
        } else {
            (window.viewport_size().width - width) / 2.
        })
        .w(width)
        .flex()
        .flex_col()
        .gap(theme.spacing(DynamicSpacing::Base12))
        .on_hover(|hovered, _, cx| {
            cx.global_mut::<Toasts>().hovered = *hovered;
            schedule(cx);
        });
    let stack = if queue.hovered {
        stack.children(
            queue
                .notices
                .iter()
                .rev()
                .map(|notice| notice.render(theme)),
        )
    } else {
        let layers = queue.notices.len().min(3);
        stack
            .children((1..layers).rev().map(|index| {
                let inset = px(10. * index as f32);
                div()
                    .absolute()
                    .left(inset)
                    .right(inset)
                    .top(px(-12. * index as f32))
                    .bottom(px(12. * index as f32))
                    .rounded(theme::sizes::RADIUS_LG)
                    .border_1()
                    .border_color(theme.hairline())
                    .bg(theme.menu_surface())
            }))
            .child(latest.render(theme))
    };
    Some(
        deferred(crate::components::BrowserClearance::popover(
            crate::components::reveal(("notice", latest.id), stack, cx),
        ))
        .with_priority(12)
        .into_any_element(),
    )
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{automations, engine, settings::SettingsStore, workspace::Workspace};

    #[test]
    fn progress_stays_visible_until_its_own_operation_finishes() {
        let app = gpui::TestAppContext::single();
        app.update(|cx| {
            set_active(true, cx);
            let first = pending("Merging…", cx);
            let second = pending("Opening…", cx);
            finish(first, Some("Merged"), cx);
            let notices = &cx.global::<Toasts>().notices;
            assert_eq!(notices.len(), 2);
            assert!(notices[0].id == second && notices[0].started.is_none());
            assert!(notices[1].kind == Kind::Success && notices[1].started.is_some());
            finish(second, None, cx);
            assert_eq!(cx.global::<Toasts>().notices.len(), 1);
        });
    }

    #[test]
    fn unsent_drafts_remain_copyable_after_transient_notifications_expire() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(dir.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (_, cx) = app.add_window_view(Workspace::new);
        cx.update(|_, cx| {
            set_active(true, cx);
            error("Could not read file", "The file has moved", cx);
            unsent_message("Your new draft was kept.", "original message", cx);
        });
        cx.run_until_parked();
        let clock = cx.update(|_, cx| cx.background_executor().clone());
        clock.advance_clock(TIMEOUT + Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(cx.global::<Toasts>().notices.len(), 1));
        let copy = cx.debug_bounds("copy-unsent-message").unwrap();
        cx.simulate_click(copy.center(), gpui::Modifiers::default());
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("original message")
            );
            assert!(cx.global::<Toasts>().notices.is_empty());
            unsent_message("Your new draft was kept.", "", cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("copy-unsent-message").is_none());
        let dismiss = cx.debug_bounds("dismiss-notification").unwrap();
        cx.simulate_click(dismiss.center(), gpui::Modifiers::default());
        cx.update(|_, cx| assert!(cx.global::<Toasts>().notices.is_empty()));
    }
}
