use super::render::ASSISTANT_CONTENT_INSET;
use super::*;
use crate::components::{ProviderInstanceIcon, TruncateText};
use crate::engine::known_model_name;
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use gpui::{canvas, Div, Role, Stateful, TransformationMatrix};
use micro_types::{CompactionActivity, CompactionReason, CompactionStatus};
use micro_types::{ProviderRetryActivity, ProviderRetryReason, ProviderRetryStatus};
use pulldown_cmark::{Event, Parser, TagEnd};

pub(super) struct WorkLogRow;

// The chevron inherits the row's interaction color while its slot stays in the layout.
fn disclosure_chevron(open: bool, size: IconSize) -> impl IntoElement {
    let path: SharedString = if open {
        "icons/chevron-down.svg"
    } else {
        "icons/chevron-right.svg"
    }
    .into();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let color = window.text_style().color;
            if color.a > 0. {
                let _ = window.paint_svg(
                    bounds,
                    path,
                    None,
                    TransformationMatrix::default(),
                    color,
                    cx,
                );
            }
        },
    )
    .flex_none()
    .size(size.rems())
}

impl WorkLogRow {
    pub(super) fn label_inset(theme: &Theme) -> gpui::Rems {
        theme.spacing(ASSISTANT_CONTENT_INSET)
            + IconSize::Small.rems()
            + theme.spacing(DynamicSpacing::Base06)
    }

