use super::work_log::WorkLogRow;
use super::*;
use crate::components::TruncateText;
use crate::components::{focus_ring, ProviderInstanceIcon};
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use micro_types::{
    AgentEvent, ChildAgentActivity, ChildAgentStatus, ContentBlock, Message, StreamEvent,
};

fn alternate_open(modifiers: gpui::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

fn preview_text(text: &str) -> String {
    let mut chars = text.chars();
    let mut preview: String = chars.by_ref().take(400).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview.trim().to_owned()
}

fn live_progress(snapshot: &micro_runtime::runtime::ChildLiveSnapshot) -> Option<String> {
    let mut finished = std::collections::HashSet::new();
    for event in snapshot.events.iter().rev() {
        match event {
            AgentEvent::ToolEnd { id, .. } | AgentEvent::NestedToolEnd { id, .. } => {
                finished.insert(id.as_str());
            }
            AgentEvent::ToolStart { id, name, .. }
            | AgentEvent::NestedToolStart { id, name, .. }
                if !finished.contains(id.as_str()) =>
            {
                return Some(format!("Using {}", preview_text(name)));
            }
            AgentEvent::MessageDelta {
                event: StreamEvent::TextEnd { text, .. },
            } => {
                let text = preview_text(text);
                if !text.is_empty() {
                    return Some(text);
                }
            }
            _ => {}
        }
    }
    snapshot
        .messages
        .iter()
        .rev()
        .find_map(|message| match message {
            Message::Assistant(message) => {
                message.content.iter().rev().find_map(|block| match block {
                    ContentBlock::Text { text } => {
                        let text = preview_text(text);
                        (!text.is_empty()).then_some(text)
                    }
                    _ => None,
                })
            }
            _ => None,
        })
}

fn agent_avatar(avatar: AnyElement, dot: Option<Hsla>, theme: &Theme) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .size(ButtonSize::Compact.rems())
        .flex()
        .items_center()
        .justify_center()
        .child(avatar)
        .when_some(dot, |avatar, dot| {
            avatar.child(
                crate::components::Indicator::new(dot)
                    .render()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .border_1()
                    .border_color(theme.editor_background),
            )
        })
}

fn provider_avatar(child: Option<&ChildAgentActivity>, theme: &Theme) -> AnyElement {
    if let Some(child) = child.filter(|child| !child.provider.is_empty()) {
        ProviderInstanceIcon::provider(&child.provider, &child.provider)
            .render(IconSize::Small.px(theme), theme)
    } else {
        icon("bot", IconSize::Small.px(theme), theme.text_muted).into_any_element()
    }
}

fn agent_label(title: String, detail: &str, failed: bool, theme: &Theme) -> gpui::Div {
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base06))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate_text()
                .text_size(LabelSize::ToolCall.rems())
                .line_height(ButtonSize::Default.rems())
                .text_color(theme.text)
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .text_size(LabelSize::Small.rems())
                .line_height(LabelSize::Large.rems())
                .text_color(if failed {
                    theme.error()
                } else {
                    theme.text_muted
                })
                .child(detail.to_owned()),
        )
}

pub(super) fn queued_agent(call_id: &str, task: &str, theme: &Theme) -> AnyElement {
    let title = task
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Subagent");
    let row_id = SharedString::from(format!("queued-child-{call_id}"));
    div()
        .id(row_id.clone())
        .group("subagent-link")
        .debug_selector(move || row_id.to_string())
        .role(gpui::Role::Status)
        .aria_label(format!("Queued: {title}"))
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .rounded(theme::sizes::RADIUS_MD)
        .px(theme.spacing(DynamicSpacing::Base04))
        .py(theme.spacing(DynamicSpacing::Base02))
        .tooltip(tooltip(format!("Queued\n\nPrompt\n{}", preview_text(task))))
        .child(agent_avatar(
            icon("bot", IconSize::Small.px(theme), theme.text_muted).into_any_element(),
            Some(theme.text_muted),
            theme,
        ))
        .child(agent_label(title.to_owned(), "Queued", false, theme))
        .into_any_element()
}

