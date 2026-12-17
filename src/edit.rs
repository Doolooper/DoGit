//! The text of a text field: cursor, selection, deleting by character, word
//! or line, undo, and the UTF-16 offsets input methods use. UI-free;
//! `field.rs` draws it. Offsets are bytes unless said otherwise.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// How far a key moves or deletes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    /// To the start or end of the line.
    Line,
}

#[derive(Clone, Debug, Default)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

#[derive(Debug, Default)]
pub struct Edit {
    text: String,
    selection: Range<usize>,
    /// The cursor is at the start of the selection.
    reversed: bool,
    /// What an input method is composing.
    marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Where the last typed character ended: typing on from there is one undo step.
    typed_to: Option<usize>,
}

impl Edit {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn is_reversed(&self) -> bool {
        self.reversed
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn cursor(&self) -> usize {
        if self.reversed { self.selection.start } else { self.selection.end }
    }

    /// Replace everything and forget the undo steps.
    pub fn reset(&mut self, text: &str) {
        *self = Self { text: text.to_string(), selection: text.len()..text.len(), ..Self::default() };
    }

    /// Put the cursor at `offset`, or stretch the selection to it.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = self.fit(offset..offset).start;
        self.typed_to = None;
        if !extend {
            self.selection = offset..offset;
            self.reversed = false;
            return;
        }
        let anchor = if self.reversed { self.selection.end } else { self.selection.start };
        self.reversed = offset < anchor;
        self.selection = offset.min(anchor)..offset.max(anchor);
    }

    pub fn select(&mut self, range: Range<usize>) {
        let range = self.fit(range);
        self.typed_to = None;
        self.selection = range;
        self.reversed = false;
    }

    pub fn select_all(&mut self) {
        self.select(0..self.text.len());
    }

    /// The word, or run of other characters, around `offset`.
    pub fn select_word(&mut self, offset: usize) {
        let word = self.text.split_word_bound_indices().find(|(i, word)| offset < i + word.len());
        match word.or_else(|| self.text.split_word_bound_indices().next_back()) {
            Some((start, word)) => self.select(start..start + word.len()),
            None => self.select(0..0),
        }
    }

    pub fn left(&mut self, unit: Unit, extend: bool) {
        // From a selection, a plain step goes to its edge.
        let to = if !extend && unit == Unit::Char && !self.selection.is_empty() { self.selection.start } else { self.before(unit) };
        self.move_to(to, extend);
    }

    pub fn right(&mut self, unit: Unit, extend: bool) {
        let to = if !extend && unit == Unit::Char && !self.selection.is_empty() { self.selection.end } else { self.after(unit) };
        self.move_to(to, extend);
    }

    /// Delete the selection, or what a step back covers.
    pub fn backspace(&mut self, unit: Unit) {
        let range = if self.selection.is_empty() { self.before(unit)..self.cursor() } else { self.selection() };
        self.replace(range, "");
    }

    /// Delete the selection, or what a step on covers.
    pub fn delete(&mut self, unit: Unit) {
        let range = if self.selection.is_empty() { self.cursor()..self.after(unit) } else { self.selection() };
        self.replace(range, "");
    }

    /// `at`, or the end of the text when it is past it, or the start of the
    /// character it is in.
    pub fn inside(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// `range` inside the text and on character boundaries. One that is
    /// not would be a mistake elsewhere: it is written to the error log
    /// rather than closing the app.
    fn fit(&self, range: Range<usize>) -> Range<usize> {
        let fitted = self.inside(range.start)..self.inside(range.end.max(range.start));
        if fitted != range {
            crate::errlog::error("a text range outside the text", &format!("{range:?} in {} bytes, cursor at {}", self.text.len(), self.cursor()));
        }
        fitted
    }

    /// Replace `range` with `new` and put the cursor after it.
    pub fn replace(&mut self, range: Range<usize>, new: &str) {
        let range = self.fit(range);
        if range.is_empty() && new.is_empty() {
            return;
        }
        let typing_on = range.is_empty() && self.typed_to == Some(range.start) && !new.contains(char::is_whitespace);
        // Composing with an input method is one step, saved when it began.
        if !typing_on && self.marked.is_none() {
            self.undo.push(Snapshot { text: self.text.clone(), selection: self.selection() });
        }
        self.redo.clear();
        self.marked = None;
        let end = range.start + new.len();
        self.text.replace_range(range, new);
        self.selection = end..end;
        self.reversed = false;
        self.typed_to = (new.chars().count() == 1).then_some(end);
    }

    /// As `replace`, for text an input method is still composing; `selection` is within it.
    pub fn replace_marked(&mut self, range: Range<usize>, new: &str, selection: Option<Range<usize>>) {
        let range = self.fit(range);
        let start = range.start;
        self.replace(range, new);
        self.marked = (!new.is_empty()).then(|| start..start + new.len());
        if let Some(selection) = selection {
            self.selection = self.fit(start + selection.start..start + selection.end);
        }
        self.typed_to = None;
    }

    /// The range a typed or composed text replaces when the system names none.
    pub fn target(&self) -> Range<usize> {
        self.marked().unwrap_or(self.selection())
    }

    pub fn undo(&mut self) {
        if let Some(step) = self.undo.pop() {
            let now = self.restore(step);
            self.redo.push(now);
        }
    }

    pub fn redo(&mut self) {
        if let Some(step) = self.redo.pop() {
            let now = self.restore(step);
            self.undo.push(now);
        }
    }

    fn restore(&mut self, step: Snapshot) -> Snapshot {
        let now = Snapshot { text: std::mem::replace(&mut self.text, step.text), selection: self.selection() };
        self.selection = step.selection;
        self.reversed = false;
        self.marked = None;
        self.typed_to = None;
        now
    }

    fn before(&self, unit: Unit) -> usize {
        let head = &self.text[..self.cursor()];
        match unit {
            Unit::Char => head.grapheme_indices(true).next_back().map_or(0, |(i, _)| i),
            Unit::Word => head.unicode_word_indices().next_back().map_or(0, |(i, _)| i),
            Unit::Line => head.rfind('\n').map_or(0, |i| i + 1),
        }
    }

    fn after(&self, unit: Unit) -> usize {
        let at = self.cursor();
        let tail = &self.text[at..];
        at + match unit {
            Unit::Char => tail.graphemes(true).next().map_or(0, str::len),
            Unit::Word => tail.unicode_word_indices().next().map_or(tail.len(), |(i, word)| i + word.len()),
            Unit::Line => tail.find('\n').unwrap_or(tail.len()),
        }
    }

    pub fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let count = |to: usize| self.text[..to].encode_utf16().count();
        count(range.start)..count(range.end)
    }

