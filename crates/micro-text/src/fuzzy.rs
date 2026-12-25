//! Fuzzy string matching with `CharBag` pre-filtering and byte-offset match positions.

use std::iter;
use std::ops::Range;

const BASE_DISTANCE_PENALTY: f64 = 0.6;
const ADDITIONAL_DISTANCE_PENALTY: f64 = 0.05;
const MIN_DISTANCE_PENALTY: f64 = 0.2;

fn simple_lowercase(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// A bit set of ASCII letters, digits, and dashes in a string (counting each letter up to twice)
/// used to reject non-matching candidates before scoring.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CharBag(u64);

impl CharBag {
    pub fn is_superset(self, other: CharBag) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, c: char) {
        let c = simple_lowercase(c);
        if c.is_ascii_lowercase() {
            let mut count = self.0;
            let idx = c as u8 - b'a';
            count >>= idx * 2;
            count = ((count << 1) | 1) & 3;
            count <<= idx * 2;
            self.0 |= count;
        } else if c.is_ascii_digit() {
            let idx = c as u8 - b'0';
            self.0 |= 1 << (idx + 52);
        } else if c == '-' {
            self.0 |= 1 << 62;
        }
    }
}

impl From<&str> for CharBag {
    fn from(s: &str) -> Self {
        let mut bag = Self(0);
        for c in s.chars() {
            bag.insert(c);
        }
        bag
    }
}

impl From<&[char]> for CharBag {
    fn from(chars: &[char]) -> Self {
        let mut bag = Self(0);
        for c in chars {
            bag.insert(*c);
        }
        bag
    }
}

/// A string to match against, tagged with the caller's id.
#[derive(Clone, Debug)]
pub struct StringMatchCandidate {
    pub id: usize,
    pub string: String,
    char_bag: CharBag,
}

impl StringMatchCandidate {
    pub fn new(id: usize, string: &str) -> Self {
        Self {
            id,
            string: string.into(),
            char_bag: string.into(),
        }
    }
}

/// A candidate that matched, with its score (higher is better) and matched byte offsets.
#[derive(Clone, Debug)]
pub struct StringMatch {
    pub candidate_id: usize,
    pub score: f64,
    pub positions: Vec<usize>,
    pub string: String,
}

impl StringMatch {
    /// The matched characters as merged byte ranges.
    pub fn ranges(&self) -> impl '_ + Iterator<Item = Range<usize>> {
        let mut positions = self.positions.iter().peekable();
        iter::from_fn(move || {
            let start = positions.next().copied()?;
            let mut end = start + self.char_len_at_index(start)?;
            while let Some(next_start) = positions.peek() {
                if end != **next_start {
                    break;
                }
                end += self.char_len_at_index(end)?;
                positions.next();
            }
            Some(start..end)
        })
    }

    fn char_len_at_index(&self, ix: usize) -> Option<usize> {
        self.string
            .get(ix..)
            .and_then(|slice| slice.chars().next().map(char::len_utf8))
    }
}

/// Match `query` against every candidate. Results are ordered highest score first, breaking ties
/// by candidate id, and capped at `max_results`.
pub fn match_strings(
    candidates: &[StringMatchCandidate],
    query: &str,
    smart_case: bool,
    penalize_length: bool,
    max_results: usize,
) -> Vec<StringMatch> {
    if candidates.is_empty() || max_results == 0 {
        return Vec::new();
    }

    if query.is_empty() {
        return candidates
            .iter()
            .take(max_results)
            .map(|candidate| StringMatch {
                candidate_id: candidate.id,
                score: 0.0,
                positions: Vec::new(),
                string: candidate.string.clone(),
            })
            .collect();
    }

    let lowercase_query = query.chars().map(simple_lowercase).collect::<Vec<_>>();
    let query = query.chars().collect::<Vec<_>>();
    let mut matcher = Matcher::new(&query, &lowercase_query, smart_case, penalize_length);
    let mut results = matcher.match_candidates(candidates);
    results.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.candidate_id.cmp(&b.candidate_id))
    });
    results.truncate(max_results);
    results
}

struct Matcher<'a> {
    query: &'a [char],
    lowercase_query: &'a [char],
    query_char_bag: CharBag,
    smart_case: bool,
    penalize_length: bool,
    match_positions: Vec<usize>,
    last_positions: Vec<usize>,
    score_matrix: Vec<Option<f64>>,
    best_position_matrix: Vec<usize>,
}

impl<'a> Matcher<'a> {
    fn new(
        query: &'a [char],
        lowercase_query: &'a [char],
        smart_case: bool,
        penalize_length: bool,
    ) -> Self {
        Self {
            query,
            lowercase_query,
            query_char_bag: CharBag::from(lowercase_query),
            smart_case,
            penalize_length,
            match_positions: vec![0; query.len()],
            last_positions: vec![0; lowercase_query.len()],
            score_matrix: Vec::new(),
            best_position_matrix: Vec::new(),
        }
    }