impl ThreadView {
    pub(super) fn render_subagent_group(
        &mut self,
        range: Range<usize>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = range.start;
        let visibility = self.thread.read(cx).transcript_visibility(cx);
        let calls: Vec<_> = self.thread.read(cx).transcript.entries[range]
            .iter()
            .filter_map(super::rows::subagent_call)
            .filter(|call| super::rows::tool_visible(call, visibility))
            .cloned()
            .collect();
        let open = (visibility == ToolCallVisibility::Verbose) != self.open_groups.contains(&key);
        let id = format!("subagent-group-{key}");
        let title = format!("{} subagents", calls.len());
        let summary = SubagentGroupSummary::from_calls(&calls);
        let elapsed = summary.elapsed();
        let active = summary.active();
        let color = if active {
            theme.text_accent
        } else if summary.failed > 0 {
            theme.error()
        } else {
            theme.text_muted
        };
        let summary = summary.label();
        let label = div()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(div().flex_none().child(title.clone()))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate_text()
                    .text_color(color)
                    .child(summary.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(LabelSize::Small.rems())
                    .children(elapsed),
            );
        let header = WorkLogRow::render(
            id,
            icon("bot", IconSize::Small.px(theme), theme.text_muted),
            label,
            title,
            Some(open),
            theme,
        )
        .aria_description(summary)
        .on_click(cx.listener(move |view, _, _, cx| {
            if !view.open_groups.remove(&key) {
                view.open_groups.insert(key);
            }
            view.relayout(cx);
        }));
        let mut group = div().w_full().min_w_0().child(header);
        if open {
            let mut panel = WorkLogRow::detail(theme);
            for call in &calls {
                panel = panel.child(self.render_step(call, theme, cx));
            }
            group = group.child(panel);
        }
        group.into_any_element()
    }

