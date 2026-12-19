//! IntelliJ-style name matching (`MinusculeMatcher` with a leading `*`).
//!
//! A pattern matches a name when its characters appear in order, the first
//! one anywhere and every later one either right after the previous match
//! or at the start of a word: a camel hump, a digit run, or after one of
//! `_ - . : / space`. So `wl` finds `WorkspaceLayout` and `work` finds
//! `for_workspace`, but `wrk` does not match `Network`. Matching ignores
//! case, rewarding the exact case slightly.

/// A successful match: its rank and the matched character indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameMatch {
    score: i32,
    positions: Vec<usize>,
}

impl NameMatch {
    /// Higher is better.
    pub fn score(&self) -> i32 {
        self.score
    }

    /// Indices of the matched characters (not bytes).
    pub fn positions(&self) -> &[usize] {
        &self.positions
    }

    /// Consumes the match into its parts.
    pub fn into_parts(self) -> (i32, Vec<usize>) {
        (self.score, self.positions)
    }
}

const BOUNDARY_BONUS: i32 = 8;
const CONSECUTIVE_BONUS: i32 = 5;
const START_BONUS: i32 = 10;
const EXACT_CASE_BONUS: i32 = 1;
const WHOLE_NAME_BONUS: i32 = 20;

/// Matches `pattern` against `name`. Whitespace in the pattern is ignored;
/// an empty pattern matches everything with score 0.
pub fn match_name(pattern: &str, name: &str) -> Option<NameMatch> {
    let pattern: Vec<char> = pattern.chars().filter(|c| !c.is_whitespace()).collect();
    if pattern.is_empty() {
        return Some(NameMatch {
            score: 0,
            positions: Vec::new(),
        });
    }
    let chars: Vec<char> = name.chars().collect();
    if pattern.len() > chars.len() {
        return None;
    }
    let boundary: Vec<bool> = (0..chars.len()).map(|i| is_boundary(&chars, i)).collect();

    // best[i][j]: the best score with pattern[..=i] matched and pattern[i]
    // at name[j]; `from[i][j]` is where pattern[i - 1] was.
    let (rows, cols) = (pattern.len(), chars.len());
    let mut best = vec![vec![None::<i32>; cols]; rows];
    let mut from = vec![vec![0usize; cols]; rows];
    for (i, &wanted) in pattern.iter().enumerate() {
        // The best previous cell strictly left of `j`, for jumps to a word
        // start.
        let mut prefix_best: Option<(i32, usize)> = None;
        for j in 0..cols {
            if i > 0
                && j > 0
                && let Some(score) = best[i - 1][j - 1]
                && prefix_best.is_none_or(|(best, _)| score > best)
            {
                prefix_best = Some((score, j - 1));
            }
            if !chars_eq(chars[j], wanted) {
                continue;
            }
            let gain = 1
                + if boundary[j] { BOUNDARY_BONUS } else { 0 }
                + if chars[j] == wanted {
                    EXACT_CASE_BONUS
                } else {
                    0
                };
            if i == 0 {
                let start = if j == 0 { START_BONUS } else { 0 };
                best[0][j] = Some(gain + start);
                continue;
            }
            let consecutive = (j > 0)
                .then(|| best[i - 1][j - 1])
                .flatten()
                .map(|score| (score + CONSECUTIVE_BONUS, j - 1));
            let jump = boundary[j].then_some(prefix_best).flatten();
            let choice = match (consecutive, jump) {
                (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
                (a, b) => a.or(b),
            };
            if let Some((score, previous)) = choice {
                best[i][j] = Some(score + gain);
                from[i][j] = previous;
            }
        }
    }

    let last = rows - 1;
    let (mut score, end) = (0..cols)
        .filter_map(|j| best[last][j].map(|score| (score, j)))
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))?;
    let mut positions = vec![0; rows];
    let mut j = end;
    for i in (0..rows).rev() {
        positions[i] = j;
        if i > 0 {
            j = from[i][j];
        }
    }
    if positions.len() == chars.len() {
        score += WHOLE_NAME_BONUS;
    }
    // Shorter names rank higher among equal matches.
    score -= (chars.len() - positions.len()) as i32 / 4;
    Some(NameMatch { score, positions })
}

