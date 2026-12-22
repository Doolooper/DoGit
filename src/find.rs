//! Finding text in the lines of a diff or a blame: where it is, and which
//! match comes next. UI-free.

use std::ops::Range;
use std::sync::Arc;

use crate::diff::{FileDiff, LineKind};
use crate::file_history::Blame;
use crate::search;

/// What is looked in.
#[derive(Clone)]
pub enum Text {
    Diff(Arc<FileDiff>),
    Blame(Arc<Blame>),
}

impl Text {
    pub fn is(&self, other: &Text) -> bool {
        match (self, other) {
            (Text::Diff(a), Text::Diff(b)) => Arc::ptr_eq(a, b),
            (Text::Blame(a), Text::Blame(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub fn line(&self, i: usize) -> &str {
        match self {
            Text::Diff(diff) => &diff.lines[i].text,
            Text::Blame(blame) => &blame.lines[i].text,
        }
    }

    /// How many lines there are.
    pub fn len(&self) -> usize {
        match self {
            Text::Diff(diff) => diff.lines.len(),
            Text::Blame(blame) => blame.lines.len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub line: usize,
    /// Bytes of the line.
    pub range: Range<usize>,
}

/// How what is typed has to match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Upper and lower case as typed.
    pub case: bool,
    /// Not a part of a longer word.
    pub words: bool,
}

/// Every place that has the text, from the top down.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found(Vec<Hit>);

impl Found {
    /// Where `wanted` is, as it was typed but for upper and lower case,
    /// unless `options` say otherwise. The headers of hunks are not the
    /// file's text.
    pub fn new(wanted: &str, options: Options, text: &Text) -> Self {
        let wanted = if options.case { wanted.to_string() } else { wanted.to_lowercase() };
        let mut hits = Vec::new();
        let mut look = |line: usize, text: &str| {
            let mut from = 0;
            while let Some((start, end)) = search::find_case(text, &wanted, from, options.case) {
                if options.words && !whole(text, start..end) {
                    // The next try starts one character on: "aa" in "aaa a" is the last one.
                    from = start + text[start..].chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                hits.push(Hit { line, range: start..end });
                from = end;
            }
        };
        match text {
            _ if wanted.is_empty() => {}
            Text::Diff(diff) => diff.lines.iter().enumerate().filter(|(_, line)| line.kind != LineKind::Hunk).for_each(|(i, line)| look(i, &line.text)),
            Text::Blame(blame) => blame.lines.iter().enumerate().for_each(|(i, line)| look(i, &line.text)),
        }
        Self(hits)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn get(&self, i: usize) -> Option<&Hit> {
        self.0.get(i)
    }

    /// The matches in a line, and the number of the first.
    pub fn in_line(&self, line: usize) -> (usize, &[Hit]) {
        let start = self.0.partition_point(|hit| hit.line < line);
        let len = self.0[start..].partition_point(|hit| hit.line == line);
        (start, &self.0[start..start + len])
    }

    /// The first match at or after this place, or else the first of all.
    pub fn from(&self, line: usize, byte: usize) -> Option<usize> {
        let at = self.0.partition_point(|hit| (hit.line, hit.range.start) < (line, byte));
        (!self.0.is_empty()).then_some(at % self.0.len().max(1))
    }
}

/// Whether the bytes `range` of `text` are a word of their own: where they
/// start or end with a letter, digit or _, the text next to them has none.
fn whole(text: &str, range: Range<usize>) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let found = &text[range.clone()];
    let joined_before = found.chars().next().is_some_and(word) && text[..range.start].chars().next_back().is_some_and(word);
    let joined_after = found.chars().next_back().is_some_and(word) && text[range.end..].chars().next().is_some_and(word);
    !joined_before && !joined_after
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::DiffLine;

    fn diff(lines: &[(LineKind, &str)]) -> Text {
        let line = |&(kind, text): &(LineKind, &str)| DiffLine { kind, old_no: None, new_no: None, text: text.into(), state: Default::default() };
        Text::Diff(Arc::new(FileDiff { lines: lines.iter().map(line).collect(), ..Default::default() }))
    }

    #[test]
    fn finds_in_lines_but_not_in_hunk_headers() {
        let text = diff(&[
            (LineKind::Hunk, "@@ -1,2 +1,3 @@ fn one"),
            (LineKind::Context, "let One = one(one);"),
            (LineKind::Removed, "two"),
            (LineKind::Added, "größe: ONE"),
        ]);
        let found = Found::new("one", Options::default(), &text);
        let places: Vec<_> = (0..found.len()).map(|i| found.get(i).unwrap()).map(|hit| (hit.line, hit.range.clone())).collect();
        assert_eq!(places, [(1, 4..7), (1, 10..13), (1, 14..17), (3, 9..12)]);
        assert_eq!((found.in_line(1).0, found.in_line(1).1.len()), (0, 3));
        assert_eq!((found.in_line(2).0, found.in_line(2).1.len()), (3, 0));
        assert_eq!((found.in_line(3).0, found.in_line(3).1.len()), (3, 1));
        // With spaces, and nothing.
        let find = |wanted| Found::new(wanted, Options::default(), &text);
        assert_eq!(find("let one ").len(), 1);
        assert_eq!(find("Größe").get(0).unwrap().range, 0..7);
        assert_eq!((find("").len(), find("three").len()), (0, 0));
    }

    #[test]
    fn matches_case_and_whole_words() {
        let text = diff(&[(LineKind::Context, "One one(one_two) Größe"), (LineKind::Added, "oneone one-one aaa a")]);
        let places = |wanted, case, words| {
            let found = Found::new(wanted, Options { case, words }, &text);
            (0..found.len()).map(|i| found.get(i).unwrap()).map(|hit| (hit.line, hit.range.start)).collect::<Vec<_>>()
        };
        assert_eq!(places("one", false, false).len(), 7);
        assert_eq!(places("One", true, false), [(0, 0)]);
        // Not in one_two or oneone; the - and ( are not part of a word.
        assert_eq!(places("one", false, true), [(0, 0), (0, 4), (1, 7), (1, 11)]);
        assert_eq!(places("one", true, true), [(0, 4), (1, 7), (1, 11)]);
        // Where what is typed starts or ends with a sign, that side may join anything.
        assert_eq!(places("one(", false, true), [(0, 4)]);
        assert_eq!(places("(one", false, true), [], "one_ still joins");
        assert_eq!(places("aa", false, true), []);
        assert_eq!(places("a", false, true), [(1, 19)]);
        assert_eq!(places("größe", false, true), [(0, 17)]);
        assert_eq!(places("größe", true, true), []);
    }

    #[test]
    fn goes_on_from_a_place() {
        let text = diff(&[(LineKind::Context, "a a"), (LineKind::Context, "b"), (LineKind::Context, "a")]);
        let found = Found::new("a", Options::default(), &text);
        assert_eq!([(0, 0), (0, 1), (1, 0), (2, 0), (2, 1)].map(|(line, byte)| found.from(line, byte)), [Some(0), Some(1), Some(2), Some(2), Some(0)]);
        assert_eq!(Found::new("x", Options::default(), &text).from(0, 0), None);
    }

    #[test]
    fn knows_the_same_text() {
        let (a, b) = (diff(&[]), diff(&[]));
        assert!(a.is(&a.clone()) && !a.is(&b));
        assert!(!a.is(&Text::Blame(Default::default())));
    }
}