    pub(super) fn subagent_link(
        &self,
        call: &ToolCall,
        child: &ChildAgentActivity,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (status, dot) = match child.status {
            ChildAgentStatus::Running => ("Running", theme.text_accent),
            ChildAgentStatus::Completed => ("Completed", theme.success()),
            ChildAgentStatus::Failed => ("Failed", theme.error()),
            ChildAgentStatus::Interrupted => ("Stopped", theme.text_muted),
        };
        let progress = (child.status == ChildAgentStatus::Running)
            .then(|| micro_runtime::runtime::watch_child(&child.session_id))
            .flatten()
            .and_then(|watch| live_progress(&watch.borrow()));
        let title = child
            .task
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("Subagent")
            .to_owned();
        let elapsed = child
            .finished_at
            .or_else(|| (child.status == ChildAgentStatus::Running).then(micro_types::now_ms))
            .map(|end| format_duration(end.saturating_sub(child.started_at).max(0) as u64 / 1000));
        let avatar = provider_avatar(Some(child), theme);
        let ring = theme.text_accent;
        let hover = theme.control_hover();
        let active = theme.control_active();
        let session_id = child.session_id.clone();
        let alternate_id = session_id.clone();
        let keyboard_id = session_id.clone();
        let menu_id = session_id.clone();
        let model = crate::engine::known_model_name(&child.provider, &child.model)
            .unwrap_or_else(|| child.model.clone());
        let mut preview = format!("{status} · {model}");
        if let Some(duration) = &elapsed {
            preview.push_str(" · ");
            preview.push_str(duration);
        }
        preview.push_str("\n\nPrompt\n");
        preview.push_str(&preview_text(&child.task));
        if let Some(progress) = &progress {
            preview.push_str("\n\nProgress\n");
            preview.push_str(progress);
        } else if let Some(error) = child
            .error
            .as_deref()
            .filter(|error| !error.trim().is_empty())
        {
            preview.push_str("\n\nError\n");
            preview.push_str(&preview_text(error));
        } else if !call.output.trim().is_empty() {
            preview.push_str("\n\nResult\n");
            preview.push_str(&preview_text(&call.output));
        }
        let row_id = SharedString::from(format!("child-session-{}", child.tool_call_id));
        div()
            .id(row_id.clone())
            .group("subagent-link")
            .debug_selector(move || row_id.to_string())
            .role(gpui::Role::Button)
            .tab_index(0)
            .aria_label(format!("Open {title}"))
            .aria_description(status)
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .rounded(theme::sizes::RADIUS_MD)
            .px(theme.spacing(DynamicSpacing::Base04))
            .py(theme.spacing(DynamicSpacing::Base02))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
            .focus_visible(move |style| style.shadow(focus_ring(ring.opacity(0.7), 2.)))
            .tooltip(tooltip(preview))
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                cx.emit(ThreadViewEvent::OpenChildSession {
                    session_id: session_id.clone(),
                    alternate: alternate_open(event.modifiers()),
                });
            }))
            .on_key_down(
                cx.listener(move |_, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "enter" && alternate_open(event.keystroke.modifiers) {
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held {
                            cx.emit(ThreadViewEvent::OpenChildSession {
                                session_id: keyboard_id.clone(),
                                alternate: true,
                            });
                        }
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(ThreadViewEvent::ChildSessionMenu {
                        session_id: menu_id.clone(),
                        position: event.position,
                    });
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(ThreadViewEvent::OpenChildSession {
                        session_id: alternate_id.clone(),
                        alternate: true,
                    });
                }),
            )
            .child(agent_avatar(avatar, Some(dot), theme))
            .child(agent_label(
                title,
                status,
                child.status == ChildAgentStatus::Failed,
                theme,
            ))
            .when_some(elapsed, |row, duration| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(duration),
                )
            })
            .child(
                icon(
                    "chevron-right",
                    IconSize::Small.px(theme),
                    theme.text_muted.opacity(0.6),
                )
                .invisible()
                .group_hover("subagent-link", |s| s.visible()),
            )
            .into_any_element()
    }
}

#[derive(Default)]
struct SubagentGroupSummary {
    running: usize,
    queued: usize,
    completed: usize,
    failed: usize,
    stopped: usize,
    started_at: Option<i64>,
    finished_at: Option<i64>,
    incomplete_timing: bool,
}

impl SubagentGroupSummary {
    fn from_calls(calls: &[ToolCall]) -> Self {
        let mut summary = Self::default();
        for call in calls {
            let Some(child) = &call.child else {
                match call.status {
                    ToolStatus::Running => summary.queued += 1,
                    ToolStatus::Done => summary.completed += 1,
                    ToolStatus::Failed | ToolStatus::Declined => summary.failed += 1,
                    ToolStatus::Stopped => summary.stopped += 1,
                }
                continue;
            };
            match child.status {
                ChildAgentStatus::Running => summary.running += 1,
                ChildAgentStatus::Completed => summary.completed += 1,
                ChildAgentStatus::Failed => summary.failed += 1,
                ChildAgentStatus::Interrupted => summary.stopped += 1,
            }
            summary.started_at = Some(
                summary
                    .started_at
                    .map_or(child.started_at, |first| first.min(child.started_at)),
            );
            if let Some(end) = child.finished_at {
                summary.finished_at = summary.finished_at.max(Some(end));
            } else {
                summary.incomplete_timing = true;
            }
        }
        summary
    }

    fn active(&self) -> bool {
        self.running > 0 || self.queued > 0
    }

    fn elapsed(&self) -> Option<String> {
        let begin = self.started_at?;
        let end = if self.active() {
            micro_types::now_ms()
        } else if self.incomplete_timing {
            return None;
        } else {
            self.finished_at?
        };
        Some(format_duration(
            end.saturating_sub(begin).max(0) as u64 / 1000,
        ))
    }

