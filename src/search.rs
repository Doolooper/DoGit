//! Searching the loaded history (step 28): which commits match what was
//! typed, and where in a row's texts, for highlighting.
//!
//! A query is split at spaces and every word must be found, ignoring case,
//! in the commit's summary, its author's name, one of its branch and tag
//! names, or at the start of its hash; if asked, also in the rest of its
//! message, which is not in memory. Only a word that is nowhere like that is
//! looked for by its letters ("tlbr" for "toolbar"). Filters (`author:`,
//! `after:`, `before:`, `path:`, in `filters.rs`) narrow the commits first.
//! UI-free.

use std::collections::HashSet;

use gix::ObjectId;

use crate::filters::Filters;
use crate::fuzzy::similar;
use crate::git::{self, CommitInfo, Messages, RepoData};
use crate::pickaxe::Wanted;
use crate::stop::Stop;

/// Fewer hex digits than this are not looked up as a hash (git's own minimum
/// for a short hash); "fe" would match one commit in 256.
const MIN_HASH: usize = 4;

/// Fewer letters than this are in order in too many texts to say anything.
const MIN_SIMILAR: usize = 3;

/// Up to this many rows are searched at once, in well under a frame; more
/// go to a background thread.
pub const INLINE_ROWS: usize = 20_000;

/// What to look for: the words typed, in lower case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    words: Vec<Word>,
    /// Look in whole messages.
    messages: bool,
    filters: Filters,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    /// In lower case, unless the case must match.
    text: String,
    by: By,
    case: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// As it was typed.
    Text,
    /// Its letters in one word, as no commit has it as it was typed.
    Letters,
    /// Its letters in words near each other, as no word has them all.
    Across,
}

impl Word {
    /// Byte offsets of the letters of its matches in `text`, ascending.
    fn marks(&self, text: &str) -> Vec<usize> {
        if self.by != By::Text {
            return similar(&self.text, text, self.by == By::Across).unwrap_or_default();
        }
        let (mut marks, mut from) = (Vec::new(), 0);
        while let Some((start, end)) = find_case(text, &self.text, from, self.case) {
            marks.extend(text[start..end].char_indices().map(|(i, _)| start + i));
            from = end;
        }
        marks
    }

    fn is_in(&self, text: &str) -> bool {
        match self.by {
            By::Text => find_case(text, &self.text, 0, self.case).is_some(),
            by => similar(&self.text, text, by == By::Across).is_some(),
        }
    }

    fn is_in_commit(&self, commit: &CommitInfo) -> bool {
        // A hash is the same in either case.
        self.is_in(&commit.summary) || self.is_in(&commit.author_name) || self.by == By::Text && hash_starts_with(commit.id, &self.text.to_ascii_lowercase())
    }

    /// The commits with a branch or tag that has it. Few have any.
    fn named(&self, repo: &RepoData) -> HashSet<usize> {
        let hits = repo.labels.iter().filter(|(_, labels)| labels.iter().any(|l| self.is_in(&l.name)));
        hits.filter_map(|(id, _)| repo.index_of.get(id).copied()).collect()
    }
}

impl Query {
    /// `None` when there is nothing to look for. With `messages` it looks in
    /// whole messages, which have to be read: not for a search in a frame.
    #[cfg(test)]
    pub fn parse(text: &str, messages: bool) -> Option<Query> {
        Self::parse_case(text, messages, false)
    }

    /// As `parse`; with `case`, what is typed must be found in the same case.
    pub fn parse_case(text: &str, messages: bool, case: bool) -> Option<Query> {
        let (filters, words) = Filters::parse(text, case);
        let word = |word: &str| Word { text: if case { word.to_string() } else { word.to_lowercase() }, by: By::Text, case };
        let words: Vec<Word> = words.iter().flat_map(|words| words.split_whitespace()).map(word).collect();
        (!words.is_empty() || !filters.is_empty()).then_some(Query { words, messages, filters })
    }

    /// Whether it reads commits or asks git, which is not for a frame.
    pub fn reads(&self) -> bool {
        self.messages || !self.filters.authors.is_empty() || !self.filters.paths.is_empty() || self.looks_in_changes()
    }

    /// Whether it looks in the changes, which takes seconds on a large history.
    pub fn looks_in_changes(&self) -> bool {
        !self.filters.code.is_empty() || !self.filters.regex.is_empty()
    }

