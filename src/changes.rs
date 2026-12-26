//! The Changes mode: unstaged and staged files as folder trees, the commit
//! message, and the diff of the selected file; conflicts are in
//! `changes/resolve.rs`, picking lines of the diff in `changes/lines.rs`,
//! the blame of the working copy in `changes/blame.rs`. Git runs on
//! background threads, one action at a time.

mod blame;
mod coauthor;
pub mod lines;
mod resolve;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gix::ObjectId;
use gpui::{
    App, ClickEvent, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle, Focusable, Hsla, MouseButton, MouseDownEvent,
    ScrollStrategy, Task, UniformListScrollHandle, Window, div, prelude::*, relative, uniform_list,
};

use crate::diff::{ChangeKind, Lines};
use crate::diff_view;
use crate::commit_help;
use crate::difftool;
use crate::discard;
use crate::field::{Changed, Field};
use crate::file_menu::{Ask, Target};
use crate::ignore;
use crate::file_tree::{self, TreeRow};
use crate::code_select::{CodeSelect, Selected as TextSelected};
use crate::find_bar::FindBar;
use crate::git;
use crate::icons;
use crate::keys::{self, CloseSearch, Collapse, Confirm, DiscardChanges, Expand, ToggleStaged};
use crate::look::{self, pt};
use crate::nav::{self, TreeMove};
use crate::partial::Pick;
use crate::parts;
use crate::parts::WithScrollbar;
use crate::patches;
use crate::shortcuts::Action;
use crate::stash_form::StashForm;
use crate::stop::Stop;
use crate::theme::{Theme, color};
use crate::worktree::{self, StatusEntry, WorkingStatus};

const ROW: f32 = 22.0;

/// With more changed files than this their lines are not counted: they are
/// all read for it, each time something changes.
const MAX_COUNTED: usize = 5_000;

/// HEAD moved, so the history must be read again.
pub struct Committed;

/// The same for the stash list.
pub struct Stashed;

/// Show this commit in the history, with this file of it: a line of the blame was clicked.
pub struct ShowCommit(pub ObjectId, pub String);

/// The file and folder lists, in the order the arrow keys go through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Conflicts,
    Unstaged,
    Staged,
}

const SIDES: [Side; 3] = [Side::Conflicts, Side::Unstaged, Side::Staged];

/// What a git action may change besides the files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Moves {
    Nothing,
    Head,
    Stashes,
}

/// What a git action did.
enum Outcome {
    Changed,
    /// A new commit, with its summary.
    Committed(String),
    /// The last commit replaced by this one.
    Amended(String),
    /// A merge or the like finished, with the message in the field.
    Continued(String),
    /// Something else, with what to say about it.
    Finished(String),
}

/// A row that stays the same row when the status is read again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Folder(String),
    File(String),
}

/// The last commit is to be replaced, not followed by another.
struct Amend {
    /// Its id.
    head: String,
    /// Its message, which the field starts with.
    was: String,
    /// What was in the field before, to go back to.
    draft: String,
}

#[derive(Default)]
struct List {
    entries: Vec<StatusEntry>,
    rows: Rc<Vec<TreeRow>>,
    scroll: UniformListScrollHandle,
}

impl List {
    fn place(&self, row: usize) -> Option<Place> {
        Some(match self.rows.get(row)? {
            TreeRow::Folder { key, .. } => Place::Folder(key.clone()),
            TreeRow::File { index, .. } => Place::File(self.entries[*index].path.clone()),
        })
    }

    fn row_of(&self, place: &Place) -> Option<usize> {
        (0..self.rows.len()).find(|&row| self.place(row).as_ref() == Some(place))
    }

    /// The files of a row: one, or all below a folder.
    fn files(&self, row: usize) -> Vec<usize> {
        match self.rows.get(row) {
            Some(TreeRow::Folder { files, .. }) => files.clone(),
            Some(TreeRow::File { index, .. }) => vec![*index],
            None => Vec::new(),
        }
    }

    /// The file the cursor goes to when the files of `row` leave the list: the
    /// next one that stays, else the one before.
    fn after_leaving(&self, row: usize) -> Option<Place> {
        let leaving = self.files(row);
        let stays = |row: &usize| matches!(&self.rows[*row], TreeRow::File { index, .. } if !leaving.contains(index));
        (row..self.rows.len()).find(stays).or_else(|| (0..row).rev().find(stays)).and_then(|row| self.place(row))
    }
}

/// The entries of each of `SIDES`.
fn split(status: &WorkingStatus) -> [Vec<StatusEntry>; 3] {
    [status.conflicted().cloned().collect(), status.unstaged().cloned().collect(), status.staged().cloned().collect()]
}

