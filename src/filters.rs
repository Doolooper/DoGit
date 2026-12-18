//! The filters of the history search: `author:`, `after:`, `before:`,
//! `path:`, `code:` and `regex:` among the words typed, and the pieces of
//! the text they are made of, for the suggestions. UI-free.
//!
//! - `author:dana`: the author's name or email has it, ignoring case.
//! - `after:2024-03`: dated on or after the start of that day, month or
//!   year; `before:2024-03`: dated before it. Dates as the commit shows
//!   them, in its own time zone. So `after:2024 before:2025` is all of 2024.
//! - `path:src/view.rs`: changed that file, or anything in a folder.
//! - `code:needle`: added or removed that text (`pickaxe.rs`), the slow one,
//!   so looked for last, among the commits the rest lets through.
//! - `regex:^fn \w+`: added or removed a line the regular expression
//!   matches, as `git log -G`; slow as `code:`. One that is not a regular
//!   expression (yet) is left out.
//!
//! A value with spaces goes in quotes: `author:"Dana Smith"`. Several
//! filters of one kind are either one (`author:a author:b`).

use std::collections::HashSet;
use std::ops::Range;

use anyhow::Result;
use gix::ObjectId;

use crate::git::RepoData;
use crate::worktree::run_git;

/// The filters there are, in the order they are offered.
pub const NAMES: [&str; 6] = ["author", "after", "before", "path", "code", "regex"];

/// A piece of the text: a word, or a filter with its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Bytes of the text, quotes included.
    pub range: Range<usize>,
    /// Which of `NAMES`, when it is a filter.
    pub filter: Option<&'static str>,
    /// The word, or the filter's value, without quotes.
    pub value: String,
}

/// The pieces of `text`, split at spaces outside quotes.
pub fn tokens(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let (mut end, mut quoted) = (start, false);
        while let Some(&(i, c)) = chars.peek() {
            if c.is_whitespace() && !quoted {
                break;
            }
            if c == '"' {
                quoted = !quoted;
            }
            end = i + c.len_utf8();
            chars.next();
        }
        tokens.push(token(text, start..end));
    }
    tokens
}

fn token(text: &str, range: Range<usize>) -> Token {
    let piece = &text[range.clone()];
    let named = piece.split_once(':').and_then(|(name, value)| NAMES.iter().find(|n| n.eq_ignore_ascii_case(name)).map(|&n| (n, value)));
    let (filter, value) = match named {
        Some((name, value)) => (Some(name), value),
        None => (None, piece),
    };
    Token { range, filter, value: value.replace('"', "") }
}

/// The token the cursor at byte `at` is in or just after, or an empty one
/// there when it is between words.
pub fn at_cursor(text: &str, at: usize) -> Token {
    tokens(text).into_iter().find(|t| t.range.start <= at && at <= t.range.end).unwrap_or(Token { range: at..at, filter: None, value: String::new() })
}

/// A filter as it is written in the box, quoted when the value needs it.
pub fn written(name: &str, value: &str) -> String {
    if value.contains(char::is_whitespace) { format!("{name}:\"{value}\"") } else { format!("{name}:{value}") }
}

/// What the filters ask for. Empty when there are none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    /// The name or email has one of them; in lower case unless `case`.
    pub authors: Vec<String>,
    /// Local seconds (time plus the commit's offset) from which commits are in.
    pub after: Option<i64>,
    /// Local seconds before which commits are in.
    pub before: Option<i64>,
    pub paths: Vec<String>,
    /// Texts a change added or removed, as typed.
    pub code: Vec<String>,
    /// Regular expressions an added or removed line matched, as typed.
    pub regex: Vec<String>,
    /// Authors, code and regular expressions in the case they were typed in.
    pub case: bool,
}

