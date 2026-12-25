use gpui::{Div, Role};

use crate::{
    components::{button, IconButton, TruncateText},
    diff::{DiffLine, FileDiff, LineKind},
    engine::TurnCheckpoint,
    store::TurnReview,
    theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize},
};

use super::*;

const PREVIEW_FILES: usize = 8;
const PREVIEW_LINES: usize = 24;

#[derive(Default)]
pub(super) struct TurnDiff {
    open: bool,
    loading: bool,
    applying: bool,
    files: Option<Result<Vec<FileDiff>, String>>,
    reject_error: Option<String>,
}

impl ThreadView {
    pub(super) fn render_turn_diff(
        &mut self,
        checkpoint: &TurnCheckpoint,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = checkpoint.entry.clone();
        let diff = self.turn_diffs.entry(entry.clone()).or_default();
        let review = self.thread.read(cx).state.turn_reviews.get(&entry).copied();
        let can_review = diff.open
            && matches!(diff.files.as_ref(), Some(Ok(files)) if !files.is_empty())
            && !diff.applying
            && review.is_none()
            && !self.thread.read(cx).is_running();
        let mut card = div()
            .id(SharedString::from(format!("turn-diff-{entry}")))
            .debug_selector({
                let entry = entry.clone();
                move || format!("turn-diff-{entry}")
            })
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(theme::sizes::RADIUS_MD)
            .border_1()
            .border_color(theme.hairline());
        let toggle = checkpoint.clone();
        let open_panel = checkpoint.clone();
        let label = match diff.files.as_ref() {
            Some(Ok(files)) => format!(
                "Turn changes · {} {}",
                files.len(),
                if files.len() == 1 { "file" } else { "files" }
            ),
            _ => "Turn changes".into(),
        };
        let decision = match review {
            Some(TurnReview::Accepted) => Some(("Accepted", theme.success())),
            Some(TurnReview::Rejected) => Some(("Rejected", theme.text_muted)),
            None => None,
        };
        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base04))
                .child(
                    div()
                        .id("toggle-turn-diff")
                        .debug_selector(|| "toggle-turn-diff".into())
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_expanded(diff.open)
                        .aria_label(label.clone())
                        .cursor_pointer()
                        .flex()
                        .flex_1()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base06))
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text)
                        .child(icon(
                            if diff.open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            IconSize::XSmall.rems(),
                            theme.text_muted,
                        ))
                        .child(label)
                        .when_some(decision, |row, (label, color)| {
                            row.child(div().text_color(color).child(label))
                        })
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.toggle_turn_diff(toggle.clone(), cx)
                        })),
                )
                .child(
                    IconButton::new("turn-diff-open-panel", "file-diff")
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .render(theme)
                        .aria_label("Open full turn diff")
                        .tooltip(tooltip("Open full turn diff"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ThreadViewEvent::OpenTurnDiff(open_panel.clone()));
                        })),
                ),
        );
        if !diff.open {
            return card.into_any_element();
        }
        let code_font = SharedString::from(SettingsStore::get(cx).code_font_family.clone());
        let body =
            match &diff.files {
                Some(Ok(files)) if files.is_empty() => review_status("No file differences", theme),
                Some(Ok(files)) => {
                    div()
                        .flex()
                        .flex_col()
                        .children(files.iter().take(PREVIEW_FILES).enumerate().map(
                            |(index, file)| render_file_preview(index, file, &code_font, theme),
                        ))
                        .when(files.len() > PREVIEW_FILES, |body| {
                            body.child(review_status("Open the full diff to see all files", theme))
                        })
                }
                Some(Err(error)) => review_status(error.clone(), theme).text_color(theme.error()),
                None => review_status("Loading changes…", theme),
            };
        let accept = checkpoint.clone();
        let reject = checkpoint.clone();
        card.child(body)
            .when_some(diff.reject_error.clone(), |card, error| {
                card.child(review_status(error, theme).text_color(theme.error()))
            })
            .when(diff.applying, |card| {
                card.child(review_status("Rejecting turn changes…", theme))
            })
            .when(can_review, |card| {
                card.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .px(theme.spacing(DynamicSpacing::Base08))
                        .py(theme.spacing(DynamicSpacing::Base06))
                        .child(
                            button("reject-turn-changes", Some("x"), "Reject", theme)
                                .tooltip(tooltip("Reverse this turn’s file changes"))
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    let answer = window.prompt(
                                        gpui::PromptLevel::Warning,
                                        "Reject turn changes?",
                                        Some("Reverse the file changes recorded for this turn."),
                                        &["Reject changes", "Cancel"],
                                        cx,
                                    );
                                    let checkpoint = reject.clone();
                                    cx.spawn(async move |view, cx| {
                                        if answer.await == Ok(0) {
                                            let _ = view.update(cx, |view, cx| {
                                                view.reject_turn_diff(checkpoint, cx)
                                            });
                                        }
                                    })
                                    .detach();
                                })),
                        )
                        .child(
                            button("accept-turn-changes", Some("check"), "Accept", theme)
                                .debug_selector(|| "accept-turn-changes".into())
                                .tooltip(tooltip("Keep the changes and mark this turn reviewed"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.finish_turn_review(&accept, TurnReview::Accepted, cx);
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    fn toggle_turn_diff(&mut self, checkpoint: TurnCheckpoint, cx: &mut Context<Self>) {
        let entry = checkpoint.entry.clone();
        let diff = self.turn_diffs.entry(entry.clone()).or_default();
        diff.open = !diff.open;
        if diff.open && !diff.loading && !matches!(diff.files, Some(Ok(_))) {
            diff.loading = true;
            diff.files = None;
            let entry = entry.clone();
            let preview =
                cx.background_spawn(async move { checkpoint.diff().map(|diff| diff.files) });
            cx.spawn(async move |view, cx| {
                let result = preview.await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(diff) = view.turn_diffs.get_mut(&entry) {
                        diff.loading = false;
                        diff.files = Some(result.map_err(|error| format!("{error:#}")));
                    }
                    view.remeasure_turn_diff(&entry, cx);
                });
            })
            .detach();
        }
        self.remeasure_turn_diff(&entry, cx);
    }

    fn reject_turn_diff(&mut self, checkpoint: TurnCheckpoint, cx: &mut Context<Self>) {
        if !self.can_decide_turn(&checkpoint, cx) {
            return;
        }
        let cwd = self.thread.read(cx).cwd();
        let diff = self.turn_diffs.entry(checkpoint.entry.clone()).or_default();
        diff.applying = true;
        diff.reject_error = None;
        self.remeasure_turn_diff(&checkpoint.entry, cx);
        let reject = checkpoint.clone();
        let operation = cx.background_spawn(async move { reject.reject(&cwd) });
        cx.spawn(async move |view, cx| {
            let result = operation.await;
            let _ = view.update(cx, |view, cx| {
                let diff = view.turn_diffs.entry(checkpoint.entry.clone()).or_default();
                diff.applying = false;
                match result {
                    Ok(()) => view.finish_turn_review(&checkpoint, TurnReview::Rejected, cx),
                    Err(error) => {
                        diff.reject_error = Some(format!("{error:#}"));
                        view.remeasure_turn_diff(&checkpoint.entry, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn can_decide_turn(&self, checkpoint: &TurnCheckpoint, cx: &App) -> bool {
        let thread = self.thread.read(cx);
        !thread.is_running()
            && !thread.state.turn_reviews.contains_key(&checkpoint.entry)
            && thread.turn_history.checkpoints.contains(checkpoint)
            && !self.turn_diffs.values().any(|diff| diff.applying)
    }

    fn finish_turn_review(
        &mut self,
        checkpoint: &TurnCheckpoint,
        decision: TurnReview,
        cx: &mut Context<Self>,
    ) {
        if decision == TurnReview::Accepted && !self.can_decide_turn(checkpoint, cx) {
            return;
        }
        self.thread.update(cx, |thread, cx| {
            thread
                .state
                .turn_reviews
                .insert(checkpoint.entry.clone(), decision);
            cx.emit(ThreadEvent::StateChanged);
            cx.notify();
        });
        if decision == TurnReview::Rejected {
            cx.emit(ThreadViewEvent::TurnFilesChanged);
        }
        self.remeasure_turn_diff(&checkpoint.entry, cx);
    }

    fn remeasure_turn_diff(&self, entry: &str, cx: &mut Context<Self>) {
        if let Some(index) = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::TurnDiff(checkpoint) if checkpoint.entry == entry))
        {
            self.list.remeasure_items(index..index + 1);
        }
        cx.notify();
    }
}

fn review_status(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .min_w_0()
        .px(theme.spacing(DynamicSpacing::Base12))
        .py(theme.spacing(DynamicSpacing::Base06))
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text_muted)
        .child(text.into())
}

fn render_file_preview(index: usize, file: &FileDiff, font: &SharedString, theme: &Theme) -> Div {
    let lines = || file.hunks.iter().flat_map(|hunk| &hunk.lines);
    div()
        .min_w_0()
        .border_t_1()
        .border_color(theme.hairline())
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .px(theme.spacing(DynamicSpacing::Base12))
                .py(theme.spacing(DynamicSpacing::Base06))
                .text_size(LabelSize::Small.rems())
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate_text()
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .text_color(theme.success())
                        .child(format!("+{}", file.additions())),
                )
                .child(
                    div()
                        .text_color(theme.error())
                        .child(format!("−{}", file.deletions())),
                ),
        )
        .when(file.binary, |section| {
            section.child(review_status("Binary file changed", theme))
        })
        .when(!file.binary, |section| {
            section
                .child(
                    div()
                        .id(("turn-diff-file", index))
                        .debug_selector(move || format!("turn-diff-file-{index}"))
                        .w_full()
                        .min_w_0()
                        .overflow_x_scroll()
                        .bg(theme.code_background())
                        .font_family(font.clone())
                        .text_size(LabelSize::Small.rems())
                        .children(
                            lines()
                                .take(PREVIEW_LINES)
                                .map(|line| render_line(line, theme)),
                        ),
                )
                .when(lines().nth(PREVIEW_LINES).is_some(), |section| {
                    section.child(review_status("Open the full diff to see all lines", theme))
                })
        })
}

fn render_line(line: &DiffLine, theme: &Theme) -> Div {
    let (marker, color) = match line.kind {
        LineKind::Added => ("+", Some(theme.success())),
        LineKind::Removed => ("−", Some(theme.error())),
        LineKind::Context => (" ", None),
    };
    let number = line
        .new_line
        .or(line.old_line)
        .map(|number| number.to_string())
        .unwrap_or_default();
    div()
        .flex()
        .items_start()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .px(theme.spacing(DynamicSpacing::Base08))
        .line_height(relative(1.45))
        .whitespace_nowrap()
        .when_some(color, |row, color| row.bg(color.opacity(0.10)))
        .child(
            div()
                .w(px(32.))
                .flex_none()
                .text_color(theme.text_muted)
                .child(number),
        )
        .child(
            div()
                .w(px(10.))
                .flex_none()
                .text_color(color.unwrap_or(theme.text_muted))
                .child(marker),
        )
        .child(
            div()
                .flex_none()
                .text_color(theme.code_foreground())
                .child(line.text.clone()),
        )
}