    /// Indices into `repo.commits` of the matching commits, in history order.
    /// Looks only at `rows` (ascending) when given, else at every commit.
    ///
    /// When there are none, words that none of them has are looked for by
    /// their letters instead, and from then on the query is for those.
    ///
    /// Once `stop` is set nobody waits for the answer, which is then any.
    pub fn run(&mut self, repo: &RepoData, rows: Option<&[usize]>, stop: &Stop) -> Vec<usize> {
        self.run_in_parts(repo, rows, stop, &|_, _, _| {})
    }

    /// As `run`; while it looks in the changes, `part` hears now and then
    /// what it found so far, and how many commits of how many it looked at.
    pub fn run_in_parts(&mut self, repo: &RepoData, rows: Option<&[usize]>, stop: &Stop, part: &(dyn Fn(&[usize], usize, usize) + Sync)) -> Vec<usize> {
        if !self.looks_in_changes() {
            return self.run_in_memory(repo, rows, stop);
        }
        // The rest first, as it is quick and leaves fewer to look at.
        let mut rest = Query { filters: Filters { code: Vec::new(), regex: Vec::new(), ..self.filters.clone() }, ..self.clone() };
        let candidates = if rest.words.is_empty() && rest.filters.is_empty() {
            rows.map_or_else(|| (0..repo.commits.len()).collect(), <[usize]>::to_vec)
        } else {
            let found = rest.run_in_memory(repo, rows, stop);
            self.words = rest.words;
            found
        };
        // Several texts and regular expressions are either one.
        let texts = self.filters.code.iter().cloned().map(Wanted::Text);
        let wanted: Vec<Wanted> = texts.chain(self.filters.regex.iter().cloned().map(Wanted::Regex)).collect();
        let mut found: Vec<usize> = Vec::new();
        for (n, one) in wanted.iter().enumerate() {
            let before = found.clone();
            let (total, done) = (candidates.len() * wanted.len(), candidates.len() * n);
            let more = crate::pickaxe::find(repo, &candidates, one, self.filters.case, stop, &|part_found, looked| {
                let mut so_far: Vec<usize> = before.iter().chain(part_found).copied().collect();
                so_far.sort_unstable();
                so_far.dedup();
                part(&so_far, done + looked, total);
            });
            found.extend(more);
            found.sort_unstable();
            found.dedup();
        }
        found
    }

    fn run_in_memory(&mut self, repo: &RepoData, rows: Option<&[usize]>, stop: &Stop) -> Vec<usize> {
        let filtered;
        let rows = if self.filters.is_empty() {
            rows
        } else {
            filtered = self.filtered(repo, rows, stop);
            if self.words.is_empty() {
                return filtered;
            }
            Some(&filtered[..])
        };
        let found = self.matching(repo, rows, stop);
        // By letters means in any case: not when the case must match.
        if !found.is_empty() || self.words.iter().any(|word| word.case) {
            return found;
        }
        let messages = self.messages;
        let anywhere = |word: &Word| {
            if messages && word.by == By::Text {
                return !Query { words: vec![word.clone()], messages, filters: Filters::default() }.matching(repo, rows, stop).is_empty();
            }
            let named = word.named(repo);
            let has = |i: usize| named.contains(&i) || word.is_in_commit(&repo.commits[i]);
            rows.map_or_else(|| (0..repo.commits.len()).any(has), |rows| rows.iter().copied().any(has))
        };
        let (alone, mut changed) = (self.words.len() == 1, false);
        for word in &mut self.words {
            if word.text.chars().count() < MIN_SIMILAR || !alone && anywhere(word) {
                continue;
            }
            changed = true;
            word.by = By::Letters;
            if !anywhere(word) {
                word.by = By::Across;
            }
        }
        if changed { self.matching(repo, rows, stop) } else { found }
    }

    /// The words that were found by their letters only, as typed but in lower case.
    pub fn by_letters(&self) -> Vec<&str> {
        self.words.iter().filter(|word| word.by != By::Text).map(|word| word.text.as_str()).collect()
    }

