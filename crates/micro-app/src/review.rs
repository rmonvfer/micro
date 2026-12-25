//! Review comments on diff lines and the prompt that hands them to the
//! agent.

use std::ops::RangeInclusive;

use crate::diff::{DiffLine, FileDiff, LineKind};

/// Which side of the diff a line number refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Old,
    New,
}

/// A diff line identified by its number: removed lines by their old number,
/// every other line by its new number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LineAnchor {
    pub side: Side,
    pub line: u32,
}

impl LineAnchor {
    pub fn of(line: &DiffLine) -> Option<Self> {
        match line.kind {
            LineKind::Removed => line.old_line.map(|line| Self {
                side: Side::Old,
                line,
            }),
            LineKind::Added | LineKind::Context => line.new_line.map(|line| Self {
                side: Side::New,
                line,
            }),
        }
    }
}

/// A note on a run of lines of one file, from `start` to `end` in diff order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: u64,
    pub path: String,
    pub start: LineAnchor,
    pub end: LineAnchor,
    pub text: String,
}

/// The lines of `file` across all of its hunks, in diff order.
pub fn file_lines(file: &FileDiff) -> impl Iterator<Item = &DiffLine> {
    file.hunks.iter().flat_map(|hunk| &hunk.lines)
}

/// The position of `anchor` among the lines of `file`.
pub fn line_index(file: &FileDiff, anchor: LineAnchor) -> Option<usize> {
    file_lines(file).position(|line| LineAnchor::of(line) == Some(anchor))
}

/// The positions covered from `start` to `end`, in whichever order they
/// appear, or `None` when either line is gone.
pub fn span(file: &FileDiff, start: LineAnchor, end: LineAnchor) -> Option<RangeInclusive<usize>> {
    let start = line_index(file, start)?;
    let end = line_index(file, end)?;
    Some(start.min(end)..=start.max(end))
}

/// `start` and `end` reordered so that `start` comes first in the diff.
pub fn ordered(file: &FileDiff, start: LineAnchor, end: LineAnchor) -> (LineAnchor, LineAnchor) {
    match (line_index(file, start), line_index(file, end)) {
        (Some(first), Some(second)) if second < first => (end, start),
        _ => (start, end),
    }
}

/// Keep the comments whose lines are all still in the diff.
pub fn retain_anchored<'a>(
    comments: &mut Vec<Comment>,
    files: impl IntoIterator<Item = &'a FileDiff>,
) {
    let files: Vec<&FileDiff> = files.into_iter().collect();
    comments.retain(|comment| {
        files
            .iter()
            .find(|file| file.path == comment.path)
            .is_some_and(|file| span(file, comment.start, comment.end).is_some())
    });
}

/// One prompt asking the agent to address every comment, each quoted with
/// the diff lines it refers to. Comments follow the order of `files`, then
/// of their lines.
pub fn format_prompt<'a>(
    comments: &[Comment],
    files: impl IntoIterator<Item = &'a FileDiff>,
) -> String {
    let mut prompt = String::from("Review comments on the current changes:\n\n");
    for file in files {
        let mut located: Vec<(RangeInclusive<usize>, &Comment)> = comments
            .iter()
            .filter(|comment| comment.path == file.path)
            .filter_map(|comment| Some((span(file, comment.start, comment.end)?, comment)))
            .collect();
        located.sort_by_key(|(range, comment)| (*range.start(), *range.end(), comment.id));
        for (range, comment) in located {
            let quoted: Vec<String> = file_lines(file)
                .skip(*range.start())
                .take(range.end() - range.start() + 1)
                .map(|line| {
                    let marker = match line.kind {
                        LineKind::Added => '+',
                        LineKind::Removed => '-',
                        LineKind::Context => ' ',
                    };
                    format!("{marker}{}", line.text)
                })
                .collect();
            let fence_length = quoted
                .iter()
                .map(|line| {
                    line.trim_start()
                        .bytes()
                        .take_while(|&byte| byte == b'`')
                        .count()
                })
                .max()
                .unwrap_or_default();
            let fence = "`".repeat((fence_length + 1).max(3));
            prompt.push_str(&format!(
                "{}:{}\n{fence}\n{}\n{fence}\n{}\n\n",
                file.path,
                location(comment),
                quoted.join("\n"),
                comment.text.trim(),
            ));
        }
    }
    prompt.push_str("Address each comment.");
    prompt
}

