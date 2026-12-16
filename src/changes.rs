//! The Changes mode: unstaged and staged files as folder trees, the commit
//! message, and the diff of the selected file; conflicts are in
//! `changes/resolve.rs`. Git runs on background threads, one action at a time.

mod resolve;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, ClickEvent, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle, Focusable, Hsla, MouseButton, MouseDownEvent,
    ScrollStrategy, Task, UniformListScrollHandle, Window, div, prelude::*, relative, uniform_list,
};

use crate::diff::ChangeKind;
use crate::diff_view;
use crate::field::{Changed, Field};
use crate::file_menu::{Ask, Target};
use crate::file_tree::{self, TreeRow};
use crate::keys::{self, Collapse, Expand, ToggleStaged};
use crate::look::{self, pt};
use crate::nav::{self, TreeMove};
use crate::parts;
use crate::shortcuts::Action;
use crate::theme::{Theme, color};
use crate::worktree::{self, StatusEntry, WorkingStatus};

const ROW: f32 = 22.0;

/// HEAD moved, so the history must be read again.
pub struct Committed;

/// The file and folder lists, in the order the arrow keys go through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Conflicts,
    Unstaged,
    Staged,
}

const SIDES: [Side; 3] = [Side::Conflicts, Side::Unstaged, Side::Staged];

/// What a git action did.
enum Outcome {
    Changed,
    /// A new commit, with its summary.
    Committed(String),
    /// An operation was continued or aborted; what to say about it.
    Finished(String),
}

/// A row that stays the same row when the status is read again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Folder(String),
    File(String),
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
    collapsed: HashSet<(Side, String)>,
    cursor: Option<(Side, Place)>,
    /// The file whose diff is shown: the cursor's, or the last it was on.
    shown: Option<(Side, String)>,
    diff: Option<diff_view::Read>,
    diff_scroll: UniformListScrollHandle,
    message: Entity<Field>,
    /// Of the lists, in points at zoom 1.0.
    width: f32,
    places: look::Places,
    busy: bool,
    error: Option<String>,
    info: Option<String>,
    /// The Resolve menu, or the question before aborting.
    popup: Option<resolve::Popup>,
    popup_focus: FocusHandle,
    /// Replacing one drops the older answer.
    reading: Task<()>,
    diffing: Task<()>,
}

impl EventEmitter<Committed> for Changes {}
impl EventEmitter<Ask> for Changes {}

impl Focusable for Changes {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Dragging the edge between the lists and the diff.
struct Edge;

impl Changes {
    pub fn new(path: PathBuf, handle: gix::ThreadSafeRepository, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| Field::new("Summary line, then optional details", true, cx));
        // The Commit button depends on the message.
        cx.subscribe(&message, |_, _, _: &Changed, cx| cx.notify()).detach();
        let mut this = Self {
            path,
            handle,
            focus: cx.focus_handle(),
            status: None,
            lists: Default::default(),
            collapsed: HashSet::new(),
            cursor: None,
            shown: None,
            diff: None,
            diff_scroll: UniformListScrollHandle::new(),
            message,
            width: 380.0,
            places: look::Places::new(cx),
            busy: false,
            error: None,
            info: None,
            popup: None,
            popup_focus: cx.focus_handle(),
            reading: Task::ready(()),
            diffing: Task::ready(()),
        };
        this.refresh(cx);
        this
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