    pub fn to_bytes(&self, range: &Range<usize>) -> Range<usize> {
        utf16_to_byte(&self.text, range.start)..utf16_to_byte(&self.text, range.end)
    }
}

/// The byte offset of UTF-16 offset `at` in `text`, at most its end.
pub fn utf16_to_byte(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= at {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &str) -> Edit {
        let mut edit = Edit::default();
        edit.reset(text);
        edit
    }

    fn type_text(edit: &mut Edit, text: &str) {
        for c in text.chars() {
            edit.replace(edit.target(), &c.to_string());
        }
    }

    #[test]
    fn a_range_past_the_text_is_cut_to_it() {
        let mut short = edit("ab");
        short.replace(1..9, "x");
        assert_eq!((short.text(), short.cursor()), ("ax", 2));
        let mut empty = edit("");
        empty.replace(31..31, "path:");
        assert_eq!(empty.text(), "path:");
        // Inside a character: before it.
        let mut wide = edit("é");
        wide.move_to(1, false);
        assert_eq!(wide.cursor(), 0);
        wide.select(0..7);
        assert_eq!(wide.selection(), 0..2);
    }

    #[test]
    fn steps_over_whole_characters() {
        let mut e = edit("ae\u{301}👨‍👩‍👧");
        e.left(Unit::Char, false);
        assert_eq!(e.cursor(), "ae\u{301}".len());
        e.backspace(Unit::Char);
        assert_eq!(e.text(), "a👨‍👩‍👧");
    }

    #[test]
    fn moves_and_deletes_by_word_and_line() {
        let mut e = edit("fix the parser\nand more");
        e.left(Unit::Word, false);
        assert_eq!(e.cursor(), "fix the parser\nand ".len());
        e.left(Unit::Line, false);
        assert_eq!(e.cursor(), "fix the parser\n".len());
        e.left(Unit::Char, false);
        e.backspace(Unit::Word);
        assert_eq!(e.text(), "fix the \nand more");
        e.left(Unit::Line, false);
        e.delete(Unit::Line);
        assert_eq!(e.text(), "\nand more");
    }

    #[test]
    fn selection_grows_shrinks_and_turns_around() {
        let mut e = edit("abcdef");
        e.move_to(3, false);
        e.right(Unit::Char, true);
        assert_eq!((e.selection(), e.is_reversed()), (3..4, false));
        e.left(Unit::Char, true);
        e.left(Unit::Char, true);
        assert_eq!((e.selection(), e.is_reversed(), e.cursor()), (2..3, true, 2));
        e.right(Unit::Char, false);
        assert_eq!(e.selection(), 3..3);
        e.select_all();
        e.replace(e.target(), "x");
        assert_eq!(e.text(), "x");
    }

    #[test]
    fn double_click_takes_the_word() {
        let mut e = edit("fix src/app.rs now");
        e.select_word(1);
        assert_eq!(e.selected_text(), "fix");
        e.select_word(100);
        assert_eq!(e.selected_text(), "now");
    }

    #[test]
    fn typing_a_word_is_one_undo_step() {
        let mut e = edit("");
        type_text(&mut e, "fix it");
        e.undo();
        assert_eq!(e.text(), "fix");
        e.undo();
        assert_eq!(e.text(), "");
        e.redo();
        e.redo();
        assert_eq!((e.text(), e.cursor()), ("fix it", 6));
        e.undo();
        type_text(&mut e, "!");
        e.redo(); // nothing left to redo
        assert_eq!(e.text(), "fix!");
    }

    #[test]
    fn composed_text_is_replaced_and_undone_as_one() {
        let mut e = edit("a");
        e.replace_marked(e.target(), "k", None);
        e.replace_marked(e.target(), "か", Some(0..3));
        assert_eq!((e.text(), e.marked()), ("aか", Some(1..4)));
        e.replace(e.target(), "蚊");
        assert_eq!((e.text(), e.marked()), ("a蚊", None));
        e.undo();
        assert_eq!(e.text(), "a");
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let e = edit("a😀é");
        let bytes = 1.."a😀".len();
        assert_eq!(e.to_utf16(&bytes), 1..3);
        assert_eq!(e.to_bytes(&(1..3)), bytes);
        assert_eq!(e.to_bytes(&(0..99)), 0..e.text().len());
    }
}