    fn matching(&self, repo: &RepoData, rows: Option<&[usize]>, stop: &Stop) -> Vec<usize> {
        if self.messages {
            let all: Vec<usize>;
            let rows = match rows {
                Some(rows) => rows,
                None => {
                    all = (0..repo.commits.len()).collect();
                    &all
                }
            };
            return self.matching_messages(repo, rows, stop);
        }
        let named: Vec<HashSet<usize>> = self.words.iter().map(|word| word.named(repo)).collect();
        let matches = |&i: &usize| {
            let commit = &repo.commits[i];
            self.words.iter().zip(&named).all(|(word, named)| word.is_in_commit(commit) || named.contains(&i))
        };
        match rows {
            Some(rows) => rows.iter().copied().filter(matches).collect(),
            None => (0..repo.commits.len()).filter(matches).collect(),
        }
    }

    /// On all cores, as the commits are read again for this.
    fn matching_messages(&self, repo: &RepoData, rows: &[usize], stop: &Stop) -> Vec<usize> {
        let named: Vec<HashSet<usize>> = self.words.iter().map(|word| word.named(repo)).collect();
        reading(repo, rows, stop, |messages, i| {
            let commit = &repo.commits[i];
            let mut left = self.words.iter().zip(&named).filter(|(word, named)| !word.is_in_commit(commit) && !named.contains(&i)).map(|(word, _)| word).peekable();
            if left.peek().is_none() {
                return true;
            }
            let Some(message) = messages.read(commit.id) else { return false };
            left.all(|word| word.by == By::Text && word.is_in(&message))
        })
    }

    /// Of `rows` (else every commit), those the filters let through, in order.
    /// An author's email is read only when the name does not have it.
    fn filtered(&self, repo: &RepoData, rows: Option<&[usize]>, stop: &Stop) -> Vec<usize> {
        let filters = &self.filters;
        // A failed git is in the error log; nothing then changed the paths.
        let paths = filters.path_commits(repo).unwrap_or_else(|_| Some(HashSet::new()));
        let quick = |&i: &usize| {
            let commit = &repo.commits[i];
            filters.dated(commit.time_seconds, commit.time_offset) && paths.as_ref().is_none_or(|paths| paths.contains(&i))
        };
        let quick: Vec<usize> = match rows {
            Some(rows) => rows.iter().copied().filter(quick).collect(),
            None => (0..repo.commits.len()).filter(quick).collect(),
        };
        if filters.authors.is_empty() {
            return quick;
        }
        reading(repo, &quick, stop, |messages, i| {
            let commit = &repo.commits[i];
            filters.name_has_author(&commit.author_name) || messages.author_email(commit.id).is_some_and(|email| filters.authors.iter().any(|author| find_case(&email, author, 0, filters.case).is_some()))
        })
    }

    /// As `marks`, for the message of a commit: nothing unless it was looked
    /// in, and then only what is there as it was typed.
    pub fn message_marks(&self, message: &str) -> Vec<usize> {
        let mut words = self.clone();
        words.words.retain(|word| word.by == By::Text);
        if self.messages { words.marks(message) } else { Vec::new() }
    }

    /// Byte offsets of the characters of `text` that match, ascending.
    pub fn marks(&self, text: &str) -> Vec<usize> {
        let mut marks: Vec<usize> = self.words.iter().flat_map(|word| word.marks(text)).collect();
        marks.sort_unstable();
        marks.dedup();
        marks
    }

    /// As `marks`, for a shown short hash of `id`.
    pub fn hash_marks(&self, id: ObjectId, shown: usize) -> Vec<usize> {
        let longest = self.words.iter().map(|word| word.text.as_str()).filter(|word| hash_starts_with(id, word)).map(str::len).max();
        (0..longest.unwrap_or(0).min(shown)).collect()
    }
}

/// The `rows` for which `keep` says yes, in order, reading commits on all
/// cores. Once `stop` is set the answer is any.
fn reading(repo: &RepoData, rows: &[usize], stop: &Stop, keep: impl Fn(&mut Messages, usize) -> bool + Sync) -> Vec<usize> {
    let keep = &keep;
    let search = |rows: &[usize]| {
        let mut messages = Messages::new(&repo.handle);
        rows.iter().copied().take_while(|_| !stop.is_set()).filter(|&i| keep(&mut messages, i)).collect::<Vec<usize>>()
    };
    let chunk = rows.len().div_ceil(git::threads()).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = rows.chunks(chunk).map(|part| scope.spawn(move || search(part))).collect();
        workers.into_iter().flat_map(|worker| worker.join().expect("search thread panicked")).collect()
    })
}

