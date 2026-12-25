use gpui::{Div, Stateful};

use crate::{
    components::{ButtonStyle, IconButton},
    theme::{ButtonSize, IconSize},
};

use super::*;

impl Thread {
    pub(crate) fn transcript_visibility(&self, cx: &App) -> ToolCallVisibility {
        self.state
            .transcript_mode
            .unwrap_or_else(|| SettingsStore::get(cx).tool_call_visibility)
    }

    pub(super) fn expand_tool_activity(&self, cx: &App) -> bool {
        match self.transcript_visibility(cx) {
            ToolCallVisibility::Verbose => true,
            ToolCallVisibility::Auto | ToolCallVisibility::Zen => false,
            _ => SettingsStore::get(cx).expand_tools,
        }
    }

    pub(super) fn expand_reasoning(&self, cx: &App) -> bool {
        match self.transcript_visibility(cx) {
            ToolCallVisibility::Verbose => true,
            ToolCallVisibility::Auto | ToolCallVisibility::Zen => false,
            _ => SettingsStore::get(cx).expand_thinking,
        }
    }
}

impl ThreadView {
    pub(super) fn full_transcript(&self, cx: &App) -> bool {
        matches!(
            self.thread.read(cx).transcript_visibility(cx),
            ToolCallVisibility::ShowAll | ToolCallVisibility::Verbose
        )
    }

    pub(crate) fn set_transcript_mode(&mut self, mode: ToolCallVisibility, cx: &mut Context<Self>) {
        if self.thread.read(cx).transcript_visibility(cx) == mode {
            return;
        }
        self.thread.update(cx, |thread, cx| {
            thread.state.transcript_mode =
                (mode != SettingsStore::get(cx).tool_call_visibility).then_some(mode);
            cx.emit(ThreadEvent::StateChanged);
        });
        self.toggled_work.clear();
        self.open_groups.clear();
        self.open_steps.clear();
        self.open_thinking.clear();
        self.unclipped_groups.clear();
        self.sync_list(cx);
        self.relayout(cx);
    }

    pub(super) fn tool_details_open(&self, id: &str, cx: &App) -> bool {
        self.thread.read(cx).expand_tool_activity(cx) != self.open_steps.contains(id)
    }

    pub(super) fn toggle_tool_details(&mut self, id: &str, cx: &mut Context<Self>) {
        let toggled = &mut self.open_steps;
        if !toggled.remove(id) {
            toggled.insert(id.to_owned());
        }
        self.relayout(cx);
    }
}

