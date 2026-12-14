//! Moving around lists with the keyboard: the fixed keys (arrows, Page
//! Up/Down, Home/End, Tab) and what they do in the history and in the file
//! trees. These keys are not configurable; actions are, in `shortcuts.rs`.
//! UI-free apart from reading key presses in `NavKeys::take`.

use eframe::egui::{Event, Key};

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
    /// Take the navigation keys (without Cmd, Ctrl or Alt) out of `events`, one per press.
    pub fn take(events: &mut Vec<Event>) -> Vec<NavKeys> {
        let mut presses = Vec::new();
        events.retain(|event| {
            let Event::Key { key, pressed: true, modifiers, .. } = event else {
                return true;
            };
            if modifiers.command || modifiers.ctrl || modifiers.alt || modifiers.mac_cmd {
                return true;
            }
            let mut keys = NavKeys::default();
            match (key, modifiers.shift) {
                (Key::ArrowUp, false) => keys.rows -= 1,
                (Key::ArrowDown, false) => keys.rows += 1,
                (Key::PageUp, false) => keys.pages -= 1,
                (Key::PageDown, false) => keys.pages += 1,
                (Key::Home, false) => keys.home = true,
                (Key::End, false) => keys.end = true,
                (Key::ArrowLeft, false) => keys.left = true,
                (Key::ArrowRight, false) => keys.right = true,
                (Key::Tab, shift) => keys.tab += if shift { -1 } else { 1 },
                _ => return true,
            }
            presses.push(keys);
            false
        });
        presses
    }

    pub fn is_empty(&self) -> bool {
        *self == NavKeys::default()
    }

    /// Moves up or down (not Left/Right or Tab).
    pub fn moves(&self) -> bool {
        self.rows != 0 || self.pages != 0 || self.home || self.end
    }
}

/// Where a list of `len` rows goes from `at`; `page` is the rows that fit on screen.
pub fn list_target(at: Option<usize>, len: usize, keys: &NavKeys, page: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if keys.home {
        return Some(0);
    }
    if keys.end {
        return Some(len - 1);
    }
    let Some(at) = at else {
        return Some(0);
    };
    let step = i64::from(keys.rows) + i64::from(keys.pages) * page.max(1) as i64;
    Some((at as i64 + step).clamp(0, len as i64 - 1) as usize)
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
    let Some(at) = at else {
        return if (keys.left || keys.right) && !rows.is_empty() { TreeMove::Select(TreeCursor::of(&rows[0])) } else { TreeMove::None };
    };
    match &rows[at] {
        TreeRow::Folder { key, expanded: true, .. } if keys.left => TreeMove::Toggle(key.clone()),
        TreeRow::Folder { key, expanded: false, .. } if keys.right => TreeMove::Toggle(key.clone()),
        TreeRow::Folder { expanded: true, .. } if keys.right => match rows.get(at + 1) {
            Some(child) => TreeMove::Select(TreeCursor::of(child)),
            None => TreeMove::None,
        },
        row if keys.left => {
            let depth = depth(row);
            match rows[..at].iter().rev().find(|r| matches!(r, TreeRow::Folder { .. }) && self::depth(r) < depth) {
                Some(parent) => TreeMove::Select(TreeCursor::of(parent)),
                None => TreeMove::None,
            }
        }
        _ => TreeMove::None,
    }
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
    use eframe::egui::Modifiers;
    use std::collections::HashSet;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    #[test]
    fn takes_only_plain_navigation_keys() {
        let mut events = vec![
            press(Key::ArrowDown, Modifiers::NONE),
            press(Key::ArrowDown, Modifiers::NONE),
            press(Key::ArrowUp, Modifiers::COMMAND),
            press(Key::Tab, Modifiers::SHIFT),
            press(Key::Space, Modifiers::NONE),
            press(Key::PageDown, Modifiers::NONE),
        ];
        let presses = NavKeys::take(&mut events);
        let down = NavKeys { rows: 1, ..Default::default() };
        let expected =
            [down, down, NavKeys { tab: -1, ..Default::default() }, NavKeys { pages: 1, ..Default::default() }];
        assert_eq!(presses, expected);
        assert_eq!(events.len(), 2, "Cmd+Up and Space are left for others");
    }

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