    fn match_candidates(&mut self, candidates: &[StringMatchCandidate]) -> Vec<StringMatch> {
        let mut results = Vec::new();
        let mut candidate_chars = Vec::new();
        let mut lowercase_candidate_chars = Vec::new();

        for candidate in candidates {
            if !candidate.char_bag.is_superset(self.query_char_bag) {
                continue;
            }

            candidate_chars.clear();
            lowercase_candidate_chars.clear();
            for c in candidate.string.chars() {
                candidate_chars.push(c);
                lowercase_candidate_chars.push(simple_lowercase(c));
            }

            if !self.find_last_positions(&lowercase_candidate_chars) {
                continue;
            }

            let matrix_len = self.query.len() * lowercase_candidate_chars.len();
            self.score_matrix.clear();
            self.score_matrix.resize(matrix_len, None);
            self.best_position_matrix.clear();
            self.best_position_matrix.resize(matrix_len, 0);

            let score = self.score_match(&candidate_chars, &lowercase_candidate_chars);
            if score > 0.0 {
                results.push(StringMatch {
                    candidate_id: candidate.id,
                    score,
                    positions: self.match_positions.clone(),
                    string: candidate.string.clone(),
                });
            }
        }
        results
    }

    fn find_last_positions(&mut self, lowercase_candidate: &[char]) -> bool {
        let mut lowercase_candidate = lowercase_candidate.iter();
        for (i, ch) in self.lowercase_query.iter().enumerate().rev() {
            let Some(j) = lowercase_candidate.rposition(|c| c == ch) else {
                return false;
            };
            self.last_positions[i] = j;
        }
        true
    }

    fn score_match(&mut self, path: &[char], path_lowercased: &[char]) -> f64 {
        let score =
            self.recursive_score_match(path, path_lowercased, 0, 0) * self.query.len() as f64;

        if score <= 0.0 {
            return 0.0;
        }

        let path_len = path.len();
        let mut cur_start = 0;
        let mut byte_ix = 0;
        let mut char_ix = 0;
        for i in 0..self.query.len() {
            let match_char_ix = self.best_position_matrix[i * path_len + cur_start];
            while char_ix < match_char_ix {
                byte_ix += path[char_ix].len_utf8();
                char_ix += 1;
            }

            self.match_positions[i] = byte_ix;

            byte_ix += path[match_char_ix].len_utf8();
            cur_start = match_char_ix + 1;
            char_ix = match_char_ix + 1;
        }

        score
    }

    fn recursive_score_match(
        &mut self,
        path: &[char],
        path_lowercased: &[char],
        query_idx: usize,
        path_idx: usize,
    ) -> f64 {
        if query_idx == self.query.len() {
            return 1.0;
        }

        let limit = self.last_positions[query_idx];
        let safe_limit = limit.min(path_lowercased.len().saturating_sub(1));
        if path_idx > safe_limit {
            return 0.0;
        }

        let path_len = path.len();
        if let Some(memoized) = self.score_matrix[query_idx * path_len + path_idx] {
            return memoized;
        }

        let mut score = 0.0;
        let mut best_position = 0;
        let query_char = self.lowercase_query[query_idx];
        let mut last_slash = 0;

        for j in path_idx..=safe_limit {
            let path_char = path_lowercased[j];
            let is_path_sep = path_char == '/';

            if query_idx == 0 && is_path_sep {
                last_slash = j;
            }
            if query_char != path_char && !(is_path_sep && query_char == '_') {
                continue;
            }

            let curr = path[j];
            let mut char_score = 1.0;
            if j > path_idx {
                let last = path[j - 1];
                if last == '/' {
                    char_score = 0.9;
                } else if (last == '-' || last == '_' || last == ' ' || last.is_numeric())
                    || (last.is_lowercase() && curr.is_uppercase())
                {
                    char_score = 0.8;
                } else if last == '.' {
                    char_score = 0.7;
                } else if query_idx == 0 {
                    char_score = BASE_DISTANCE_PENALTY;
                } else {
                    char_score = MIN_DISTANCE_PENALTY.max(
                        BASE_DISTANCE_PENALTY
                            - (j - path_idx - 1) as f64 * ADDITIONAL_DISTANCE_PENALTY,
                    );
                }
            }

            if (self.smart_case || curr == '/') && self.query[query_idx] != curr {
                char_score *= 0.001;
            }

            let mut multiplier = char_score;
            if self.penalize_length && query_idx == 0 {
                multiplier /= (path.len() - last_slash) as f64;
            }

            let new_score = self.recursive_score_match(path, path_lowercased, query_idx + 1, j + 1)
                * multiplier;

            if new_score > score {
                score = new_score;
                best_position = j;
                if new_score >= 1.0 {
                    break;
                }
            }
        }

        self.score_matrix[query_idx * path_len + path_idx] = Some(score);
        self.best_position_matrix[query_idx * path_len + path_idx] = best_position;
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_exact_and_word_start_matches_with_positions() {
        let candidates = vec![
            StringMatchCandidate::new(0, "crates/micro-tui/src/app.rs"),
            StringMatchCandidate::new(1, "crates/micro-text/src/fuzzy.rs"),
            StringMatchCandidate::new(2, "README.md"),
        ];
        let matches = match_strings(&candidates, "fuzzy", false, true, 10);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].candidate_id, 1);
        let ranges: Vec<_> = matches[0].ranges().collect();
        assert_eq!(ranges, vec![22..27]);
    }
}
