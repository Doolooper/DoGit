//! Moving around lists with the keyboard: what the fixed keys (arrows, Page
//! Up/Down, Home/End) do in the history and in the file trees. They are not
//! configurable; actions are, in `shortcuts.rs`. UI-free.

use crate::file_tree::TreeRow;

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

/// Right (`open`) or Left on the row `at`. Left closes an open folder, or
/// goes to the parent folder. Right opens a closed folder, or goes into an
/// open one.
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
    fn steps_stop_at_the_ends() {
        assert_eq!(step(Some(3), 10, 1), Some(4));
        assert_eq!(step(Some(9), 10, 1), Some(9));
        assert_eq!(step(Some(3), 10, -5), Some(0));
        assert_eq!(step(None, 10, 1), Some(0));
        assert_eq!(step(Some(3), 10, isize::MAX), Some(9));
        assert_eq!(step(Some(3), 0, 1), None);
    }

    #[test]
    fn left_and_right_in_a_tree() {
        let paths = ["src/app.rs", "src/ui/b.rs", "top.rs"];
        let rows = file_tree::rows(&paths, &HashSet::new());
        let src = TreeCursor::Folder("src".into());
        let ui = TreeCursor::Folder("src/ui".into());
        let go = |rows: &[TreeRow], from: &TreeCursor, open| fold_move(rows, from.row_in(rows).unwrap(), open);

        // Left on a file goes to its folder; on an open folder it closes it.
        assert_eq!(go(&rows, &TreeCursor::File(1), false), TreeMove::Select(ui.clone()));
        assert_eq!(go(&rows, &ui, false), TreeMove::Toggle("src/ui".into()));
        assert_eq!(go(&rows, &TreeCursor::File(0), false), TreeMove::Select(src.clone()));
        assert_eq!(go(&rows, &TreeCursor::File(2), false), TreeMove::None);
        // Right goes into an open folder; on a closed one it opens it.
        assert_eq!(go(&rows, &src, true), TreeMove::Select(ui));
        assert_eq!(go(&rows, &TreeCursor::File(0), true), TreeMove::None);
        let closed = file_tree::rows(&paths, &HashSet::from(["src".to_string()]));
        assert_eq!(go(&closed, &src, true), TreeMove::Toggle("src".into()));
        // A file in a closed folder has no row.
        assert_eq!(TreeCursor::File(1).row_in(&closed), None);
    }

    #[test]
    fn rows_of_a_page() {
        assert_eq!(page_rows(240.0, 24.0), 9);
        assert_eq!(page_rows(10.0, 24.0), 1);
    }
}
