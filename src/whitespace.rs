//! Spaces and tabs of code as they are drawn: a tab is four columns, and
//! when whitespace is shown a space is `·` and a tab `→`. The lines keep
//! their tabs; what is drawn is made here, with where each byte went, so
//! that highlights and matches found in a line still fall on it. UI-free.

use std::ops::Range;

/// Columns of a tab.
pub const TAB: usize = 4;
const SPACE_MARK: char = '·';
const TAB_MARK: char = '→';

/// A line as drawn.
#[derive(Debug, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    /// Where each byte of the line is in `text`, and its end.
    to: Vec<usize>,
    /// The marks standing for spaces and tabs.
    pub marks: Vec<Range<usize>>,
}

/// `line` as drawn, or `None` when that is the line itself.
pub fn shown(line: &str, visible: bool) -> Option<Shown> {
    if !line.contains('\t') && !(visible && line.contains(' ')) {
        return None;
    }
    let mut shown = Shown { text: String::with_capacity(line.len() + 8), to: Vec::with_capacity(line.len() + 1), marks: Vec::new() };
    for c in line.chars() {
        let at = shown.text.len();
        shown.to.extend(std::iter::repeat_n(at, c.len_utf8()));
        match c {
            '\t' if visible => {
                shown.text.push(TAB_MARK);
                shown.marks.push(at..shown.text.len());
                shown.text.push_str(&" ".repeat(TAB - 1));
            }
            '\t' => shown.text.push_str(&" ".repeat(TAB)),
            ' ' if visible => {
                shown.text.push(SPACE_MARK);
                shown.marks.push(at..shown.text.len());
            }
            c => shown.text.push(c),
        }
    }
    shown.to.push(shown.text.len());
    // Marks next to each other are one.
    shown.marks.dedup_by(|next, last| {
        let joined = last.end == next.start;
        if joined {
            last.end = next.end;
        }
        joined
    });
    Some(shown)
}

impl Shown {
    /// Where byte `at` of the line is drawn.
    pub fn at(&self, at: usize) -> usize {
        self.to[at.min(self.to.len() - 1)]
    }

    /// `range` of the line, as drawn.
    pub fn range(&self, range: &Range<usize>) -> Range<usize> {
        self.at(range.start)..self.at(range.end)
    }

    /// The byte of the line that is drawn at `at`: the start of its character.
    pub fn back(&self, at: usize) -> usize {
        let after = self.to.partition_point(|&to| to <= at);
        let drawn = self.to[after.saturating_sub(1)];
        self.to.partition_point(|&to| to < drawn)
    }
}

/// How many columns `line` takes, with its tabs.
pub fn columns(line: &str) -> usize {
    line.chars().map(|c| if c == '\t' { TAB } else { 1 }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_character_that_is_drawn_somewhere() {
        for visible in [false, true] {
            let line = "a\tö b";
            let shown = shown(line, visible).unwrap_or_else(|| panic!("a tab is not drawn as it is"));
            for at in line.char_indices().map(|(at, _)| at).chain([line.len()]) {
                assert_eq!(shown.back(shown.at(at)), at, "{at} {visible}");
            }
            // Inside a tab: its start.
            assert_eq!(shown.back(shown.at(2) - 1), 1);
        }
    }

    #[test]
    fn plain_lines_are_kept() {
        assert_eq!(shown("let x = 1;", false), None);
        assert_eq!(shown("nothing_spaced", true), None);
    }

    #[test]
    fn tabs_take_four_columns() {
        let line = "\tif x {\t// é";
        let drawn = shown(line, false).unwrap();
        assert_eq!(drawn.text, "    if x {    // é");
        assert!(drawn.marks.is_empty());
        // `x` and the `é` after the second tab.
        assert_eq!(drawn.range(&(4..5)), 7..8);
        let e = line.find('é').unwrap();
        assert_eq!(&drawn.text[drawn.range(&(e..e + 2))], "é");
        assert_eq!(drawn.at(line.len()), drawn.text.len());
        assert_eq!(columns(line), 18);
    }

    #[test]
    fn whitespace_is_marked_when_shown() {
        let line = "\ta  b\t";
        let drawn = shown(line, true).unwrap();
        assert_eq!(drawn.text, "→   a··b→   ");
        let marked: Vec<&str> = drawn.marks.iter().map(|r| &drawn.text[r.clone()]).collect();
        assert_eq!(marked, ["→", "··", "→"]);
        // The word `b` and the end of the line.
        assert_eq!(&drawn.text[drawn.range(&(4..5))], "b");
        assert_eq!(drawn.at(6), drawn.text.len());
    }
}
