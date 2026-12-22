//! Text selected in the lines of a diff or a blame: from where to where, by
//! characters, words or lines, on one side of a diff side by side, and what
//! is copied of it. UI-free.

use std::ops::Range;

use crate::diff::LineKind;
use crate::find::Text;

/// A place in the text: the line, and a byte of it.
type Spot = (usize, usize);

/// What a selection grows by: a double click takes words, a triple one lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Line,
}

impl Unit {
    pub fn of_clicks(clicks: usize) -> Self {
        match clicks {
            0 | 1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Line,
        }
    }

    /// The one at byte `at` of `line`.
    fn around(self, line: &str, at: usize) -> Range<usize> {
        match self {
            Unit::Char => at..at,
            Unit::Word => word(line, at),
            Unit::Line => 0..line.len(),
        }
    }
}

/// The word at byte `at`, or the run of spaces or of signs; after the end, the last.
fn word(line: &str, at: usize) -> Range<usize> {
    let kind = |c: char| if c.is_alphanumeric() || c == '_' { 0 } else if c.is_whitespace() { 1 } else { 2 };
    let Some(here) = line[at..].chars().next().or(line.chars().next_back()).map(kind) else { return 0..0 };
    let start = line[..at].char_indices().rev().take_while(|&(_, c)| kind(c) == here).last().map_or(at, |(i, _)| i);
    let end = line[at..].char_indices().find(|&(_, c)| kind(c) != here).map_or(line.len(), |(i, _)| at + i);
    start..end
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    /// The side of a diff side by side it is on: `Some(true)` for the new file.
    side: Option<bool>,
    unit: Unit,
    /// What was pressed on, and what the mouse is on now.
    from: Range<Spot>,
    to: Range<Spot>,
}

impl Selection {
    pub fn new(text: &Text, side: Option<bool>, (line, byte): Spot, unit: Unit) -> Self {
        let around = unit.around(text.line(line), byte);
        let from = (line, around.start)..(line, around.end);
        Self { side, unit, to: from.clone(), from }
    }

    /// All of it, or `None` when there is no line.
    pub fn all(text: &Text) -> Option<Self> {
        let last = text.len().checked_sub(1)?;
        let end = (last, text.line(last).len());
        Some(Self { side: None, unit: Unit::Char, from: (0, 0)..(0, 0), to: end..end })
    }

    pub fn side(&self) -> Option<bool> {
        self.side
    }

    pub fn unit(&self) -> Unit {
        self.unit
    }

    /// Up to this place, from where it was started.
    pub fn extend(&mut self, text: &Text, (line, byte): Spot) {
        let around = self.unit.around(text.line(line), byte);
        self.to = (line, around.start)..(line, around.end);
    }

    fn range(&self) -> Range<Spot> {
        self.from.start.min(self.to.start)..self.from.end.max(self.to.end)
    }

    pub fn is_empty(&self) -> bool {
        self.range().is_empty()
    }

    /// Whether line `i` can be selected: the headers of hunks are not the
    /// file's text, and side by side only the lines of its side are.
    pub fn takes(&self, text: &Text, i: usize) -> bool {
        let Text::Diff(diff) = text else { return true };
        match diff.lines[i].kind {
            LineKind::Hunk => false,
            LineKind::Context => true,
            LineKind::Removed => self.side != Some(true),
            LineKind::Added => self.side != Some(false),
        }
    }

    /// The bytes of line `i` that are selected; an empty range for an empty line.
    pub fn in_line(&self, text: &Text, i: usize) -> Option<Range<usize>> {
        let Range { start, end } = self.range();
        if start == end || i < start.0 || i > end.0 || !self.takes(text, i) {
            return None;
        }
        let from = if i == start.0 { start.1 } else { 0 };
        let to = if i == end.0 { end.1 } else { text.line(i).len() };
        Some(from..to)
    }

