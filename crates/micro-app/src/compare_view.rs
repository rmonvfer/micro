//! Parallel attempts: one prompt sent to several threads at once, each in a
//! worktree of its own, and the page that lays their results side by side
//! so one can be picked.

use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, Context, Entity, EntityId, EventEmitter,
    FocusHandle, Focusable, FontWeight, ScrollHandle, SharedString, Subscription, Window,
};

use crate::{
    components::{button, icon, icon_button, muted_button, spinner},
    diff_view::{DiffView, DiffViewEvent},
    store::{now_ms, Attempt},
    theme::{self, ActiveThemeExt, Theme},
    thread::{Thread, ThreadEvent, ThreadStatus},
    thread_view::{short_model_name, work_duration},
    transcript::Entry,
};

/// The most attempts one prompt can be run as.
pub const MAX_ATTEMPTS: usize = 4;
/// Narrowest a column gets before the page scrolls sideways.
const COLUMN_MIN_WIDTH: f32 = 380.;
const HEADER_HEIGHT: f32 = 44.;
const FOOTER_HEIGHT: f32 = 46.;
/// Words of the prompt's title that name the attempts' branches.
const BRANCH_WORDS: usize = 5;
const TITLE_LENGTH: usize = 60;

/// The letter of the attempt at `index`: 'A', 'B', …
pub fn attempt_letter(index: usize) -> char {
    char::from(b'A' + (index % 26) as u8)
}

/// What a run of attempts is called: the first line of its prompt.
pub fn run_title(prompt: &str) -> String {
    let line = prompt.lines().next().unwrap_or_default().trim();
    if line.is_empty() {
        return "Image".to_string();
    }
    let mut title: String = line.chars().take(TITLE_LENGTH).collect();
    if line.chars().count() > TITLE_LENGTH {
        title.push('…');
    }
    title
}

/// The title of one attempt's thread: "Fix the build · B".
pub fn attempt_title(run_title: &str, letter: char) -> String {
    format!("{run_title} · {letter}")
}

/// The label an attempt's worktree and branch are named from: the first
/// words of the run's title and the attempt's letter, so the branches of a
/// run read `harness/fix-the-build-a-…`, `harness/fix-the-build-b-…`.
pub fn worktree_label(run_title: &str, letter: char) -> String {
    let words: Vec<&str> = run_title
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(BRANCH_WORDS)
        .collect();
    let stem = match words.is_empty() {
        true => "attempt".to_string(),
        false => words.join(" "),
    };
    format!("{stem} {}", letter.to_ascii_lowercase())
}

/// A fresh id for a run of attempts.
pub fn new_run_id() -> String {
    format!("r{:x}", now_ms())
}

/// The members of `run` among `threads`, in letter order.
pub fn run_members<T: Clone>(threads: &[(T, Option<Attempt>)], run: &str) -> Vec<T> {
    let mut members: Vec<(char, T)> = threads
        .iter()
        .filter_map(|(thread, attempt)| {
            attempt
                .as_ref()
                .filter(|attempt| attempt.run == run)
                .map(|attempt| (attempt.letter, thread.clone()))
        })
        .collect();
    members.sort_by_key(|(letter, _)| *letter);
    members.into_iter().map(|(_, thread)| thread).collect()
}

/// The run a group of threads holds the attempts of, if any.
pub fn group_run<'a>(attempts: impl IntoIterator<Item = Option<&'a Attempt>>) -> Option<String> {
    attempts
        .into_iter()
        .flatten()
        .next()
        .map(|attempt| attempt.run.clone())
}

/// How long the agent worked on the thread, over all of its turns.
fn worked_seconds(thread: &Thread) -> Option<u64> {
    let total = thread
        .transcript
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Worked { seconds } => Some(*seconds),
            _ => None,
        })
        .sum::<u64>();
    (total > 0).then_some(total)
}

/// Where an attempt stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    Waiting,
    Running,
    Done,
    Failed,
    Interrupted,
}

fn progress(thread: &Thread) -> Progress {
    if thread.is_running() || thread.status == ThreadStatus::Starting {
        return Progress::Running;
    }
    match thread.turn_outcome {
        crate::thread::TurnOutcome::Failed => Progress::Failed,
        crate::thread::TurnOutcome::Interrupted => Progress::Interrupted,
        _ if thread.transcript.entries.is_empty() => Progress::Waiting,
        _ => Progress::Done,
    }
}

pub enum CompareEvent {
    /// Merge this attempt and drop the others.
    Pick(Entity<Thread>),
    Open(Entity<Thread>),
    Close,
}

