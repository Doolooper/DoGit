//! What the history search offers under its box while typing: the filters
//! there are, and then values for the one being typed (authors, files and
//! folders, dates). UI-free.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use crate::filters::{self, NAMES, Token};
use crate::git::{CommitInfo, civil_from_days};
use crate::search::find;

/// At most this many rows are offered; typing more narrows them.
pub const MOST: usize = 8;

/// A word shorter than this is not taken for the start of a filter's name.
const NAME_FROM: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    /// Shown beside it, weaker.
    pub hint: String,
    /// What takes the place of the word at the cursor; `None` for a row that
    /// only explains.
    pub insert: Option<String>,
}

/// What values are offered from.
#[derive(Default)]
pub struct Sources {
    /// Author names, most commits first.
    pub authors: Vec<String>,
    /// Files and folders (ending in `/`) of the checked-out commit, sorted;
    /// `None` while they are read.
    pub paths: Option<Vec<String>>,
    /// Days since 1970-01-01, today.
    pub today: i64,
}

/// Author names, the ones with most commits first.
pub fn authors(commits: &[CommitInfo]) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for commit in commits {
        *counts.entry(commit.author_name.as_str()).or_default() += 1;
    }
    let mut authors: Vec<(&str, usize)> = counts.into_iter().filter(|(name, _)| !name.is_empty()).collect();
    authors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    authors.into_iter().map(|(name, _)| name.to_string()).collect()
}

/// The files of a tree, with every folder they are in, sorted.
pub fn with_folders(files: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut all = BTreeSet::new();
    for file in files {
        for (i, _) in file.match_indices('/') {
            all.insert(file[..=i].to_string());
        }
        all.insert(file);
    }
    all.into_iter().collect()
}

/// The bytes of `text` a picked row replaces, and the rows, for the cursor
/// at byte `at`.
pub fn suggest(text: &str, at: usize, sources: &Sources) -> (Range<usize>, Vec<Suggestion>) {
    let token = filters::at_cursor(text, at);
    let rows = match token.filter {
        None if text.trim().is_empty() => NAMES.iter().map(|name| name_row(name)).collect(),
        None => names(&token),
        Some("author") => authors_for(&token.value, &sources.authors),
        Some("code") => vec![Suggestion { label: "Text a change added or removed".into(), hint: "quote it if it has spaces".into(), insert: None }],
        Some("regex") => vec![regex_row(&token.value)],
        Some("path") => match &sources.paths {
            Some(paths) => paths_for(&token.value, paths),
            None => vec![Suggestion { label: "Reading the files…".into(), hint: String::new(), insert: None }],
        },
        Some(name) => dates(name, &token.value, sources.today),
    };
    (token.range, rows)
}

fn name_row(name: &str) -> Suggestion {
    let hint = match name {
        "author" => "name or email",
        "after" => "on or after a date",
        "before" => "before a date",
        "path" => "changed a file or folder",
        "regex" => "added or removed a line it matches (slower)",
        _ => "added or removed text in a change (slower)",
    };
    Suggestion { label: format!("{name}:"), hint: hint.into(), insert: Some(format!("{name}:")) }
}

/// What `regex:` takes, or what is wrong with what is typed so far.
fn regex_row(value: &str) -> Suggestion {
    let wrong = (!value.is_empty()).then(|| crate::pickaxe::regex(value, false).err()).flatten();
    let label = match &wrong {
        // The last line of the error says what is wrong.
        Some(error) => format!("Not a regular expression yet: {}", error.to_string().lines().last().unwrap_or_default().trim_start_matches("error: ")),
        None => "A regular expression an added or removed line matches".into(),
    };
    Suggestion { label, hint: "as git log -G; quote it if it has spaces".into(), insert: None }
}

/// The filters whose names start with the word.
fn names(token: &Token) -> Vec<Suggestion> {
    let word = token.value.to_lowercase();
    if word.chars().count() < NAME_FROM {
        return Vec::new();
    }
    NAMES.iter().filter(|name| name.starts_with(&word)).map(|name| name_row(name)).collect()
}

fn authors_for(typed: &str, authors: &[String]) -> Vec<Suggestion> {
    let typed = typed.to_lowercase();
    let picked = authors.iter().filter(|name| typed.is_empty() || find(name, &typed, 0).is_some());
    picked.take(MOST).map(|name| Suggestion { label: name.clone(), hint: String::new(), insert: Some(filters::written("author", name) + " ") }).collect()
}

/// What is in the folder typed so far, a level at a time; else the paths
/// that have what was typed anywhere, shortest first.
fn paths_for(typed: &str, paths: &[String]) -> Vec<Suggestion> {
    let lower = typed.to_lowercase();
    let starts = |path: &str| path.len() > typed.len() && path.get(..typed.len()).is_some_and(|start| start.eq_ignore_ascii_case(typed));
    let next_level = |path: &&String| starts(path) && path[typed.len()..].trim_end_matches('/').find('/').is_none();
    let mut picked: Vec<&String> = paths.iter().filter(next_level).collect();
    if picked.is_empty() && !typed.is_empty() {
        picked = paths.iter().filter(|path| find(path, &lower, 0).is_some()).collect();
        picked.sort_by_key(|path| (path.len(), path.as_str()));
    }
    // Folders first, as they lead on.
    picked.sort_by_key(|path| !path.ends_with('/'));
    let row = |path: &String| {
        // A folder takes no space after it: what is in it is offered next.
        let insert = filters::written("path", path) + if path.ends_with('/') { "" } else { " " };
        Suggestion { label: path.clone(), hint: if path.ends_with('/') { "folder".into() } else { String::new() }, insert: Some(insert) }
    };
    picked.into_iter().take(MOST).map(row).collect()
}