pub struct Changes {
    path: PathBuf,
    handle: gix::ThreadSafeRepository,
    focus: FocusHandle,
    status: Option<WorkingStatus>,
    lists: [List; 3],
    /// How many lines each file adds and removes, as last counted.
    lines: HashMap<(Side, String), Lines>,
    collapsed: HashSet<(Side, String)>,
    cursor: Option<(Side, Place)>,
    /// The file whose diff is shown: the cursor's, or the last it was on.
    shown: Option<(Side, String)>,
    diff: Option<diff_view::Read>,
    /// The file that `diff` is of: that of `shown`, except while it is read.
    diff_of: Option<(Side, String)>,
    /// The lines picked in the diff.
    pick: Option<Pick>,
    /// Pick this hunk or line (true: line) of the next diff, if it is of this list.
    resume: Option<(Side, bool, usize)>,
    /// The mouse went down on a line and is not up yet.
    dragging: bool,
    lines_focus: FocusHandle,
    diff_scroll: UniformListScrollHandle,
    /// The blame is shown in place of the diff.
    blame_on: bool,
    blame: Option<crate::blame_view::Read>,
    /// The file that `blame` is of, or is being read for.
    blame_of: Option<String>,
    blame_scroll: UniformListScrollHandle,
    /// The line of the blame the keys are on.
    blame_at: Option<usize>,
    find: Entity<FindBar>,
    /// The text selected in the diff or blame. Then no lines are picked.
    select: Entity<CodeSelect>,
    message: Entity<Field>,
    /// The message git prepared for Continue, as last put in the field.
    prepared: String,
    /// git's commit template, as last put in the field.
    templated: String,
    /// Of the co-author list's search.
    coauthor_search: Entity<Field>,
    amend: Option<Amend>,
    /// Of the lists, in points at zoom 1.0.
    width: f32,
    /// Of the Staged list, in points at zoom 1.0, once its edge was dragged;
    /// until then the two lists share the room.
    staged_height: Option<f32>,
    places: look::Places,
    busy: bool,
    error: Option<String>,
    info: Option<String>,
    /// The Resolve menu, the question before aborting or discarding, or what to stash.
    popup: Option<resolve::Popup>,
    stash: StashForm,
    popup_focus: FocusHandle,
    /// The question is about lines of the diff, where the keyboard goes back to.
    back_to_lines: bool,
    /// Replacing one drops the older answer.
    reading: Task<()>,
    diffing: Task<()>,
    blaming: Task<()>,
    counting: Task<()>,
    /// Reads the message to amend.
    recalling: Task<()>,
    /// Reads the people for the co-author list.
    reading_authors: Task<()>,
}

impl EventEmitter<Committed> for Changes {}
impl EventEmitter<Stashed> for Changes {}
impl EventEmitter<Ask> for Changes {}
impl EventEmitter<ShowCommit> for Changes {}

impl Focusable for Changes {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Dragging the edge between the lists and the diff.
struct Edge;

/// Dragging the edge between the Unstaged and Staged lists. A type of its
/// own: the column of the lists measures it, not the whole mode.
struct StagedEdge;

impl Changes {
    pub fn new(path: PathBuf, handle: gix::ThreadSafeRepository, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| Field::new("Summary line, then optional details", true, cx));
        // The Commit button depends on the message.
        cx.subscribe(&message, |_, _, _: &Changed, cx| cx.notify()).detach();
        let coauthor_search = cx.new(|cx| Field::new("Search by name or email", false, cx));
        // The list follows the search, from its first row.
        cx.subscribe(&coauthor_search, |this: &mut Self, _, _: &Changed, cx| {
            if let Some(resolve::Popup::CoAuthor { at, .. }) = &mut this.popup {
                *at = 0;
            }
            cx.notify();
        })
        .detach();
        let lines_focus = cx.focus_handle();
        let select = cx.new(|cx| CodeSelect::new(lines_focus.clone(), true, cx));
        cx.observe(&select, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&select, |this: &mut Self, _, _: &TextSelected, _| (this.pick, this.blame_at, this.dragging) = (None, None, false)).detach();
        let mut this = Self {
            path,
            handle,
            focus: cx.focus_handle(),
            status: None,
            lists: Default::default(),
            lines: HashMap::new(),
            collapsed: HashSet::new(),
            cursor: None,
            shown: None,
            diff: None,
            diff_of: None,
            pick: None,
            resume: None,
            dragging: false,
            find: cx.new(|cx| FindBar::new(lines_focus.clone(), cx)),
            select,
            lines_focus,
            diff_scroll: UniformListScrollHandle::new(),
            blame_on: false,
            blame: None,
            blame_of: None,
            blame_scroll: UniformListScrollHandle::new(),
            blame_at: None,
            message,
            prepared: String::new(),
            templated: String::new(),
            coauthor_search,
            amend: None,
            width: 380.0,
            staged_height: None,
            places: look::Places::new(cx),
            busy: false,
            error: None,
            info: None,
            popup: None,
            stash: StashForm::new(cx),
            popup_focus: cx.focus_handle(),
            back_to_lines: false,
            reading: Task::ready(()),
            diffing: Task::ready(()),
            blaming: Task::ready(()),
            counting: Task::ready(()),
            recalling: Task::ready(()),
            reading_authors: Task::ready(()),
        };
        this.refresh(cx);
        this
    }

    pub fn find(&self) -> &Entity<FindBar> {
        &self.find
    }

    /// How many files are changed, once known.
    pub fn count(&self) -> Option<usize> {
        self.status.as_ref().map(|status| status.entries.len())
    }

    pub fn status(&self) -> Option<&WorkingStatus> {
        self.status.as_ref()
    }

    /// A git command runs, from here, the Stashes mode, the branch window or the toolbar.
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Start no git command here until `release`. False if one is running.
    pub fn hold(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        !std::mem::replace(&mut self.busy, true)
    }

