//! Moving around lists with the keyboard: the fixed keys (arrows, Page
//! Up/Down, Home/End, Tab) and what they do in the history and in the file
//! trees. These keys are not configurable; actions are, in `shortcuts.rs`.
//! UI-free and shared with `gpui/`; reading egui's key presses is in
//! `key_input.rs`.

use crate::file_tree::TreeRow;

/// The list that gets the arrow keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    History,
    CommitFiles,
    Unstaged,
    Staged,
}

impl Pane {
    /// The panes shown in a mode, in Tab order.
    pub fn cycle(changes_mode: bool) -> &'static [Pane] {
        if changes_mode { &[Pane::Unstaged, Pane::Staged] } else { &[Pane::History, Pane::CommitFiles] }
    }

    /// The next pane (or previous with `back`) among those shown in the mode.
    pub fn next(self, changes_mode: bool, back: bool) -> Pane {
        let panes = Self::cycle(changes_mode);
        let at = panes.iter().position(|&p| p == self).unwrap_or(0);
        let step = if back { panes.len() - 1 } else { 1 };
        panes[(at + step) % panes.len()]
    }
}

/// One navigation key press. Presses are applied one per frame, in order, so
/// a move followed by Left acts on the row the move reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavKeys {
    /// Rows to move: ±1 per arrow.
    pub rows: i32,
    /// Pages to move: ±1 per Page Up/Down.
    pub pages: i32,
    pub home: bool,
    pub end: bool,
    pub left: bool,
    pub right: bool,
    /// +1 for Tab, -1 for Shift+Tab.
    pub tab: i32,
}

impl NavKeys {
    pub fn is_empty(&self) -> bool {
        *self == NavKeys::default()
    }

    /// How far to go, for `step`.
    fn by(&self, page: usize) -> isize {
        if self.home {
            isize::MIN
        } else if self.end {
            isize::MAX
        } else {
            self.rows as isize + self.pages as isize * page.max(1) as isize
        }
    }

    /// Moves up or down (not Left/Right or Tab).
    pub fn moves(&self) -> bool {
        self.rows != 0 || self.pages != 0 || self.home || self.end
    }
}

/// Where a list of `len` rows goes from `at`; `page` is the rows that fit on screen.
pub fn list_target(at: Option<usize>, len: usize, keys: &NavKeys, page: usize) -> Option<usize> {
    step(at, len, keys.by(page))
}

/// The row `by` further from `at` in a list of `len`, stopping at its ends
/// (`isize::MIN` and `MAX` go there). From nowhere to the first, or the last.
pub fn step(at: Option<usize>, len: usize, by: isize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match at {
        Some(at) => at.saturating_add_signed(by).min(last),
        None if by == isize::MAX => last,
        None => 0,
    })
}

/// `step` in a list where not every row can be selected: on to the next that
/// can, or else back to the nearest.
pub fn step_over(at: Option<usize>, len: usize, by: isize, selectable: impl Fn(usize) -> bool) -> Option<usize> {
    let selectable = |&i: &usize| selectable(i);
    let to = step(at, len, by)?;
    if by < 0 {
        (0..=to).rev().find(selectable).or_else(|| (to..len).find(selectable))
    } else {
        (to..len).find(selectable).or_else(|| (0..to).rev().find(selectable))
    }
}

/// A position in a folder tree: a folder by its key, or a file by its index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeCursor {
    Folder(String),
    File(usize),
}

impl TreeCursor {
    pub fn of(row: &TreeRow) -> TreeCursor {
        match row {
            TreeRow::Folder { key, .. } => TreeCursor::Folder(key.clone()),
            TreeRow::File { index, .. } => TreeCursor::File(*index),
        }
    }

    /// The row this cursor is on, if it is visible.
    pub fn row_in(&self, rows: &[TreeRow]) -> Option<usize> {
        rows.iter().position(|row| match (self, row) {
            (TreeCursor::Folder(k), TreeRow::Folder { key, .. }) => k == key,
            (TreeCursor::File(i), TreeRow::File { index, .. }) => i == index,
            _ => false,
        })
    }
}