/// IntelliJ's matching degree of a match (`MinusculeMatcher.matchingDegree`
/// for `*pattern`, as `NameUtil.buildMatcher("*" + pattern)` builds it):
/// 1000 for a match that starts a word, adjusted by case agreement, the
/// number of fragments, skipped humps and whether the match starts or ends
/// the name. Search Everywhere's All tab mixes the results of all
/// contributors by it.
///
/// `positions` are the matched character indices of `name`, as
/// [`match_name`] gives them; consecutive ones form a fragment.
pub fn matching_degree(pattern: &str, name: &str, positions: &[usize]) -> i32 {
    let pattern: Vec<char> = std::iter::once('*')
        .chain(pattern.chars().filter(|c| !c.is_whitespace()))
        .collect();
    let chars: Vec<char> = name.chars().collect();
    let mut fragments: Vec<std::ops::Range<usize>> = Vec::new();
    for &position in positions {
        match fragments.last_mut() {
            Some(last) if last.end == position => last.end += 1,
            _ => fragments.push(position..position + 1),
        }
    }
    let Some(first) = fragments.first().cloned() else {
        return 0;
    };
    if first.end > chars.len() || fragments.iter().any(|f| f.end > chars.len()) {
        return 0;
    }
    let mut matching_case = 0;
    let mut p: Option<usize> = None;
    let mut skipped_humps = 0;
    let mut next_hump_start = 0;
    let mut hump_start_matched_upper_case = false;
    'fragments: for (index, range) in fragments.iter().enumerate() {
        for i in range.clone() {
            let after_gap = i == range.start && index > 0;
            let mut is_hump_start = false;
            while next_hump_start <= i {
                if next_hump_start == i {
                    is_hump_start = true;
                } else if after_gap {
                    skipped_humps += 1;
                }
                next_hump_start =
                    if next_hump_start < chars.len() && chars[next_hump_start].is_ascii_digit() {
                        next_hump_start + 1
                    } else {
                        next_word(&chars, next_hump_start)
                    };
            }
            let c = chars[i];
            let from = p.map_or(0, |p| p + 1);
            let Some(found) = (from..pattern.len()).find(|&k| chars_eq(pattern[k], c)) else {
                break 'fragments;
            };
            p = Some(found);
            let wanted = pattern[found];
            if is_hump_start {
                hump_start_matched_upper_case = c == wanted && wanted.is_uppercase();
            }
            matching_case += if after_gap && is_hump_start && wanted.is_lowercase() {
                -10
            } else if c == wanted {
                if wanted.is_uppercase() {
                    50
                } else if is_hump_start {
                    1
                } else {
                    0
                }
            } else if is_hump_start || (wanted.is_lowercase() && hump_start_matched_upper_case) {
                -1
            } else {
                0
            };
        }
    }
    let start = first.start;
    let word_start =
        start == 0 || (is_word_start(&chars, start) && !is_word_start(&chars, start - 1));
    let final_match = fragments.last().is_some_and(|last| last.end == chars.len());
    (if word_start { 1000 } else { 0 }) + matching_case
        - fragments.len() as i32
        - skipped_humps * 10
        // No hard separators: `afterSeparator` is false.
        + 2
        + i32::from(start == 0)
        + i32::from(final_match)
}

/// `NameUtilCore.isWordStart`.
fn is_word_start(chars: &[char], i: usize) -> bool {
    let current = chars[i];
    let previous = i.checked_sub(1).map(|j| chars[j]);
    if current.is_uppercase() {
        if previous.is_some_and(char::is_uppercase) {
            return chars.get(i + 1).is_some_and(|next| next.is_lowercase());
        }
        return true;
    }
    if current.is_ascii_digit() {
        return true;
    }
    if !current.is_alphabetic() {
        return false;
    }
    previous.is_none_or(|previous| !previous.is_alphanumeric())
}

/// `NameUtilCore.nextWord`: where the hump after the one at `start` begins.
fn next_word(chars: &[char], start: usize) -> usize {
    if !chars[start].is_alphanumeric() {
        return start + 1;
    }
    let mut i = start;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i > start {
        return i;
    }
    while i < chars.len() && chars[i].is_uppercase() {
        i += 1;
    }
    if i > start + 1 {
        if i == chars.len() || !chars[i].is_alphabetic() {
            return i;
        }
        return i - 1;
    }
    if i == start {
        i += 1;
    }
    while i < chars.len() && chars[i].is_alphabetic() && !is_word_start(chars, i) {
        i += 1;
    }
    i
}

