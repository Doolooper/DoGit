//! The changed files of a commit or a stash as a folder tree: its rows, which
//! folders are closed, the file that is open, and the keyboard's place.

use std::collections::HashSet;

use gpui::{Div, Stateful, div, prelude::*};

use crate::diff::{self, FileChange, Lines};
use crate::file_tree::{self, TreeRow};
use crate::icons;
use crate::look::pt;
use crate::nav::{self, TreeCursor, TreeMove};
use crate::parts;
use crate::stop::Stop;
use crate::theme::{Theme, color};

/// The height of a row.
pub const ROW: f32 = 22.0;

pub struct Files {
    files: Vec<FileChange>,
    /// Of each file, once they are counted.
    lines: Vec<Option<Lines>>,
    rows: Vec<TreeRow>,
    closed: HashSet<String>,
    open: Option<usize>,
    /// On the open file, or on a folder while that stays open.
    cursor: Option<TreeCursor>,
}

impl Files {
    pub fn new(files: Vec<FileChange>) -> Self {
        let mut files = Self { files, lines: Vec::new(), rows: Vec::new(), closed: HashSet::new(), open: None, cursor: None };
        files.arrange();
        files
    }

    /// The job that counts the lines of every file, for `show_lines`.
    pub fn count(&self, handle: gix::ThreadSafeRepository, stop: Stop) -> impl FnOnce() -> Vec<Option<Lines>> + Send + use<> {
        let files = self.files.clone();
        move || diff::count_lines(&handle, &files, &stop, diff::file_lines)
    }

    pub fn show_lines(&mut self, lines: Vec<Option<Lines>>) {
        self.lines = lines;
    }

    /// Lay out the rows again.
    fn arrange(&mut self) {
        let paths: Vec<&str> = self.files.iter().map(|f| f.path.as_str()).collect();
        self.rows = file_tree::rows(&paths, &self.closed);
    }

    /// As git lists them.
    pub fn all(&self) -> &[FileChange] {
        &self.files
    }

    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// The file that is open.
    pub fn open(&self) -> Option<&FileChange> {
        self.files.get(self.open?)
    }

    pub fn open_file(&mut self, index: usize) -> Option<&FileChange> {
        let file = self.files.get(index)?;
        self.open = Some(index);
        self.cursor = Some(TreeCursor::File(index));
        Some(file)
    }

    /// The row of the cursor, unless a closed folder hides it.
    pub fn cursor_row(&self) -> Option<usize> {
        self.cursor.as_ref()?.row_in(&self.rows)
    }

    /// What the cursor is on, unless a closed folder hides it.
    pub fn at_cursor(&self) -> Option<(usize, TreeCursor)> {
        Some((self.cursor_row()?, self.cursor.clone()?))
    }

    /// Open or close a folder.
    pub fn toggle(&mut self, key: &str) {
        if !self.closed.remove(key) {
            self.closed.insert(key.to_string());
        }
        self.arrange();
    }

    /// A click on a folder: the cursor goes there too.
    pub fn press(&mut self, key: &str) {
        self.toggle(key);
        self.cursor = Some(TreeCursor::Folder(key.to_string()));
    }

    /// Move the cursor `by` rows. Says which file to open, if it is on another.
    pub fn step(&mut self, by: isize) -> Option<usize> {
        let to = nav::step(self.cursor_row(), self.rows.len(), by)?;
        self.put_cursor(TreeCursor::of(&self.rows[to]))
    }

    /// Right (`open`) or Left; then as `step`.
    pub fn fold(&mut self, open: bool) -> Option<usize> {
        match nav::fold_move(&self.rows, self.cursor_row()?, open) {
            TreeMove::Toggle(key) => self.toggle(&key),
            TreeMove::Select(to) => return self.put_cursor(to),
            TreeMove::None => {}
        }
        None
    }

