use super::*;

/// One item of the list: a transcript entry, or a run of tool calls shown
/// together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Entry(usize),
    /// A final reply whose reasoning is folded into the work header.
    AnswerText(usize),
    AssistantImages(usize),
    Tools(Range<usize>),
    Subagents(Range<usize>),
    Work {
        index: usize,
        seconds: Option<u64>,
    },
    Stopped {
        index: usize,
        seconds: Option<u64>,
    },
    Working,
    TurnDiff(crate::engine::TurnCheckpoint),
    FollowUps,
}

pub(super) fn transcript_anchor(
    old: &[Row],
    new: &[Row],
    offset: ListOffset,
) -> Option<ListOffset> {
    let anchor = old.get(offset.item_ix)?;
    let same_row = |row: &Row| match (anchor, row) {
        (
            Row::Entry(a) | Row::AnswerText(a) | Row::AssistantImages(a),
            Row::Entry(b) | Row::AnswerText(b) | Row::AssistantImages(b),
        ) => a == b,
        (Row::Tools(a), Row::Tools(b)) | (Row::Subagents(a), Row::Subagents(b)) => {
            a.start == b.start
        }
        _ => anchor == row,
    };
    if let Some(item_ix) = new.iter().position(same_row) {
        return Some(ListOffset { item_ix, ..offset });
    }
    let item_ix = old[..offset.item_ix]
        .iter()
        .rev()
        .find_map(|previous| new.iter().position(|row| row == previous))
        .unwrap_or(0);
    Some(ListOffset {
        item_ix,
        offset_in_item: px(0.),
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Selection<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub effort: Option<ThinkingLevel>,
}

impl<'a> Selection<'a> {
    fn model(provider: &'a str, model: &'a str) -> Self {
        Self {
            provider,
            model,
            effort: None,
        }
    }

    fn selected(value: &'a crate::engine::ModelSelection) -> Self {
        Self {
            provider: &value.provider,
            model: &value.model,
            effort: Some(value.thinking),
        }
    }
}

fn is_selection(entry: &Entry) -> bool {
    matches!(
        entry,
        Entry::ModelChanged { .. } | Entry::SelectionChanged { .. }
    )
}

/// Only the last selection before a message takes effect. Keep the underlying
/// events intact so replay and branching retain their original indices.
pub(super) fn selection_change(
    entries: &[Entry],
    last: usize,
) -> Option<(Option<Selection<'_>>, Selection<'_>)> {
    let first = entries[..=last]
        .iter()
        .rev()
        .take_while(|entry| is_selection(entry))
        .last()?;
    let before = match first {
        Entry::ModelChanged { previous, .. } => previous
            .as_ref()
            .map(|(provider, model)| Selection::model(provider, model)),
        Entry::SelectionChanged { from, .. } => Some(Selection::selected(from)),
        _ => return None,
    };
    let after = match &entries[last] {
        Entry::ModelChanged {
            provider, model, ..
        } => Selection::model(provider, model),
        Entry::SelectionChanged { to, .. } => Selection::selected(to),
        _ => return None,
    };
    (before != Some(after)).then_some((before, after))
}

/// Group consecutive tool calls and adjacent delegations into disclosures.
pub(super) fn rows(entries: &[Entry]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut index = 0;
    while index < entries.len() {
        if is_empty_reply(&entries[index]) {
            index += 1;
            continue;
        }
        if is_selection(&entries[index]) {
            if !entries.get(index + 1).is_some_and(is_selection)
                && selection_change(entries, index).is_some()
            {
                rows.push(Row::Entry(index));
            }
            index += 1;
        } else if subagent_call(&entries[index]).is_some() {
            let start = index;
            while index < entries.len() && subagent_call(&entries[index]).is_some() {
                index += 1;
            }
            rows.push(if index - start == 1 {
                Row::Entry(start)
            } else {
                Row::Subagents(start..index)
            });
        } else if is_work_step(&entries[index]) {
            let start = index;
            let mut end = index;
            // A reply that said nothing between two calls (the model went
            // straight to its next call) does not split the run.
            while index < entries.len()
                && (is_work_step(&entries[index]) || is_empty_reply(&entries[index]))
            {
                if is_work_step(&entries[index]) {
                    end = index + 1;
                }
                index += 1;
            }
            rows.push(Row::Tools(start..end));
            index = end.max(start + 1);
        } else {
            rows.push(Row::Entry(index));
            index += 1;
        }
    }
    rows
}

pub(super) fn is_work_step(entry: &Entry) -> bool {
    matches!(entry, Entry::Tool(_)) && subagent_call(entry).is_none()
}

pub(super) fn subagent_call(entry: &Entry) -> Option<&ToolCall> {
    match entry {
        Entry::Tool(call)
            if call.child.is_some()
                || call.name == "subagent"
                    && call
                        .arguments
                        .get("task")
                        .and_then(|task| task.as_str())
                        .is_some_and(|task| !task.trim().is_empty()) =>
        {
            Some(call)
        }
        _ => None,
    }
}

pub(super) fn fold_entries(timeline: &mut Vec<Row>, start: usize, entries: &[Entry]) -> Vec<Row> {
    let active = |entry| {
        subagent_call(entry).is_some_and(|call| {
            call.child
                .as_ref()
                .map_or(call.status == ToolStatus::Running, |child| {
                    child.status == micro_types::ChildAgentStatus::Running
                })
        })
    };
    timeline
        .drain(start..)
        .filter_map(|row| match row {
            Row::Entry(index) if matches!(entries[index], Entry::ToolImages(_)) => Some(row),
            Row::Entry(index) if has_assistant_images(&entries[index]) => {
                Some(Row::AssistantImages(index))
            }
            Row::Entry(index) => active(&entries[index]).then_some(row),
            Row::Subagents(ref range) => entries[range.clone()].iter().any(active).then_some(row),
            Row::AssistantImages(_) => Some(row),
            _ => None,
        })
        .collect()
}

/// A completed turn presents its work above its final answer. Notices and
/// intervening user prompts stay visible and start a separate segment.
#[cfg(test)]
pub(super) fn timeline_rows(
    entries: &[Entry],
    toggled: &HashSet<usize>,
    expand: bool,
    running: bool,
) -> Vec<Row> {
    timeline_rows_visible(
        entries,
        toggled,
        expand,
        running,
        ToolCallVisibility::ShowAll,
    )
}

pub(super) fn timeline_rows_visible(
    entries: &[Entry],
    toggled: &HashSet<usize>,
    expand: bool,
    running: bool,
    visibility: ToolCallVisibility,
) -> Vec<Row> {
    if visibility == ToolCallVisibility::Zen {
        let mut result = visible_rows(entries, visibility, running);
        if running {
            result.push(Row::Working);
        }
        return result;
    }
    let mut timeline = Vec::new();
    let mut work_start = 0;
    for row in visible_rows(entries, visibility, running) {
        let Row::Entry(index) = row else {
            timeline.push(row);
            continue;
        };
        match &entries[index] {
            Entry::Worked { seconds } => {
                if !fold_work(
                    &mut timeline,
                    entries,
                    work_start,
                    Some(*seconds),
                    toggled,
                    expand,
                    visibility,
                ) && timeline.len() > work_start
                {
                    if expand == toggled.contains(&index) {
                        let active_children = fold_entries(&mut timeline, work_start, entries);
                        timeline.extend(active_children);
                    }
                    timeline.insert(
                        work_start,
                        Row::Work {
                            index,
                            seconds: Some(*seconds),
                        },
                    );
                }
                work_start = timeline.len();
            }
            Entry::User { .. } => {
                fold_work(
                    &mut timeline,
                    entries,
                    work_start,
                    None,
                    toggled,
                    expand,
                    visibility,
                );
                timeline.push(row);
                work_start = timeline.len();
            }
            Entry::Interrupted { seconds } => {
                let auto = visibility == ToolCallVisibility::Auto;
                if timeline.len() > work_start
                    && (auto
                        || entries[index + 1..]
                            .iter()
                            .any(|entry| matches!(entry, Entry::User { .. })))
                {
                    if expand == toggled.contains(&index) {
                        let reply = if auto {
                            last_reply(&timeline[work_start..], entries)
                        } else {
                            None
                        };
                        fold_with_reply(&mut timeline, work_start, entries, reply);
                    }
                    timeline.insert(
                        work_start,
                        Row::Stopped {
                            index,
                            seconds: *seconds,
                        },
                    );
                } else {
                    timeline.push(row);
                }
                work_start = timeline.len();
            }
            Entry::ModelChanged { .. }
            | Entry::SelectionChanged { .. }
            | Entry::Compaction { .. }
            | Entry::CompactionActivity(_)
            | Entry::Notice { .. } => {
                timeline.push(row);
                work_start = timeline.len();
            }
            _ => timeline.push(row),
        }
    }
    if running {
        timeline.insert(work_start, Row::Working);
    } else {
        fold_work(
            &mut timeline,
            entries,
            work_start,
            None,
            toggled,
            expand,
            visibility,
        );
    }
    timeline
}

pub(super) fn tool_visible(call: &ToolCall, visibility: ToolCallVisibility) -> bool {
    if visibility != ToolCallVisibility::Zen
        && (crate::task_list::TaskUpdate::from_call(call).is_some() || call.name == "propose_plan")
    {
        return true;
    }
    match visibility {
        ToolCallVisibility::ShowAll | ToolCallVisibility::Verbose | ToolCallVisibility::Auto => {
            true
        }
        ToolCallVisibility::HideSuccessful => {
            call.status != ToolStatus::Done
                || call
                    .nested
                    .iter()
                    .any(|nested| tool_visible(nested, visibility))
        }
        ToolCallVisibility::HideAll | ToolCallVisibility::Zen => false,
    }
}

pub(super) fn visible_rows(
    entries: &[Entry],
    visibility: ToolCallVisibility,
    running: bool,
) -> Vec<Row> {
    if matches!(
        visibility,
        ToolCallVisibility::ShowAll | ToolCallVisibility::Verbose | ToolCallVisibility::Auto
    ) {
        return rows(entries);
    }
    let mut result = Vec::new();
    for row in rows(entries) {
        match row {
            Row::Tools(range) => {
                let mut start = None;
                for index in range.clone() {
                    let visible = matches!(&entries[index], Entry::Tool(call) if tool_visible(call, visibility));
                    if visible {
                        start.get_or_insert(index);
                    } else if let Some(first) = start.take() {
                        result.push(Row::Tools(first..index));
                    }
                }
                if let Some(first) = start {
                    result.push(Row::Tools(first..range.end));
                }
            }
            Row::Subagents(range) if visibility == ToolCallVisibility::HideSuccessful => {
                let mut visible = range.clone().filter(|&index| {
                    subagent_call(&entries[index])
                        .is_some_and(|call| tool_visible(call, visibility))
                });
                if let Some(first) = visible.next() {
                    if visible.next().is_some() {
                        result.push(Row::Subagents(range));
                    } else {
                        result.push(Row::Entry(first));
                    }
                }
            }
            Row::Subagents(_) => {}
            Row::Entry(index) if matches!(&entries[index], Entry::Tool(call) if !tool_visible(call, visibility)) =>
                {}
            Row::Entry(index)
                if visibility == ToolCallVisibility::Zen
                    && matches!(&entries[index], Entry::Worked { .. }) => {}
            Row::Entry(index)
                if visibility == ToolCallVisibility::Zen
                    && matches!(&entries[index], Entry::Assistant { .. }) =>
            {
                let next_user = entries[index + 1..]
                    .iter()
                    .position(|entry| matches!(entry, Entry::User { .. }))
                    .map_or(entries.len(), |offset| index + 1 + offset);
                let later_answer = entries[index + 1..next_user].iter().any(has_reply);
                if has_reply(&entries[index])
                    && !later_answer
                    && !(running && next_user == entries.len())
                {
                    result.push(Row::AnswerText(index));
                } else if has_assistant_images(&entries[index]) {
                    result.push(Row::AssistantImages(index));
                }
            }
            _ => result.push(row),
        }
    }
    result
}

pub(super) fn thread_rows(
    thread: &Thread,
    toggled: &HashSet<usize>,
    expand: bool,
    visibility: ToolCallVisibility,
) -> Vec<Row> {
    let entries = &thread.transcript.entries;
    let running = thread.is_running();
    let full = matches!(
        visibility,
        ToolCallVisibility::ShowAll | ToolCallVisibility::Verbose
    );
    let mut rows = if full {
        full_transcript_rows(entries, running)
    } else {
        timeline_rows_visible(entries, toggled, expand, running, visibility)
    };
    if let Some(notice) = thread.failure.as_ref().and_then(|failure| failure.notice) {
        rows.retain(|row| *row != Row::Entry(notice));
    }
    if rows.is_empty() && thread.status == crate::thread::ThreadStatus::Starting {
        rows.push(Row::Working);
    }
    if (full || visibility != ToolCallVisibility::Zen)
        && !thread.turn_history.checkpoints.is_empty()
    {
        let checkpoints: HashMap<_, _> = thread
            .turn_history
            .checkpoints
            .iter()
            .filter(|checkpoint| checkpoint.before != checkpoint.after)
            .map(|checkpoint| (checkpoint.entry.as_str(), checkpoint))
            .collect();
        let mut users = thread.turn_history.users.iter();
        let mut pending = None;
        let mut reviewed = Vec::with_capacity(rows.len() + checkpoints.len());
        for row in rows {
            if matches!(row, Row::Entry(index) if matches!(thread.transcript.entries[index], Entry::User { .. }))
            {
                reviewed.extend(pending.take().map(Row::TurnDiff));
                pending = users
                    .next()
                    .and_then(|entry| checkpoints.get(entry.as_str()))
                    .map(|checkpoint| (*checkpoint).clone());
            }
            reviewed.push(row);
        }
        reviewed.extend(pending.map(Row::TurnDiff));
        rows = reviewed;
    }
    if !thread.pending_steers().is_empty() || thread.waiting_follow_ups().len() > 0 {
        rows.push(Row::FollowUps);
    }
    rows
}

fn full_transcript_rows(entries: &[Entry], running: bool) -> Vec<Row> {
    let mut transcript = rows(entries);
    if running {
        let start = transcript
            .iter()
            .rposition(|row| matches!(row, Row::Entry(index) if matches!(entries[*index], Entry::User { .. })))
            .map_or(0, |row| row + 1);
        transcript.insert(start, Row::Working);
    }
    transcript
}

pub(super) enum WorkLogEdge {
    Start,
    End,
}

pub(super) fn work_log_edge(row: &Row, entries: &[Entry], edge: WorkLogEdge) -> bool {
    match row {
        Row::Tools(_) | Row::Subagents(_) => true,
        Row::Entry(index) => {
            if matches!(entries[*index], Entry::ProviderRetry(_))
                || subagent_call(&entries[*index]).is_some()
            {
                return true;
            }
            let blocks = entries[*index].assistant_blocks();
            let block = match edge {
                WorkLogEdge::Start => blocks.first(),
                WorkLogEdge::End => blocks.last(),
            };
            matches!(block, Some(Block::Thinking(_)))
        }
        _ => false,
    }
}

fn has_reply(entry: &Entry) -> bool {
    entry.assistant_blocks().iter().any(|block| match block {
        Block::Text(text) => !text.trim().is_empty(),
        Block::Image(_) => true,
        Block::Thinking(_) => false,
    })
}

fn last_reply(segment: &[Row], entries: &[Entry]) -> Option<usize> {
    segment
        .iter()
        .rposition(|row| matches!(row, Row::Entry(ix) if has_reply(&entries[*ix])))
}

fn fold_with_reply(timeline: &mut Vec<Row>, start: usize, entries: &[Entry], reply: Option<usize>) {
    let reply = reply.map(|offset| timeline.remove(start + offset));
    let retained = fold_entries(timeline, start, entries);
    timeline.extend(retained);
    if let Some(Row::Entry(index)) = reply {
        timeline.push(Row::AnswerText(index));
    }
}

/// A saved conversation can supply the work and answer without a duration.
pub(super) fn fold_work(
    timeline: &mut Vec<Row>,
    entries: &[Entry],
    start: usize,
    seconds: Option<u64>,
    toggled: &HashSet<usize>,
    expand: bool,
    visibility: ToolCallVisibility,
) -> bool {
    let segment = &timeline[start..];
    let last_reply = last_reply(segment, entries);
    if visibility == ToolCallVisibility::Auto && last_reply != segment.len().checked_sub(1) {
        if seconds.is_some() && last_reply.is_none() {
            return false;
        }
        // A saved turn can end with tools, without a final message or duration.
        let index = match segment.last() {
            Some(Row::Tools(range) | Row::Subagents(range)) => range.start,
            Some(Row::Entry(ix)) => *ix,
            _ => return false,
        };
        if expand == toggled.contains(&index) {
            fold_with_reply(timeline, start, entries, last_reply);
        }
        timeline.insert(start, Row::Work { index, seconds });
        return true;
    }
    let Some(Row::Entry(index)) = segment.last().cloned() else {
        return false;
    };
    let answer = &entries[index];
    let blocks = answer.assistant_blocks();
    let has_reasoning = blocks
        .iter()
        .any(|block| matches!(block, Block::Thinking(text) if !text.trim().is_empty()));
    let expandable = timeline.len() - start > 1 || has_reasoning;
    if !blocks.iter().any(|block| match block {
        Block::Text(text) => !text.trim().is_empty(),
        Block::Image(_) => true,
        Block::Thinking(_) => false,
    }) {
        return false;
    }
    if !expandable {
        return true;
    }
    let header = Row::Work { index, seconds };
    if expand != toggled.contains(&index) {
        timeline.insert(start, header);
    } else {
        timeline.pop();
        let active_children = fold_entries(timeline, start, entries);
        timeline.push(header);
        timeline.extend(active_children);
        timeline.push(if has_reasoning {
            Row::AnswerText(index)
        } else {
            Row::Entry(index)
        });
    }
    true
}

/// An assistant message with nothing to show yet, or ever.
pub(super) fn is_empty_reply(entry: &Entry) -> bool {
    matches!(entry, Entry::Assistant { .. }) && entry.assistant_blocks().is_empty()
}

fn has_assistant_images(entry: &Entry) -> bool {
    entry
        .assistant_blocks()
        .iter()
        .any(|block| matches!(block, Block::Image(_)))
}

#[cfg(all(test, feature = "dev-control"))]
mod layout_tests {
    use gpui::{
        size, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    };

    use super::*;
    use crate::store::ThreadState;

    #[test]
    fn scroll_anchor_follows_a_growing_tool_group_and_keeps_its_pixel_offset() {
        let old = [
            Row::Entry(0),
            Row::Working,
            Row::Tools(2..4),
            Row::FollowUps,
        ];
        let new = [Row::Entry(0), Row::Tools(2..5), Row::FollowUps];
        assert_eq!(
            transcript_anchor(
                &old,
                &new,
                ListOffset {
                    item_ix: 2,
                    offset_in_item: px(17.)
                }
            ),
            Some(ListOffset {
                item_ix: 1,
                offset_in_item: px(17.)
            })
        );
        assert_eq!(
            transcript_anchor(
                &old,
                &new,
                ListOffset {
                    item_ix: 1,
                    offset_in_item: px(4.)
                }
            ),
            Some(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.)
            })
        );
    }

    #[test]
    fn generated_images_survive_collapsed_work_and_zen_projection() {
        let image = crate::transcript::decode_image(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==",
            "image/png",
        )
        .unwrap();
        let entries = [
            Entry::ToolImages(vec![image.clone()]),
            Entry::Assistant {
                blocks: vec![Block::Image(image)],
                streaming: Default::default(),
            },
            Entry::Assistant {
                blocks: vec![Block::Text("Done".into())],
                streaming: Default::default(),
            },
            Entry::Worked { seconds: 1 },
        ];
        let toggled = HashSet::new();
        for visibility in [ToolCallVisibility::ShowAll, ToolCallVisibility::Zen] {
            let rows = timeline_rows_visible(&entries, &toggled, false, false, visibility);
            assert!(rows.contains(&Row::Entry(0)));
            assert!(rows.contains(&Row::AssistantImages(1)));
        }
        let rows = timeline_rows_visible(&entries, &toggled, false, true, ToolCallVisibility::Zen);
        assert!(rows.contains(&Row::Entry(0)));
        assert!(rows.contains(&Row::AssistantImages(1)));

        let rows = timeline_rows_visible(
            &entries[..2],
            &toggled,
            false,
            false,
            ToolCallVisibility::ShowAll,
        );
        assert!(rows.contains(&Row::Entry(1)));
        assert!(!rows.contains(&Row::AssistantImages(1)));
    }

    #[test]
    fn selection_runs_show_only_the_net_change_between_messages() {
        let selection = |model: &str, thinking| crate::engine::ModelSelection {
            provider: "local".into(),
            model: model.into(),
            thinking,
        };
        let start = selection("a", ThinkingLevel::Low);
        let middle = selection("b", ThinkingLevel::High);
        let end = selection("c", ThinkingLevel::Medium);
        let change = |from: &crate::engine::ModelSelection, to: &crate::engine::ModelSelection| {
            Entry::SelectionChanged {
                from: from.clone(),
                to: to.clone(),
            }
        };
        let mut entries = vec![change(&start, &middle), change(&middle, &end)];
        assert_eq!(rows(&entries), vec![Row::Entry(1)]);
        assert_eq!(
            selection_change(&entries, 1),
            Some((Some(Selection::selected(&start)), Selection::selected(&end)))
        );
        entries.push(change(&end, &start));
        assert!(rows(&entries).is_empty());
        entries.push(Entry::User {
            timestamp: 0,
            text: "Prompt".into(),
            images: vec![],
            files: vec![],
        });
        entries.push(change(&start, &end));
        assert_eq!(rows(&entries), vec![Row::Entry(3), Row::Entry(4)]);
    }

    #[test]
    fn transcript_aligns_user_bubbles_to_the_right_and_keeps_wide_tables_scrollable() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let clipboard = app.clone();
        let text = "A prompt with a long identifier: ".to_owned() + &"x".repeat(90);
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Aligned messages", None);
            let thread = cx.new(|_| {
                let mut thread = Thread::new(directory.path().to_owned(), state);
                thread.transcript.entries = vec![
                    Entry::User {
                        timestamp: 0,
                        text: text.clone(),
                        files: Vec::new(),
                        images: Vec::new(),
                    },
                    Entry::Assistant {
                        blocks: vec![Block::Text(
                            "A plain response.\n\n| First | Second | Third |\n| --- | --- | --- |\n| This ordinary cell wraps in a narrow pane. | Short | Text |\n\n| One | Two | Three | Four | Five |\n| --- | --- | --- | --- | --- |\n| A long cell wraps. | B | C | D | Final column |".into(),
                        )],
                        streaming: Default::default(),
                    },
                    Entry::User {
                        timestamp: 1,
                        text: "Follow-up prompt".into(),
                        files: Vec::new(),
                        images: Vec::new(),
                    },
                ];
                thread
            });
            ThreadView::new(thread, window, cx)
        });

        for width in [1060., 368.] {
            cx.simulate_resize(size(px(width), px(860.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx))
            });
            cx.run_until_parked();
            let lane = cx.debug_bounds("transcript-first-entry").unwrap();
            let card = cx.debug_bounds("user-message-card-0").unwrap();
            let user = cx.debug_bounds("user-message-text-0").unwrap();
            let assistant = cx.debug_bounds("assistant-message-text-1-0").unwrap();
            assert_eq!(card.right(), lane.right());
            assert!(card.size.width <= lane.size.width * 0.8 + px(1.));
            assert_eq!(user.left() - card.left(), px(13.));
            assert_eq!(card.right() - user.right(), px(13.));
            assert_eq!(user.top() - card.top(), px(7.));
            assert_eq!(card.bottom() - user.bottom(), px(7.));
            assert!(user.left() > assistant.left());
            assert_eq!(assistant.left() - lane.left(), px(20.));
            assert_eq!(assistant.top() - card.bottom(), px(16.));
            let next_card = cx.debug_bounds("user-message-card-2").unwrap();
            assert_eq!(next_card.right(), card.right());
            assert!(next_card.size.width < card.size.width);
            assert_eq!(next_card.top() - assistant.bottom(), px(32.));

            let standard_table = cx.debug_bounds("markdown-table-scroll-1").unwrap();
            let standard_cell = cx.debug_bounds("markdown-table-cell-1-1-2").unwrap();
            let header_cell = cx.debug_bounds("markdown-table-cell-1-0-2").unwrap();
            assert_eq!(header_cell.left(), standard_cell.left());
            assert_eq!(header_cell.right(), standard_cell.right());
            assert!(standard_cell.right() <= standard_table.right());
            let table = cx.debug_bounds("markdown-table-scroll-2").unwrap();
            let final_cell = cx.debug_bounds("markdown-table-cell-2-1-4").unwrap();
            assert!(table.right() <= assistant.right());
            if width < 400. {
                assert!(user.size.height >= px(48.));
                assert!(final_cell.right() > table.right());
                cx.simulate_mouse_move(table.center(), None, Modifiers::default());
                cx.simulate_event(ScrollEvent {
                    position: table.center(),
                    delta: ScrollDelta::Pixels(point(px(-720.), px(0.))),
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                });
                cx.run_until_parked();
                let scrolled = cx.debug_bounds("markdown-table-cell-2-1-4").unwrap();
                assert!(scrolled.right() < final_cell.right());
                assert!(
                    scrolled.right() <= table.right(),
                    "scrolled cell={scrolled:?}; table={table:?}; initial cell={final_cell:?}",
                );
            } else {
                assert!(final_cell.right() <= table.right());
            }

            cx.simulate_mouse_move(card.center(), None, Modifiers::default());
            cx.run_until_parked();
            let toolbar = cx.debug_bounds("user-message-toolbar-0").unwrap();
            assert!(toolbar.bottom() <= user.top());
            let copy = cx.debug_bounds("copy-message-0").unwrap();
            cx.simulate_click(copy.center(), Modifiers::default());
            assert_eq!(
                clipboard.read_from_clipboard().and_then(|item| item.text()),
                Some(text.clone()),
            );

            cx.simulate_mouse_move(assistant.center(), None, Modifiers::default());
            cx.run_until_parked();
            let copy = cx.debug_bounds("copy-message-1").unwrap();
            assert!(copy.top() >= assistant.bottom());
            assert!(copy.bottom() < next_card.top());
            cx.simulate_click(copy.center(), Modifiers::default());
            let copied = clipboard.read_from_clipboard().and_then(|item| item.text());
            assert!(copied.is_some_and(|content| content.starts_with("A plain response.")));
        }
    }
}