struct Column {
    letter: char,
    thread: Entity<Thread>,
    diff: Entity<DiffView>,
    _subscriptions: [Subscription; 2],
}

/// The attempts of one run, a column each: how each went, and its changes.
pub struct CompareView {
    run: String,
    title: String,
    columns: Vec<Column>,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<CompareEvent> for CompareView {}

impl Focusable for CompareView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CompareView {
    pub fn new(
        run: String,
        title: String,
        threads: Vec<Entity<Thread>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let columns = threads
            .into_iter()
            .enumerate()
            .map(|(index, thread)| Self::column(index, thread, cx))
            .collect();
        Self {
            run,
            title,
            columns,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    fn column(index: usize, thread: Entity<Thread>, cx: &mut Context<Self>) -> Column {
        let state = thread.read(cx);
        let letter = state
            .state
            .attempt
            .as_ref()
            .map_or_else(|| attempt_letter(index), |attempt| attempt.letter);
        let (dir, base) = match &state.state.worktree {
            Some(worktree) => (worktree.path.clone(), Some(worktree.base.clone())),
            None => (state.cwd(), None),
        };
        let diff = cx.new(|cx| DiffView::new(dir, base, cx));
        let thread_events = cx.subscribe(&thread, {
            let diff = diff.clone();
            move |_, _, event: &ThreadEvent, cx| {
                if matches!(event, ThreadEvent::Finished) {
                    diff.update(cx, |diff, cx| diff.refresh(cx));
                }
                cx.notify();
            }
        });
        let diff_events = cx.subscribe(&diff, {
            let thread = thread.clone();
            move |_, _, event: &DiffViewEvent, cx| {
                if let DiffViewEvent::SendPrompt(prompt) = event {
                    let prompt = prompt.clone();
                    thread.update(cx, |thread, cx| thread.send(prompt, cx));
                }
                cx.notify();
            }
        });
        Column {
            letter,
            thread,
            diff,
            _subscriptions: [thread_events, diff_events],
        }
    }

    pub fn run(&self) -> &str {
        &self.run
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// Drop the column of a thread that is gone.
    pub fn remove(&mut self, thread: EntityId, cx: &mut Context<Self>) {
        self.columns
            .retain(|column| column.thread.entity_id() != thread);
        cx.notify();
    }

    fn render_column(&self, column: &Column, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let thread = column.thread.read(cx);
        let progress = progress(thread);
        let model = thread
            .info
            .as_ref()
            .map(|info| info.model_name.clone())
            .or_else(|| thread.state.model_name.clone())
            .or_else(|| thread.state.model.as_ref().map(|(_, id)| id.clone()))
            .unwrap_or_else(|| "Default model".to_string());
        let worked = worked_seconds(thread);
        let cost = thread.cost.filter(|cost| *cost > 0.);
        let branch = thread
            .state
            .worktree
            .as_ref()
            .map(|worktree| worktree.branch.clone());
        let (files, added, removed) = column.diff.read(cx).totals();
        let can_pick = branch.is_some() && progress != Progress::Running;
        let id = column.thread.entity_id().as_u64() as usize;
        let status: AnyElement = match progress {
            Progress::Running => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(spinner(
                    ("compare-spinner", id),
                    theme::ICON_XSMALL,
                    theme.text_muted,
                ))
                .child("Working")
                .into_any_element(),
            Progress::Failed => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon("circle-x", theme::ICON_XSMALL, theme.error()))
                .child("Failed")
                .into_any_element(),
            Progress::Interrupted => div().child("Interrupted").into_any_element(),
            Progress::Done => div().child("Done").into_any_element(),
            Progress::Waiting => div().child("Not started").into_any_element(),
        };
        let mut facts: Vec<AnyElement> = Vec::new();
        if let Some(seconds) = worked {
            facts.push(
                div()
                    .child(format!("Worked for {}", work_duration(seconds)))
                    .into_any_element(),
            );
        }
        if let Some(cost) = cost {
            facts.push(
                div()
                    .child(crate::usage::format_cost(cost))
                    .into_any_element(),
            );
        }
        facts.push(
            div()
                .flex()
                .gap(px(4.))
                .child(div().text_color(theme.success()).child(format!("+{added}")))
                .child(div().text_color(theme.error()).child(format!("−{removed}")))
                .into_any_element(),
        );
        facts.push(
            div()
                .child(match files {
                    1 => "1 file".to_string(),
                    files => format!("{files} files"),
                })
                .into_any_element(),
        );
        let separated: Vec<AnyElement> = facts
            .into_iter()
            .enumerate()
            .flat_map(|(index, fact)| {
                let dot = (index > 0).then(|| div().child("·").into_any_element());
                dot.into_iter().chain(std::iter::once(fact))
            })
            .collect();
        let pick = {
            let thread = column.thread.clone();
            button(("compare-pick", id), None, "Pick this", theme)
                .when(!can_pick, |button| button.opacity(0.45).cursor_default())
                .when(can_pick, |button| {
                    button.on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(CompareEvent::Pick(thread.clone()))
                    }))
                })
        };
        let open = {
            let thread = column.thread.clone();
            muted_button(("compare-open", id), None, "Open thread", theme).on_click(cx.listener(
                move |_, _: &ClickEvent, _, cx| cx.emit(CompareEvent::Open(thread.clone())),
            ))
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(COLUMN_MIN_WIDTH))
            .h_full()
            .overflow_hidden()
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.surface)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(4.))
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .bg(theme.card_surface())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(theme::TEXT_SMALL)
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(20.))
                                    .rounded(theme::RADIUS_SM)
                                    .border_1()
                                    .border_color(theme.hairline())
                                    .bg(theme.badge_fill())
                                    .text_size(theme::TEXT_SMALL)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(SharedString::from(column.letter.to_string())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme.text_muted)
                                    .child(short_model_name(&model).to_string()),
                            )
                            .child(div().flex_none().text_color(theme.text_muted).child(status)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme.text_placeholder)
                            .children(separated),
                    ),
            )
            .child(div().flex_1().min_h_0().child(column.diff.clone()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(FOOTER_HEIGHT))
                    .px(px(12.))
                    .border_t_1()
                    .border_color(theme.hairline())
                    .bg(theme.card_surface())
                    .child(pick)
                    .child(open)
                    .children(branch.map(|branch| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .ml(px(6.))
                            .truncate()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme.text_placeholder)
                            .child(branch)
                    })),
            )
            .into_any_element()
    }
}