    fn put_cursor(&mut self, to: TreeCursor) -> Option<usize> {
        let file = if let TreeCursor::File(index) = to { Some(index) } else { None };
        self.cursor = Some(to);
        file.filter(|_| file != self.open)
    }

    /// How a row looks, and what it is of; give it what a click does.
    pub fn row(&self, row: usize, theme: &'static Theme) -> Option<(Stateful<Div>, TreeCursor)> {
        let at = self.rows.get(row)?;
        let lines = if let TreeRow::File { index, .. } = at { self.lines.get(*index).copied().flatten() } else { None };
        let (label, selector) = match at {
            TreeRow::Folder { key, name, depth, expanded, files } => (parts::folder_label(*depth, *expanded, name, files.len(), theme), format!("folder-{key}")),
            TreeRow::File { index, depth, name } => {
                let file = &self.files[*index];
                let name = match &file.old_path {
                    Some(old) => format!("{name} ← {old}"),
                    None => name.clone(),
                };
                (parts::tree_label(*depth, file.kind.letter(), theme.change(file.kind), icons::FILE, theme.weak, name), format!("file-{index}"))
            }
        };
        let target = TreeCursor::of(at);
        let hover = color(theme.hover);
        let el = div()
            .id(row)
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .w_full()
            .h(pt(ROW))
            .px_3()
            .map(|el| if self.cursor.as_ref() == Some(&target) { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
            .child(label)
            .when(lines.is_some(), |el| el.gap_2().child(parts::line_counts(lines, theme)));
        Some((el, target))
    }
}

#[cfg(test)]
pub mod tests {
    use gix::ObjectId;

    use super::*;
    use crate::diff::ChangeKind;

    impl Files {
        /// Each file with its counted lines, as "a.txt +1 -2".
        pub fn counted(&self) -> Vec<String> {
            let lines = self.lines.iter().map(|lines| lines.map_or(String::new(), |lines| format!(" +{} -{}", lines.added, lines.removed)));
            self.files.iter().zip(lines).map(|(file, lines)| file.path.clone() + &lines).collect()
        }

        /// The folder or file the cursor is on.
        pub fn cursor_name(&self) -> String {
            match &self.cursor {
                Some(TreeCursor::Folder(key)) => format!("{key}/"),
                Some(TreeCursor::File(index)) => self.files[*index].path.clone(),
                None => String::new(),
            }
        }
    }

    #[test]
    fn the_cursor_opens_files_and_passes_over_folders() {
        let file = |path: &str| FileChange {
            path: path.into(),
            old_path: None,
            kind: ChangeKind::Added,
            old_id: None,
            new_id: Some(ObjectId::null(gix::hash::Kind::Sha1)),
            is_submodule: false,
        };
        let mut files = Files::new(["README.md", "src/app.rs", "src/ui/a.rs"].map(file).to_vec());
        // src, src/ui, a.rs, app.rs, README.md
        files.open_file(0);
        assert_eq!(files.cursor_row(), Some(4));
        assert_eq!(files.step(-1), Some(1));
        files.open_file(1);
        assert_eq!((files.step(-2), files.cursor_name()), (None, "src/ui/".into()));
        assert_eq!(files.open().unwrap().path, "src/app.rs", "a folder leaves the file open");
        assert_eq!((files.step(2), files.cursor_name()), (None, "src/app.rs".into()), "it is open already");
        assert_eq!((files.fold(false), files.cursor_name()), (None, "src/".into()));
        files.fold(false);
        assert_eq!(files.rows(), 2);
        assert_eq!(files.step(isize::MAX), Some(0));
        // A file that a closed folder hides has no row; the keys start at the top.
        files.open_file(2);
        assert_eq!(files.cursor_row(), None);
        assert_eq!(files.fold(true), None);
        assert_eq!((files.step(1), files.cursor_name()), (None, "src/".into()));
        assert_eq!(Files::new(Vec::new()).step(1), None);
    }
}