impl Filters {
    /// The filters in `text`, and the words that are not filters. A filter
    /// with no value, or a date that is not one, is left out: it is still
    /// being typed.
    pub fn parse(text: &str, case: bool) -> (Filters, Vec<String>) {
        let (mut filters, mut words) = (Filters::default(), Vec::new());
        for token in tokens(text) {
            let value = token.value.trim().to_string();
            match token.filter {
                None if !value.is_empty() => words.push(value),
                None => {}
                Some(_) if value.is_empty() => {}
                Some("author") => filters.authors.push(if case { value } else { value.to_lowercase() }),
                Some("path") => filters.paths.push(value.trim_start_matches("./").to_string()),
                // Spaces in it count, as in `code:"a = 1"`.
                Some("code") => filters.code.push(token.value.clone()),
                Some("regex") if crate::pickaxe::regex(&token.value, case).is_ok() => filters.regex.push(token.value.clone()),
                Some("regex") => {}
                Some(name) => {
                    let Some((start, _)) = date_range(&value) else { continue };
                    if name == "after" {
                        filters.after = Some(filters.after.map_or(start, |at| at.max(start)));
                    } else {
                        filters.before = Some(filters.before.map_or(start, |at| at.min(start)));
                    }
                }
            }
        }
        // Only when there are some: the case alone asks for nothing.
        filters.case = case && !filters.is_empty();
        (filters, words)
    }

    pub fn is_empty(&self) -> bool {
        self.authors.is_empty() && self.after.is_none() && self.before.is_none() && self.paths.is_empty() && self.code.is_empty() && self.regex.is_empty()
    }

    /// Whether a commit's time is in the dates asked for.
    pub fn dated(&self, seconds: i64, offset: i32) -> bool {
        let local = seconds + i64::from(offset);
        self.after.is_none_or(|after| local >= after) && self.before.is_none_or(|before| local < before)
    }

    /// Whether a name has one of the authors asked for (or there are none).
    pub fn name_has_author(&self, name: &str) -> bool {
        self.authors.is_empty() || self.authors.iter().any(|author| crate::search::find_case(name, author, 0, self.case).is_some())
    }

    /// The commits that changed one of the paths, from every branch, tag and
    /// HEAD, as `git log -- <paths>` lists them. `None` when there are no paths.
    pub fn path_commits(&self, repo: &RepoData) -> Result<Option<HashSet<usize>>> {
        if self.paths.is_empty() {
            return Ok(None);
        }
        let mut tips: Vec<String> = repo.local_branches.iter().chain(&repo.remote_branches).chain(&repo.tags).filter_map(|r| r.target).chain(repo.head_id).map(|id| id.to_string()).collect();
        tips.sort();
        tips.dedup();
        if tips.is_empty() {
            return Ok(Some(HashSet::new()));
        }
        // The tips come on stdin: there may be thousands, too many for a command line.
        let mut args = vec!["log", "--format=%H", "--stdin", "--"];
        args.extend(self.paths.iter().map(String::as_str));
        let out = run_git(&repo.path, &args, Some(tips.join("\n").as_bytes()))?;
        let ids = out.lines().filter_map(|line| ObjectId::from_hex(line.trim().as_bytes()).ok());
        Ok(Some(ids.filter_map(|id| repo.index_of.get(&id).copied()).collect()))
    }
}

/// The local seconds at which the day, month or year `text` starts, and the
/// next one does: "2024", "2024-03" or "2024-03-15".
pub fn date_range(text: &str) -> Option<(i64, i64)> {
    let parts: Vec<&str> = text.split('-').collect();
    let number = |part: &str, digits: usize| (part.len() == digits && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse::<i64>().ok()).flatten();
    let year = number(parts.first()?, 4)?;
    let (start, next) = match parts[1..] {
        [] => ((year, 1, 1), (year + 1, 1, 1)),
        [month] => {
            let month = number(month, 2).filter(|m| (1..=12).contains(m))?;
            ((year, month, 1), if month == 12 { (year + 1, 1, 1) } else { (year, month + 1, 1) })
        }
        [month, day] => {
            let (month, day) = (number(month, 2).filter(|m| (1..=12).contains(m))?, number(day, 2)?);
            if day < 1 || day > days_in_month(year, month) {
                return None;
            }
            let start = days_from_civil(year, month, day);
            return Some((start * 86_400, (start + 1) * 86_400));
        }
        _ => return None,
    };
    let seconds = |(y, m, d): (i64, i64, i64)| days_from_civil(y, m, d) * 86_400;
    Some((seconds(start), seconds(next)))
}

fn days_in_month(year: i64, month: i64) -> i64 {
    days_from_civil(year + i64::from(month == 12), if month == 12 { 1 } else { month + 1 }, 1) - days_from_civil(year, month, 1)
}

