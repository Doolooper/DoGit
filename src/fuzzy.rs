//! Fuzzy matching for the branch and repository windows.
//!
//! Every query character must appear in the candidate, in order, ignoring
//! case. Among all ways to match, the best-scoring one is chosen: matches at
//! the start of the name or of a segment (after `/`, `-`, `_`, `.`, space,
//! `\`) and runs of consecutive characters score higher; skipped characters
//! cost a little.

const MATCH: i32 = 16;
const START_BONUS: i32 = 12;
const SEGMENT_BONUS: i32 = 10;
const CAMEL_BONUS: i32 = 6;
const CONSECUTIVE_BONUS: i32 = 12;
const GAP_PENALTY: i32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    /// Byte offsets of the matched characters in the candidate, ascending.
    pub positions: Vec<usize>,
}

/// Match `query` against `candidate`. Spaces in the query are ignored; an
/// empty query matches everything with score 0.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<Match> {
    let query: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return Some(Match { score: 0, positions: Vec::new() });
    }
    let chars: Vec<(usize, char)> = candidate.char_indices().collect();
    let lower: Vec<char> = chars.iter().map(|&(_, c)| c.to_lowercase().next().unwrap_or(c)).collect();

    // Quick reject: is the query a subsequence at all?
    let mut qi = 0;
    for &c in &lower {
        if qi < query.len() && c == query[qi] {
            qi += 1;
        }
    }
    if qi < query.len() {
        return None;
    }

    let n = chars.len();
    let m = query.len();
    let bonus: Vec<i32> = (0..n)
        .map(|j| {
            if j == 0 {
                return START_BONUS;
            }
            let prev = chars[j - 1].1;
            let cur = chars[j].1;
            if matches!(prev, '/' | '\\' | '-' | '_' | '.' | ' ') {
                SEGMENT_BONUS
            } else if prev.is_lowercase() && cur.is_uppercase() {
                CAMEL_BONUS
            } else {
                0
            }
        })
        .collect();

    const NONE: i32 = i32::MIN / 2;
    // score[i][j]: best score with query[i] matched at candidate[j].
    let mut score = vec![vec![NONE; n]; m];
    let mut from = vec![vec![usize::MAX; n]; m];
    for j in 0..n {
        if lower[j] == query[0] {
            // Characters skipped before the first match cost a little too.
            score[0][j] = MATCH + bonus[j] - (j as i32).min(10) * GAP_PENALTY;
        }
    }
    for i in 1..m {
        // Best previous match k < j, with the gap penalty for j-1-k skipped characters.
        let mut running = NONE;
        let mut running_at = usize::MAX;
        for j in 1..n {
            let prev = score[i - 1][j - 1];
            if running != NONE {
                running -= GAP_PENALTY;
            }
            if prev != NONE && prev >= running {
                running = prev;
                running_at = j - 1;
            }
            if lower[j] != query[i] || running == NONE {
                continue;
            }
            let consecutive = if prev != NONE { prev + CONSECUTIVE_BONUS } else { NONE };
            let (best, at) = if consecutive >= running { (consecutive, j - 1) } else { (running, running_at) };
            score[i][j] = best + MATCH + bonus[j];
            from[i][j] = at;
        }
    }

    let (mut j, best) = score[m - 1]
        .iter()
        .enumerate()
        .filter(|&(_, &s)| s != NONE)
        .max_by_key(|&(j, &s)| (s, std::cmp::Reverse(j)))?;
    let best = *best;
    let mut positions = vec![0; m];
    for i in (0..m).rev() {
        positions[i] = chars[j].0;
        if i > 0 {
            j = from[i][j];
        }
    }
    Some(Match { score: best, positions })
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match;

    fn score(q: &str, c: &str) -> i32 {
        fuzzy_match(q, c).map(|m| m.score).unwrap_or(i32::MIN)
    }

    #[test]
    fn requires_subsequence_in_order() {
        assert!(fuzzy_match("fkat", "feature/KAT1-57910").is_some());
        assert!(fuzzy_match("tkaf", "feature/KAT1-57910").is_none());
        assert!(fuzzy_match("xyz", "main").is_none());
    }

    #[test]
    fn empty_query_matches_everything() {
        let m = fuzzy_match("  ", "anything").unwrap();
        assert_eq!(m.score, 0);
        assert!(m.positions.is_empty());
    }

    #[test]
    fn ignores_case_and_spaces() {
        assert!(fuzzy_match("KAT 579", "feature/kat1-57910").is_some());
    }

    #[test]
    fn segment_start_beats_middle() {
        assert!(score("kat", "feature/KAT1-1") > score("kat", "feature/xkatx"));
    }

    #[test]
    fn consecutive_beats_scattered() {
        assert!(score("main", "main") > score("main", "m-a-i-n"));
        assert!(score("579", "bugfix/KAT1-57910") > score("579", "5x7x9"));
    }

    #[test]
    fn finds_best_alignment_not_first() {
        // Greedy would match the first "a" in "release"; the best match is the "ambiance" segment.
        let m = fuzzy_match("amb", "release/ambiance/2.16").unwrap();
        assert_eq!(m.positions, vec![8, 9, 10]);
    }

    #[test]
    fn positions_are_byte_offsets() {
        let m = fuzzy_match("ü2", "aü/2").unwrap();
        assert_eq!(m.positions, vec![1, 4]);
    }
}