    pub(super) fn detail(theme: &Theme) -> Div {
        let half_marker = IconSize::Small.rems() * 0.5;
        div()
            .min_w_0()
            .ml(theme.spacing(ASSISTANT_CONTENT_INSET) + half_marker)
            .pl(half_marker + theme.spacing(DynamicSpacing::Base06))
            .pr(theme.spacing(ASSISTANT_CONTENT_INSET))
            .py(theme.spacing(DynamicSpacing::Base04))
            .mb(theme.spacing(DynamicSpacing::Base04))
            .border_l_1()
            .border_color(theme.border_variant)
            .text_size(LabelSize::ToolCall.rems())
            .line_height(relative(1.5))
            .text_color(theme.text_muted)
    }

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
        let hover = theme.ghost_hover;
        let disclosure_color = theme.text_muted;
        div()
            .id(header_id.clone())
            .debug_selector(move || header_id.to_string())
            .w_full()
            .min_w_0()
            .py(theme.spacing(DynamicSpacing::Base02))
            .min_h(ButtonSize::Default.rems())
            .px(theme.spacing(ASSISTANT_CONTENT_INSET))
            .flex()
            .items_start()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .rounded(theme::sizes::RADIUS_MD)
            .text_size(LabelSize::ToolCall.rems())
            .line_height(ButtonSize::Default.rems())
            .text_color(theme.text_muted)
            .aria_label(accessible_name)
            .child(
                div()
                    .id(slot_id.clone())
                    .debug_selector(move || slot_id.to_string())
                    .flex_shrink_0()
                    .w(IconSize::Small.rems())
                    .h(theme::sizes::LIST_ROW_HEIGHT)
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
                    .min_h(theme::sizes::LIST_ROW_HEIGHT)
                    .flex()
                    .flex_col()
                    .justify_center()
                    .text_color(theme.text_muted)
                    .child(label),
            )
            .when_some(disclosure, |row, open| {
                row.role(Role::Button)
                    .tab_index(0)
                    .aria_expanded(open)
                    .cursor_pointer()
                    .text_color(disclosure_color.opacity(0.))
                    .hover(move |style| style.bg(hover).text_color(disclosure_color))
                    .focus_visible(move |style| {
                        style
                            .text_color(disclosure_color)
                            .shadow(crate::components::focus_ring(ring.opacity(0.7), 2.))
                    })
                    .child(
                        div()
                            .id(chevron_id.clone())
                            .debug_selector(move || chevron_id.to_string())
                            .w(IconSize::XSmall.rems())
                            .h(theme::sizes::LIST_ROW_HEIGHT)
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(disclosure_chevron(open, IconSize::XSmall)),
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
            .mx(theme.spacing(ASSISTANT_CONTENT_INSET))
            .flex()
            .items_center()
            .pt(theme.spacing(DynamicSpacing::Base04))
            .pb(theme.spacing(DynamicSpacing::Base08))
            .gap(theme.spacing(DynamicSpacing::Base06))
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
        let disclosure_color = theme.text_muted;
        div()
            .id(selector.clone())
            .debug_selector(move || selector.to_string())
            .min_w_0()
            .min_h(theme::sizes::LIST_ROW_HEIGHT)
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .rounded(theme::sizes::RADIUS_MD)
            .text_size(LabelSize::ToolCall.rems())
            .line_height(ButtonSize::Default.rems())
            .text_color(theme.text_muted)
            .aria_label(label.clone())
            .child(
                div()
                    .min_w_0()
                    .text_color(theme.text_muted)
                    .truncate_text()
                    .child(label),
            )
            .when_some(expanded, |row, open| {
                row.role(Role::Button)
                    .tab_index(0)
                    .aria_expanded(open)
                    .cursor_pointer()
                    .text_color(disclosure_color.opacity(0.))
                    .hover(move |style| style.text_color(disclosure_color))
                    .focus_visible(move |style| {
                        style
                            .text_color(disclosure_color)
                            .shadow(crate::components::focus_ring(ring.opacity(0.7), 2.))
                    })
                    .child(disclosure_chevron(open, IconSize::Small))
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

struct ModelChip<'a> {
    provider: &'a str,
    name: String,
    effort: Option<String>,
}

impl<'a> ModelChip<'a> {
    fn new(provider: &'a str, id: &str) -> Self {
        Self {
            provider,
            name: known_model_name(provider, id).unwrap_or_else(|| id.to_owned()),
            effort: None,
        }
    }

    fn label(&self) -> String {
        match &self.effort {
            Some(level) => format!("{} · {level}", self.name),
            None => self.name.clone(),
        }
    }

    fn render(self, id: String, theme: &Theme) -> Stateful<Div> {
        let label = self.label();
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id.clone())
            .aria_label(label.clone())
            .tooltip(tooltip(label))
            .flex()
            .min_w_0()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .px(theme.spacing(DynamicSpacing::Base06))
            .py(theme.spacing(DynamicSpacing::Base02))
            .rounded(theme::sizes::RADIUS_MD)
            .bg(theme.element_background)
            .line_height(crate::components::UI_LABEL_LINE_HEIGHT)
            .child(
                ProviderInstanceIcon::provider(self.provider, self.provider)
                    .render(IconSize::Small.px(theme), theme),
            )
            .child(
                div()
                    .min_w_0()
                    .text_color(theme.text)
                    .truncate_text()
                    .child(self.name),
            )
            .when_some(self.effort, |chip, level| {
                chip.child(div().flex_none().child(level))
            })
    }
}

pub(super) fn selection_divider(
    ix: usize,
    from: Option<Selection<'_>>,
    to: Selection<'_>,
    theme: &Theme,
) -> AnyElement {
    let mut after = ModelChip::new(to.provider, to.model);
    let mut before = from.map(|value| ModelChip::new(value.provider, value.model));
    if from.and_then(|value| value.effort) != to.effort {
        after.effort = to.effort.map(|level| effort_label(level).to_owned());
        if let Some(chip) = &mut before {
            chip.effort = from
                .and_then(|value| value.effort)
                .map(|level| effort_label(level).to_owned());
        }
    }
    if let Some(origin) = from
        && origin.provider == to.provider
        && origin.model == to.model
    {
        if let (Some(start), Some(end)) = (origin.effort, to.effort) {
            after.effort = Some(format!("{} → {}", effort_label(start), effort_label(end)));
        }
        let label = after.label();
        let chip = after.render(format!("model-to-{ix}"), theme);
        return divider(
            format!("model-change-{ix}"),
            label,
            div().flex().min_w_0().child(chip),
            theme,
        )
        .into_any_element();
    }
    model_divider(ix, before, after, theme)
}

fn model_divider(
    ix: usize,
    before: Option<ModelChip<'_>>,
    after: ModelChip<'_>,
    theme: &Theme,
) -> AnyElement {
    let label = match &before {
        Some(previous) => format!("{} → {}", previous.label(), after.label()),
        None => format!("Switched to {}", after.label()),
    };
    let content = div()
        .min_w_0()
        .flex()
        .flex_wrap()
        .justify_center()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base06))
        .when_some(before, |row, previous| {
            row.child(previous.render(format!("model-from-{ix}"), theme))
                .child(icon(
                    "arrow-right",
                    IconSize::Small.px(theme),
                    theme.text_muted,
                ))
        })
        .child(after.render(format!("model-to-{ix}"), theme));
    divider(format!("model-change-{ix}"), label, content, theme).into_any_element()
}

pub(super) fn system_divider(
    id: String,
    icon_name: Option<&'static str>,
    label: String,
    theme: &Theme,
) -> Stateful<Div> {
    let content = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base06))
        .children(icon_name.map(|name| icon(name, IconSize::XSmall.px(theme), theme.text_muted)))
        .child(div().truncate_text().child(label.clone()));
    divider(id, label, content, theme)
}

