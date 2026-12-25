//! Presentation-neutral line differencing (Myers algorithm).

/// Beyond this many lines the alignment falls back to wholesale delete+insert.
const MAX_ALIGNED_LINES: usize = 4_000;

/// One line-level diff operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Equal(String),
    Delete(String),
    Insert(String),
}

/// Align `old` against `new`, line by line, using Myers' diff algorithm.
pub fn diff_lines(old: &str, new: &str) -> Vec<Change> {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);

    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut changes: Vec<Change> = old_lines[..prefix]
        .iter()
        .map(|line| Change::Equal((*line).to_string()))
        .collect();
    changes.extend(align(
        &old_lines[prefix..old_lines.len() - suffix],
        &new_lines[prefix..new_lines.len() - suffix],
    ));
    changes.extend(
        old_lines[old_lines.len() - suffix..]
            .iter()
            .map(|line| Change::Equal((*line).to_string())),
    );
    changes
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let text = text.strip_suffix('\n').unwrap_or(text);
    text.split('\n').collect()
}

fn align(old: &[&str], new: &[&str]) -> Vec<Change> {
    if old.is_empty() {
        return new
            .iter()
            .map(|line| Change::Insert((*line).to_string()))
            .collect();
    }
    if new.is_empty() {
        return old
            .iter()
            .map(|line| Change::Delete((*line).to_string()))
            .collect();
    }
    if old.len() + new.len() > MAX_ALIGNED_LINES {
        let mut changes: Vec<Change> = old
            .iter()
            .map(|line| Change::Delete((*line).to_string()))
            .collect();
        changes.extend(new.iter().map(|line| Change::Insert((*line).to_string())));
        return changes;
    }
    myers(old, new)
}

fn myers(old: &[&str], new: &[&str]) -> Vec<Change> {
    let n = old.len() as isize;
    let m = new.len() as isize;
    let max = (old.len() + new.len()) as isize;

    let offset = max + 1;
    let mut furthest = vec![0isize; (2 * max + 3) as usize];
    let mut trace: Vec<Vec<isize>> = Vec::new();

    for steps in 0..=max {
        trace.push(furthest.clone());
        let mut diagonal = -steps;
        while diagonal <= steps {
            let index = (diagonal + offset) as usize;
            let mut x = if diagonal == -steps
                || (diagonal != steps && furthest[index - 1] < furthest[index + 1])
            {
                furthest[index + 1]
            } else {
                furthest[index - 1] + 1
            };
            let mut y = x - diagonal;

            while x < n && y < m && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            furthest[index] = x;

            if x >= n && y >= m {
                return backtrack(&trace, old, new, offset);
            }
            diagonal += 2;
        }
    }

    unreachable!("a path of at most old.len() + new.len() steps always exists")
}

fn backtrack(trace: &[Vec<isize>], old: &[&str], new: &[&str], offset: isize) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut x = old.len() as isize;
    let mut y = new.len() as isize;

    for (steps, furthest) in trace.iter().enumerate().rev() {
        let steps = steps as isize;
        let diagonal = x - y;
        let index = (diagonal + offset) as usize;
        let previous_diagonal = if diagonal == -steps
            || (diagonal != steps && furthest[index - 1] < furthest[index + 1])
        {
            diagonal + 1
        } else {
            diagonal - 1
        };
        let previous_x = furthest[(previous_diagonal + offset) as usize];
        let previous_y = previous_x - previous_diagonal;

        while x > previous_x && y > previous_y {
            changes.push(Change::Equal(old[(x - 1) as usize].to_string()));
            x -= 1;
            y -= 1;
        }

        if steps > 0 {
            if x == previous_x {
                changes.push(Change::Insert(new[(y - 1) as usize].to_string()));
                y -= 1;
            } else {
                changes.push(Change::Delete(old[(x - 1) as usize].to_string()));
                x -= 1;
            }
        }
    }

    changes.reverse();
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_insertions_deletions_and_context() {
        let changes = diff_lines("a\nb\nc\n", "a\nx\nc\nd\n");
        assert_eq!(
            changes,
            vec![
                Change::Equal("a".into()),
                Change::Delete("b".into()),
                Change::Insert("x".into()),
                Change::Equal("c".into()),
                Change::Insert("d".into()),
            ]
        );
    }

    #[test]
    fn handles_empty_inputs() {
        assert_eq!(diff_lines("", ""), Vec::<Change>::new());
        assert_eq!(
            diff_lines("", "one\ntwo"),
            vec![Change::Insert("one".into()), Change::Insert("two".into())]
        );
        assert_eq!(diff_lines("one", ""), vec![Change::Delete("one".into())]);
    }
}