/// The row Enter goes to from `at` among `len` matches: the next one, or the
/// previous with `back`, going around at the ends.
pub fn step(at: Option<usize>, len: usize, back: bool) -> Option<usize> {
    match (at, len) {
        (_, 0) => None,
        (None, _) => Some(if back { len - 1 } else { 0 }),
        (Some(at), _) => Some((at + if back { len - 1 } else { 1 }) % len),
    }
}

/// Is `word` (lower case) the start of the hash, and long enough to mean one?
fn hash_starts_with(id: ObjectId, word: &str) -> bool {
    let bytes = id.as_bytes();
    if word.len() < MIN_HASH || word.len() > bytes.len() * 2 {
        return false;
    }
    word.bytes().enumerate().all(|(i, c)| {
        let nibble = if i % 2 == 0 { bytes[i / 2] >> 4 } else { bytes[i / 2] & 15 };
        c == b"0123456789abcdef"[usize::from(nibble)]
    })
}

/// As `find`, or with `case` where `text` has `word` as it is.
pub fn find_case(text: &str, word: &str, from: usize, case: bool) -> Option<(usize, usize)> {
    if case {
        return text[from..].find(word).map(|at| (from + at, from + at + word.len()));
    }
    find(text, word, from)
}

/// The first place at or after byte `from` where `text` has `word` (lower
/// case), ignoring case, as a byte range.
pub fn find(text: &str, word: &str, from: usize) -> Option<(usize, usize)> {
    if word.is_ascii() {
        // ASCII bytes are never part of another character in UTF-8, so bytes will do.
        let (text, word) = (text.as_bytes(), word.as_bytes());
        let (&first, last_start) = (word.first()?, text.len().checked_sub(word.len())?);
        return (from..=last_start)
            .find(|&i| text[i].to_ascii_lowercase() == first && text[i..i + word.len()].eq_ignore_ascii_case(word))
            .map(|i| (i, i + word.len()));
    }
    text[from..].char_indices().find_map(|(i, _)| {
        let start = from + i;
        prefix_len(&text[start..], word).map(|len| (start, start + len))
    })
}