fn divider(id: String, label: String, content: Div, theme: &Theme) -> Stateful<Div> {
    let edge = || {
        div()
            .min_w(theme.spacing(DynamicSpacing::Base12))
            .flex_1()
            .h(px(1.))
            .bg(theme.hairline())
    };
    let selector = SharedString::from(id);
    div()
        .id(selector.clone())
        .debug_selector(move || selector.to_string())
        .role(Role::Splitter)
        .aria_label(label.clone())
        .min_w_0()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .py(theme.spacing(DynamicSpacing::Base08))
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text_muted)
        .child(edge())
        .child(content.max_w(relative(0.88)))
        .child(edge())
}

pub(super) fn notice_row(index: usize, text: &str, kind: NoticeKind, theme: &Theme) -> AnyElement {
    let (marker, color) = match kind {
        NoticeKind::Error => ("circle-alert", theme.error()),
        NoticeKind::Info => ("zap", theme.text_muted),
    };
    WorkLogRow::render(
        format!("timeline-notice-{index}"),
        icon(marker, IconSize::Small.px(theme), color),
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
            icon(marker, IconSize::Small.px(theme), theme.text_muted),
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
                    WorkLogRow::detail(theme)
                        .id(("provider-retry-detail", index))
                        .debug_selector(move || format!("provider-retry-detail-{index}"))
                        .flex()
                        .flex_col()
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
            CompactionStatus::Stopped => (
                "circle-stop",
                format!("Context compaction stopped ({reason})"),
                None,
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
            icon(marker, IconSize::Small.px(theme), theme.text_muted),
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
                    WorkLogRow::detail(theme)
                        .id(("compaction-detail", index))
                        .debug_selector(move || format!("compaction-detail-{index}"))
                        .max_h(px(384.))
                        .overflow_y_scroll()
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
            || self.thread.read(cx).expand_tool_activity(cx) != self.toggled_work.contains(&index);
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
            || self.thread.read(cx).expand_reasoning(cx) != self.open_thinking.contains(&key);
        let id = key.0 * 1000 + key.1;
        let fallback = if live { "Thinking" } else { "Thought" };
        let preview = if open {
            String::new()
        } else {
            thought_preview(text.trim_start().lines().next().unwrap_or_default())
        };
        let label = if preview.is_empty() {
            fallback.to_owned()
        } else {
            preview
        };
        let trigger = WorkLogRow::render(
            format!("thinking-{id}"),
            icon("brain", IconSize::Small.px(theme), theme.text_muted),
            self.composer_glass.label(label.clone()).truncate_text(),
            label,
            Some(open),
            theme,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let toggled = &mut this.open_thinking;
            if !toggled.remove(&key) {
                toggled.insert(key);
            }
            this.relayout(cx);
        }));
        let markdown = open.then(|| self.markdown_for((key.0, key.1 + 500), text));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(trigger)
            .children(markdown.map(|markdown| {
                let scroll = self
                    .detail_scrolls
                    .entry(format!("reasoning-{id}"))
                    .or_default()
                    .clone();
                WorkLogRow::detail(theme)
                    .id(("reasoning-detail", id))
                    .debug_selector(move || format!("reasoning-detail-{id}"))
                    .max_h(px(384.))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(
                        self.render_found_markdown(
                            key,
                            Some(&scroll),
                            &markdown,
                            ("thinking-text", id),
                            theme,
                            &MarkdownStyle {
                                text_size: LabelSize::ToolCall
                                    .rems()
                                    .to_pixels(SettingsStore::ui_rem_size(cx)),
                                ..markdown_style(cx)
                            },
                            cx,
                        ),
                    )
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
            && self.rows.iter().rev().find(|row| **row != Row::FollowUps)
                == Some(&Row::Tools(range.clone()));
        let running = live;
        let group_key = range.start;
        let unfolded =
            self.thread.read(cx).expand_tool_activity(cx) != self.open_groups.contains(&group_key);
        let folded = !live && calls.len() >= FOLD_AT && !unfolded;
        if folded {
            return self.render_group_summary(group_key, &calls, false, theme, cx);
        }

        let hidden = match running && !unfolded && !self.unclipped_groups.contains(&group_key) {
            true => calls.len().saturating_sub(RUNNING_STEPS_SHOWN),
            false => 0,
        };
        let mut column = div().min_w_0().flex().flex_col();
        if !running && calls.len() >= FOLD_AT {
            column = column.child(self.render_group_summary(group_key, &calls, true, theme, cx));
        }
        if hidden > 0 {
            let label = format!("{hidden} earlier steps");
            column = column.child(
                WorkLogRow::render(
                    format!("earlier-steps-{group_key}"),
                    icon("layers", IconSize::Small.px(theme), theme.text_muted),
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
        let (icon_name, color) = if failed > 0 {
            ("circle-alert", theme.error_foreground())
        } else if stopped > 0 {
            ("circle-stop", theme.text_muted)
        } else if declined > 0 {
            ("circle-x", theme.warning())
        } else {
            (tool_label::group_icon(calls), theme.text_muted)
        };
        WorkLogRow::render(
            format!("tool-group-{group_key}"),
            icon(icon_name, IconSize::Small.px(theme), color),
            self.composer_glass
                .label(summary.clone())
                .font_weight(gpui::FontWeight::MEDIUM)
                .truncate_text(),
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
        let full = self.full_transcript(cx);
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
        let status = match call.status {
            ToolStatus::Failed => Some(("circle-alert", "Failed", theme.error_foreground())),
            ToolStatus::Stopped => Some(("circle-stop", "Stopped", theme.text_muted)),
            ToolStatus::Declined => Some(("circle-x", "Declined", theme.warning())),
            _ => None,
        };
        let has_details = tool_details::can_expand(call)
            || full && !call.arguments.is_object() && !call.arguments.is_null();
        let open = has_details && self.tool_details_open(&call.id, cx);
        let label = tool_label::describe(call, running);
        let id = call.id.clone();
        let marker = icon(
            status.map_or(label.icon, |(marker, _, _)| marker),
            IconSize::Small.px(theme),
            status.map_or(theme.text_muted, |(_, _, color)| color),
        );
        let verb = if matches!(call.status, ToolStatus::Stopped | ToolStatus::Declined) {
            call.name.as_str()
        } else {
            label.verb.as_str()
        };
        let text = match &label.target {
            Some(target) => format!("{verb} {target}"),
            None => verb.to_owned(),
        };
        let accessible =
            status.map_or_else(|| text.clone(), |(_, state, _)| format!("{text} · {state}"));
        let target_id = format!("step-{}-summary", call.id);
        let status_id = format!("step-{}-status", call.id);
        let label_view = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .child(
                div()
                    .id(SharedString::from(target_id.clone()))
                    .debug_selector(move || target_id)
                    .min_w_0()
                    .truncate_text()
                    .tooltip(tooltip(accessible.clone()))
                    .child(shimmer(
                        SharedString::from(format!("tool-activity-{}", call.id)),
                        self.composer_glass.label(text),
                        running,
                    )),
            )
            .children(status.map(|(_, state, color)| {
                div()
                    .debug_selector(move || status_id)
                    .flex_none()
                    .text_color(color)
                    .child(state)
            }))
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
                this.toggle_tool_details(&id, cx);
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
    fn model_markers_resolve_historical_provider_names_and_efforts() {
        let mut previous = ModelChip::new("openai-codex", "gpt-6.2-sol");
        assert_eq!(previous.label(), "GPT-6.2 Sol");
        previous.effort = Some(effort_label(ThinkingLevel::High).to_owned());
        assert_eq!(previous.label(), "GPT-6.2 Sol · High");
        assert_eq!(
            ModelChip::new("google", "gemini-4-hydrogen").label(),
            "Gemini 4 Hydrogen"
        );
    }

    #[test]
    fn model_markers_fit_the_transcript() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Model switch", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;

                let selection = |thinking| crate::engine::ModelSelection {
                    provider: "google".into(),
                    model: "gemini-4-hydrogen".into(),
                    thinking,
                };
                thread.transcript.entries = vec![
                    Entry::ModelChanged {
                        provider: "google".into(),
                        model: "gemini-4-hydrogen".into(),
                        previous: Some(("openai-codex".into(), "gpt-6.2-sol".into())),
                    },
                    Entry::SelectionChanged {
                        from: selection(ThinkingLevel::Medium),
                        to: selection(ThinkingLevel::High),
                    },
                    Entry::User {
                        timestamp: 0,
                        text: "First prompt".into(),
                        images: vec![],
                        files: vec![],
                    },
                    Entry::SelectionChanged {
                        from: selection(ThinkingLevel::High),
                        to: selection(ThinkingLevel::Low),
                    },
                ];
                cx.emit(ThreadEvent::Updated);
            });
            view
        });
        for width in [850., 320.] {
            cx.simulate_resize(size(px(width), px(860.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx))
            });
            cx.run_until_parked();
            let lane = cx.debug_bounds("transcript-first-entry").unwrap();
            assert!(cx.debug_bounds("model-change-0").is_none());
            let from = cx.debug_bounds("model-from-1").unwrap();
            let to = cx.debug_bounds("model-to-1").unwrap();
            assert!(cx.debug_bounds("model-from-3").is_none());
            let effort = cx.debug_bounds("model-to-3").unwrap();
            for chip in [from, to, effort] {
                assert!(chip.left() >= lane.left() && chip.right() <= lane.right());
                assert!(chip.size.width > px(78.));
            }
            assert!(from.right() < to.left() || from.bottom() < to.top());
            if width > 400. {
                assert_eq!(from.top(), to.top());
            }
        }
    }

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
            SettingsStore::update(cx, |settings| {
                settings.tool_call_visibility = ToolCallVisibility::HideSuccessful;
            });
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
            SettingsStore::update(cx, |settings| {
                settings.tool_call_visibility = ToolCallVisibility::ShowAll;
            });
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
                        blocks: vec![
                            Block::Thinking("Check the exit status".into()),
                            Block::Thinking("Summarize the result".into()),
                            Block::Text("The build failed.".into()),
                        ],
                        streaming: Default::default(),
                    },
                    Entry::Worked { seconds: 12 },
                ];
                cx.emit(ThreadEvent::Updated);
            });
            view
        });

        cx.run_until_parked();
        let group = cx
            .debug_bounds("tool-group-2")
            .expect("collapsed group for consecutive commands");
        assert!(cx.debug_bounds("step-read-marker").is_none());
        cx.simulate_click(group.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        for width in [1060., 368.] {
            cx.simulate_resize(size(px(width), px(860.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx))
            });
            cx.run_until_parked();
            let thought = cx.debug_bounds("thinking-1000-marker").unwrap();
            let label = cx.debug_bounds("thinking-1000-label").unwrap();
            let chevron = cx.debug_bounds("thinking-1000-chevron").unwrap();
            let summary = cx.debug_bounds("step-command-summary").unwrap();
            let status = cx.debug_bounds("step-command-status").unwrap();
            let tool_disclosure = cx.debug_bounds("step-command-chevron").unwrap();
            let reply = cx.debug_bounds("assistant-message-text-4-2").unwrap();
            let final_thought = cx.debug_bounds("thinking-4001").unwrap();
            assert_eq!(thought.left(), reply.left());
            assert_eq!(chevron.right(), reply.right());
            assert_eq!(reply.top() - final_thought.bottom(), px(8.));
            let marker_centers = [
                thought.center().y,
                cx.debug_bounds("tool-group-2-marker").unwrap().center().y,
                cx.debug_bounds("step-read-marker").unwrap().center().y,
                cx.debug_bounds("step-command-marker").unwrap().center().y,
                cx.debug_bounds("thinking-4000-marker").unwrap().center().y,
                cx.debug_bounds("thinking-4001-marker").unwrap().center().y,
            ];
            for adjacent in marker_centers.windows(2) {
                assert_eq!(adjacent[1] - adjacent[0], px(28.));
            }
            assert!(summary.right() < status.left());
            assert!(status.right() <= tool_disclosure.left());
            assert!(status.size.width > px(24.));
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
                assert_eq!(marker.size.width, px(14.));
                assert_eq!(content.origin.x, label.origin.x);
                assert_eq!(content.origin.x - marker.right(), px(6.));
                assert_eq!(disclosure.origin.x, chevron.origin.x);
                assert!(content.right() <= disclosure.left());
                assert!(disclosure.right() <= px(width));
            }
        }
        let thought = cx.debug_bounds("thinking-1000").unwrap();
        let thought_label = cx.debug_bounds("thinking-1000-label").unwrap();
        let thought_chevron = cx.debug_bounds("thinking-1000-chevron").unwrap();
        cx.simulate_mouse_move(thought.center(), None, gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("thinking-1000-label"), Some(thought_label));
        assert_eq!(
            cx.debug_bounds("thinking-1000-chevron"),
            Some(thought_chevron)
        );
        cx.simulate_click(thought.center(), gpui::Modifiers::default());
        assert!(view.read_with(cx, |view, _| view.open_thinking.contains(&(1, 0))));
        let reasoning = cx.debug_bounds("reasoning-detail-1000").unwrap();
        assert_eq!(
            reasoning.left(),
            cx.debug_bounds("thinking-1000-marker").unwrap().center().x
        );
        assert!(reasoning.top() >= thought.bottom());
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
