use super::*;
use gpui::{Div, Role, Stateful};
use micro_types::{CompactionActivity, CompactionReason, CompactionStatus};
use micro_types::{ProviderRetryActivity, ProviderRetryReason, ProviderRetryStatus};
use pulldown_cmark::{Event, Parser, TagEnd};

pub(super) struct WorkLogRow;

impl WorkLogRow {
    pub(super) fn render(
        id: String,
        marker: impl IntoElement,
        label: impl IntoElement,
        accessible_name: String,
        disclosure: Option<bool>,
        theme: &Theme,
    ) -> Stateful<Div> {
        let header_id = SharedString::from(id.clone());
        let slot_id = SharedString::from(format!("{id}-marker"));
        let label_id = SharedString::from(format!("{id}-label"));
        let chevron_id = SharedString::from(format!("{id}-chevron"));
        let ring = theme.text_accent;
        div()
            .id(header_id.clone())
            .debug_selector(move || header_id.to_string())
            .w_full()
            .min_w_0()
            .min_h(px(STEP_HEIGHT))
            .px(px(2.))
            .flex()
            .items_start()
            .gap(px(6.))
            .rounded(theme::RADIUS_MD)
            .text_size(px(14.))
            .line_height(px(23.))
            .text_color(theme.text_muted)
            .aria_label(accessible_name)
            .child(
                div()
                    .id(slot_id.clone())
                    .debug_selector(move || slot_id.to_string())
                    .flex_shrink_0()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(marker),
            )
            .child(
                div()
                    .id(label_id.clone())
                    .debug_selector(move || label_id.to_string())
                    .min_w_0()
                    .flex_1()
                    .min_h(px(24.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(label),
            )
            .when_some(disclosure, |row, open| {
                row.role(Role::Button)
                    .tab_index(0)
                    .aria_expanded(open)
                    .cursor_pointer()
                    .focus_visible(move |style| {
                        style.shadow(crate::components::focus_ring(ring.opacity(0.7), 2.))
                    })
                    .child(
                        div()
                            .id(chevron_id.clone())
                            .debug_selector(move || chevron_id.to_string())
                            .w(px(16.))
                            .h(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(
                                if open {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                },
                                px(12.),
                                theme.text_muted.opacity(0.7),
                            )),
                    )
            })
    }
}

/// A turn heading spans the conversation, with its disclosure beside its label.
pub(super) struct TurnFold;

impl TurnFold {
    pub(super) fn frame(theme: &Theme) -> Div {
        div()
            .min_w_0()
            .w_full()
            .flex()
            .items_center()
            .pt(px(4.))
            .pb(px(8.))
            .pr(px(2.))
            .border_b_1()
            .border_color(theme.hairline())
    }

    pub(super) fn label(
        id: String,
        label: String,
        expanded: Option<bool>,
        theme: &Theme,
    ) -> Stateful<Div> {
        let selector = SharedString::from(id);
        let ring = theme.text_accent;
        let text = theme.text;
        div()
            .id(selector.clone())
            .debug_selector(move || selector.to_string())
            .min_w_0()
            .min_h(px(24.))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(theme::RADIUS_MD)
            .text_size(px(14.))
            .line_height(px(23.))
            .text_color(theme.text_muted)
            .aria_label(label.clone())
            .child(label)
            .when_some(expanded, |row, open| {
                row.role(Role::Button)
                    .tab_index(0)
                    .aria_expanded(open)
                    .cursor_pointer()
                    .hover(move |style| style.text_color(text))
                    .focus_visible(move |style| {
                        style.shadow(crate::components::focus_ring(ring.opacity(0.7), 2.))
                    })
                    .child(icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        px(14.),
                        theme.text_muted,
                    ))
            })
    }
}

pub(super) fn thought_preview(text: &str) -> String {
    let source_end = text
        .char_indices()
        .nth(8192)
        .map_or(text.len(), |(offset, _)| offset);
    let mut plain = String::new();
    for event in Parser::new(&text[..source_end]) {
        match event {
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => plain.push_str(&text),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => plain.push(' '),
            _ => {}
        }
    }
    plain
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(2048)
        .collect()
}

pub(super) fn model_change_label(
    previous_provider: &str,
    previous_model: &str,
    provider: &str,
    model: &str,
) -> String {
    if previous_provider == provider {
        format!("{previous_model} → {model}")
    } else {
        format!("{previous_provider}/{previous_model} → {provider}/{model}")
    }
}

pub(super) fn selection_change_label(
    from: &crate::engine::ModelSelection,
    to: &crate::engine::ModelSelection,
) -> String {
    let model_changed = from.provider != to.provider || from.model != to.model;
    let thinking_changed = from.thinking != to.thinking;
    let thinking = || {
        format!(
            "Reasoning {} → {}",
            from.thinking.as_str(),
            to.thinking.as_str()
        )
    };
    if !model_changed {
        return thinking();
    }
    let model = model_change_label(&from.provider, &from.model, &to.provider, &to.model);
    if thinking_changed {
        format!("{model} · {}", thinking())
    } else {
        model
    }
}

pub(super) fn system_divider(
    id: String,
    icon_name: Option<&'static str>,
    label: String,
    theme: &Theme,
) -> Stateful<Div> {
    let edge = || div().min_w(px(12.)).flex_1().h(px(1.)).bg(theme.hairline());
    let selector = SharedString::from(id);
    div()
        .id(selector.clone())
        .debug_selector(move || selector.to_string())
        .role(Role::Splitter)
        .aria_label(label.clone())
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .py(px(8.))
        .text_size(px(12.))
        .text_color(theme.text_muted)
        .child(edge())
        .child(
            div()
                .min_w_0()
                .max_w(relative(0.88))
                .flex()
                .items_center()
                .gap(px(6.))
                .children(icon_name.map(|name| icon(name, px(12.), theme.text_muted)))
                .child(div().min_w_0().truncate().child(label)),
        )
        .child(edge())
}

pub(super) fn notice_row(index: usize, text: &str, kind: NoticeKind, theme: &Theme) -> AnyElement {
    let (marker, color) = match kind {
        NoticeKind::Error => ("circle-alert", theme.error()),
        NoticeKind::Info => ("zap", theme.text_muted),
    };
    WorkLogRow::render(
        format!("timeline-notice-{index}"),
        icon(marker, px(16.), color),
        div().min_w_0().text_color(color).child(text.to_owned()),
        text.to_owned(),
        None,
        theme,
    )
    .into_any_element()
}

fn retry_delay(ms: u64) -> String {
    if ms >= 1000 && ms.is_multiple_of(1000) {
        format!("{}s", ms / 1000)
    } else {
        format!("{ms}ms")
    }
}

impl ThreadView {
    pub(super) fn render_provider_retry(
        &mut self,
        index: usize,
        activity: &ProviderRetryActivity,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(latest) = activity.attempts.last() else {
            return div().into_any_element();
        };
        let progress = format!("{}/{}", latest.attempt, activity.max_attempts);
        let (marker, label) = match activity.status {
            ProviderRetryStatus::Waiting if latest.delay_ms > 0 => (
                "refresh-cw",
                format!(
                    "Retrying provider in {} ({progress})",
                    retry_delay(latest.delay_ms)
                ),
            ),
            ProviderRetryStatus::Waiting | ProviderRetryStatus::Running => {
                ("refresh-cw", format!("Retrying provider ({progress})"))
            }
            ProviderRetryStatus::Recovered => ("check", format!("Provider recovered ({progress})")),
            ProviderRetryStatus::Exhausted => (
                "circle-alert",
                format!("Provider retries exhausted ({progress})"),
            ),
            ProviderRetryStatus::Failed => (
                "circle-alert",
                format!("Provider retry failed ({progress})"),
            ),
            ProviderRetryStatus::Stopped => (
                "circle-stop",
                format!("Provider retry stopped ({progress})"),
            ),
        };
        let details = activity.attempts.iter().map(|attempt| {
            let reason = match &attempt.reason {
                ProviderRetryReason::Http { status } => {
                    let description = reqwest::StatusCode::from_u16(*status)
                        .ok()
                        .and_then(|code| code.canonical_reason());
                    match description {
                        Some(description) => format!("HTTP {status} {description}"),
                        None => format!("HTTP {status}"),
                    }
                }
                ProviderRetryReason::OutputBudget { max_tokens } => {
                    format!("Insufficient credits. Reduced output limit to {max_tokens} tokens")
                }
            };
            format!(
                "Attempt {}/{} · {reason} · Delay {}",
                attempt.attempt,
                activity.max_attempts,
                retry_delay(attempt.delay_ms),
            )
        });
        let key = activity.id.clone();
        let open = self.open_retries.contains(&key);
        let header = WorkLogRow::render(
            format!("provider-retry-{index}"),
            icon(marker, px(16.), theme.text_muted),
            label.clone(),
            label,
            Some(open),
            theme,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            if !view.open_retries.remove(&key) {
                view.open_retries.insert(key.clone());
            }
            view.relayout(cx);
        }));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .when(open, |row| {
                row.child(
                    div()
                        .id(("provider-retry-detail", index))
                        .debug_selector(move || format!("provider-retry-detail-{index}"))
                        .ml(px(30.))
                        .py(px(4.))
                        .flex()
                        .flex_col()
                        .text_sm()
                        .text_color(theme.text_muted)
                        .children(details.map(|detail| div().child(detail))),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_compaction(
        &mut self,
        index: usize,
        activity: &CompactionActivity,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reason = match activity.reason {
            CompactionReason::Automatic => "automatic",
            CompactionReason::Requested => "requested",
        };
        let (marker, label, detail) = match &activity.status {
            CompactionStatus::Running => {
                ("minimize-2", format!("Compacting context ({reason})"), None)
            }
            CompactionStatus::Completed {
                summary,
                tokens_after,
            } => (
                "minimize-2",
                format!(
                    "Context compacted ({reason}) · ≈{} → ≈{tokens_after} tokens",
                    activity.tokens_before
                ),
                Some(summary.as_str()),
            ),
            CompactionStatus::Failed { error } => (
                "circle-alert",
                format!("Context compaction failed ({reason})"),
                Some(error.as_str()),
            ),
            CompactionStatus::Stopped { detail } => (
                "circle-stop",
                format!("Context compaction stopped ({reason})"),
                detail.as_deref(),
            ),
        };
        let id = format!("compaction-{index}");
        let Some(detail) = detail.filter(|text| !text.trim().is_empty()) else {
            return system_divider(id, Some(marker), label, theme).into_any_element();
        };
        let key = activity.id.clone();
        let open = self.open_compactions.contains(&key);
        let header = WorkLogRow::render(
            id,
            icon(marker, px(16.), theme.text_muted),
            label.clone(),
            label,
            Some(open),
            theme,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            if !view.open_compactions.remove(&key) {
                view.open_compactions.insert(key.clone());
            }
            view.relayout(cx);
        }));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .when(open, |row| {
                row.child(
                    div()
                        .id(("compaction-detail", index))
                        .debug_selector(move || format!("compaction-detail-{index}"))
                        .ml(px(30.))
                        .py(px(4.))
                        .max_h(px(384.))
                        .overflow_y_scroll()
                        .text_sm()
                        .text_color(theme.text_muted)
                        .child(detail.to_owned()),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_turn_fold(
        &self,
        index: usize,
        label: String,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.thread_find.forces_work(index)
            || SettingsStore::get(cx).expand_tools != self.toggled_work.contains(&index);
        let trigger = TurnFold::label(format!("turn-work-{index}"), label, Some(open), theme)
            .on_click(cx.listener(move |view, _, _, cx| {
                if !view.toggled_work.remove(&index) {
                    view.toggled_work.insert(index);
                }
                view.sync_list(cx);
                view.relayout(cx);
            }));
        TurnFold::frame(theme).child(trigger).into_any_element()
    }

    pub(super) fn render_thinking(
        &mut self,
        key: (usize, usize),
        text: &str,
        live: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.thread_find.forces_thought(key)
            || SettingsStore::get(cx).expand_thinking != self.open_thinking.contains(&key);
        let id = key.0 * 1000 + key.1;
        let fallback = if live { "Thinking" } else { "Thought" };
        let preview = if open {
            String::new()
        } else {
            work_log::thought_preview(text)
        };
        let label = if preview.is_empty() {
            fallback.to_owned()
        } else {
            preview
        };
        let trigger = WorkLogRow::render(
            format!("thinking-{id}"),
            icon("brain", px(16.), theme.text_muted),
            div().min_w_0().truncate().child(label.clone()),
            label,
            Some(open),
            theme,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.open_thinking.remove(&key) {
                this.open_thinking.insert(key);
            }
            this.relayout(cx);
        }));
        let markdown = open.then(|| self.markdown_for((key.0, key.1 + 500), text));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .py(px(2.))
            .child(trigger)
            .children(markdown.map(|markdown| {
                let scroll = self
                    .detail_scrolls
                    .entry(format!("reasoning-{id}"))
                    .or_default()
                    .clone();
                div()
                    .id(("reasoning-detail", id))
                    .ml(px(30.))
                    .pr(px(2.))
                    .py(px(4.))
                    .max_h(px(384.))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(self.render_found_markdown(
                        key,
                        Some(&scroll),
                        &markdown,
                        ("thinking-text", id),
                        theme,
                        &markdown_style(cx),
                        cx,
                    ))
            }))
            .into_any_element()
    }

    pub(super) fn render_tools(
        &mut self,
        range: Range<usize>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let calls: Vec<ToolCall> = {
            let entries = &self.thread.read(cx).transcript.entries;
            entries[range.clone()]
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Tool(call) => Some(call.clone()),
                    _ => None,
                })
                .collect()
        };
        // The run the agent is still adding to stays open and steady; it
        // folds once, when the agent moves past it.
        let live = self.thread.read(cx).is_running()
            && self.rows.last() == Some(&Row::Tools(range.clone()));
        let running = live;
        let group_key = range.start;
        let unfolded = SettingsStore::get(cx).expand_tools != self.open_groups.contains(&group_key);
        let folded = !live && calls.len() >= FOLD_AT && !unfolded;
        if folded {
            return self.render_group_summary(group_key, &calls, false, theme, cx);
        }

        let hidden = match running && !self.unclipped_groups.contains(&group_key) {
            true => calls.len().saturating_sub(RUNNING_STEPS_SHOWN),
            false => 0,
        };
        let mut column = div()
            .min_w_0()
            .flex()
            .flex_col()
            .when(calls.len() == 1, |column| column.py(px(2.)));
        if !running && calls.len() >= FOLD_AT {
            column = column.child(self.render_group_summary(group_key, &calls, true, theme, cx));
        }
        if hidden > 0 {
            let label = format!("{hidden} earlier steps");
            column = column.child(
                WorkLogRow::render(
                    format!("earlier-steps-{group_key}"),
                    icon("layers", px(16.), theme.text_muted),
                    label.clone(),
                    label,
                    Some(false),
                    theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.unclipped_groups.insert(group_key);
                    this.relayout(cx);
                })),
            );
        }
        for call in calls.iter().skip(hidden) {
            column = column.child(self.render_step(call, theme, cx));
        }
        column.into_any_element()
    }

    fn render_group_summary(
        &mut self,
        group_key: usize,
        calls: &[ToolCall],
        open: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let refs: Vec<&ToolCall> = calls.iter().collect();
        let failed = calls
            .iter()
            .filter(|call| call.status == ToolStatus::Failed)
            .count();
        let stopped = calls
            .iter()
            .filter(|call| call.status == ToolStatus::Stopped)
            .count();
        let declined = calls
            .iter()
            .filter(|call| call.status == ToolStatus::Declined)
            .count();
        let mut summary = tool_label::summarize(&refs);
        if failed > 0 {
            summary.push_str(&format!(" · {failed} failed"));
        }
        if stopped > 0 {
            summary.push_str(&format!(" · {stopped} stopped"));
        }
        if declined > 0 {
            summary.push_str(&format!(" · {declined} declined"));
        }
        let icon_name = tool_label::group_icon(calls);
        WorkLogRow::render(
            format!("tool-group-{group_key}"),
            icon(icon_name, px(16.), theme.text_muted),
            div().min_w_0().truncate().child(summary.clone()),
            summary,
            Some(open),
            theme,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.open_groups.remove(&group_key) {
                this.open_groups.insert(group_key);
            }
            this.relayout(cx);
        }))
        .into_any_element()
    }

    pub(super) fn render_step(
        &mut self,
        call: &ToolCall,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(child) = &call.child {
            return self.subagent_link(call, child, theme, cx);
        }
        if let Some(task) = call.queued_child_task() {
            return super::subagent_link::queued_agent(&call.id, task, theme);
        }
        if proposed_plan::proposed_plan_text(call).is_some() {
            return self.render_proposed_plan(call, theme, cx);
        }
        if let Some(update) = crate::task_list::TaskUpdate::from_call(call) {
            return self.render_task_update(call, update, theme, cx);
        }
        let running = call.status == ToolStatus::Running;
        let failed = call.status == ToolStatus::Failed;
        let status_label = match call.status {
            ToolStatus::Stopped => Some(("circle-stop", "Stopped")),
            ToolStatus::Declined => Some(("circle-x", "Declined")),
            _ => None,
        };
        let open = self.open_steps.contains(&call.id);
        let label = tool_label::describe(call, running);
        let id = call.id.clone();
        let marker = icon(
            status_label.map_or(label.icon, |(marker, _)| marker),
            px(16.),
            if failed {
                theme.error().opacity(0.4)
            } else {
                theme.text_muted
            },
        );
        let has_details = tool_details::can_expand(call);
        let mut text = match &label.target {
            Some(target) => format!("{} {target}", label.verb),
            None => label.verb.clone(),
        };
        if let Some((_, status)) = status_label {
            text = match &label.target {
                Some(target) => format!("{} {target} · {status}", call.name),
                None => format!("{} · {status}", call.name),
            };
        }
        let accessible = if failed {
            format!("{text}, tool call failed")
        } else {
            text.clone()
        };
        let label_view = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().min_w_0().truncate().child(shimmer(
                SharedString::from(format!("tool-activity-{}", call.id)),
                text,
                running,
            )))
            .when(label.added > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_color(theme.success())
                        .child(format!("+{}", label.added)),
                )
            })
            .when(label.removed > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_color(theme.error())
                        .child(format!("−{}", label.removed)),
                )
            });
        let header = WorkLogRow::render(
            format!("step-{}", call.id),
            marker,
            label_view,
            accessible,
            has_details.then_some(open),
            theme,
        )
        .when(has_details, |row| {
            row.on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_steps.remove(&id) {
                    this.open_steps.insert(id.clone());
                }
                this.relayout(cx);
            }))
        });
        let details = open.then(|| self.render_step_details(call, theme, cx));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .children(details)
            .into_any_element()
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::store::ThreadState;
    use gpui::size;
    use serde_json::json;

    #[test]
    fn completed_compaction_discloses_its_summary_with_the_keyboard() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Compaction", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                thread.transcript.compaction_activity(CompactionActivity {
                    id: "summary".into(),
                    reason: CompactionReason::Requested,
                    tokens_before: 100,
                    status: CompactionStatus::Completed {
                        summary: "Retained context".into(),
                        tokens_after: 25,
                    },
                });
                cx.emit(ThreadEvent::Updated);
            });
            view
        });

        cx.run_until_parked();
        let row = cx.debug_bounds("compaction-0").unwrap();
        assert!(cx.debug_bounds("compaction-detail-0").is_none());
        cx.simulate_click(row.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.open_compactions.contains("summary")));
        assert!(cx.debug_bounds("compaction-detail-0").is_some());
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("compaction-detail-0").is_none());
    }

    #[test]
    fn recovered_provider_retry_discloses_details_inside_the_work_fold() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Provider retry", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                thread.transcript.entries = vec![
                    Entry::ProviderRetry(ProviderRetryActivity {
                        id: "retry".into(),
                        max_attempts: 5,
                        attempts: vec![micro_types::ProviderRetryAttempt {
                            attempt: 2,
                            delay_ms: 1000,
                            reason: ProviderRetryReason::Http { status: 429 },
                        }],
                        status: ProviderRetryStatus::Recovered,
                    }),
                    Entry::Assistant {
                        blocks: vec![Block::Text("Recovered answer".into())],
                        streaming: Default::default(),
                    },
                    Entry::Worked { seconds: 2 },
                ];
                cx.emit(ThreadEvent::Updated);
            });
            view
        });

        cx.run_until_parked();
        let turn = cx.debug_bounds("turn-work-1").unwrap();
        assert!(cx.debug_bounds("provider-retry-0").is_none());
        cx.simulate_click(turn.center(), gpui::Modifiers::default());
        cx.run_until_parked();

        let row = cx.debug_bounds("provider-retry-0").unwrap();
        assert!(cx.debug_bounds("provider-retry-detail-0").is_none());
        cx.simulate_click(row.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.open_retries.contains("retry")));
        assert!(cx.debug_bounds("provider-retry-detail-0").is_some());
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("provider-retry-detail-0").is_none());
    }

    #[test]
    fn transcript_aligns_reasoning_and_tools_at_wide_and_narrow_widths() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Work log", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                let call = |id: &str, name: &str, arguments, status| {
                    Entry::Tool(ToolCall {
                        id: id.into(),
                        name: name.into(),
                        arguments,
                        status,
                        output: "output line that belongs to this tool".into(),
                        nested: Vec::new(),
                        child: None,
                    })
                };
                thread.transcript.entries = vec![
                    Entry::User {
                        timestamp: 0,
                        text: "Check it".into(),
                        files: Vec::new(),
                        images: Vec::new(),
                    },
                    Entry::Assistant {
                        blocks: vec![Block::Thinking(
                            "**Inspect** the file before running the long command".into(),
                        )],
                        streaming: Default::default(),
                    },
                    call(
                        "read",
                        "read",
                        json!({"path":"src/main.rs"}),
                        ToolStatus::Done,
                    ),
                    call(
                        "command",
                        "bash",
                        json!({"command": "build-and-test ".repeat(20)}),
                        ToolStatus::Failed,
                    ),
                    Entry::Assistant {
                        blocks: vec![Block::Text("The build failed.".into())],
                        streaming: Default::default(),
                    },
                    Entry::Worked { seconds: 12 },
                ];
                cx.emit(ThreadEvent::Updated);
            });
            view
        });

        cx.run_until_parked();
        let fold = cx
            .debug_bounds("turn-work-4")
            .expect("completed turn heading");
        cx.simulate_click(fold.center(), gpui::Modifiers::default());
        for width in [1060., 368.] {
            cx.simulate_resize(size(px(width), px(860.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx))
            });
            cx.run_until_parked();
            let thought = cx.debug_bounds("thinking-1000-marker").unwrap();
            let label = cx.debug_bounds("thinking-1000-label").unwrap();
            let chevron = cx.debug_bounds("thinking-1000-chevron").unwrap();
            for (marker, label_id, chevron_id) in [
                ("step-read-marker", "step-read-label", "step-read-chevron"),
                (
                    "step-command-marker",
                    "step-command-label",
                    "step-command-chevron",
                ),
            ] {
                let marker = cx.debug_bounds(marker).unwrap();
                let content = cx.debug_bounds(label_id).unwrap();
                let disclosure = cx.debug_bounds(chevron_id).unwrap();
                assert_eq!(marker.origin.x, thought.origin.x);
                assert_eq!(marker.size.width, px(24.));
                assert_eq!(content.origin.x, label.origin.x);
                assert_eq!(content.origin.x - marker.right(), px(6.));
                assert_eq!(disclosure.origin.x, chevron.origin.x);
                assert!(content.right() <= disclosure.left());
                assert!(disclosure.right() <= px(width));
            }
        }
        let thought = cx.debug_bounds("thinking-1000").unwrap();
        cx.simulate_click(thought.center(), gpui::Modifiers::default());
        assert!(view.read_with(cx, |view, _| view.open_thinking.contains(&(1, 0))));
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        assert!(view.read_with(cx, |view, _| !view.open_thinking.contains(&(1, 0))));
        let command = cx.debug_bounds("step-command").unwrap();
        cx.simulate_click(command.center(), gpui::Modifiers::default());
        assert!(view.read_with(cx, |view, _| view.open_steps.contains("command")));
        cx.simulate_keystrokes("space");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").unwrap(),
        });
        assert!(view.read_with(cx, |view, _| !view.open_steps.contains("command")));
    }
}