    /// What is copied: the lines without their signs, or `None` when nothing is selected.
    pub fn copied(&self, text: &Text) -> Option<String> {
        let Range { start, end } = self.range();
        let lines: Vec<&str> = (start.0..=end.0).filter_map(|i| Some(&text.line(i)[self.in_line(text, i)?])).collect();
        Some(lines.join("\n")).filter(|copied| !copied.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::diff::{DiffLine, FileDiff};

    fn text() -> Text {
        let line = |(kind, text): (LineKind, &str)| DiffLine { kind, old_no: None, new_no: None, text: text.into(), state: Default::default() };
        let lines = [
            (LineKind::Hunk, "@@ -1,3 +1,3 @@"),
            (LineKind::Context, "let one = größe(1);"),
            (LineKind::Removed, "old"),
            (LineKind::Added, "new"),
            (LineKind::Hunk, "@@ -9 +9 @@"),
            (LineKind::Context, ""),
            (LineKind::Context, "end"),
        ];
        Text::Diff(Arc::new(FileDiff { lines: lines.into_iter().map(line).collect(), ..Default::default() }))
    }

    fn select(side: Option<bool>, from: Spot, to: Spot, unit: Unit) -> Selection {
        let mut selection = Selection::new(&text(), side, from, unit);
        selection.extend(&text(), to);
        selection
    }

    fn copied(selection: &Selection) -> String {
        selection.copied(&text()).unwrap_or_default()
    }

    #[test]
    fn copies_what_is_between_two_places_either_way_round() {
        assert_eq!(copied(&select(None, (1, 4), (1, 7), Unit::Char)), "one");
        assert_eq!(copied(&select(None, (1, 7), (1, 4), Unit::Char)), "one");
        // Over a hunk's header, which is left out, and an empty line, which is not.
        let across = select(None, (3, 1), (6, 2), Unit::Char);
        assert_eq!(copied(&across), "ew\n\nen");
        assert_eq!(copied(&select(None, (6, 2), (3, 1), Unit::Char)), "ew\n\nen");
        let marked: Vec<_> = (0..7).map(|i| across.in_line(&text(), i)).collect();
        assert_eq!(marked, [None, None, None, Some(1..3), None, Some(0..0), Some(0..2)]);
        // A click selects nothing.
        let click = select(None, (1, 4), (1, 4), Unit::Char);
        assert!(click.is_empty() && click.in_line(&text(), 1).is_none() && click.copied(&text()).is_none());
    }

    #[test]
    fn side_by_side_only_one_side_is_copied() {
        assert_eq!(copied(&select(None, (1, 18), (6, 3), Unit::Char)), "1);\nold\nnew\n\nend");
        assert_eq!(copied(&select(Some(false), (1, 18), (6, 3), Unit::Char)), "1);\nold\n\nend");
        assert_eq!(copied(&select(Some(true), (1, 18), (6, 3), Unit::Char)), "1);\nnew\n\nend");
    }

    #[test]
    fn takes_whole_words_and_lines() {
        let word = |at| copied(&select(None, (1, at), (1, at), Unit::Word));
        assert_eq!([word(5), word(3), word(8), word(12), word(18)], ["one", " ", "=", "größe", "1"]);
        // After the last character: the last run.
        assert_eq!(word(20), ");");
        assert_eq!(copied(&select(None, (5, 0), (5, 0), Unit::Word)), "");
        // Dragged on, back past the word it began with.
        assert_eq!(copied(&select(None, (1, 5), (1, 14), Unit::Word)), "one = größe");
        assert_eq!(copied(&select(None, (1, 14), (1, 5), Unit::Word)), "one = größe");
        assert_eq!(copied(&select(None, (2, 1), (3, 1), Unit::Line)), "old\nnew");
        assert_eq!(copied(&Selection::all(&text()).unwrap()), "let one = größe(1);\nold\nnew\n\nend");
        assert_eq!(Selection::all(&Text::Diff(Arc::default())), None);
    }
}
