//! Searching the loaded history (step 28): which commits match what was
//! typed, and where in a row's texts, for highlighting.
//!
//! A query is split at spaces and every word must be found, ignoring case,
//! in the commit's summary, its author's name, one of its branch and tag
//! names, or at the start of its hash; if asked, also in the rest of its
//! message, which is not in memory. Only a word that is nowhere like that is
//! looked for by its letters ("tlbr" for "toolbar"). UI-free.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use gix::ObjectId;

use crate::fuzzy::similar;
use crate::git::{self, CommitInfo, Messages, RepoData};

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
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    text: String,
    by: By,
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
        while let Some((start, end)) = find(text, &self.text, from) {
            marks.extend(text[start..end].char_indices().map(|(i, _)| start + i));
            from = end;
        }
        marks
    }

    fn is_in(&self, text: &str) -> bool {
        match self.by {
            By::Text => find(text, &self.text, 0).is_some(),
            by => similar(&self.text, text, by == By::Across).is_some(),
        }
    }

    fn is_in_commit(&self, commit: &CommitInfo) -> bool {
        self.is_in(&commit.summary) || self.is_in(&commit.author_name) || self.by == By::Text && hash_starts_with(commit.id, &self.text)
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
    pub fn parse(text: &str, messages: bool) -> Option<Query> {
        let words: Vec<Word> = text.split_whitespace().map(|word| Word { text: word.to_lowercase(), by: By::Text }).collect();
        (!words.is_empty()).then_some(Query { words, messages })
    }

    /// Indices into `repo.commits` of the matching commits, in history order.
    /// Looks only at `rows` (ascending) when given, else at every commit.
    ///
    /// When there are none, words that none of them has are looked for by
    /// their letters instead, and from then on the query is for those.
    ///
    /// Once `stop` is set nobody waits for the answer, which is then any.
    pub fn run(&mut self, repo: &RepoData, rows: Option<&[usize]>, stop: &AtomicBool) -> Vec<usize> {
        let found = self.matching(repo, rows, stop);
        if !found.is_empty() {
            return found;
        }
        let messages = self.messages;
        let anywhere = |word: &Word| {
            if messages && word.by == By::Text {
                return !Query { words: vec![word.clone()], messages }.matching(repo, rows, stop).is_empty();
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

    fn matching(&self, repo: &RepoData, rows: Option<&[usize]>, stop: &AtomicBool) -> Vec<usize> {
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
    fn matching_messages(&self, repo: &RepoData, rows: &[usize], stop: &AtomicBool) -> Vec<usize> {
        let named: Vec<HashSet<usize>> = self.words.iter().map(|word| word.named(repo)).collect();
        let search = |rows: &[usize]| {
            let mut messages = Messages::new(&repo.handle);
            let mut matches = |i: usize| {
                let commit = &repo.commits[i];
                let mut left = self.words.iter().zip(&named).filter(|(word, named)| !word.is_in_commit(commit) && !named.contains(&i)).map(|(word, _)| word).peekable();
                if left.peek().is_none() {
                    return true;
                }
                let Some(message) = messages.read(commit.id) else { return false };
                left.all(|word| word.by == By::Text && word.is_in(&message))
            };
            rows.iter().copied().take_while(|_| !stop.load(Ordering::Relaxed)).filter(|&i| matches(i)).collect::<Vec<usize>>()
        };
        let chunk = rows.len().div_ceil(git::threads()).max(1);
        std::thread::scope(|scope| {
            let workers: Vec<_> = rows.chunks(chunk).map(|part| scope.spawn(move || search(part))).collect();
            workers.into_iter().flat_map(|worker| worker.join().expect("search thread panicked")).collect()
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
        query.run(repo, rows, &AtomicBool::new(false))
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
        near.run(&data, None, &AtomicBool::new(false));
        assert_eq!((near.by_letters(), near.marks("Grace: toolbar")), (vec!["tlbr"], vec![0, 1, 2, 3, 4, 7, 10, 11, 13]));
        let mut exact = query("grace ada");
        assert!(exact.run(&data, None, &AtomicBool::new(false)).is_empty() && exact.by_letters().is_empty(), "both are there, only not together");
        let hash = data.commits[1].id.to_string();
        assert_eq!(found(&hash[..12], None), ["Fix a crash"]);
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
            let found = query.run(&data, rows, &AtomicBool::new(false));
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
        assert_eq!(Query::parse("toolbar", true).unwrap().run(&data, None, &AtomicBool::new(true)), [0; 0]);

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
            let found = query.run(&repo, None, &AtomicBool::new(false));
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
    }
}
