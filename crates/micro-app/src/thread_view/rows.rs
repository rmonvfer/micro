use super::*;

/// One item of the list: a transcript entry, or a run of tool calls shown
/// together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Entry(usize),
    /// A final reply whose reasoning is folded into the work header.
    AnswerText(usize),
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
    FollowUps,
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
        if subagent_call(&entries[index]).is_some() {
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
        .filter(|row| match row {
            Row::Entry(index) => active(&entries[*index]),
            Row::Subagents(range) => entries[range.clone()].iter().any(active),
            _ => false,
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
                fold_work(&mut timeline, entries, work_start, None, toggled, expand);
                timeline.push(row);
                work_start = timeline.len();
            }
            Entry::Interrupted { seconds } => {
                let later_turn = entries[index + 1..]
                    .iter()
                    .any(|entry| matches!(entry, Entry::User { .. }));
                if later_turn && timeline.len() > work_start {
                    if expand == toggled.contains(&index) {
                        let active_children = fold_entries(&mut timeline, work_start, entries);
                        timeline.extend(active_children);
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
            | Entry::SandboxApproval(_)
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
        fold_work(&mut timeline, entries, work_start, None, toggled, expand);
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
        ToolCallVisibility::ShowAll => true,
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
    if visibility == ToolCallVisibility::ShowAll {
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
                let later_answer = entries[index + 1..next_user].iter().any(|entry| {
                    matches!(entry, Entry::Assistant { .. }) && !is_empty_reply(entry)
                });
                if !later_answer && !(running && next_user == entries.len()) {
                    result.push(Row::AnswerText(index));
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
    let mut rows = timeline_rows_visible(
        &thread.transcript.entries,
        toggled,
        expand,
        thread.is_running(),
        visibility,
    );
    if let Some(notice) = thread.failure.as_ref().and_then(|failure| failure.notice) {
        rows.retain(|row| *row != Row::Entry(notice));
    }
    if !thread.pending_steers().is_empty() || thread.waiting_follow_ups().len() > 0 {
        rows.push(Row::FollowUps);
    }
    rows
}

pub(super) fn work_log_row(row: &Row, entries: &[Entry]) -> bool {
    match row {
        Row::Tools(_) | Row::Subagents(_) => true,
        Row::Entry(index) => {
            if matches!(entries[*index], Entry::ProviderRetry(_))
                || subagent_call(&entries[*index]).is_some()
            {
                return true;
            }
            let blocks = entries[*index].assistant_blocks();
            !blocks.is_empty()
                && blocks
                    .iter()
                    .all(|block| matches!(block, Block::Thinking(_)))
        }
        _ => false,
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
) -> bool {
    let Some(Row::Entry(index)) = timeline[start..].last().cloned() else {
        return false;
    };
    let answer = &entries[index];
    let blocks = answer.assistant_blocks();
    let has_reasoning = blocks
        .iter()
        .any(|block| matches!(block, Block::Thinking(text) if !text.trim().is_empty()));
    let expandable = timeline.len() - start > 1 || has_reasoning;
    if !blocks
        .iter()
        .any(|block| matches!(block, Block::Text(text) if !text.trim().is_empty()))
    {
        return false;
    }
    if !expandable {
        return true;
    }
    let header = Row::Work { index, seconds };
    if expand != toggled.contains(&index) {
        timeline.insert(start, header);
    } else {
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