/// Matches a file `pattern` against a file: the name, or with `/` in the
/// pattern, the directories too (`work/lib` finds `workspace/src/lib.rs`).
/// The positions are indices into `name`.
pub fn match_path(pattern: &str, directory: &str, name: &str) -> Option<NameMatch> {
    let pattern = pattern.trim().trim_start_matches('/');
    let Some((dirs, file)) = pattern.rsplit_once('/') else {
        return match_name(pattern, name);
    };
    let mut segments = directory.split(['/', '\\']).filter(|s| !s.is_empty());
    let mut bonus = 0;
    for wanted in dirs.split('/').filter(|s| !s.is_empty()) {
        let matched = segments
            .by_ref()
            .find_map(|segment| match_name(wanted, segment))?;
        bonus += matched.score() / 2;
    }
    let mut matched = match_name(file, name)?;
    matched.score += bonus;
    Some(matched)
}

fn is_boundary(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let (previous, current) = (chars[index - 1], chars[index]);
    matches!(
        previous,
        '_' | '-' | '.' | ':' | '/' | '\\' | ' ' | '(' | '<'
    ) || (previous.is_lowercase() && current.is_uppercase())
        || (!previous.is_ascii_digit() && current.is_ascii_digit())
}

fn chars_eq(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// Byte ranges of `text` covering the character indices in `positions`,
/// merged into runs, for highlighting.
pub fn byte_ranges(text: &str, positions: &[usize]) -> Vec<std::ops::Range<usize>> {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut wanted = positions.iter().copied().peekable();
    for (index, (offset, ch)) in text.char_indices().enumerate() {
        let Some(&next) = wanted.peek() else { break };
        if next != index {
            continue;
        }
        wanted.next();
        let end = offset + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == offset => last.end = end,
            _ => ranges.push(offset..end),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(pattern: &str, name: &str) -> i32 {
        match_name(pattern, name)
            .unwrap_or_else(|| panic!("{pattern:?} should match {name:?}"))
            .score()
    }

    #[test]
    fn camel_humps_and_word_starts() {
        assert_eq!(
            match_name("wl", "WorkspaceLayout").unwrap().positions(),
            [0, 9]
        );
        assert_eq!(
            match_name("NPE", "NullPointerException")
                .unwrap()
                .positions(),
            [0, 4, 11]
        );
        assert!(match_name("work", "for_workspace").is_some());
        // `r` and `k` are neither consecutive nor at a word start.
        assert!(match_name("wrk", "Network").is_none());
        assert!(match_name("xyz", "Workspace").is_none());
        assert_eq!(match_name("", "anything").unwrap().score(), 0);
    }

    #[test]
    fn ranking_prefers_prefixes_exact_names_and_short_names() {
        assert!(score("work", "Workspace") > score("work", "for_workspace"));
        assert!(score("work", "Workspace") > score("work", "SwitchNetwork"));
        assert!(score("map", "map") > score("map", "HashMap"));
        assert!(match_name("ws", "Workspace").is_none());
        assert!(match_name("ws", "WorkSpace").is_some());
        assert!(score("work", "Workspace") > score("work", "WorkspaceLayoutStore"));
        assert!(score("Work", "Workspace") > score("Work", "workspace"));
    }

    #[test]
    fn path_patterns_match_directories() {
        let found = match_path("work/lib", "crates/workspace/src", "lib.rs").unwrap();
        assert_eq!(found.positions(), [0, 1, 2]);
        assert!(match_path("ed/lib", "crates/workspace/src", "lib.rs").is_none());
        assert!(match_path("lib", "anything", "lib.rs").is_some());
    }

    fn degree(pattern: &str, name: &str) -> i32 {
        let found = match_name(pattern, name).expect("matches");
        matching_degree(pattern, name, found.positions())
    }

    #[test]
    fn matching_degree_follows_minuscule_matcher() {
        // A word-start match: 1000, minus the skipped humps and fragments.
        assert_eq!(degree("store", "Scroll to Results During Typing"), 959);
        assert_eq!(degree("store", "Start/Stop Macro Recording"), 959);
        // Inside a word: no word-start bonus.
        assert_eq!(degree("store", "Restore Current Layout"), 1);
        assert_eq!(degree("store", "Restore Default Settings…"), 1);
        // A file name that starts with the pattern ranks above all of them.
        assert_eq!(degree("store", "store.rs"), 1003);
    }

    #[test]
    fn byte_ranges_merge_runs() {
        assert_eq!(byte_ranges("Workspace", &[0, 1, 2, 3]), vec![(0..4)]);
        assert_eq!(byte_ranges("ÄbÖ", &[0, 2]), [0..2, 3..5]);
    }
}