/// What a key does in a folder tree.
#[derive(Debug, PartialEq, Eq)]
pub enum TreeMove {
    None,
    /// Put the cursor here.
    Select(TreeCursor),
    /// Open or close this folder (by key); the cursor stays on it.
    Toggle(String),
}

/// Up/Down/Page/Home/End move over all rows. Left closes an open folder, or
/// goes to the parent folder. Right opens a closed folder, or goes into an
/// open one.
pub fn tree_move(rows: &[TreeRow], cursor: Option<&TreeCursor>, keys: &NavKeys, page: usize) -> TreeMove {
    let at = cursor.and_then(|c| c.row_in(rows));
    if keys.moves() {
        return match list_target(at, rows.len(), keys, page) {
            Some(row) if Some(row) != at => TreeMove::Select(TreeCursor::of(&rows[row])),
            _ => TreeMove::None,
        };
    }
    if !keys.left && !keys.right {
        return TreeMove::None;
    }
    match at {
        Some(at) => fold_move(rows, at, keys.right),
        None => rows.first().map_or(TreeMove::None, |first| TreeMove::Select(TreeCursor::of(first))),
    }
}

/// Right (`open`) or Left on the row `at`, as in `tree_move`.
pub fn fold_move(rows: &[TreeRow], at: usize, open: bool) -> TreeMove {
    let to = match &rows[at] {
        TreeRow::Folder { key, expanded, .. } if *expanded != open => return TreeMove::Toggle(key.clone()),
        TreeRow::Folder { .. } if open => rows.get(at + 1),
        TreeRow::File { .. } if open => None,
        row => rows[..at].iter().rev().find(|r| matches!(r, TreeRow::Folder { .. }) && depth(r) < depth(row)),
    };
    to.map_or(TreeMove::None, |row| TreeMove::Select(TreeCursor::of(row)))
}

fn depth(row: &TreeRow) -> usize {
    match row {
        TreeRow::Folder { depth, .. } | TreeRow::File { depth, .. } => *depth,
    }
}

/// Scroll offset that brings `row` (of `row_height`) into a view of
/// `view_height` currently at `offset`, if it is outside.
pub fn scroll_into_view(row: usize, row_height: f32, offset: f32, view_height: f32) -> Option<f32> {
    let top = row as f32 * row_height;
    let bottom = top + row_height;
    if top < offset {
        Some(top)
    } else if bottom > offset + view_height {
        Some(bottom - view_height)
    } else {
        None
    }
}

/// Where a scrolling list is, so a keyboard move scrolls only when the row
/// would leave the view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ListView {
    /// Scroll offset and visible height, from the last frame.
    pub offset: f32,
    pub height: f32,
    /// Offset to scroll to on the next frame.
    pub pending: Option<f32>,
}

impl ListView {
    pub fn reveal(&mut self, row: usize, row_height: f32) {
        if let Some(offset) = scroll_into_view(row, row_height, self.offset, self.height) {
            self.pending = Some(offset);
        }
    }

    pub fn page(&self, row_height: f32) -> usize {
        page_rows(self.height, row_height)
    }
}