fn dates(name: &str, typed: &str, today: i64) -> Vec<Suggestion> {
    let day = |days: i64| {
        let (y, m, d) = civil_from_days(days);
        format!("{y:04}-{m:02}-{d:02}")
    };
    let (year, _, _) = civil_from_days(today);
    let picks = [
        (day(today), "today"),
        (day(today - 7), "a week ago"),
        (day(today - 30), "a month ago"),
        (day(today - 365), "a year ago"),
        (format!("{year:04}"), "this year"),
    ];
    let mut rows = vec![Suggestion { label: "2024, 2024-03 or 2024-03-15".into(), hint: "a year, month or day".into(), insert: None }];
    let fits = picks.into_iter().filter(|(date, _)| date.starts_with(typed) && date != typed);
    rows.extend(fits.map(|(date, hint)| Suggestion { label: date.clone(), hint: hint.into(), insert: Some(filters::written(name, &date) + " ") }));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::days_from_civil;

    fn sources() -> Sources {
        Sources {
            authors: vec!["Grace Hopper".into(), "Ada".into(), "Linus".into()],
            paths: Some(with_folders(["src/view.rs", "src/changes/lines.rs", "README.md", "docs/STEPS.md"].map(String::from))),
            today: days_from_civil(2026, 12, 17),
        }
    }

    fn labels(text: &str) -> Vec<String> {
        suggest(text, text.len(), &sources()).1.into_iter().map(|row| row.label).collect()
    }

    #[test]
    fn an_empty_box_offers_every_filter() {
        assert_eq!(labels(""), ["author:", "after:", "before:", "path:", "code:", "regex:"]);
        assert_eq!(labels("  "), ["author:", "after:", "before:", "path:", "code:", "regex:"]);
        assert_eq!(labels("co"), ["code:"]);
        assert_eq!(suggest("code:", 5, &sources()).1[0].insert, None, "only explains");
        assert_eq!(labels("re"), ["regex:"]);
        assert_eq!(labels("regex:^fn"), ["A regular expression an added or removed line matches"]);
        assert_eq!(labels("regex:fn("), ["Not a regular expression yet: unclosed group"]);
    }

    #[test]
    fn the_start_of_a_name_offers_its_filters() {
        assert_eq!(labels("fix au"), ["author:"]);
        assert_eq!(labels("AF"), ["after:"]);
        assert!(labels("fix a").is_empty(), "one letter is a word");
        assert!(labels("fix").is_empty());
        assert!(labels("fix ").is_empty(), "between words");
        // The word at the cursor, not the last one.
        let (range, rows) = suggest("pa fix", 2, &sources());
        assert_eq!((range, rows[0].insert.as_deref()), (0..2, Some("path:")));
    }

    #[test]
    fn authors_most_commits_first_and_quoted() {
        assert_eq!(labels("author:"), ["Grace Hopper", "Ada", "Linus"]);
        assert_eq!(labels("author:IN"), ["Linus"]);
        let (range, rows) = suggest("fix author:hop", 14, &sources());
        assert_eq!((range, rows[0].insert.as_deref()), (4..14, Some("author:\"Grace Hopper\" ")));
        assert_eq!(authors(&[]), Vec::<String>::new());
    }

    #[test]
    fn paths_a_folder_at_a_time() {
        assert_eq!(with_folders(["a/b/c.rs".to_string()]), ["a/", "a/b/", "a/b/c.rs"]);
        assert_eq!(labels("path:"), ["docs/", "src/", "README.md"]);
        assert_eq!(labels("path:src/"), ["src/changes/", "src/view.rs"]);
        assert_eq!(labels("path:SRC/v"), ["src/view.rs"]);
        // Not the start of a path: anywhere, shortest first.
        assert_eq!(labels("path:lines"), ["src/changes/lines.rs"]);
        assert_eq!(labels("path:steps"), ["docs/STEPS.md"]);
        let rows = suggest("path:src/", 9, &sources()).1;
        assert_eq!(rows.iter().map(|row| row.insert.as_deref()).collect::<Vec<_>>(), [Some("path:src/changes/"), Some("path:src/view.rs ")]);
        let reading = Sources { paths: None, ..sources() };
        assert_eq!(suggest("path:", 5, &reading).1[0].insert, None);
    }

    #[test]
    fn dates_explained_and_offered() {
        let rows = suggest("after:", 6, &sources()).1;
        assert_eq!(rows[0].insert, None, "how to write one");
        assert_eq!(
            rows[1..].iter().map(|row| (row.label.as_str(), row.hint.as_str())).collect::<Vec<_>>(),
            [("2026-12-17", "today"), ("2026-12-10", "a week ago"), ("2026-11-17", "a month ago"), ("2025-12-17", "a year ago"), ("2026", "this year")]
        );
        assert_eq!(rows[2].insert.as_deref(), Some("after:2026-12-10 "));
        assert_eq!(labels("before:2025"), ["2024, 2024-03 or 2024-03-15", "2025-12-17"]);
    }
}
