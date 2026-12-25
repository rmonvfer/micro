use crate::components::TruncateText;
use crate::theme::{DynamicSpacing, IconSize};
use gpui::{HighlightStyle, StrikethroughStyle, StyledText};
use micro_runtime::tasks::TaskStatus;

use super::{work_log::WorkLogRow, *};
use crate::task_list::TaskUpdate;

impl ThreadView {
    pub(super) fn render_task_update(
        &mut self,
        call: &ToolCall,
        update: TaskUpdate<'_>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = update.list();
        let label = update.summary(list.as_ref());
        let full = self.full_transcript(cx);
        let open = self.tool_details_open(&call.id, cx);
        let id = call.id.clone();
        let running = call.status == ToolStatus::Running;
        let error = match call.status {
            ToolStatus::Failed | ToolStatus::Stopped | ToolStatus::Declined => {
                let output = call.output.trim();
                (!output.is_empty()).then_some(output)
            }
            ToolStatus::Running | ToolStatus::Done => None,
        };
        let disclosure = (full || list.is_some() || error.is_some()).then_some(open);
        let (glyph, color) = match call.status {
            ToolStatus::Failed => ("circle-alert", theme.error()),
            ToolStatus::Stopped => ("circle-stop", theme.text_muted),
            ToolStatus::Declined => ("circle-x", theme.text_muted),
            ToolStatus::Running | ToolStatus::Done => ("square-check", theme.text_muted),
        };
        let header = WorkLogRow::render(
            format!("step-{}", call.id),
            icon(glyph, IconSize::Small.px(theme), color),
            div().truncate_text().child(shimmer(
                SharedString::from(format!("tool-activity-{}", call.id)),
                self.composer_glass.label(label.clone()),
                running,
            )),
            label,
            disclosure,
            theme,
        )
        .when_some(disclosure, |row, _| {
            row.on_click(cx.listener(move |view, _, _, cx| {
                view.toggle_tool_details(&id, cx);
            }))
        });
        let details = disclosure == Some(true);
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .when(details, |row| {
                let selector = SharedString::from(format!("task-checklist-{}", call.id));
                row.child(
                    WorkLogRow::detail(theme)
                        .id(selector.clone())
                        .debug_selector(move || selector.to_string())
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .when_some(error, |detail, text| {
                            detail.child(div().text_color(color).child(text.to_owned()))
                        })
                        .when_some(list, |detail, list| {
                            detail
                                .when_some(list.explanation, |detail, explanation| {
                                    detail.child(
                                        div()
                                            .min_w_0()
                                            .text_color(theme.text_muted)
                                            .child(explanation.to_owned()),
                                    )
                                })
                                .when(list.steps.is_empty(), |detail| {
                                    detail
                                        .child(div().text_color(theme.text_muted).child("No tasks"))
                                })
                                .children(list.steps.into_iter().enumerate().map(
                                    |(index, (label, status))| {
                                        task_row(&call.id, index, label, status, theme)
                                    },
                                ))
                        }),
                )
            })
            .when(full && open, |row| {
                row.child(self.render_step_details(call, theme, cx))
            })
            .into_any_element()
    }
}

fn task_row(
    call_id: &str,
    index: usize,
    label: &str,
    status: TaskStatus,
    theme: &Theme,
) -> impl IntoElement {
    let (marker, color, status_text) = match status {
        TaskStatus::Pending => ("circle-dot", theme.text_placeholder, "Pending"),
        TaskStatus::Running => ("circle-dot", theme.text_accent, "In progress"),
        TaskStatus::Completed => ("check", theme.success(), "Completed"),
    };
    let mut text = StyledText::new(label.to_owned());
    if status == TaskStatus::Completed {
        text = text.with_highlights([(
            0..label.len(),
            HighlightStyle {
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
                ..HighlightStyle::default()
            },
        )]);
    }
    div()
        .id(SharedString::from(format!("task-{call_id}-{index}")))
        .min_w_0()
        .flex()
        .items_start()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .aria_label(format!("{status_text}: {label}"))
        .child(div().pt(theme.spacing(DynamicSpacing::Base02)).child(icon(
            marker,
            IconSize::Small.px(theme),
            color,
        )))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_color(if status == TaskStatus::Completed {
                    theme.text_muted
                } else {
                    theme.text
                })
                .child(text),
        )
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use gpui::size;
    use micro_types::AgentEvent;
    use serde_json::json;

    use super::*;
    use crate::store::ThreadState;

    #[test]
    fn historical_checklists_open_independently_inside_folded_work() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (_, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Tasks", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                for (id, name, arguments) in [
                    (
                        "start",
                        "update_plan",
                        json!({"plan":[
                            {"step":"Check the file", "status":"pending"}
                        ]}),
                    ),
                    ("read", "read", json!({"path":"README.md"})),
                    (
                        "finish",
                        "update_plan",
                        json!({"plan":[
                            {"step":"Check the file", "status":"completed"}
                        ]}),
                    ),
                ] {
                    thread.transcript.apply(AgentEvent::ToolStart {
                        id: id.into(),
                        name: name.into(),
                        arguments,
                    });
                    thread.transcript.apply(AgentEvent::ToolEnd {
                        id: id.into(),
                        name: name.into(),
                        output: String::new(),
                        is_error: false,
                    });
                }
                thread.transcript.worked(2);
                cx.emit(ThreadEvent::Updated);
            });
            view
        });

        cx.simulate_resize(size(px(860.), px(760.)));
        cx.run_until_parked();
        let folded = cx.debug_bounds("turn-work-3").unwrap();
        assert!(cx.debug_bounds("step-start").is_none());
        cx.simulate_click(folded.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let group = cx.debug_bounds("tool-group-0").unwrap();
        assert!(cx.debug_bounds("step-start").is_none());
        cx.simulate_click(group.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let first = cx.debug_bounds("step-start").unwrap();
        assert!(cx.debug_bounds("task-checklist-start").is_none());
        cx.simulate_click(first.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("task-checklist-start").is_some());
        assert!(cx.debug_bounds("task-checklist-finish").is_none());
        let next = cx.debug_bounds("step-finish").unwrap();
        cx.simulate_click(next.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("task-checklist-start").is_some());
        assert!(cx.debug_bounds("task-checklist-finish").is_some());
    }
}
