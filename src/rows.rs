//! The rows a diff is drawn in. All are of one height, which the list needs:
//! a line that is wrapped takes several, and side by side the shorter of two
//! lines gets empty ones below it. What scrolls to a line, marks it or
//! selects in it asks here which rows it has. UI-free.

use std::collections::HashMap;
use std::ops::Range;

use crate::diff::{FileDiff, LineKind};
use crate::whitespace;

/// What the rows depend on; when it changes they are made again.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub sides: bool,
    /// How wide the code of the old and of the new side may be (in one column
    /// both the same), when lines are wrapped.
    pub wrap: Option<[f32; 2]>,
    /// The font and size the characters are measured in.
    pub font: (String, f32),
}

/// A line that has more than one row.
#[derive(Debug, PartialEq)]
struct Wrapped {
    /// How far in the rows after the first start: as far as the line's code.
    indent: f32,
    /// The bytes they start at.
    breaks: Vec<usize>,
}

/// What a row shows of a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Its bytes; empty, at the end of the line, below its last one.
    pub range: Range<usize>,
    /// Which of the line's rows it is.
    pub nth: usize,
    pub indent: f32,
}

#[derive(Debug)]
pub struct Rows {
    pub layout: Layout,
    /// The row that each line starts in, or each pair side by side, and how
    /// many rows there are. Empty when every one has a single row.
    starts: Vec<usize>,
    /// How many lines, or pairs.
    lines: usize,
    /// By line, and whether it is the new side's: unchanged lines are on both.
    wrapped: HashMap<(usize, bool), Wrapped>,
    /// The columns of the longest line of the old and of the new side.
    pub longest: [usize; 2],
}

impl Rows {
    /// `width` is that of a character.
    pub fn new(diff: &FileDiff, layout: Layout, mut width: impl FnMut(char) -> f32) -> Self {
        let lines = if layout.sides { diff.pairs().len() } else { diff.lines.len() };
        let mut rows = Self { lines, starts: Vec::new(), wrapped: HashMap::new(), longest: [0; 2], layout };
        if rows.layout.sides {
            for line in diff.lines.iter().filter(|line| line.kind != LineKind::Hunk) {
                let columns = whitespace::columns(&line.text);
                for new in [false, true].into_iter().filter(|&new| line.kind != if new { LineKind::Removed } else { LineKind::Added }) {
                    rows.longest[usize::from(new)] = rows.longest[usize::from(new)].max(columns);
                }
            }
        }
        let Some(widths) = rows.layout.wrap else { return rows };
        let mut wrap = |i: usize, new: bool| {
            let line = &diff.lines[i];
            // A hunk's header is cut instead.
            let wrapped = Some(line).filter(|line| line.kind != LineKind::Hunk).and_then(|line| wrap(&line.text, widths[usize::from(new)], &mut width));
            wrapped.map_or(1, |wrapped| {
                let rows_of_it = wrapped.breaks.len() + 1;
                rows.wrapped.insert((i, new), wrapped);
                rows_of_it
            })
        };
        let mut starts = Vec::with_capacity(lines + 1);
        let mut row = 0;
        for at in 0..lines {
            starts.push(row);
            row += if rows.layout.sides {
                let pair = diff.pairs()[at];
                pair.old.map_or(1, |i| wrap(i, false)).max(pair.new.map_or(1, |i| wrap(i, true)))
            } else {
                wrap(at, false)
            };
        }
        starts.push(row);
        rows.starts = starts;
        rows
    }

    pub fn len(&self) -> usize {
        self.starts.last().copied().unwrap_or(self.lines)
    }

    /// The line (or the pair) in `row`, and which of its rows that is.
    pub fn at(&self, row: usize) -> (usize, usize) {
        if self.starts.is_empty() {
            return (row, 0);
        }
        let at = self.starts.partition_point(|&start| start <= row).saturating_sub(1);
        (at, row - self.starts[at])
    }