/// `12` for one line, `12-14` for a range.
pub fn location(comment: &Comment) -> String {
    if comment.start.line == comment.end.line {
        comment.start.line.to_string()
    } else {
        format!("{}-{}", comment.start.line, comment.end.line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{FileStatus, Hunk};

    fn line(kind: LineKind, old_line: Option<u32>, new_line: Option<u32>, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old_line,
            new_line,
            text: text.to_string(),
        }
    }

    fn sample() -> FileDiff {
        FileDiff {
            path: "src/lib.rs".into(),
            old_path: None,
            status: FileStatus::Modified,
            binary: false,
            hunks: vec![Hunk {
                header: "@@ -1,3 +1,3 @@".into(),
                lines: vec![
                    line(LineKind::Context, Some(1), Some(1), "fn one() {}"),
                    line(LineKind::Removed, Some(2), None, "fn two() {}"),
                    line(LineKind::Added, None, Some(2), "fn deux() {}"),
                    line(LineKind::Context, Some(3), Some(3), "fn three() {}"),
                ],
            }],
        }
    }

    fn new(line: u32) -> LineAnchor {
        LineAnchor {
            side: Side::New,
            line,
        }
    }

    fn old(line: u32) -> LineAnchor {
        LineAnchor {
            side: Side::Old,
            line,
        }
    }

    fn comment(id: u64, start: LineAnchor, end: LineAnchor, text: &str) -> Comment {
        Comment {
            id,
            path: "src/lib.rs".into(),
            start,
            end,
            text: text.into(),
        }
    }

    #[test]
    fn anchors_removed_lines_on_the_old_side() {
        let file = sample();
        let anchors: Vec<_> = file_lines(&file).map(LineAnchor::of).collect();
        assert_eq!(
            anchors,
            [Some(new(1)), Some(old(2)), Some(new(2)), Some(new(3))]
        );
        assert_eq!(line_index(&file, old(2)), Some(1));
        assert_eq!(line_index(&file, new(2)), Some(2));
        assert_eq!(line_index(&file, old(9)), None);
    }

    #[test]
    fn orders_ranges_by_diff_position() {
        let file = sample();
        assert_eq!(span(&file, new(3), old(2)), Some(1..=3));
        assert_eq!(ordered(&file, new(3), old(2)), (old(2), new(3)));
        assert_eq!(ordered(&file, new(1), new(2)), (new(1), new(2)));
    }

    #[test]
    fn drops_comments_whose_lines_are_gone() {
        let file = sample();
        let mut comments = vec![
            comment(1, new(1), new(2), "kept"),
            comment(2, new(2), new(7), "line gone"),
            Comment {
                path: "other.rs".into(),
                ..comment(3, new(1), new(1), "file gone")
            },
        ];
        retain_anchored(&mut comments, [&file]);
        let ids: Vec<u64> = comments.iter().map(|comment| comment.id).collect();
        assert_eq!(ids, [1]);
    }

    #[test]
    fn formats_one_prompt_in_diff_order() {
        let file = sample();
        let comments = [
            comment(1, new(3), new(3), "Rename this too."),
            comment(2, old(2), new(2), "  Why the French name?\n"),
        ];
        assert_eq!(
            format_prompt(&comments, [&file]),
            "Review comments on the current changes:\n\n\
             src/lib.rs:2\n```\n-fn two() {}\n+fn deux() {}\n```\nWhy the French name?\n\n\
             src/lib.rs:3\n```\n fn three() {}\n```\nRename this too.\n\n\
             Address each comment."
        );
    }

    #[test]
    fn diff_quotes_keep_literal_fences_inside_the_snippet() {
        let mut file = sample();
        file.hunks[0].lines[0].text = "```".into();
        let note = comment(1, new(1), new(1), "Explain the fence.");
        let prompt = format_prompt(&[note], [&file]);
        assert!(prompt.contains("src/lib.rs:1\n````\n ```\n````\nExplain the fence."));
    }
}