/// Days since 1970-01-01 of a date. Howard Hinnant's algorithm, the other
/// way from `git::civil_from_days`.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_spaces_outside_quotes() {
        let text = r#"fix author:"Dana Smith" Path:src/ after:"#;
        let found: Vec<(Option<&str>, String, &str)> = tokens(text).into_iter().map(|t| (t.filter, t.value, &text[t.range])).collect();
        assert_eq!(
            found,
            [
                (None, "fix".into(), "fix"),
                (Some("author"), "Dana Smith".into(), r#"author:"Dana Smith""#),
                (Some("path"), "src/".into(), "Path:src/"),
                (Some("after"), String::new(), "after:"),
            ]
        );
        // Not a filter: an unknown name, or a colon in a word.
        assert_eq!(tokens("http://x fixme:").iter().map(|t| t.filter).collect::<Vec<_>>(), [None, None]);
    }

    #[test]
    fn the_token_at_the_cursor() {
        let text = "fix auth";
        assert_eq!(at_cursor(text, 8).value, "auth");
        assert_eq!(at_cursor(text, 6).range, 4..8);
        assert_eq!(at_cursor(text, 3).value, "fix");
        assert_eq!(at_cursor("fix  x", 4), Token { range: 4..4, filter: None, value: String::new() });
        assert_eq!(at_cursor("", 0).range, 0..0);
    }

    #[test]
    fn writes_quotes_only_when_needed() {
        assert_eq!(written("author", "dana"), "author:dana");
        assert_eq!(written("author", "Dana Smith"), r#"author:"Dana Smith""#);
    }

    #[test]
    fn parses_filters_and_leaves_the_words() {
        let (filters, words) = Filters::parse(r#"Fix author:Dana after:2024-03 before:2024-04-02 path:./src/ "two words" author:"Lee B" code:"x = 1""#, false);
        assert_eq!(filters.code, ["x = 1"]);
        assert_eq!(words, ["Fix", "two words"]);
        assert_eq!(filters.authors, ["dana", "lee b"]);
        assert_eq!(filters.paths, ["src/"]);
        assert_eq!(filters.after, Some(days_from_civil(2024, 3, 1) * 86_400));
        assert_eq!(filters.before, Some(days_from_civil(2024, 4, 2) * 86_400));
        // Still being typed: nothing yet.
        assert!(Filters::parse("after: before:2024-1 author: regex:fn( regex:", false).0.is_empty());
        assert_eq!(Filters::parse(r#"regex:"^fn \w+\(" regex:x"#, false).0.regex, [r"^fn \w+\(", "x"]);
        assert_eq!(Filters::parse("author:Dana", true).0.authors, ["Dana"], "as typed when the case counts");
        // The narrowest dates win.
        let (filters, _) = Filters::parse("after:2020 after:2022 before:2025 before:2023", false);
        assert_eq!((filters.after, filters.before), (Some(days_from_civil(2022, 1, 1) * 86_400), Some(days_from_civil(2023, 1, 1) * 86_400)));
    }

    #[test]
    fn dates_are_days_months_or_years() {
        let day = |y, m, d| days_from_civil(y, m, d) * 86_400;
        assert_eq!(date_range("2024"), Some((day(2024, 1, 1), day(2025, 1, 1))));
        assert_eq!(date_range("2024-12"), Some((day(2024, 12, 1), day(2025, 1, 1))));
        assert_eq!(date_range("2024-02-29"), Some((day(2024, 2, 29), day(2024, 3, 1))));
        for wrong in ["", "24", "2024-2", "2024-13", "2023-02-29", "2024-01-32", "2024-01-01-01", "abcd"] {
            assert_eq!(date_range(wrong), None, "{wrong}");
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(crate::git::civil_from_days(days_from_civil(2000, 2, 29)), (2000, 2, 29));
    }

    #[test]
    fn dated_by_the_commits_own_time_zone() {
        let (filters, _) = Filters::parse("after:2024-03-15 before:2024-03-16", false);
        let midnight = days_from_civil(2024, 3, 15) * 86_400;
        // 23:30 UTC on the 14th is the 15th at UTC+1.
        assert!(filters.dated(midnight - 1800, 3600));
        assert!(!filters.dated(midnight - 1800, 0));
        assert!(filters.dated(midnight + 86_399, 0));
        assert!(!filters.dated(midnight + 86_400, 0));
    }
}
