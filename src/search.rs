//! Searching the loaded history (step 28): which commits match what was
//! typed, and where in a row's texts, for highlighting.
//!
//! A query is split at spaces and every word must be found, ignoring case,
//! in the commit's summary, its author's name, one of its branch and tag
//! names, or at the start of its hash. UI-free.

use std::collections::HashSet;

use gix::ObjectId;

use crate::git::{CommitInfo, RepoData};

/// Fewer hex digits than this are not looked up as a hash (git's own minimum
/// for a short hash); "fe" would match one commit in 256.
const MIN_HASH: usize = 4;

/// Up to this many rows are searched at once, in well under a frame; more
/// go to a background thread.
pub const INLINE_ROWS: usize = 20_000;

/// What to look for: the words typed, in lower case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    words: Vec<String>,
}

impl Query {
    /// `None` when there is nothing to look for.
    pub fn parse(text: &str) -> Option<Query> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        (!words.is_empty()).then_some(Query { words })
    }

    /// Indices into `repo.commits` of the matching commits, in history order.
    /// Looks only at `rows` (ascending) when given, else at every commit.
    pub fn run(&self, repo: &RepoData, rows: Option<&[usize]>) -> Vec<usize> {
        // Few commits have branches or tags: find those first, per word.
        let named: Vec<HashSet<usize>> = self
            .words
            .iter()
            .map(|word| {
                let hits = repo.labels.iter().filter(|(_, labels)| labels.iter().any(|l| find(&l.name, word, 0).is_some()));
                hits.filter_map(|(id, _)| repo.index_of.get(id).copied()).collect()
            })
            .collect();
        let matches = |&i: &usize| {
            let commit = &repo.commits[i];
            self.words.iter().zip(&named).all(|(word, named)| in_commit(commit, word) || named.contains(&i))
        };
        match rows {
            Some(rows) => rows.iter().copied().filter(matches).collect(),
            None => (0..repo.commits.len()).filter(matches).collect(),
        }
    }

    /// Byte offsets of the characters of `text` that match, ascending.
    pub fn marks(&self, text: &str) -> Vec<usize> {
        let mut marks = Vec::new();
        for word in &self.words {
            let mut from = 0;
            while let Some((start, end)) = find(text, word, from) {
                marks.extend(text[start..end].char_indices().map(|(i, _)| start + i));
                from = end;
            }
        }
        marks.sort_unstable();
        marks.dedup();
        marks
    }

    /// As `marks`, for a shown short hash of `id`.
    pub fn hash_marks(&self, id: ObjectId, shown: usize) -> Vec<usize> {
        let longest = self.words.iter().filter(|word| hash_starts_with(id, word)).map(String::len).max();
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

fn in_commit(commit: &CommitInfo, word: &str) -> bool {
    find(&commit.summary, word, 0).is_some() || find(&commit.author_name, word, 0).is_some() || hash_starts_with(commit.id, word)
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
fn find(text: &str, word: &str, from: usize) -> Option<(usize, usize)> {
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
        Query::parse(text).unwrap()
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
        assert!(Query::parse("  ").is_none());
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
            query(text).run(&data, rows).into_iter().map(|i| data.commits[i].summary.as_str()).collect()
        };
        // The middle one by its tag.
        assert_eq!(found("toolbar", None), ["Fix the Toolbar", "Fix a crash", "Add the toolbar"]);
        assert_eq!(found("grace crash", None), ["Fix a crash"], "every word, in any field");
        assert_eq!(found("ada crash", None), [""; 0]);
        assert_eq!(found("main", None), ["Fix the Toolbar"]);
        assert_eq!(found("toolbar", Some(&[1, 2])), ["Fix a crash", "Add the toolbar"]);
        let hash = data.commits[1].id.to_string();
        assert_eq!(found(&hash[..12], None), ["Fix a crash"]);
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
        for text in ["e", "fix", "merge pull", "zzzzzz", "größe", &hash[..8]] {
            let times: Vec<_> = (0..5)
                .map(|_| {
                    let start = std::time::Instant::now();
                    std::hint::black_box(query(text).run(&repo, None));
                    start.elapsed()
                })
                .collect();
            println!("  {text:?}: {} matches, {:?}", query(text).run(&repo, None).len(), times.iter().min().unwrap());
        }
    }
}
