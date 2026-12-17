//! Fuzzy matching: `fuzzy_match` for the branch and repository windows, which
//! put the best match first, and the stricter `similar` for the history, which
//! stays in its order.
//!
//! For `fuzzy_match` every query character must appear in the candidate, in order, ignoring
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

/// Does `text` have the letters of `word` (lower case) in order, the first at
/// the start of a word? "tlbr" is in "Fix toolbar", "olbr" is not. All in one
/// word; or with `across` also going on at the start of one of the next two,
/// as "fixtool" in "Fix the toolbar". Gives the byte offsets of the letters.
pub fn similar(word: &str, text: &str, across: bool) -> Option<Vec<usize>> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    // Most texts do not even have the letters: say so before anything is allocated.
    let has_letters = if word.is_ascii() {
        // ASCII bytes are never part of another character in UTF-8.
        let mut bytes = text.bytes();
        word.bytes().all(|wanted| bytes.any(|b| b.to_ascii_lowercase() == wanted))
    } else {
        let mut chars = text.chars();
        word.chars().all(|wanted| chars.any(|c| lower(c) == wanted))
    };
    if word.is_empty() || !has_letters {
        return None;
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let places = chars.iter().enumerate().map(|(j, &(_, c))| {
        let before = j.checked_sub(1).map(|before| chars[before].1);
        let place = if !c.is_alphanumeric() {
            Place::Between
        } else if before.is_none_or(|before| !before.is_alphanumeric()) {
            Place::Start
        } else if before.is_some_and(char::is_lowercase) && c.is_uppercase() {
            Place::Hump
        } else {
            Place::Inside
        };
        (lower(c), place)
    });
    let mut search = Similar { word: word.chars().collect(), text: places.collect(), across, failed: Vec::new(), at: Vec::new() };
    search.failed = vec![false; search.word.len() * chars.len()];
    let found = (0..chars.len()).any(|j| matches!(search.text[j].1, Place::Start | Place::Hump) && search.rest(0, j));
    found.then(|| search.at.iter().map(|&j| chars[j].0).collect())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Start,
    /// The "B" of "toolBar".
    Hump,
    Inside,
    Between,
}

struct Similar {
    word: Vec<char>,
    text: Vec<(char, Place)>,
    across: bool,
    /// Letter by place: tried, and it does not go on from there.
    failed: Vec<bool>,
    at: Vec<usize>,
}

impl Similar {
    /// Letter `i` at `j`, and the others after it.
    fn rest(&mut self, i: usize, j: usize) -> bool {
        let tried = i * self.text.len() + j;
        if self.failed[tried] || self.text[j].0 != self.word[i] {
            return false;
        }
        self.at.push(j);
        if i + 1 == self.word.len() {
            return true;
        }
        // Words begun since `j`, and whether a hump was passed.
        let (mut begun, mut hump, mut left) = (0, false, false);
        for next in j + 1..self.text.len() {
            let place = self.text[next].1;
            match place {
                Place::Start => (begun, hump) = (begun + 1, false),
                Place::Hump => hump = true,
                Place::Between => left = true,
                Place::Inside => {}
            }
            if next > j + 1 && left && !self.across || begun > 2 {
                break;
            }
            let goes_on = match place {
                Place::Start | Place::Hump => true,
                Place::Inside => !hump && begun == 0,
                Place::Between => false,
            };
            if (next == j + 1 || goes_on) && self.rest(i + 1, next) {
                return true;
            }
        }
        self.at.pop();
        self.failed[tried] = true;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{fuzzy_match, similar};

    #[test]
    fn similar_words_start_where_words_do() {
        let spelled = |word: &str, text: &str, across: bool| {
            similar(word, text, across).map(|at| at.iter().map(|&i| text[i..].chars().next().unwrap()).collect::<String>())
        };
        assert_eq!(similar("tlbr", "Fix toolbar", false), Some(vec![4, 7, 8, 10]));
        assert_eq!(spelled("uitb", "the BigUiTab", false).as_deref(), Some("UiTb"));
        // What is between words counts when it was typed.
        assert_eq!(spelled("fix-tl", "a fix-tool", false).as_deref(), Some("fix-tl"));
        assert_eq!(spelled("fixtl", "a fix-tool", false), None);
        // The first "t" goes nowhere, the second does.
        assert_eq!(similar("tlr", "the taller", false), Some(vec![4, 6, 9]));
        assert_eq!(similar("größe", "Die GRÖSSE, GRÖßE", false), Some(vec![13, 14, 15, 17, 19]));
        for (word, text) in [("olbr", "Fix toolbar"), ("tlbr", "total number"), ("abc", ""), ("", "abc"), ("toolbra", "toolbar")] {
            assert_eq!(similar(word, text, true), None, "{word} in {text}");
        }
        // Over to the next two words, at their start.
        assert_eq!(spelled("fixtool", "Fix the Toolbar", true).as_deref(), Some("FixTool"));
        assert_eq!(spelled("ftb", "Fix the bar", true).as_deref(), Some("Ftb"));
        assert_eq!(spelled("ftb", "Fix the bar", false), None);
        assert_eq!(spelled("fixtool", "Fix a very old tool", true), None);
        assert_eq!(spelled("fixool", "Fix the tool", true), None);
    }

    #[test]
    fn similar_gives_up_soon() {
        let text = "a".repeat(800);
        assert!(similar(&format!("{}b", "a".repeat(60)), &format!("{text} cb"), true).is_none());
        let text = "a ".repeat(400);
        assert!(similar(&format!("{}bc", "a".repeat(60)), &format!("{text}d d d b c"), true).is_none());
    }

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