impl Render for CompareView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let columns: Vec<AnyElement> = self
            .columns
            .iter()
            .map(|column| self.render_column(column, &theme, cx))
            .collect();
        div()
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.surface)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(HEADER_HEIGHT))
                    .pl(px(16.))
                    .pr(px(8.))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme::TEXT_DEFAULT)
                            .text_color(theme.text)
                            .child("Compare attempts"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme.text_muted)
                            .child(self.title.clone()),
                    )
                    .child(icon_button("compare-close", "x", &theme).on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(CompareEvent::Close)),
                    )),
            )
            .child(
                div()
                    .id("compare-columns")
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .p(px(12.))
                    .gap(px(12.))
                    .overflow_x_scroll()
                    .track_scroll(&self.scroll)
                    .children(columns),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(run: &str, letter: char) -> Option<Attempt> {
        Some(Attempt {
            run: run.into(),
            letter,
        })
    }

    #[test]
    fn attempts_are_lettered_in_order() {
        let letters: String = (0..MAX_ATTEMPTS).map(attempt_letter).collect();
        assert_eq!(letters, "ABCD");
    }

    #[test]
    fn titles_and_branches_name_the_attempt() {
        assert_eq!(run_title("Fix the build\nand more"), "Fix the build");
        assert_eq!(run_title("   "), "Image");
        assert_eq!(run_title(&"x".repeat(80)).chars().count(), TITLE_LENGTH + 1);
        assert_eq!(attempt_title("Fix the build", 'B'), "Fix the build · B");
        assert_eq!(worktree_label("Fix the build", 'A'), "Fix the build a");
        assert_eq!(
            worktree_label("Make the CLI's --help flag print usage, please", 'C'),
            "Make the CLI s help c"
        );
        assert_eq!(worktree_label("…", 'D'), "attempt d");
    }

    #[test]
    fn a_run_gathers_its_attempts_in_letter_order() {
        let threads = vec![
            (1, attempt("r1", 'B')),
            (2, None),
            (3, attempt("r2", 'A')),
            (4, attempt("r1", 'A')),
            (5, attempt("r1", 'C')),
        ];
        assert_eq!(run_members(&threads, "r1"), vec![4, 1, 5]);
        assert_eq!(run_members(&threads, "r2"), vec![3]);
        assert!(run_members(&threads, "r3").is_empty());
    }

    #[test]
    fn a_group_holds_the_run_of_its_first_attempt() {
        let a = attempt("r1", 'A');
        let b = attempt("r1", 'B');
        assert_eq!(group_run([None, a.as_ref(), b.as_ref()]), Some("r1".into()));
        assert_eq!(group_run([None, None]), None);
    }
}