    /// The command `hold` was for is done, and may have changed files.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        self.busy = false;
        self.refresh(cx);
        cx.notify();
    }

    /// Rows that fit in a list, less one to keep the place.
    pub fn page(&self, cx: &App) -> isize {
        parts::page(&self.list(Side::Unstaged).scroll, ROW, cx)
    }

    fn list(&self, side: Side) -> &List {
        &self.lists[side as usize]
    }

    /// Read the status again; what is shown stays until it is there.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let job = cx.background_spawn(async move { worktree::status(&path) });
        self.reading = cx.spawn(async move |this, cx| {
            let status = job.await;
            this.update(cx, |this, cx| {
                match status {
                    Ok(status) => this.show_status(status, cx),
                    Err(error) => this.error = Some(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn show_status(&mut self, status: WorkingStatus, cx: &mut Context<Self>) {
        for (list, entries) in self.lists.iter_mut().zip(split(&status)) {
            list.entries = entries;
        }
        self.status = Some(status);
        self.arrange();
        self.check_popup();
        self.check_amend(cx);
        self.take_prepared(cx);
        self.take_template(cx);
        // Keep the cursor if its row is still there, else take the first file.
        let there = self.cursor.as_ref().is_some_and(|(side, place)| self.list(*side).row_of(place).is_some());
        if !there {
            self.cursor = SIDES.into_iter().find_map(|side| {
                let list = self.list(side);
                let first = list.rows.iter().position(|row| matches!(row, TreeRow::File { .. }))?;
                Some((side, list.place(first)?))
            });
        }
        let before = self.shown.clone();
        self.show_cursor_file();
        if self.shown != before {
            self.diff_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        self.read_diff(cx);
        self.count_lines(cx);
    }

    /// Count the lines of every file; the last counts stay until then.
    fn count_lines(&mut self, cx: &mut Context<Self>) {
        let of = |side: Side| self.list(side).entries.iter().map(move |entry| (entry.clone(), side == Side::Staged));
        let entries: Vec<_> = of(Side::Unstaged).chain(of(Side::Staged)).collect();
        if entries.is_empty() || entries.len() > MAX_COUNTED {
            self.lines.clear();
            self.counting = Task::ready(());
            return;
        }
        let (handle, stop) = (self.handle.clone(), Stop::default());
        let on_drop = stop.on_drop();
        let job = cx.background_spawn(async move {
            let lines = worktree::count_lines(&handle, &entries, &stop).unwrap_or_default();
            let side = |staged| if staged { Side::Staged } else { Side::Unstaged };
            entries.into_iter().zip(lines).filter_map(|((entry, staged), lines)| Some(((side(staged), entry.path), lines?))).collect()
        });
        self.counting = cx.spawn(async move |this, cx| {
            let _on_drop = on_drop;
            let lines = job.await;
            this.update(cx, |this, cx| {
                this.lines = lines;
                cx.notify();
            })
            .ok();
        });
    }

    /// Lay out the folder trees again. The conflicts are a plain list.
    fn arrange(&mut self) {
        let conflicts = &mut self.lists[Side::Conflicts as usize];
        conflicts.rows = Rc::new((0..conflicts.entries.len()).map(|index| TreeRow::File { index, depth: 0, name: String::new() }).collect());
        for side in [Side::Unstaged, Side::Staged] {
            let collapsed = self.collapsed.iter().filter(|(at, _)| *at == side).map(|(_, key)| key.clone()).collect();
            let list = &mut self.lists[side as usize];
            let paths: Vec<&str> = list.entries.iter().map(|e| e.path.as_str()).collect();
            list.rows = Rc::new(file_tree::rows(&paths, &collapsed));
        }
    }

    /// The diff follows the cursor, and stays on its file while the cursor is on a folder.
    fn show_cursor_file(&mut self) {
        if let Some((side, Place::File(path))) = &self.cursor {
            self.shown = Some((*side, path.clone()));
        }
        if self.shown_entry().is_none() {
            self.shown = None;
        }
    }

    fn shown_entry(&self) -> Option<&StatusEntry> {
        let (side, path) = self.shown.as_ref()?;
        self.list(*side).entries.iter().find(|e| &e.path == path)
    }

    /// Read the diff of the shown file again, as whitespace is ignored or not now.
    pub fn reread_diff(&mut self, cx: &mut Context<Self>) {
        self.read_diff(cx);
    }

    /// Read the diff of the shown file, and its blame when that is shown.
    fn read_diff(&mut self, cx: &mut Context<Self>) {
        self.read_blame(cx);
        let (Some(entry), Some((side, _))) = (self.shown_entry().cloned(), &self.shown) else {
            self.diff = None;
            self.diffing = Task::ready(());
            return;
        };
        let (handle, staged, options) = (self.handle.clone(), *side == Side::Staged, look::diff_options(cx));
        let job = cx.background_spawn(async move { worktree::entry_diff(&handle.to_thread_local(), &entry, staged, options) });
        self.diffing = cx.spawn(async move |this, cx| {
            let diff = job.await;
            this.update(cx, |this, cx| {
                this.show_diff(diff.map(Arc::new).map_err(|e| format!("{e:#}")), cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn put_cursor(&mut self, side: Side, place: Place, cx: &mut Context<Self>) {
        if let Some(row) = self.list(side).row_of(&place) {
            self.list(side).scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.cursor = Some((side, place));
        let before = self.shown.clone();
        self.show_cursor_file();
        if self.shown != before {
            self.diff = None;
            self.diff_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
            self.read_diff(cx);
        }
        cx.notify();
    }

    /// Move the cursor `by` rows, from the end of one list on into the next.
    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows: Vec<(Side, usize)> = SIDES.into_iter().flat_map(|side| (0..self.list(side).rows.len()).map(move |row| (side, row))).collect();
        let here = self.cursor.as_ref().and_then(|(side, place)| Some((*side, self.list(*side).row_of(place)?)));
        let at = here.and_then(|here| rows.iter().position(|row| *row == here));
        if let Some(&(side, row)) = nav::step(at, rows.len(), by).map(|to| &rows[to])
            && let Some(place) = self.list(side).place(row)
        {
            self.put_cursor(side, place, cx);
        }
    }

    fn fold(&mut self, side: Side, key: String, open: bool, cx: &mut Context<Self>) {
        let key = (side, key);
        if open { self.collapsed.remove(&key) } else { self.collapsed.insert(key) };
        self.arrange();
        cx.notify();
    }

    /// Right opens the folder under the cursor, or goes into it. Left closes
    /// it, or goes to the folder around.
    fn fold_cursor(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some((side, place)) = self.cursor.clone() else { return };
        let list = self.list(side);
        let Some(row) = list.row_of(&place) else { return };
        match nav::fold_move(&list.rows, row, open) {
            TreeMove::Toggle(key) => self.fold(side, key, open, cx),
            TreeMove::Select(to) => {
                if let Some(place) = to.row_in(&list.rows).and_then(|row| list.place(row)) {
                    self.put_cursor(side, place, cx);
                }
            }
            TreeMove::None => {}
        }
    }

    /// Stage or unstage, or ask how to resolve a conflict.
    fn toggle_staged(&mut self, _: &ToggleStaged, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((side, place)) = self.cursor.clone()
            && let Some(row) = self.list(side).row_of(&place)
        {
            if side == Side::Conflicts {
                self.open_menu(row, None, window, cx);
            } else {
                self.stage_row(side, row, cx);
            }
        }
    }

    /// Stage or unstage a file, or everything below a folder.
    fn stage_row(&mut self, side: Side, row: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let list = self.list(side);
        let files = list.files(row);
        let entries = files.iter().map(|&i| &list.entries[i]);
        if side == Side::Unstaged {
            let paths: Vec<String> = entries.map(|e| e.path.clone()).collect();
            self.leave(side, row);
            self.run(cx, Moves::Nothing, move |repo| worktree::stage(repo, &paths).map(|()| Outcome::Changed));
        } else {
            let paths = unstage_paths(entries);
            self.leave(side, row);
            self.run(cx, Moves::Nothing, move |repo| worktree::unstage(repo, &paths).map(|()| Outcome::Changed));
        }
    }

    /// Move the cursor off the files of `row` if it is on them, staying in this list.
    fn leave(&mut self, side: Side, row: usize) {
        let list = self.list(side);
        let on_it = self.cursor.as_ref().is_some_and(|(at, place)| *at == side && list.row_of(place) == Some(row));
        if on_it && let Some(next) = list.after_leaving(row) {
            self.cursor = Some((side, next));
        }
    }

    pub fn stage_all(&mut self, cx: &mut Context<Self>) {
        let entries = &self.list(Side::Unstaged).entries;
        if entries.is_empty() {
            return;
        }
        if self.needs_attention() {
            // `git add -A` would also mark conflicted files resolved, markers and all.
            let paths: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
            self.run(cx, Moves::Nothing, move |repo| worktree::stage(repo, &paths).map(|()| Outcome::Changed));
        } else {
            self.run(cx, Moves::Nothing, |repo| worktree::stage_all(repo).map(|()| Outcome::Changed));
        }
    }

    pub fn unstage_all(&mut self, cx: &mut Context<Self>) {
        let entries = &self.list(Side::Staged).entries;
        if entries.is_empty() {
            return;
        }
        if self.needs_attention() {
            // `git reset` would also forget the merge in progress and which files conflict.
            let paths = unstage_paths(entries.iter());
            self.run(cx, Moves::Nothing, move |repo| worktree::unstage(repo, &paths).map(|()| Outcome::Changed));
        } else {
            self.run(cx, Moves::Nothing, |repo| worktree::unstage_all(repo).map(|()| Outcome::Changed));
        }
    }

    /// Ask whether to discard the changes of the file or folder the cursor is on.
    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((Side::Unstaged, place)) = &self.cursor
            && let list = self.list(Side::Unstaged)
            && let Some(row) = list.row_of(place)
        {
            let files = list.files(row).into_iter().map(|i| list.entries[i].clone()).collect();
            self.ask_discard(files, window, cx);
        }
    }

    /// Add `pattern` to the repository's `.gitignore`, then read the status again.
    pub fn ignore(&mut self, pattern: String, cx: &mut Context<Self>) {
        self.run(cx, Moves::Nothing, move |path| {
            let added = ignore::add(path, &pattern)?;
            Ok(Outcome::Finished(if added { format!("Added {pattern} to .gitignore") } else { format!(".gitignore has {pattern} already") }))
        });
    }

    /// Show the shown file's changes in the diff tool. DoGit goes on while it
    /// is open; a failure is said when it closes.
    pub fn open_in_diff_tool(&mut self, cx: &mut Context<Self>) {
        let (Some(entry), Some((side, _))) = (self.shown_entry().cloned(), self.shown.clone()) else { return };
        let Some(tool) = self.status.as_ref().and_then(|status| status.diff_tool.clone()) else { return };
        if entry.nested || entry.is_conflicted() || (side == Side::Unstaged && entry.untracked) {
            return;
        }
        let ask = match side {
            Side::Staged => difftool::Ask::Staged { path: entry.path.clone(), old_path: entry.orig_path.clone() },
            _ => difftool::Ask::Unstaged { path: entry.path.clone() },
        };
        (self.info, self.error) = (Some(format!("Opened {} in {tool}", entry.path)), None);
        let repo = self.path.clone();
        let name = tool.clone();
        let job = cx.background_spawn(async move { difftool::run(&repo, &name, &ask) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = job.await {
                this.update(cx, |this, cx| {
                    this.error = Some(format!("{tool}: {}", parts::git_said(&format!("{error:#}"))));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }

    /// Apply the patch in `file`: a plain diff to the working copy, one that
    /// `git format-patch` made as commits.
    pub fn apply_patch(&mut self, file: std::path::PathBuf, cx: &mut Context<Self>) {
        self.run(cx, Moves::Head, move |path| patches::apply(path, &file).map(Outcome::Finished));
    }

    pub fn discard_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_discard(self.list(Side::Unstaged).entries.clone(), window, cx);
    }

    /// Amend the last commit, with its message to start from, or go back to
    /// writing a new one.
    pub fn toggle_amend(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(amend) = self.amend.take() {
            self.message.update(cx, |message, cx| message.set_text(&amend.draft, cx));
            cx.notify();
            return;
        }
        let Some(status) = self.status.as_ref().filter(|status| status.cannot_amend().is_none()) else { return };
        let Some(head) = status.head.clone() else { return };
        let (handle, id) = (self.handle.clone(), head.clone());
        let job = cx.background_spawn(async move { git::commit_text(&handle.to_thread_local(), gix::ObjectId::from_hex(id.as_bytes())?) });
        self.recalling = cx.spawn(async move |this, cx| {
            let text = job.await;
            this.update(cx, |this, cx| {
                match text {
                    // Not if a commit was started meanwhile.
                    Ok(_) if this.busy => {}
                    Ok(text) => {
                        let was = text.message.trim_end().to_string();
                        let draft = this.message.read(cx).text().to_string();
                        this.message.update(cx, |message, cx| message.set_text(&was, cx));
                        this.amend = Some(Amend { head, was, draft });
                        this.check_amend(cx);
                    }
                    Err(error) => this.error = Some(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Stop amending when the last commit is another one now, or a merge or
    /// the like began. A message that was changed stays.
    fn check_amend(&mut self, cx: &mut Context<Self>) {
        let (Some(status), Some(amend)) = (&self.status, &self.amend) else { return };
        if status.cannot_amend().is_none() && status.head.as_ref() == Some(&amend.head) {
            return;
        }
        if self.message.read(cx).text().trim() == amend.was {
            self.message.update(cx, |message, cx| message.set_text(&amend.draft, cx));
        }
        self.amend = None;
        self.info = Some("No longer amending: the last commit changed, or another operation began".into());
    }

    /// Put the message of a commit that was undone in the field, to commit
    /// it again, unless the user wrote something there.
    pub fn give_back(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.amend.is_none() && (self.message.read(cx).text().trim().is_empty() || self.untouched_template(cx)) {
            self.message.update(cx, |message, cx| message.set_text(text.trim_end(), cx));
        }
    }

    /// Put git's message for Continue in the field, unless the user wrote
    /// something else there; take it away when the operation is over.
    fn take_prepared(&mut self, cx: &mut Context<Self>) {
        let op = self.status.as_ref().and_then(|status| status.operation.as_ref());
        let prepared = op.filter(|op| op.kind.takes_message()).map_or_else(String::new, |op| op.message.clone());
        let text = self.message.read(cx).text();
        if prepared != text && (text.trim().is_empty() || text == self.prepared) {
            self.message.update(cx, |message, cx| message.set_text(&prepared, cx));
        }
        self.prepared = prepared;
    }

    /// Put git's commit template in an empty box, once: not again after it
    /// is cleared, until the next commit.
    fn take_template(&mut self, cx: &mut Context<Self>) {
        let Some(template) = self.status.as_ref().and_then(|status| status.commit_template.clone()) else { return };
        if self.amend.is_none() && self.prepared.is_empty() && self.templated != template && self.message.read(cx).text().trim().is_empty() {
            // The summary goes at the top, above the template's lines.
            self.message.update(cx, |message, cx| {
                message.set_text(&template, cx);
                message.put_cursor(0, cx);
            });
            self.templated = template;
        }
    }

    /// The template with nothing written in it yet.
    fn untouched_template(&self, cx: &App) -> bool {
        let template = self.status.as_ref().and_then(|status| status.commit_template.as_deref());
        template.is_some_and(|template| commit_help::untouched(self.message.read(cx).text(), template))
    }

    /// The message Continue gives the commit: the field's, if it is not git's.
    fn continue_message(&self, cx: &App) -> Option<String> {
        let text = self.message.read(cx).text();
        (!text.trim().is_empty() && text != self.prepared).then(|| text.to_string())
    }

    /// Something to commit is staged, or the message of the last commit changed.
    fn has_something(&self, cx: &App) -> bool {
        let reworded = self.amend.as_ref().is_some_and(|amend| self.message.read(cx).text().trim() != amend.was.trim());
        reworded || !self.list(Side::Staged).entries.is_empty()
    }

    fn can_commit(&self, cx: &App) -> bool {
        !self.busy && self.has_something(cx) && !self.message.read(cx).text().trim().is_empty() && !self.untouched_template(cx)
    }

    /// What the Commit button does, or why it does nothing.
    fn about_commit(&self, cx: &App) -> String {
        if self.busy {
            "Another git command is running".into()
        } else if !self.has_something(cx) {
            if self.amend.is_some() { "Stage a file or change the message to amend the commit" } else { "Stage a file to commit it" }.into()
        } else if !self.can_commit(cx) {
            "Write a message to commit".into()
        } else if self.amend.is_some() {
            keys::tip("Replace the last commit", Action::Commit, cx)
        } else {
            keys::tip("Commit the staged files", Action::Commit, cx)
        }
    }

    pub fn commit(&mut self, cx: &mut Context<Self>) {
        if self.can_commit(cx) {
            let message = self.message.read(cx).text().to_string();
            match &self.amend {
                Some(Amend { head, .. }) => {
                    let head = head.clone();
                    self.run(cx, Moves::Head, move |repo| worktree::amend(repo, &head, &message).map(Outcome::Amended));
                }
                None => self.run(cx, Moves::Head, move |repo| worktree::commit(repo, &message).map(Outcome::Committed)),
            }
        }
    }

    /// Why nothing can be stashed now, if so.
    pub fn cannot_stash(&self) -> Option<String> {
        match &self.status {
            _ if self.busy => Some("Another git command is running".into()),
            Some(status) => status.cannot_stash(),
            None => Some("Reading the status…".into()),
        }
    }

    /// Run a git action in the background, then read again the status and
    /// what else the action `moves`.
    fn run(&mut self, cx: &mut Context<Self>, moves: Moves, action: impl FnOnce(&Path) -> anyhow::Result<Outcome> + Send + 'static) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.info = None;
        let path = self.path.clone();
        let job = cx.background_spawn(async move { action(&path) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Outcome::Committed(commit)) => {
                        this.info = Some(format!("Committed {commit}"));
                        this.message.update(cx, |message, cx| message.clear(cx));
                        // The template again, as git's editor would.
                        this.templated.clear();
                    }
                    Ok(Outcome::Amended(commit)) => {
                        this.info = Some(format!("Amended {commit}"));
                        let draft = this.amend.take().map_or(String::new(), |amend| amend.draft);
                        this.message.update(cx, |message, cx| message.set_text(&draft, cx));
                    }
                    Ok(Outcome::Finished(info)) => this.info = Some(info),
                    Ok(Outcome::Continued(info)) => {
                        this.info = Some(info);
                        this.message.update(cx, |message, cx| message.clear(cx));
                        this.prepared.clear();
                    }
                    Ok(Outcome::Changed) => {}
                    Err(error) => {
                        this.error = Some(format!("{error:#}"));
                        this.resume = None;
                    }
                }
                // Also after a failure: git may have changed something before
                // it, as a rebase that goes on and stops at a later commit.
                match moves {
                    Moves::Nothing => {}
                    Moves::Head => cx.emit(Committed),
                    Moves::Stashes => cx.emit(Stashed),
                }
                this.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn side_list(&self, side: Side, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let list = self.list(side);
        let count = list.entries.len();
        let (title, all) = match side {
            Side::Staged => ("Staged", "Unstage all"),
            _ => ("Unstaged", "Stage all"),
        };
        let button = parts::button(all, all, !self.busy && count > 0, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match side {
            Side::Staged => this.unstage_all(cx),
            _ => this.stage_all(cx),
        }));
        let button = button.tooltip(parts::tip(match side {
            Side::Staged => keys::tip("Unstage everything", Action::UnstageAll, cx),
            _ => keys::tip("Stage everything", Action::StageAll, cx),
        }));
        let rows = uniform_list(
            title,
            list.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.filter_map(|row| this.file_row(side, row, theme, cx)).collect()),
        )
        .size_full()
        .track_scroll(&list.scroll);
        let handle = list.scroll.0.borrow().base_handle.clone();
        let bar = if side == Side::Staged { "staged-bar" } else { "unstaged-bar" };
        let height = self.staged_height.filter(|_| side == Side::Staged);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .map(|el| match height {
                Some(height) => el.flex_shrink_0().h(pt(height)).max_h(relative(parts::MOST_HEIGHT)),
                None => el.flex_1(),
            })
            // The line between the two lists.
            .when(side == Side::Staged, |el| el.relative().debug_selector(|| "staged-list".into()).border_t_1().border_color(color(theme.line)))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(format!("{title} ({count})")))
                    .when(side == Side::Unstaged, |el| {
                        let discard = parts::button("discard-all", "Discard all…", !self.busy && count > 0, theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.discard_all(window, cx)));
                        el.child(discard.debug_selector(|| "discard-all".into()).tooltip(parts::tip("Discard every change that is not staged")))
                    })
                    .child(button),
            )
            .child(match (&self.status, count) {
                (None, _) => parts::hint("Reading the status…", theme),
                (_, 0) => parts::hint("Nothing here", theme),
                _ => div().relative().flex_1().min_h_0().child(rows).scrollbar(bar, &handle, theme),
            })
            // Last, so that it is over the header: the strip that moves the line.
            .when(side == Side::Staged, |el| el.child(parts::splitter("staged-edge", parts::EdgeAt::Top, || StagedEdge)))
    }

    /// What the right-click menu of a row is about.
    fn row_target(&self, side: Side, row: usize) -> Option<Target> {
        let list = self.list(side);
        Some(match list.rows.get(row)? {
            TreeRow::File { index, .. } => menu_target(&list.entries[*index], side, self.status.as_ref().and_then(|status| status.diff_tool.as_deref())),
            TreeRow::Folder { key, files, .. } => {
                let discard = (side == Side::Unstaged).then_some("Of every file below it that is not staged");
                // One with only new files below it has no history yet.
                let tracked = files.iter().any(|&i| menu_target(&list.entries[i], side, None).history.is_some());
                let history = tracked.then(|| key.clone());
                // Only a folder of files that are not tracked: ignoring the others does nothing.
                let ignore = side == Side::Unstaged && files.iter().all(|&i| list.entries[i].untracked);
                Target { path: key.clone(), folder: true, history, blame: false, discard, ignore, patch: false, difftool: None }
            }
        })
    }

    /// Open the menu of the file or folder the cursor is on, as a right click
    /// does; not while the message is typed.
    pub fn ask_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.message.focus_handle(cx).is_focused(window) {
            return;
        }
        let Some((side, place)) = self.cursor.clone() else { return };
        let Some(row) = self.list(side).row_of(&place) else { return };
        if side == Side::Conflicts {
            self.open_menu(row, None, window, cx);
        } else if let Some(target) = self.row_target(side, row) {
            cx.emit(Ask(target, parts::under_row(&self.list(side).scroll, row, ROW, cx)));
        }
    }

    /// Give the keyboard to the commit message, with its cursor where it was.
    pub fn write_message(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.message.focus_handle(cx).focus(window, cx);
    }

    pub fn toggle_blame(&mut self, cx: &mut Context<Self>) {
        self.show_blame(!self.blame_on, cx);
    }

    fn file_row(&self, side: Side, row: usize, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let list = self.list(side);
        let place = list.place(row)?;
        let on_cursor = self.cursor.as_ref().is_some_and(|(at, here)| *at == side && *here == place);
        let sign = if side == Side::Staged { "−" } else { "+" };
        let (hover, weak) = (color(theme.hover), color(theme.weak));
        let lines = match &place {
            Place::File(path) => self.lines.get(&(side, path.clone())).copied(),
            Place::Folder(_) => None,
        };
        let label = match &list.rows[row] {
            TreeRow::Folder { name, depth, expanded, files, .. } => parts::folder_label(*depth, *expanded, name, files.len(), theme),
            TreeRow::File { index, depth, name } => {
                let entry = &list.entries[*index];
                let (letter, letter_color) = letter(entry, side, theme);
                let name = match &entry.orig_path {
                    Some(old) if side == Side::Staged => format!("{name} ← {old}"),
                    _ => name.clone(),
                };
                parts::tree_label(*depth, letter, letter_color, icons::FILE, theme.weak, name)
            }
        };
        let stage = div()
            .id("stage")
            .w(pt(18.0))
            .flex_shrink_0()
            .text_center()
            .rounded(pt(3.0))
            .text_color(weak)
            .hover(move |el| el.bg(color(theme.line)))
            .child(sign)
            .tooltip(parts::tip(if side == Side::Staged { keys::tip("Unstage", Action::Unstage, cx) } else { keys::tip("Stage", Action::Stage, cx) }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.stage_row(side, row, cx);
            }));
        let menu = self.row_target(side, row).zip(Some(place.clone()));
        Some(
            div()
                .id(row)
                .debug_selector(|| format!("{side:?}-{row}"))
                .when_some(menu, |el, (target, place)| {
                    let open = cx.listener(move |this: &mut Self, event: &MouseDownEvent, _, cx| {
                        this.put_cursor(side, place.clone(), cx);
                        cx.emit(Ask(target.clone(), event.position));
                    });
                    el.on_mouse_down(MouseButton::Right, open)
                })
                .flex()
                .items_center()
                .gap_1()
                .w_full()
                .h(pt(ROW))
                .pl_2()
                .pr_3()
                .map(|el| if on_cursor { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(stage)
                .child(label)
                .when(lines.is_some(), |el| el.child(parts::line_counts(lines, theme).pl_1()))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.focus.focus(window, cx);
                    if let Place::Folder(key) = &place {
                        let open = this.collapsed.contains(&(side, key.clone()));
                        this.fold(side, key.clone(), open, cx);
                    } else if event.click_count() == 2 {
                        this.stage_row(side, row, cx);
                        return;
                    }
                    this.put_cursor(side, place.clone(), cx);
                })),
        )
    }

    fn commit_box(&self, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let staged = self.list(Side::Staged).entries.len();
        let files = format!("{staged} file{}", if staged == 1 { "" } else { "s" });
        let label = match (&self.amend, staged) {
            (None, _) => format!("Commit {files}"),
            (Some(_), 0) => "Amend the message".into(),
            (Some(_), _) => format!("Amend with {files}"),
        };
        let cannot_amend = self.status.as_ref().and_then(WorkingStatus::cannot_amend);
        let can_amend = !self.busy && self.status.is_some() && cannot_amend.is_none();
        let amend = parts::check("amend", "Amend the last commit", self.amend.is_some(), can_amend, theme)
            .debug_selector(|| "amend".into())
            .when(can_amend, |el| el.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_amend(cx))))
            .tooltip(parts::tip(cannot_amend.unwrap_or_else(|| keys::tip("Put what is staged into the last commit, or change its message", Action::Amend, cx))));
        let cannot_stash = self.cannot_stash();
        let stash = parts::button("stash", "Stash…", cannot_stash.is_none(), theme)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_stash(window, cx)))
            .debug_selector(|| "stash".into())
            .tooltip(parts::tip(cannot_stash.unwrap_or_else(|| keys::tip("Put the uncommitted changes aside", Action::Stash, cx))));
        let coauthor = parts::button("coauthor", "Co-author…", !self.busy, theme)
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.ask_coauthor(event.position(), window, cx)))
            .debug_selector(|| "coauthor".into())
            .tooltip(parts::tip("Name someone who made this commit with you (Co-authored-by)"))
            .py_0()
            .text_size(pt(12.0));
        let pushed = self.amend.is_some() && self.status.as_ref().is_some_and(|status| status.pushed);
        let hint = worktree::summary_hint(self.message.read(cx).text());
        let message = |text: &String, color: Hsla| div().id("message").max_h(pt(90.0)).overflow_y_scroll().text_color(color).child(text.clone());
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(color(theme.line))
            // Escape in the message: back to the files.
            .on_action(cx.listener(|this, _: &CloseSearch, window, cx| this.focus.focus(window, cx)))
            .child(div().h(pt(96.0)).debug_selector(|| "message".into()).child(self.message.clone()))
            .child(div().flex().items_center().justify_between().child(amend).child(coauthor))
            .when(pushed, |el| {
                let text = "This commit is already pushed. The amended one can only be pushed by force, which is offered when Push is refused.";
                el.child(div().text_color(color(theme.palette.modified)).child(text))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(parts::button("commit", label, self.can_commit(cx), theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.commit(cx))).tooltip(parts::tip(self.about_commit(cx))))
                    .child(match (self.busy, hint) {
                        (true, _) => parts::cut("beside-commit", "Running git…").text_color(color(theme.weak)),
                        (false, Some((text, warn))) => parts::cut("summary-hint", text).debug_selector(|| "summary-hint".into()).text_color(color(if warn { theme.palette.modified } else { theme.weak })),
                        (false, None) => parts::cut("beside-commit", keys::labels(Action::Commit, cx).into_iter().next().unwrap_or_default()).text_color(color(theme.weak)),
                    }.flex_1())
                    .child(stash),
            )
            .when_some(self.error.as_ref(), |el, text| el.child(message(text, color(theme.palette.deleted))))
            .when_some(self.info.as_ref(), |el, text| el.child(message(text, color(theme.weak))))
    }
}

/// Unstaging a rename must also restore its source path.
fn unstage_paths<'a>(entries: impl Iterator<Item = &'a StatusEntry>) -> Vec<String> {
    entries.flat_map(|e| std::iter::once(e.path.clone()).chain(e.orig_path.clone())).collect()
}

/// A file that HEAD does not have has no history; a renamed one has its old name's.
/// `tool`: the diff tool, which shows a file's changes but not one that is new.
fn menu_target(entry: &StatusEntry, side: Side, tool: Option<&str>) -> Target {
    let tracked = !entry.untracked && entry.staged != Some(ChangeKind::Added);
    let history = tracked.then(|| entry.orig_path.clone().unwrap_or_else(|| entry.path.clone()));
    let discard = (side == Side::Unstaged && !entry.nested).then_some(match (discard::is_new(entry), entry.is_staged()) {
        (true, _) => "Delete the new file",
        (false, true) => "Back to what is staged",
        (false, false) => "Back to the last commit",
    });
    let ignore = side == Side::Unstaged && entry.untracked;
    let patch = !entry.nested && !entry.is_conflicted();
    let difftool = tool.filter(|_| patch && !(side == Side::Unstaged && entry.untracked)).map(String::from);
    Target { path: entry.path.clone(), folder: false, history, blame: blame::can_blame(entry), discard, ignore, patch, difftool }
}

fn letter(entry: &StatusEntry, side: Side, theme: &Theme) -> (&'static str, Hsla) {
    let kind = if side == Side::Staged { entry.staged } else { entry.unstaged };
    match kind {
        _ if entry.is_conflicted() => ("!", color(theme.palette.deleted)),
        Some(kind) => (kind.letter(), theme.change(kind)),
        None => ("?", color(theme.palette.added)),
    }
}

impl Render for Changes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let [conflicts, unstaged, staged] = SIDES.map(|side| look::of_list(&self.list(side).scroll));
        self.places.keep([conflicts, unstaged, staged, look::of_list(&self.diff_scroll)], cx);
        let theme = Theme::of(window, cx);
        let shown = self.shown_entry().zip(self.shown.as_ref()).map(|(entry, (side, path))| {
            let (letter, color) = letter(entry, *side, theme);
            (letter, color, path.as_str())
        });
        div()
            .flex()
            .size_full()
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Edge>, _, cx| {
                let wanted = event.event.position.x - event.bounds.left();
                this.width = look::points(wanted.min(event.bounds.size.width * parts::MOST_WIDTH), cx).max(240.0);
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .w(pt(self.width))
                    .max_w(relative(parts::MOST_WIDTH))
                    .border_r_1()
                    .border_color(color(theme.line))
                    .child(
                        div()
                            .key_context(match &self.cursor {
                                Some((side, _)) => format!("Files {side:?}"),
                                None => "Files".into(),
                            }.as_str())
                            .track_focus(&self.focus)
                            .on_action(cx.listener(Self::toggle_staged))
                            // Enter on a conflicted file: its Resolve menu.
                            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.toggle_staged(&ToggleStaged, window, cx)))
                            .on_action(cx.listener(|this, _: &DiscardChanges, window, cx| this.discard(window, cx)))
                            .on_action(cx.listener(|this, _: &Expand, _, cx| this.fold_cursor(true, cx)))
                            .on_action(cx.listener(|this, _: &Collapse, _, cx| this.fold_cursor(false, cx)))
                            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<StagedEdge>, _, cx| {
                                let (at, bounds) = (event.event.position, event.bounds);
                                let wanted = (bounds.bottom() - at.y).min(bounds.size.height * parts::MOST_HEIGHT);
                                this.staged_height = Some(look::points(wanted, cx).max(60.0));
                                cx.notify();
                            }))
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .children(self.conflicts_box(theme, cx))
                            .child(self.side_list(Side::Unstaged, theme, cx))
                            .child(self.side_list(Side::Staged, theme, cx)),
                    )
                    .child(self.commit_box(theme, cx))
                    .child(parts::splitter("changes-edge", parts::EdgeAt::Right, || Edge)),
            )
            .child(self.diff_panel(shown, theme, cx))
            .children(self.popup(theme, window, cx))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl Changes {
        /// The Staged list's height, once its edge was dragged.
        pub fn staged_height(&self) -> Option<f32> {
            self.staged_height
        }

        /// The file's counted lines, added and removed.
        pub fn counted(&self, side: Side, path: &str) -> Option<(u32, u32)> {
            self.lines.get(&(side, path.to_string())).map(|lines| (lines.added, lines.removed))
        }

        /// The paths in a list, for the window's tests.
        pub fn paths(&self, side: Side) -> Vec<&str> {
            self.list(side).entries.iter().map(|e| e.path.as_str()).collect()
        }

        /// The folder or file the cursor is on.
        pub fn cursor_name(&self) -> String {
            match &self.cursor {
                Some((_, Place::Folder(name) | Place::File(name))) => name.clone(),
                None => String::new(),
            }
        }

        /// Where the rows of a list start in the window.
        pub fn top(&self, side: Side) -> gpui::Pixels {
            self.list(side).scroll.0.borrow().base_handle.bounds().top()
        }

        pub fn message(&self) -> &Entity<Field> {
            &self.message
        }

        pub fn shown(&self) -> Option<&str> {
            self.shown.as_ref().map(|(_, path)| path.as_str())
        }

        pub fn info(&self) -> Option<&str> {
            self.info.as_deref()
        }

        pub fn is_amending(&self) -> bool {
            self.amend.is_some()
        }

        pub fn error(&self) -> Option<&str> {
            self.error.as_deref()
        }
    }

    fn list(paths: &[&str]) -> List {
        let entries: Vec<StatusEntry> = paths.iter().flat_map(|path| worktree::parse_status(&format!("? {path}\0")).entries).collect();
        List { rows: Rc::new(file_tree::rows(paths, &HashSet::new())), entries, ..List::default() }
    }

    #[test]
    fn cursor_goes_to_the_next_file_that_stays() {
        // Rows: src/, src/a, src/b, x, y.
        let list = list(&["src/a", "src/b", "x", "y"]);
        let file = |path: &str| Some(Place::File(path.into()));
        assert_eq!(list.after_leaving(1), file("src/b"));
        assert_eq!(list.after_leaving(0), file("x")); // the whole folder leaves
        assert_eq!(list.after_leaving(4), file("x")); // the last: back up
        assert_eq!(super::tests::list(&["only"]).after_leaving(0), None);
    }
}
