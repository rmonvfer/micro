use super::{
    controls::{DetailRow, DetailsSection},
    Action, ThreadDetails,
};
use crate::components::{icon, tooltip};
use crate::theme::{self, Theme};
use gpui::{div, prelude::*, px, AnyElement, Context};
use micro_types::{ChildAgentActivity, ChildAgentStatus};

impl ThreadDetails {
    pub(super) fn lineage_section(
        &self,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<DetailsSection> {
        let thread = self.thread.read(cx);
        let mut rows = Vec::new();
        if let Some(id) = &thread.state.delegated_by {
            rows.push(
                DetailRow::new(
                    "lineage-parent",
                    "corner-left-up",
                    self.parent_title.as_deref().unwrap_or("Parent agent"),
                    Action::Parent(id.clone()),
                )
                .hint("Open parent agent in this chat")
                .render(theme, cx),
            );
        }
        rows.extend(
            self.related
                .iter()
                .filter(|other| *other != &self.thread)
                .map(|other| {
                    let state = &other.read(cx).state;
                    DetailRow::new(
                        format!("thread-relative-{}", state.key),
                        "git-fork",
                        state.title.clone(),
                        Action::Related(other.clone()),
                    )
                    .trailing(
                        state
                            .attempt
                            .as_ref()
                            .map(|a| format!("Attempt {}", a.letter))
                            .unwrap_or_default(),
                    )
                    .render(theme, cx)
                }),
        );
        let (active, previous): (Vec<_>, Vec<_>) = thread
            .transcript
            .delegated_agents()
            .into_iter()
            .partition(|child| child.status == ChildAgentStatus::Running);
        let running_count = active.len();
        rows.extend(active.into_iter().map(|child| child_row(child, theme, cx)));
        let title = if running_count > 0 {
            Some(format!("Lineage · {running_count} running"))
        } else if rows.is_empty() {
            None
        } else {
            Some("Lineage".into())
        };
        if !previous.is_empty() {
            let failures = previous
                .iter()
                .filter(|child| child.status == ChildAgentStatus::Failed)
                .count();
            let trailing = if failures > 0 {
                format!("{failures} failed")
            } else if !self.previous_agents_expanded {
                previous.len().to_string()
            } else {
                String::new()
            };
            rows.push(
                DetailRow::new(
                    "lineage-previous-agents",
                    "bot",
                    "Previous agents",
                    Action::TogglePreviousAgents,
                )
                .trailing(trailing)
                .render(theme, cx),
            );
            if self.previous_agents_expanded {
                rows.extend(
                    previous
                        .into_iter()
                        .rev()
                        .map(|child| child_row(child, theme, cx)),
                );
            }
        }
        (!rows.is_empty()).then(|| DetailsSection::new(title.as_deref(), rows))
    }
}

fn child_row(child: &ChildAgentActivity, theme: &Theme, cx: &Context<ThreadDetails>) -> AnyElement {
    let status = match child.status {
        ChildAgentStatus::Running => "Working",
        ChildAgentStatus::Completed => "Completed",
        ChildAgentStatus::Failed => "Failed",
        ChildAgentStatus::Interrupted => "Interrupted",
    };
    let row = DetailRow::new(
        format!("lineage-child-{}", child.session_id),
        "bot",
        child.task.lines().next().unwrap_or("Subagent"),
        Action::Child(child.session_id.clone(), false),
    )
    .trailing(status)
    .hint("Open subagent")
    .render(theme, cx);
    if child.status != ChildAgentStatus::Running
        || micro_runtime::runtime::watch_child(&child.session_id).is_none()
    {
        return row;
    }
    let id = child.session_id.clone();
    let hover = theme.error_surface();
    let error_border = theme.error_foreground().opacity(0.35);
    let group: gpui::SharedString = format!("lineage-run-{id}").into();
    div()
        .relative()
        .group(group.clone())
        .child(row)
        .child(
            div()
                .id(gpui::SharedString::from(format!("stop-child-{id}")))
                .role(gpui::Role::Button)
                .aria_label(format!("Stop subagent {}", child.task))
                .tab_index(0)
                .absolute()
                .right(px(4.))
                .top(px(4.))
                .size(px(24.))
                .rounded(theme::RADIUS_MD)
                .border_1()
                .border_color(theme.control_border())
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.control_fill())
                .opacity(0.)
                .group_hover(group, |style| style.opacity(1.))
                .focus_visible(|style| style.opacity(1.))
                .hover(move |style| style.bg(hover).border_color(error_border).opacity(1.))
                .cursor_pointer()
                .tooltip(tooltip("Stop subagent"))
                .child(icon("square", px(12.), theme.error_foreground()))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    if !micro_runtime::runtime::stop_child(&id) {
                        crate::toast::error(
                            "Could not stop subagent",
                            "The subagent is no longer running.",
                            cx,
                        );
                    }
                })),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        automations,
        settings::SettingsStore,
        store::ThreadState,
        thread::Thread,
        thread_details::WorkspaceAction,
        transcript::{Entry, ToolCall, ToolStatus},
    };
    use gpui::{Modifiers, TestAppContext};
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn details_shows_running_children_and_discloses_previous_agents() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
        });
        let (details, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let mut state = ThreadState::new("Parent", None);
                state.chat = true;
                let mut thread = Thread::new(directory.path().to_owned(), state);
                for (id, status, tool_status) in [
                    ("active", ChildAgentStatus::Running, ToolStatus::Running),
                    ("finished", ChildAgentStatus::Completed, ToolStatus::Done),
                ] {
                    thread.transcript.entries.push(Entry::Tool(ToolCall {
                        id: id.into(),
                        name: "subagent".into(),
                        arguments: serde_json::Value::Null,
                        output: String::new(),
                        status: tool_status,
                        nested: Vec::new(),
                        child: Some(ChildAgentActivity {
                            session_id: id.into(),
                            parent_session_id: "parent".into(),
                            tool_call_id: id.into(),
                            task: id.into(),
                            model: "model".into(),
                            provider: "test".into(),
                            thinking: None,
                            started_at: 1000,
                            finished_at: (status == ChildAgentStatus::Completed).then_some(2000),
                            status,
                            error: None,
                        }),
                    }));
                }
                thread
            });
            ThreadDetails::new(thread, window, cx)
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&details, move |_, event, _| {
                if let WorkspaceAction::Child(id, alternate) = event {
                    events.borrow_mut().push((id.clone(), *alternate));
                }
            })
            .detach();
        });
        cx.run_until_parked();
        let active = cx.debug_bounds("lineage-child-active").unwrap();
        assert!(cx.debug_bounds("lineage-child-finished").is_none());
        cx.simulate_click(active.center(), Modifiers::default());
        let previous = cx.debug_bounds("lineage-previous-agents").unwrap();
        cx.simulate_click(previous.center(), Modifiers::default());
        let finished = cx.debug_bounds("lineage-child-finished").unwrap();
        cx.simulate_click(
            finished.center(),
            Modifiers {
                platform: cfg!(target_os = "macos"),
                control: !cfg!(target_os = "macos"),
                ..Default::default()
            },
        );
        assert_eq!(
            *events.borrow(),
            vec![("active".into(), false), ("finished".into(), true)]
        );
    }
}