pub(crate) fn transcript_selector<F>(
    current: ToolCallVisibility,
    theme: &Theme,
    handler: impl Fn(ToolCallVisibility) -> F,
) -> Stateful<Div>
where
    F: Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
{
    let choices = [
        (
            ToolCallVisibility::Verbose,
            "transcript-verbose",
            "list-tree",
            "Verbose",
            "Show all calls, outputs and thoughts",
        ),
        (
            ToolCallVisibility::Auto,
            "transcript-auto",
            "layers",
            "Auto",
            "Show live steps and fold finished work",
        ),
        (
            ToolCallVisibility::Zen,
            "transcript-zen",
            "message-square-text",
            "Zen",
            "Show prompts and final answers",
        ),
    ];
    div()
        .id("transcript-mode")
        .flex_none()
        .flex()
        .items_center()
        .rounded(theme::sizes::RADIUS_MD)
        .bg(theme.element_background)
        .aria_label("Transcript mode")
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(
            choices
                .into_iter()
                .map(|(mode, id, icon, name, description)| {
                    let selected = current == mode;
                    IconButton::new(id, icon)
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::Small)
                        .style(if selected {
                            ButtonStyle::Tinted(theme.text_accent)
                        } else {
                            ButtonStyle::Subtle
                        })
                        .toggled(selected)
                        .on_click(handler(mode))
                        .render(theme)
                        .debug_selector(move || id.into())
                        .aria_label(name)
                        .tooltip(tooltip(format!("{name} · {description}")))
                }),
        )
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use gpui::AppContext as _;
    use micro_types::AgentEvent;
    use serde_json::json;

    use crate::{engine::TimelineMarker, store::ThreadState, thread::ThreadStatus};

    use super::*;

    #[test]
    fn grouped_transcript_discloses_tool_groups_and_calls_independently() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| {
                settings.tool_call_visibility = ToolCallVisibility::ShowAll;
            });
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let mut state = ThreadState::new("Projectless chat", None);
                state.chat = true;
                let mut thread = Thread::new(directory.path().into(), state);
                thread.status = ThreadStatus::Idle;
                let tool = |id: &str| {
                    Entry::Tool(ToolCall {
                        id: id.into(),
                        name: "bash".into(),
                        arguments: json!({"command": "pwd"}),
                        output: "Recorded tool output".into(),
                        status: ToolStatus::Done,
                        nested: Vec::new(),
                        child: None,
                    })
                };
                thread.transcript.entries = vec![
                    tool("one"),
                    tool("two"),
                    Entry::Assistant {
                        blocks: vec![Block::Thinking("Recorded reasoning".into())],
                        streaming: Default::default(),
                    },
                    tool("three"),
                    tool("four"),
                    Entry::Assistant {
                        blocks: vec![Block::Text("Done".into())],
                        streaming: Default::default(),
                    },
                    Entry::Worked { seconds: 1 },
                ];
                thread
            });
            let mut view = ThreadView::new(thread, window, cx);
            view.set_canvas_width(px(640.), true, cx);
            view
        });
        cx.simulate_resize(gpui::size(px(960.), px(900.)));
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, cx| view.full_transcript(cx)));
        assert!(cx.debug_bounds("thinking-2000").is_some());
        assert!(cx.debug_bounds("tool-group-3").is_some());
        assert!(cx.debug_bounds("step-one").is_none());
        assert!(cx.debug_bounds("step-three").is_none());

        let group = cx.debug_bounds("tool-group-0").unwrap();
        cx.simulate_click(group.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("step-three").is_none());
        assert!(cx.debug_bounds("tool-output-one").is_none());
        let step = cx.debug_bounds("step-one").unwrap();
        cx.simulate_click(step.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("tool-output-one").is_some());
        assert!(cx.debug_bounds("step-two").is_some());
        assert!(cx.debug_bounds("tool-output-two").is_none());
    }

    #[test]
    fn projectless_chat_switches_modes_and_auto_folds_an_interrupted_run() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let mut state = ThreadState::new("Projectless chat", None);
                state.chat = true;
                let mut thread = Thread::new(directory.path().into(), state);
                thread.status = ThreadStatus::Idle;
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: "Check the output".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                });
                for event in [
                    AgentEvent::ToolStart {
                        id: "parent".into(),
                        name: "code".into(),
                        arguments: json!({"code": "read the file"}),
                    },
                    AgentEvent::NestedToolStart {
                        parent_id: "parent".into(),
                        id: "nested".into(),
                        name: "read".into(),
                        arguments: json!({"path": "notes.txt"}),
                    },
                    AgentEvent::NestedToolEnd {
                        parent_id: "parent".into(),
                        id: "nested".into(),
                        name: "read".into(),
                        output: "Inner result".into(),
                        is_error: false,
                    },
                    AgentEvent::ToolEnd {
                        id: "parent".into(),
                        name: "code".into(),
                        output: "Outer result".into(),
                        is_error: false,
                    },
                ] {
                    thread.transcript.apply(event);
                }
                thread.transcript.entries.push(Entry::Assistant {
                    blocks: vec![
                        Block::Thinking("Recorded rationale".into()),
                        Block::Text("The final reply".into()),
                    ],
                    streaming: Default::default(),
                });
                thread.transcript.entries.push(Entry::Worked { seconds: 1 });
                thread
            });
            let mut view = ThreadView::new(thread, window, cx);
            view.set_canvas_width(px(640.), true, cx);
            view
        });
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, cx| {
            view.thread.read(cx).transcript_visibility(cx) == ToolCallVisibility::Auto
        }));
        assert!(cx.debug_bounds("step-parent").is_none());
        let toggle = cx
            .debug_bounds("transcript-verbose")
            .expect("transcript switch");
        cx.simulate_click(toggle.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("step-parent").is_some());
        assert!(cx.debug_bounds("tool-output-parent").is_some());
        assert!(cx.debug_bounds("step-nested").is_some());
        assert!(cx.debug_bounds("tool-output-nested").is_some());
        assert!(cx.debug_bounds("reasoning-detail-2000").is_some());

        cx.simulate_click(toggle.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("tool-output-nested").is_some());

        assert!(view.read_with(cx, |view, cx| {
            let state = &view.thread.read(cx).state;
            serde_json::from_str::<ThreadState>(&serde_json::to_string(state).unwrap())
                .unwrap()
                .transcript_mode
                == Some(ToolCallVisibility::Verbose)
        }));
        let auto = cx.debug_bounds("transcript-auto").unwrap();
        cx.simulate_click(auto.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("step-parent").is_none());
        let thread = view.read_with(cx, |view, _| view.thread.clone());
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.transcript.entries.pop();
                thread.status = ThreadStatus::Running;
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("turn-working").is_some());
        assert!(cx.debug_bounds("step-parent").is_some());
        assert!(cx.debug_bounds("tool-output-parent").is_none());
        assert!(cx.debug_bounds("reasoning-detail-2000").is_none());
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.status = ThreadStatus::Idle;
                thread.transcript.interrupted(None);
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("step-parent").is_none());
        assert!(cx.debug_bounds("assistant-message-text-2-1").is_some());
        let fold = cx.debug_bounds("turn-work-3").unwrap();
        cx.simulate_click(fold.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("step-parent").is_some());
        assert!(cx.debug_bounds("tool-output-parent").is_none());
        assert!(cx.debug_bounds("reasoning-detail-2000").is_none());
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.transcript.entries.pop();
                thread
                    .transcript
                    .apply_marker(&TimelineMarker::Interrupted { seconds: 1 });
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        let fold = cx.debug_bounds("turn-work-3").unwrap();
        cx.simulate_click(fold.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("step-parent").is_none());
        assert!(cx.debug_bounds("assistant-message-text-2-1").is_some());
        let toggle = cx.debug_bounds("transcript-zen").unwrap();
        cx.simulate_click(toggle.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("step-parent").is_none());
        assert!(view.read_with(cx, |view, cx| {
            view.thread.read(cx).transcript_visibility(cx) == ToolCallVisibility::Zen
                && SettingsStore::get(cx).tool_call_visibility == ToolCallVisibility::Auto
        }));
    }
}