/// Rows that fit in `view_height`, at least one.
pub fn page_rows(view_height: f32, row_height: f32) -> usize {
    ((view_height / row_height).floor() as usize).saturating_sub(1).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_tree;
    use std::collections::HashSet;

    #[test]
    fn list_moves_clamp() {
        let down = NavKeys { rows: 1, ..Default::default() };
        let page_up = NavKeys { pages: -1, ..Default::default() };
        assert_eq!(list_target(Some(3), 10, &down, 5), Some(4));
        assert_eq!(list_target(Some(9), 10, &down, 5), Some(9));
        assert_eq!(list_target(Some(3), 10, &page_up, 5), Some(0));
        assert_eq!(list_target(None, 10, &down, 5), Some(0));
        assert_eq!(list_target(Some(3), 10, &NavKeys { end: true, ..Default::default() }, 5), Some(9));
        assert_eq!(list_target(Some(3), 0, &down, 5), None);
    }

    #[test]
    fn steps_pass_over_headers_and_stop_at_the_ends() {
        // Rows 0 and 6 are headers.
        let step = |at, by| step_over(at, 8, by, |i| i != 0 && i != 6);
        assert_eq!(step(None, 0), Some(1));
        assert_eq!(step(None, -1), Some(1));
        assert_eq!(step(Some(5), 1), Some(7));
        assert_eq!(step(Some(7), -1), Some(5));
        assert_eq!(step(Some(1), -1), Some(1));
        assert_eq!(step(Some(7), 1), Some(7));
        assert_eq!(step(Some(4), isize::MIN), Some(1));
        assert_eq!(step(Some(4), isize::MAX), Some(7));
        assert_eq!(step(None, isize::MAX), Some(7));
        assert_eq!(step(Some(4), 2), Some(7));
        assert_eq!(step_over(None, 0, 1, |_| true), None);
        assert_eq!(step_over(None, 2, 0, |_| false), None);
    }

    #[test]
    fn tabs_between_the_panes_of_a_mode() {
        assert_eq!(Pane::History.next(false, false), Pane::CommitFiles);
        assert_eq!(Pane::CommitFiles.next(false, false), Pane::History);
        assert_eq!(Pane::Unstaged.next(true, true), Pane::Staged);
        // A pane from the other mode starts the cycle.
        assert_eq!(Pane::History.next(true, false), Pane::Staged);
    }

    #[test]
    fn tree_keys() {
        let paths = ["src/app.rs", "src/ui/b.rs", "top.rs"];
        let rows = file_tree::rows(&paths, &HashSet::new());
        // src, ui, b.rs, app.rs, top.rs
        let down = NavKeys { rows: 1, ..Default::default() };
        let left = NavKeys { left: true, ..Default::default() };
        let right = NavKeys { right: true, ..Default::default() };
        let src = TreeCursor::Folder("src".into());
        let ui = TreeCursor::Folder("src/ui".into());

        assert_eq!(tree_move(&rows, Some(&src), &down, 5), TreeMove::Select(ui.clone()));
        assert_eq!(tree_move(&rows, None, &down, 5), TreeMove::Select(src.clone()));
        // Left on a file goes to its folder; on an open folder it closes it.
        assert_eq!(tree_move(&rows, Some(&TreeCursor::File(1)), &left, 5), TreeMove::Select(ui.clone()));
        assert_eq!(tree_move(&rows, Some(&ui), &left, 5), TreeMove::Toggle("src/ui".into()));
        assert_eq!(tree_move(&rows, Some(&TreeCursor::File(0)), &left, 5), TreeMove::Select(src.clone()));
        assert_eq!(tree_move(&rows, Some(&TreeCursor::File(2)), &left, 5), TreeMove::None);
        // Right goes into an open folder; on a closed one it opens it.
        assert_eq!(tree_move(&rows, Some(&src), &right, 5), TreeMove::Select(ui.clone()));
        let closed = file_tree::rows(&paths, &HashSet::from(["src".to_string()]));
        assert_eq!(tree_move(&closed, Some(&src), &right, 5), TreeMove::Toggle("src".into()));
        // A file that is hidden in a closed folder: start from the top.
        assert_eq!(tree_move(&closed, Some(&TreeCursor::File(1)), &down, 5), TreeMove::Select(src));
    }

    #[test]
    fn scrolls_only_when_needed() {
        assert_eq!(scroll_into_view(0, 24.0, 48.0, 240.0), Some(0.0));
        assert_eq!(scroll_into_view(3, 24.0, 0.0, 240.0), None);
        assert_eq!(scroll_into_view(20, 24.0, 0.0, 240.0), Some(21.0 * 24.0 - 240.0));
        assert_eq!(page_rows(240.0, 24.0), 9);
        assert_eq!(page_rows(10.0, 24.0), 1);
    }
}