/// How many bytes of `text` its start needs to spell `word` in lower case.
fn prefix_len(text: &str, word: &str) -> Option<usize> {
    let mut left = word.chars();
    for (i, c) in text.char_indices() {
        if left.as_str().is_empty() {
            return Some(i);
        }
        for lower in c.to_lowercase() {
            if left.next() != Some(lower) {
                return None;
            }
        }
    }
    left.as_str().is_empty().then_some(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    fn query(text: &str) -> Query {
        Query::parse(text, false).unwrap()
    }

    fn run(mut query: Query, repo: &RepoData, rows: Option<&[usize]>) -> Vec<usize> {
        query.run(repo, rows, &Stop::default())
    }

    #[test]
    fn finds_ignoring_case_in_any_script() {
        assert_eq!(find("Fix the Toolbar", "toolbar", 0), Some((8, 15)));
        assert_eq!(find("Fix the Toolbar", "toolbars", 0), None);
        assert_eq!(find("aXax", "ax", 1), Some((2, 4)));
        assert_eq!(find("", "a", 0), None);
        // An ASCII word after wider characters, and a word with them.
        assert_eq!(find("Größe: Fix", "fix", 0), Some((9, 12)));
        assert_eq!(find("Die GRÖßE", "größe", 0), Some((4, 11)));
        assert_eq!(find("Die GRÖßE", "größen", 0), None);
    }

    #[test]
    fn marks_every_match_of_every_word() {
        assert_eq!(query("ab b").marks("ab xAB"), [0, 1, 4, 5]);
        assert_eq!(query("ö").marks("Öö"), [0, 2]);
        assert!(query("zz").marks("ab").is_empty());
        assert!(Query::parse("  ", true).is_none());
    }

    #[test]
    fn hashes_match_by_prefix_from_four_digits() {
        let id = ObjectId::from_hex(b"0123abcd00000000000000000000000000000000").unwrap();
        assert_eq!(query("0123").hash_marks(id, 8), [0, 1, 2, 3]);
        assert_eq!(query("0123ABCD000").hash_marks(id, 8).len(), 8);
        assert_eq!(query(&id.to_string()).hash_marks(id, 8).len(), 8);
        assert!(query("012").hash_marks(id, 8).is_empty(), "too short");
        assert!(query("123a").hash_marks(id, 8).is_empty(), "not at the start");
        assert!(query(&format!("{id}0")).hash_marks(id, 8).is_empty(), "longer than a hash");
    }

    #[test]
    fn enter_goes_around() {
        assert_eq!(step(None, 3, false), Some(0));
        assert_eq!(step(None, 3, true), Some(2));
        assert_eq!(step(Some(2), 3, false), Some(0));
        assert_eq!(step(Some(0), 3, true), Some(2));
        assert_eq!(step(Some(1), 3, true), Some(0));
        assert_eq!(step(None, 0, false), None);
    }

    #[test]
    fn searches_summary_author_hash_and_refs() {
        let (_tmp, repo) = temp_repo();
        let commit = |summary: &str, author: &str| {
            git(&repo, &["commit", "-q", "--allow-empty", "-m", summary, "--author", &format!("{author} <a@example.invalid>")]);
        };
        commit("Add the toolbar", "Ada");
        commit("Fix a crash", "Grace");
        git(&repo, &["tag", "v1-toolbar"]);
        commit("Fix the Toolbar", "Grace");
        let data = crate::git::load(&repo).unwrap();
        let found = |text: &str, rows: Option<&[usize]>| -> Vec<&str> {
            run(query(text), &data, rows).into_iter().map(|i| data.commits[i].summary.as_str()).collect()
        };
        // The middle one by its tag.
        assert_eq!(found("toolbar", None), ["Fix the Toolbar", "Fix a crash", "Add the toolbar"]);
        assert_eq!(found("grace crash", None), ["Fix a crash"], "every word, in any field");
        assert_eq!(found("ada crash", None), [""; 0]);
        assert_eq!(found("main", None), ["Fix the Toolbar"]);
        assert_eq!(found("toolbar", Some(&[1, 2])), ["Fix a crash", "Add the toolbar"]);
        // By letters only what is nowhere as typed: "tool" keeps its own matches.
        assert_eq!(found("tlbr", None), ["Fix the Toolbar", "Fix a crash", "Add the toolbar"]);
        assert_eq!(found("tlbr grace fix", None), ["Fix the Toolbar", "Fix a crash"]);
        assert_eq!(found("grc", Some(&[1, 2])), ["Fix a crash"], "an author");
        assert_eq!(found("crash", Some(&[0, 2])), [""; 0]);
        assert_eq!(found("fixtool", None), ["Fix the Toolbar"], "across words");
        assert_eq!(found("tb", None), [""; 0], "too short");
        assert_eq!(found("olbr", None), [""; 0]);
        let mut near = query("Tlbr grace");
        near.run(&data, None, &Stop::default());
        assert_eq!((near.by_letters(), near.marks("Grace: toolbar")), (vec!["tlbr"], vec![0, 1, 2, 3, 4, 7, 10, 11, 13]));
        let mut exact = query("grace ada");
        assert!(exact.run(&data, None, &Stop::default()).is_empty() && exact.by_letters().is_empty(), "both are there, only not together");
        let hash = data.commits[1].id.to_string();
        assert_eq!(found(&hash[..12], None), ["Fix a crash"]);
        // In the case typed: no letters then, and a hash in either case.
        let cased = |text: &str| -> Vec<&str> {
            let query = Query::parse_case(text, false, true).unwrap();
            run(query, &data, None).into_iter().map(|i| data.commits[i].summary.as_str()).collect()
        };
        assert_eq!(cased("Toolbar"), ["Fix the Toolbar"]);
        assert_eq!(cased("toolbar"), ["Fix a crash", "Add the toolbar"], "and the tag");
        assert_eq!(cased("grace"), [""; 0]);
        assert_eq!(cased("tlbr"), [""; 0], "not by letters");
        assert_eq!(cased(&hash[..12].to_uppercase()), ["Fix a crash"]);
        assert_eq!(query("Toolbar").marks("toolbar Toolbar"), [0, 1, 2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14]);
        assert_eq!(Query::parse_case("Toolbar", false, true).unwrap().marks("toolbar Toolbar"), [8, 9, 10, 11, 12, 13, 14]);
    }

    #[test]
    fn filters_by_author_dates_and_path() {
        let (_tmp, repo) = temp_repo();
        let commit = |summary: &str, author: &str, date: &str, file: Option<&str>| {
            if let Some(file) = file {
                std::fs::create_dir_all(repo.join(file).parent().unwrap()).unwrap();
                std::fs::write(repo.join(file), summary).unwrap();
                git(&repo, &["add", "-A"]);
            }
            let author = format!("--author={author}");
            let date = format!("--date={date}");
            git(&repo, &["commit", "-q", "--allow-empty", "-m", summary, &author, &date]);
        };
        commit("one", "Ada Lovelace <ada@math.invalid>", "2023-12-31T23:30:00+01:00", Some("src/a.rs"));
        commit("two", "Grace <g@navy.invalid>", "2024-03-15T10:00:00+00:00", Some("docs/b.md"));
        commit("three", "Grace <g@navy.invalid>", "2024-07-01T10:00:00+00:00", Some("src/c.rs"));
        commit("fix four", "Ada Lovelace <ada@math.invalid>", "2025-01-01T00:00:00-05:00", None);
        let data = crate::git::load(&repo).unwrap();
        let found = |text: &str| -> Vec<&str> {
            let query = query(text);
            assert!(query.reads() || !text.contains("author:") && !text.contains("path:") && !text.contains("code:"));
            run(query, &data, None).into_iter().map(|i| data.commits[i].summary.as_str()).collect()
        };
        assert_eq!(found("author:grace"), ["three", "two"]);
        assert_eq!(found("author:navy"), ["three", "two"], "by email");
        assert_eq!(found(r#"author:"ada lovelace" fix"#), ["fix four"]);
        assert_eq!(found("author:grace author:math.inv"), ["fix four", "three", "two", "one"], "either author");
        // Dates as each commit shows them: "one" is on the 31st of December.
        assert_eq!(found("after:2024"), ["fix four", "three", "two"]);
        assert_eq!(found("before:2024"), ["one"]);
        assert_eq!(found("after:2024-03 before:2024-04"), ["two"]);
        assert_eq!(found("after:2024-03-16 before:2025"), ["three"]);
        assert_eq!(found("before:2025-01-01"), ["three", "two", "one"], "the 1st of January at -05:00");
        assert_eq!(found("path:src/"), ["three", "one"]);
        assert_eq!(found("path:docs/b.md path:src/a.rs"), ["two", "one"]);
        assert_eq!(found("path:src author:grace"), ["three"]);
        assert_eq!(found("path:nowhere"), [""; 0]);
        // In the changes, among what the rest lets through.
        assert_eq!(found("code:ONE"), ["one"]);
        assert_eq!(found("code:o"), ["two", "one"], "the summary is what each file has");
        assert_eq!(found("code:o author:grace"), ["two"]);
        assert_eq!(found("code:o code:zzz before:2024"), ["one"], "either text");
        assert_eq!(found("regex:^o.e$"), ["one"]);
        assert_eq!(found("regex:^T regex:zzz"), ["three", "two"], "either one, in any case");
        assert_eq!(found("regex:^t code:one"), ["three", "two", "one"], "or a text");
        assert!(Query::parse("regex:(", false).is_none(), "not yet a regular expression");
        let cased = |text: &str| -> Vec<usize> { run(Query::parse_case(text, false, true).unwrap(), &data, None) };
        assert!(cased("author:grace").is_empty() && cased("code:ONE").is_empty() && cased("regex:^T").is_empty());
        assert_eq!(cased("author:Grace").len(), 2);
        // Only on the rows shown.
        assert_eq!(run(query("author:grace"), &data, Some(&[0, 1])), [1]);
        // Still being typed: no filter yet, so nothing to look for.
        assert!(Query::parse("author: after:20", false).is_none());
    }

    #[test]
    fn searches_whole_messages_when_asked() {
        let (_tmp, repo) = temp_repo();
        let commit = |message: &str| git(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        commit("Add the toolbar\n\nWith icons. Größe: 16.");
        commit("Fix a crash\n\nIt came from the Toolbar,\nin dark themes.");
        commit("Update docs");
        let data = crate::git::load(&repo).unwrap();
        let whole = |text: &str, rows: Option<&[usize]>| -> (Vec<&str>, String) {
            let mut query = Query::parse(text, true).unwrap();
            let found = query.run(&data, rows, &Stop::default());
            (found.into_iter().map(|i| data.commits[i].summary.as_str()).collect(), query.by_letters().join(" "))
        };
        assert_eq!(run(query("toolbar"), &data, None).len(), 1);
        assert_eq!(whole("toolbar", None).0, ["Fix a crash", "Add the toolbar"]);
        assert_eq!(whole("toolbar", Some(&[0, 2])).0, ["Add the toolbar"]);
        // One word in the summary, the other in the rest, over the end of a line.
        assert_eq!(whole("crash themes", None).0, ["Fix a crash"]);
        assert_eq!(whole("größe", None).0, ["Add the toolbar"]);
        // "icons" is there, only not with "docs", so it is not looked for by its letters.
        assert_eq!(whole("docs icons", None), (vec![], String::new()));
        assert_eq!(whole("tlbr", None), (vec!["Add the toolbar"], "tlbr".into()));
        assert_eq!(whole("tlbr icons", None), (vec!["Add the toolbar"], "tlbr".into()));
        // Stopped, it ends at once.
        let stopped = Stop::default();
        stopped.set();
        assert_eq!(Query::parse("toolbar", true).unwrap().run(&data, None, &stopped), [0; 0]);

        assert_eq!(query("icons").message_marks("With icons"), [0; 0]);
        assert_eq!(Query::parse("icons", true).unwrap().message_marks("With icons"), [5, 6, 7, 8, 9]);
    }

    /// Time searches on a real repository:
    /// `DOGIT_TEST_REPO=/path cargo test --release search_real_repo -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn search_real_repo() {
        let path = std::env::var("DOGIT_TEST_REPO").expect("set DOGIT_TEST_REPO");
        let repo = crate::git::load(std::path::Path::new(&path)).unwrap();
        let hash = repo.commits[repo.commits.len() / 2].id.to_string();
        println!("{} commits", repo.commits.len());
        for text in ["e", "fix", "merge pull", "zzzzzz", "größe", "tlbr", "updt deps", "rfctr", "fixtest", "accnt", "eee", &hash[..8]] {
            let times: Vec<_> = (0..5)
                .map(|_| {
                    let start = std::time::Instant::now();
                    std::hint::black_box(run(query(text), &repo, None));
                    start.elapsed()
                })
                .collect();
            let mut query = query(text);
            let found = query.run(&repo, None, &Stop::default());
            println!("  {text:?}: {} matches, {:?} {}", found.len(), times.iter().min().unwrap(), if query.by_letters().is_empty() { "" } else { "by letters" });
            if std::env::var_os("DOGIT_TEST_SHOW").is_some() && !query.by_letters().is_empty() {
                found.iter().step_by(found.len() / 12 + 1).for_each(|&i| println!("      {}", repo.commits[i].summary));
            }
            let times = (0..3).map(|_| {
                let start = std::time::Instant::now();
                (run(Query::parse(text, true).unwrap(), &repo, None).len(), start.elapsed())
            });
            println!("    in whole messages: {:?}", times.min_by_key(|(_, time)| *time).unwrap());
        }
        // The filters, and what their suggestions are read from.
        let best = |work: &dyn Fn() -> usize| (0..3).map(|_| {
            let start = std::time::Instant::now();
            (work(), start.elapsed())
        }).min_by_key(|(_, time)| *time).unwrap();
        let authors = best(&|| crate::suggest::authors(&repo.commits).len());
        let files = best(&|| crate::git::tree_files(&repo.handle, repo.head_id.unwrap()).unwrap().len());
        println!("  authors to offer: {authors:?}; files of HEAD: {files:?}");
        let top = crate::suggest::authors(&repo.commits)[0].split_whitespace().next().unwrap().to_lowercase();
        let year = crate::git::format_time(repo.commits[repo.commits.len() / 2].time_seconds, 0)[..4].to_string();
        let path = std::env::var("DOGIT_TEST_FILE").unwrap_or_else(|_| "README.md".into());
        let next = year.parse::<i32>().unwrap() + 1;
        for text in [format!("author:{top}"), "author:zzzzzz".into(), format!("fix author:{top}"), format!("after:{year}"), format!("after:{year} before:{next}"), format!("path:{path}"), format!("path:{path} author:{top}")] {
            let (found, time) = best(&|| run(query(&text), &repo, None).len());
            println!("  {text:?}: {found} matches, {time:?}");
        }
    }
}