    fn label(&self) -> String {
        [
            (self.running, "running"),
            (self.queued, "queued"),
            (self.completed, "completed"),
            (self.failed, "failed"),
            (self.stopped, "stopped"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, status)| format!("{count} {status}"))
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    #[test]
    fn live_progress_uses_only_visible_text_or_active_tool_names() {
        let mut snapshot = micro_runtime::runtime::ChildLiveSnapshot::default();
        snapshot.events.push(AgentEvent::MessageDelta {
            event: StreamEvent::ThinkingEnd {
                index: 0,
                thinking: "private thought".into(),
            },
        });
        assert_eq!(live_progress(&snapshot), None);
        snapshot.events.push(AgentEvent::MessageDelta {
            event: StreamEvent::TextEnd {
                index: 1,
                text: "Reviewing the build".into(),
            },
        });
        snapshot.events.push(AgentEvent::ToolStart {
            id: "1".into(),
            name: "read".into(),
            arguments: serde_json::json!({"secret": "hidden"}),
        });
        assert_eq!(live_progress(&snapshot).as_deref(), Some("Using read"));
        snapshot.events.push(AgentEvent::ToolEnd {
            id: "1".into(),
            name: "read".into(),
            output: "hidden result".into(),
            is_error: false,
        });
        assert_eq!(
            live_progress(&snapshot).as_deref(),
            Some("Reviewing the build")
        );
        assert_eq!(preview_text(&"x".repeat(500)).chars().count(), 401);
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::store::ThreadState;
    use std::cell::RefCell;

    #[test]
    fn child_link_uses_the_recorded_session_and_keeps_a_running_child_visible_under_the_fold() {
        child_link_uses_recorded_session(ToolCallVisibility::HideSuccessful);
    }

    #[test]
    fn child_link_uses_the_recorded_session_in_the_default_transcript() {
        child_link_uses_recorded_session(ToolCallVisibility::ShowAll);
    }

    fn child_link_uses_recorded_session(visibility: ToolCallVisibility) {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| settings.tool_call_visibility = visibility);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Delegate", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                let child = ChildAgentActivity {
                    session_id: "actual-child-session".into(),
                    parent_session_id: "parent-session".into(),
                    tool_call_id: "actual-tool-call".into(),
                    task: "Review the build".into(),
                    model: "model".into(),
                    provider: "anthropic".into(),
                    thinking: None,
                    started_at: micro_types::now_ms(),
                    finished_at: None,
                    status: ChildAgentStatus::Running,
                    error: None,
                };
                thread.transcript.entries = vec![
                    Entry::Tool(ToolCall {
                        id: "ordinary".into(),
                        name: "subagent".into(),
                        arguments: serde_json::json!({}),
                        output: "ordinary tool output".into(),
                        status: ToolStatus::Done,
                        nested: Vec::new(),
                        child: None,
                    }),
                    Entry::Tool(ToolCall {
                        id: child.tool_call_id.clone(),
                        name: "subagent".into(),
                        arguments: serde_json::json!({}),
                        output: String::new(),
                        status: ToolStatus::Running,
                        nested: Vec::new(),
                        child: Some(child),
                    }),
                    Entry::Tool(ToolCall {
                        id: "waiting-review".into(),
                        name: "subagent".into(),
                        arguments: serde_json::json!({"task": "Review the CLI"}),
                        output: String::new(),
                        status: ToolStatus::Running,
                        nested: Vec::new(),
                        child: None,
                    }),
                    Entry::Assistant {
                        blocks: vec![Block::Text("I delegated the review.".into())],
                        streaming: Default::default(),
                    },
                    Entry::Worked { seconds: 2 },
                ];
                cx.emit(ThreadEvent::Updated);
            });
            view
        });
        let opened = Rc::new(RefCell::new(Vec::new()));
        let menu = Rc::new(RefCell::new(None));
        let _subscription = cx.update(|_, cx| {
            let opened = opened.clone();
            let menu = menu.clone();
            cx.subscribe(&view, move |_, event, _| match event {
                ThreadViewEvent::OpenChildSession {
                    session_id,
                    alternate,
                } => {
                    opened.borrow_mut().push((session_id.clone(), *alternate));
                }
                ThreadViewEvent::ChildSessionMenu {
                    session_id,
                    position,
                } => {
                    *menu.borrow_mut() = Some((session_id.clone(), *position));
                }
                _ => {}
            })
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("turn-work-3").is_some(),
            visibility == ToolCallVisibility::HideSuccessful
        );
        let group = cx.debug_bounds("subagent-group-1").unwrap();
        assert!(cx.debug_bounds("child-session-actual-tool-call").is_none());
        assert!(cx.debug_bounds("queued-child-waiting-review").is_none());
        cx.update(|_, cx| {
            let thread = view.read(cx).thread.read(cx);
            let calls = thread.transcript.entries[1..3]
                .iter()
                .filter_map(super::super::rows::subagent_call)
                .cloned()
                .collect::<Vec<_>>();
            let summary = SubagentGroupSummary::from_calls(&calls);
            assert_eq!(summary.label(), "1 running · 1 queued");
        });
        cx.simulate_click(group.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let child = cx.debug_bounds("child-session-actual-tool-call").unwrap();
        assert!(cx.debug_bounds("child-session-ordinary").is_none());
        let queued = cx.debug_bounds("queued-child-waiting-review").unwrap();
        assert_eq!(queued.left(), child.left());
        assert_eq!(queued.right(), child.right());
        assert_eq!(
            cx.debug_bounds("subagent-group-1-label")
                .unwrap()
                .left()
                .floor(),
            (child.left() - px(1.)).floor()
        );
        cx.simulate_click(queued.center(), gpui::Modifiers::default());
        assert!(opened.borrow().is_empty());
        cx.simulate_click(child.center(), gpui::Modifiers::default());
        let modifier = gpui::Modifiers {
            platform: cfg!(target_os = "macos"),
            control: !cfg!(target_os = "macos"),
            ..Default::default()
        };
        cx.simulate_click(child.center(), modifier);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        });
        cx.simulate_mouse_down(
            child.center(),
            MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        cx.simulate_mouse_up(
            child.center(),
            MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        cx.simulate_mouse_down(
            child.center(),
            MouseButton::Right,
            gpui::Modifiers::default(),
        );
        cx.simulate_mouse_up(
            child.center(),
            MouseButton::Right,
            gpui::Modifiers::default(),
        );
        assert_eq!(
            menu.borrow().as_ref(),
            Some(&("actual-child-session".to_owned(), child.center()))
        );
        assert_eq!(
            &*opened.borrow(),
            &[
                ("actual-child-session".into(), false),
                ("actual-child-session".into(), true),
                ("actual-child-session".into(), true),
                ("actual-child-session".into(), true)
            ]
        );
        cx.update(|_, cx| {
            let thread = view.read(cx).thread.clone();
            thread.update(cx, |thread, cx| {
                let mut activity = (*thread.transcript.delegated_agents()[0]).clone();
                activity.tool_call_id = "waiting-review".into();
                activity.session_id = "cli-session".into();
                activity.task = "Review the CLI".into();
                thread.transcript.apply(AgentEvent::ChildAgent { activity });
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("queued-child-waiting-review").is_none());
        assert!(cx.debug_bounds("child-session-waiting-review").is_some());
        cx.update(|_, cx| {
            let thread = view.read(cx).thread.read(cx);
            let calls = thread.transcript.entries[1..3]
                .iter()
                .filter_map(super::super::rows::subagent_call)
                .cloned()
                .collect::<Vec<_>>();
            let summary = SubagentGroupSummary::from_calls(&calls);
            assert_eq!(summary.label(), "2 running");
        });
        cx.simulate_click(group.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("child-session-waiting-review").is_none());
    }
}