    /// The first row of a line (or a pair); after the last one, how many rows there are.
    pub fn first(&self, at: usize) -> usize {
        self.starts.get(at).copied().unwrap_or(at)
    }

    /// What the `nth` row of line `i` shows, `len` bytes long, on the new side or the old.
    pub fn part(&self, i: usize, new: bool, nth: usize, len: usize) -> Part {
        let wrapped = self.wrapped.get(&(i, new && self.layout.sides));
        let breaks = wrapped.map_or(&[][..], |wrapped| &wrapped.breaks);
        let from = match nth {
            0 => 0,
            nth => breaks.get(nth - 1).copied().unwrap_or(len),
        };
        Part { range: from..breaks.get(nth).copied().unwrap_or(len), nth, indent: wrapped.filter(|_| nth > 0).map_or(0.0, |wrapped| wrapped.indent) }
    }

    /// The row that byte `at` of line `i` is in; of an unchanged line, on the old side.
    pub fn row_of(&self, diff: &FileDiff, i: usize, at: usize) -> usize {
        let new = self.layout.sides && diff.lines[i].kind == LineKind::Added;
        let nth = self.wrapped.get(&(i, new)).map_or(0, |wrapped| wrapped.breaks.partition_point(|&start| start <= at));
        self.first(if self.layout.sides { diff.pair_of(i) } else { i }) + nth
    }

    /// The first and the last row of line `i`.
    pub fn rows_of(&self, diff: &FileDiff, i: usize) -> (usize, usize) {
        (self.row_of(diff, i, 0), self.row_of(diff, i, usize::MAX))
    }

    /// The line in `row`, and what is shown of it there: that on `side`
    /// (`Some(true)` for the new one), or without one the old one, if there is.
    pub fn line_in(&self, diff: &FileDiff, row: usize, side: Option<bool>) -> Option<(usize, Part)> {
        let (at, nth) = self.at(row);
        let (i, new) = if self.layout.sides {
            let pair = diff.pairs().get(at)?;
            match side {
                Some(new) => (if new { pair.new } else { pair.old }?, new),
                None => pair.old.map(|i| (i, false)).or(pair.new.map(|i| (i, true)))?,
            }
        } else {
            (Some(at).filter(|&at| at < self.lines)?, false)
        };
        Some((i, self.part(i, new, nth, diff.lines[i].text.len())))
    }

    /// Where what is in `row` here is in `now`, other rows of the same diff.
    pub fn moved(&self, now: &Rows, diff: &FileDiff, row: usize) -> usize {
        self.line_in(diff, row, None).map_or(row, |(i, part)| now.row_of(diff, i, part.range.start))
    }
}

/// Where `line` goes on in the next row so that none is wider than `most`:
/// before a word if it can, or else anywhere. `None` when it fits in one.
fn wrap(line: &str, most: f32, width: &mut impl FnMut(char) -> f32) -> Option<Wrapped> {
    let mut width = |c: char| if c == '\t' { width(' ') * whitespace::TAB as f32 } else { width(c) };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let code = line.len() - line.trim_start().len();
    let mut breaks = Vec::new();
    let (mut start, mut at, mut x, mut indent, mut last) = (0, 0, 0.0, 0.0, ' ');
    // The best place to break this row at, and whether it is after a space.
    let mut best: Option<(usize, bool)> = None;
    while let Some(c) = line[at..].chars().next() {
        if at == code && breaks.is_empty() {
            // Deep in, there would be little room left.
            indent = if x <= most / 2.0 { x } else { 0.0 };
        }
        // Not in the spaces before the code: the row would be empty.
        if at > code.max(start) && !c.is_whitespace() {
            if last.is_whitespace() {
                best = Some((at, true));
            } else if word(c) && !word(last) && best.is_none_or(|(_, space)| !space) {
                best = Some((at, false));
            }
        }
        let wide = width(c);
        if x + wide > most && at > start {
            // The next row is measured from its start.
            start = best.take().map_or(at, |(to, _)| to);
            breaks.push(start);
            (at, x) = (start, indent);
            continue;
        }
        x += wide;
        last = c;
        at += c.len_utf8();
    }
    (!breaks.is_empty()).then_some(Wrapped { indent, breaks })
}

