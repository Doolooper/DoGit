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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub line: usize,
    /// Bytes of the line.
    pub range: Range<usize>,
}

/// Every place that has the text, from the top down.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found(Vec<Hit>);

impl Found {
    /// Where `wanted` is, as it was typed but for upper and lower case. The
    /// headers of hunks are not the file's text.
    pub fn new(wanted: &str, text: &Text) -> Self {
        let wanted = wanted.to_lowercase();
        let mut hits = Vec::new();
        let mut look = |line: usize, text: &str| {
            let mut from = 0;
            while let Some((start, end)) = search::find(text, &wanted, from) {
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
        let found = Found::new("one", &text);
        let places: Vec<_> = (0..found.len()).map(|i| found.get(i).unwrap()).map(|hit| (hit.line, hit.range.clone())).collect();
        assert_eq!(places, [(1, 4..7), (1, 10..13), (1, 14..17), (3, 9..12)]);
        assert_eq!((found.in_line(1).0, found.in_line(1).1.len()), (0, 3));
        assert_eq!((found.in_line(2).0, found.in_line(2).1.len()), (3, 0));
        assert_eq!((found.in_line(3).0, found.in_line(3).1.len()), (3, 1));
        // With spaces, and nothing.
        assert_eq!(Found::new("let one ", &text).len(), 1);
        assert_eq!(Found::new("Größe", &text).get(0).unwrap().range, 0..7);
        assert_eq!((Found::new("", &text).len(), Found::new("three", &text).len()), (0, 0));
    }

    #[test]
    fn goes_on_from_a_place() {
        let text = diff(&[(LineKind::Context, "a a"), (LineKind::Context, "b"), (LineKind::Context, "a")]);
        let found = Found::new("a", &text);
        assert_eq!([(0, 0), (0, 1), (1, 0), (2, 0), (2, 1)].map(|(line, byte)| found.from(line, byte)), [Some(0), Some(1), Some(2), Some(2), Some(0)]);
        assert_eq!(Found::new("x", &text).from(0, 0), None);
    }

    #[test]
    fn knows_the_same_text() {
        let (a, b) = (diff(&[]), diff(&[]));
        assert!(a.is(&a.clone()) && !a.is(&b));
        assert!(!a.is(&Text::Blame(Default::default())));
    }
}