    fn read_diff(&mut self, cx: &mut Context<Self>) {
        let (Some(entry), Some((side, _))) = (self.shown_entry().cloned(), &self.shown) else {
            self.diff = None;
            self.diffing = Task::ready(());
            return;
        };
        let (handle, staged) = (self.handle.clone(), *side == Side::Staged);
        let job = cx.background_spawn(async move { worktree::entry_diff(&handle.to_thread_local(), &entry, staged) });
        self.diffing = cx.spawn(async move |this, cx| {
            let diff = job.await;
            this.update(cx, |this, cx| {
                this.diff = Some(diff.map(Arc::new).map_err(|e| format!("{e:#}")));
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
            self.run(cx, false, move |repo| worktree::stage(repo, &paths).map(|()| Outcome::Changed));
        } else {
            let paths = unstage_paths(entries);
            self.leave(side, row);
            self.run(cx, false, move |repo| worktree::unstage(repo, &paths).map(|()| Outcome::Changed));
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
            self.run(cx, false, move |repo| worktree::stage(repo, &paths).map(|()| Outcome::Changed));
        } else {
            self.run(cx, false, |repo| worktree::stage_all(repo).map(|()| Outcome::Changed));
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
            self.run(cx, false, move |repo| worktree::unstage(repo, &paths).map(|()| Outcome::Changed));
        } else {
            self.run(cx, false, |repo| worktree::unstage_all(repo).map(|()| Outcome::Changed));
        }
    }

    fn can_commit(&self, cx: &App) -> bool {
        !self.busy && !self.list(Side::Staged).entries.is_empty() && !self.message.read(cx).text().trim().is_empty()
    }

    /// What the Commit button does, or why it does nothing.
    fn about_commit(&self, cx: &App) -> String {
        if self.busy {
            "Another git command is running".into()
        } else if self.list(Side::Staged).entries.is_empty() {
            "Stage a file to commit it".into()
        } else if !self.can_commit(cx) {
            "Write a message to commit".into()
        } else {
            keys::tip("Commit the staged files", Action::Commit, cx)
        }
    }

    pub fn commit(&mut self, cx: &mut Context<Self>) {
        if self.can_commit(cx) {
            let message = self.message.read(cx).text().to_string();
            self.run(cx, true, move |repo| worktree::commit(repo, &message).map(Outcome::Committed));
        }
    }

    /// Run a git action in the background, then read the status again, and
    /// the history too if the action `moves_head`.
    fn run(&mut self, cx: &mut Context<Self>, moves_head: bool, action: impl FnOnce(&Path) -> anyhow::Result<Outcome> + Send + 'static) {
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
                    }
                    Ok(Outcome::Finished(info)) => this.info = Some(info),
                    Ok(Outcome::Changed) => {}
                    Err(error) => this.error = Some(format!("{error:#}")),
                }
                // Also after a failure: git may have changed something before
                // it, as a rebase that goes on and stops at a later commit.
                if moves_head {
                    cx.emit(Committed);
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
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(format!("{title} ({count})")))
                    .child(button),
            )
            .child(match (&self.status, count) {
                (None, _) => parts::hint("Reading the status…", theme),
                (_, 0) => parts::hint("Nothing here", theme),
                _ => div().relative().flex_1().min_h_0().child(rows).child(parts::scrollbar(bar, &handle, theme)),
            })
    }

    fn file_row(&self, side: Side, row: usize, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let list = self.list(side);
        let place = list.place(row)?;
        let on_cursor = self.cursor.as_ref().is_some_and(|(at, here)| *at == side && *here == place);
        let sign = if side == Side::Staged { "−" } else { "+" };
        let (hover, weak) = (color(theme.hover), color(theme.weak));
        let label = match &list.rows[row] {
            TreeRow::Folder { name, depth, expanded, files, .. } => parts::folder_label(*depth, *expanded, name, files.len(), theme),
            TreeRow::File { index, depth, name } => {
                let entry = &list.entries[*index];
                let (letter, letter_color) = letter(entry, side, theme);
                let name = match &entry.orig_path {
                    Some(old) if side == Side::Staged => format!("{name} ← {old}"),
                    _ => name.clone(),
                };
                parts::tree_label(*depth, letter, letter_color, name)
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
        let menu = match &list.rows[row] {
            TreeRow::File { index, .. } => Some((menu_target(&list.entries[*index]), place.clone())),
            TreeRow::Folder { .. } => None,
        };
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
        let label = format!("Commit {staged} file{}", if staged == 1 { "" } else { "s" });
        let message = |text: &String, color: Hsla| div().id("message").max_h(pt(90.0)).overflow_y_scroll().text_color(color).child(text.clone());
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(color(theme.line))
            .child(div().h(pt(96.0)).child(self.message.clone()))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(parts::button("commit", label, self.can_commit(cx), theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.commit(cx))).tooltip(parts::tip(self.about_commit(cx))))
                    .child(div().text_color(color(theme.weak)).child(if self.busy {
                        "Running git…".into()
                    } else {
                        keys::labels(Action::Commit, cx).into_iter().next().unwrap_or_default()
                    })),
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
fn menu_target(entry: &StatusEntry) -> Target {
    let tracked = !entry.untracked && entry.staged != Some(ChangeKind::Added);
    let history = tracked.then(|| entry.orig_path.clone().unwrap_or_else(|| entry.path.clone()));
    Target { path: entry.path.clone(), history, blame: false }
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
                                Some((Side::Conflicts, _)) => "Files Conflicts",
                                Some((Side::Unstaged, _)) => "Files Unstaged",
                                Some((Side::Staged, _)) => "Files Staged",
                                None => "Files",
                            })
                            .track_focus(&self.focus)
                            .on_action(cx.listener(Self::toggle_staged))
                            .on_action(cx.listener(|this, _: &Expand, _, cx| this.fold_cursor(true, cx)))
                            .on_action(cx.listener(|this, _: &Collapse, _, cx| this.fold_cursor(false, cx)))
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
            .child(diff_view::panel(shown, self.diff.as_ref(), &self.diff_scroll, theme).flex_1().min_w_0())
            .children(self.popup(theme, window, cx))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl Changes {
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