/// How wide the old side and the new side are in a view of this width, with a
/// line one wide between them: the old one takes `share` of it, and each at
/// least `least`, or half of it.
pub fn split(view: f32, share: f32, least: f32) -> [f32; 2] {
    let room = (view - 1.0).max(0.0);
    let least = least.min(room / 2.0);
    let old = (room * share).round().clamp(least, room - least);
    [old, room - old]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{DiffLine, diff_bytes};

    /// The rows of `line` with `most` letters in each.
    fn wrapped(line: &str, most: usize) -> Vec<&str> {
        let breaks = wrap(line, most as f32, &mut |_| 1.0).map_or(Vec::new(), |wrapped| wrapped.breaks);
        let ends = breaks.iter().copied().chain([line.len()]);
        [0].into_iter().chain(breaks.iter().copied()).zip(ends).map(|(from, to)| &line[from..to]).collect()
    }

    #[test]
    fn wraps_before_words() {
        assert_eq!(wrapped("let one = two;", 14), ["let one = two;"]);
        assert_eq!(wrapped("let one = two;", 13), ["let one = ", "two;"]);
        // After a sign where there is no space, and anywhere in a long word.
        assert_eq!(wrapped("one::two::three", 12), ["one::two::", "three"]);
        assert_eq!(wrapped("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        // A space is better than a sign, though that is further on.
        assert_eq!(wrapped("call it(one.two)", 12), ["call ", "it(one.two)"]);
        assert_eq!(wrapped("größe größe", 7), ["größe ", "größe"]);
        assert_eq!(wrapped("", 4), [""]);
        // Narrower than a letter: one in each row, and it ends.
        assert_eq!(wrapped("abc", 0), ["a", "b", "c"]);
    }

    #[test]
    fn goes_on_below_the_code() {
        // Four in, so that six letters fit in the other rows; a tab is four wide.
        for line in ["    abcdefghijklmnop", "\tabcdefghijklmnop"] {
            assert_eq!(wrap(line, 10.0, &mut |_| 1.0).unwrap().indent, 4.0);
            assert_eq!(wrapped(line, 10).iter().map(|row| row.trim_start()).collect::<Vec<_>>(), ["abcdef", "ghijkl", "mnop"]);
        }
        // Too far in to go on there.
        assert_eq!(wrap("        abcdefghijkl", 10.0, &mut |_| 1.0), Some(Wrapped { indent: 0.0, breaks: vec![10] }));
    }

    #[test]
    fn no_row_is_too_wide() {
        let line = "\tif self.starts.is_empty() && !other.is_some_and(|other| other.len() > 界界界界) { return; }  ";
        let mut wide = |c: char| if c == '界' { 2.0 } else { 1.0 };
        for most in 8..90 {
            let Some(Wrapped { indent, breaks }) = wrap(line, most as f32, &mut wide) else { continue };
            for (nth, from) in [0].into_iter().chain(breaks.iter().copied()).enumerate() {
                let row = &line[from..breaks.get(nth).copied().unwrap_or(line.len())];
                let room = most as f32 - if nth > 0 { indent } else { 0.0 };
                let width: f32 = row.chars().map(|c| if c == '\t' { 4.0 } else { wide(c) }).sum();
                assert!(!row.is_empty() && width <= room, "{row:?} in {room}");
            }
        }
    }

    fn layout(sides: bool, wrap: Option<[f32; 2]>) -> Layout {
        Layout { sides, wrap, font: Default::default() }
    }

    /// Header, "same", "-old words here", "+new", "+more", "last one".
    fn diff() -> FileDiff {
        diff_bytes(b"same\nold words here\nlast one\n", b"same\nnew\nmore\nlast one\n")
    }

    #[test]
    fn a_wrapped_line_takes_several_rows() {
        let diff = diff();
        let plain = Rows::new(&diff, layout(false, None), |_| 1.0);
        assert_eq!((plain.len(), plain.at(3), plain.first(3), plain.row_of(&diff, 3, 2)), (6, (3, 0), 3, 3));
        assert_eq!(plain.line_in(&diff, 6, None), None);
        // "old ", "words ", "here"; "last ", "one".
        let rows = Rows::new(&diff, layout(false, Some([6.0; 2])), |_| 1.0);
        assert_eq!(rows.len(), 9);
        assert_eq!((0..9).map(|row| rows.at(row)).collect::<Vec<_>>(), [(0, 0), (1, 0), (2, 0), (2, 1), (2, 2), (3, 0), (4, 0), (5, 0), (5, 1)]);
        assert_eq!((rows.row_of(&diff, 2, 5), rows.rows_of(&diff, 2), rows.first(6)), (3, (2, 4), 9));
        let shown = |row: usize| rows.line_in(&diff, row, None).map(|(i, part)| &diff.lines[i].text[part.range]);
        assert_eq!([2, 3, 4, 8, 9].map(shown), [Some("old "), Some("words "), Some("here"), Some("one"), None]);
        // What is at the top stays there when they are wrapped, and back.
        assert_eq!((plain.moved(&rows, &diff, 5), rows.moved(&plain, &diff, 8), rows.moved(&plain, &diff, 3)), (7, 5, 2));
    }

    #[test]
    fn side_by_side_the_longer_line_makes_the_rows() {
        let diff = diff();
        // Header, "same", old beside new, nothing beside more, "last one".
        let rows = Rows::new(&diff, layout(true, Some([6.0, 20.0])), |_| 1.0);
        assert_eq!((rows.longest, rows.len()), ([14, 8], 8));
        assert_eq!((2..8).map(|row| rows.at(row)).collect::<Vec<_>>(), [(2, 0), (2, 1), (2, 2), (3, 0), (4, 0), (4, 1)]);
        let shown = |row: usize, new: bool| rows.line_in(&diff, row, Some(new)).map(|(i, part)| &diff.lines[i].text[part.range]);
        assert_eq!([2, 3, 4, 5].map(|row| shown(row, false)), [Some("old "), Some("words "), Some("here"), None]);
        assert_eq!([2, 3, 4, 5].map(|row| shown(row, true)), [Some("new"), Some(""), Some(""), Some("more")]);
        // An unchanged line is wrapped only where there is no room for it.
        assert_eq!((shown(6, false), shown(6, true), shown(7, true)), (Some("last "), Some("last one"), Some("")));
        assert_eq!((rows.row_of(&diff, 4, 0), rows.row_of(&diff, 5, 6)), (5, 7));
    }

    #[test]
    fn headers_of_hunks_are_not_wrapped() {
        let line = DiffLine { kind: LineKind::Hunk, old_no: None, new_no: None, text: "@@ -1,2 +1,2 @@ fn long()".into(), state: Default::default() };
        let diff = FileDiff { lines: vec![line], ..Default::default() };
        assert_eq!(Rows::new(&diff, layout(false, Some([4.0; 2])), |_| 1.0).len(), 1);
    }

    #[test]
    fn splits_the_view() {
        assert_eq!(split(101.0, 0.5, 20.0), [50.0, 50.0]);
        assert_eq!(split(101.0, 0.75, 20.0), [75.0, 25.0]);
        assert_eq!(split(101.0, 0.0, 20.0), [20.0, 80.0]);
        assert_eq!(split(101.0, 1.0, 20.0), [80.0, 20.0]);
        // No room for either.
        assert_eq!(split(31.0, 0.9, 20.0), [15.0, 15.0]);
        assert_eq!(split(0.0, 0.5, 20.0), [0.0, 0.0]);
    }
}
