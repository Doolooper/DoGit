//! The branch window (Cmd/Ctrl+B): branches and tags as a tree by `/`, fuzzy
//! search, checkout and "show in history". The lists and checkout logic are
//! in `branches.rs`; making, renaming and deleting one is in `change.rs`.

mod change;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gix::ObjectId;
use gpui::{ClickEvent, Context, Entity, EventEmitter, Focusable, MouseDownEvent, ScrollStrategy, UniformListScrollHandle, Window, div, prelude::*, uniform_list};

use crate::branches::{self, Catalog, Checkout, Row};
use crate::changes::Changes;
use crate::field::{Changed, Field};
use crate::git::{RefKind, RepoData};
use crate::keys::{Cancel, Collapse, Confirm, DeleteBranch, Down, Expand, First, Last, NewBranch, PageDown, PageUp, RenameBranch, ShowMenu, ShowInHistory, Up};
use crate::look::pt;
use crate::nav;
use crate::parts;
use crate::parts::WithScrollbar;
use crate::picker::{self, ROW};
use crate::shortcuts;
use crate::theme::{Theme, color};
use change::{Act, Over};

pub enum PickerEvent {
    /// The window closed; the keyboard is free.
    Closed,
    /// A checkout finished: HEAD moved.
    CheckedOut,
    /// A branch or tag was made, renamed or deleted.
    Changed,
    /// A merge or rebase stopped on conflicts: Changes has them.
    Stopped,
    /// Select this commit in the history.
    Show(ObjectId),
    /// Show what this branch has that the current one has not.
    Compare { id: ObjectId, name: String },
    /// Open the Remotes window.
    Remotes,
}

/// A row that stays the same row when the list is built again.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pick {
    Folder(String),
    Ref(usize, usize),
}

pub struct BranchPicker {
    search: Entity<Field>,
    /// The new name of a branch.
    name: Entity<Field>,
    /// Of the menu and dialogs over the window.
    over_focus: gpui::FocusHandle,
    /// Open folders, kept per repository while the app runs.
    expanded: HashMap<PathBuf, HashSet<String>>,
    scroll: UniformListScrollHandle,
    /// `None` while the window is closed.
    open: Option<Opened>,
}

struct Opened {
    repo: PathBuf,
    /// The working copy, for one git command at a time; none in a bare repository.
    changes: Option<Entity<Changes>>,
    catalog: Catalog,
    /// For the search text and the open folders.
    rows: Vec<Row>,
    pick: Option<Pick>,
    /// A tag whose checkout waits for a second Enter.
    confirm: Option<(usize, usize)>,
    /// What git is doing.
    busy: Option<&'static str>,
    /// Stops git, while what it does can be cancelled.
    stop: Option<Arc<AtomicBool>>,
    error: Option<String>,
    /// What was done.
    note: Option<String>,
    over: Option<Over>,
    /// Reads what a deletion takes with it. Dropped with the window.
    reading: gpui::Task<()>,
    /// Reads how far the branches are from their upstreams.
    tracking: gpui::Task<()>,
    /// What the annotated tags say, by name; read as the window opens.
    notes: HashMap<String, crate::branch_ops::TagNote>,
    noting: gpui::Task<()>,
    now: i64,
}

impl Opened {
    fn selected(&self) -> Option<usize> {
        let pick = self.pick.as_ref()?;
        (0..self.rows.len()).find(|&i| pick_of(&self.rows, i).as_ref() == Some(pick))
    }
}

fn pick_of(rows: &[Row], i: usize) -> Option<Pick> {
    match rows.get(i)? {
        Row::Header { .. } => None,
        Row::Folder { key, .. } => Some(Pick::Folder(key.clone())),
        Row::Ref { section, index, .. } => Some(Pick::Ref(*section, *index)),
    }
}

fn step(rows: &[Row], at: Option<usize>, by: isize) -> Option<usize> {
    nav::step_over(at, rows.len(), by, |i| !matches!(rows[i], Row::Header { .. }))
}

impl EventEmitter<PickerEvent> for BranchPicker {}

impl BranchPicker {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Search branches and tags", false, cx));
        cx.subscribe(&search, |this, _, _: &Changed, cx| this.searched(cx)).detach();
        let name = cx.new(|cx| Field::new("New name", false, cx));
        // Whether the name will do is said as it is typed.
        cx.subscribe(&name, |_, _, _: &Changed, cx| cx.notify()).detach();
        Self { search, name, over_focus: cx.focus_handle(), expanded: HashMap::new(), scroll: UniformListScrollHandle::new(), open: None }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Open the window on the branches of `repo`, at the ref `at` (its full
    /// name) or at the current branch.
    pub fn open(&mut self, repo: &RepoData, changes: Option<Entity<Changes>>, at: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let catalog = Catalog::new(repo);
        let named = at.and_then(|name| {
            let mut sections = catalog.sections.iter().enumerate();
            sections.find_map(|(s, section)| section.refs.iter().position(|r| r.full == name).map(|i| (s, i)))
        });
        let start = named.or_else(|| catalog.head());
        let expanded = self.expanded.entry(repo.path.clone()).or_insert_with(|| catalog.default_expanded());
        if let Some((section, index)) = start {
            expanded.extend(catalog.ancestor_keys(section, index));
        }
        self.open = Some(Opened {
            repo: repo.path.clone(),
            changes,
            catalog,
            rows: Vec::new(),
            pick: start.map(|(section, index)| Pick::Ref(section, index)),
            confirm: None,
            busy: None,
            stop: None,
            error: None,
            note: None,
            over: None,
            reading: gpui::Task::ready(()),
            tracking: gpui::Task::ready(()),
            notes: HashMap::new(),
            noting: gpui::Task::ready(()),
            now: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64),
        });
        self.search.update(cx, |search, cx| {
            search.clear(cx);
            search.take_focus(window, cx);
        });
        self.arrange(cx);
        self.reveal(ScrollStrategy::Center);
        self.read_tracking(cx);
        self.read_notes(cx);
        cx.notify();
    }

    /// How far each branch is behind and ahead of its upstream, as last
    /// fetched; shown when it comes.
    fn read_tracking(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let repo = open.repo.clone();
        let job = cx.background_spawn(async move { crate::branch_ops::tracking(&repo) });
        open.tracking = cx.spawn(async move |this, cx| {
            let Ok(tracking) = job.await else { return };
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.open {
                    open.catalog.set_tracking(&tracking);
                    cx.notify();
                }
            })
            .ok();
        });
    }

    fn read_notes(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let repo = open.repo.clone();
        let job = cx.background_spawn(async move { crate::branch_ops::tag_notes(&repo) });
        open.noting = cx.spawn(async move |this, cx| {
            let Ok(notes) = job.await else { return };
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.open {
                    open.notes = notes;
                    cx.notify();
                }
            })
            .ok();
        });
    }

    /// The note of the selected tag, when it is an annotated one.
    fn selected_note<'a>(&self, open: &'a Opened) -> Option<(&'a str, &'a crate::branch_ops::TagNote)> {
        let Some(Pick::Ref(section, index)) = &open.pick else { return None };
        let tag = open.catalog.get(*section, *index);
        (tag.kind == RefKind::Tag).then(|| open.notes.get_key_value(&tag.full)).flatten().map(|(name, note)| (name.as_str(), note))
    }

    /// Under the list: who made the selected annotated tag, when, and its message.
    fn note_box(&self, open: &Opened, theme: &'static Theme) -> Option<impl IntoElement + use<>> {
        let (name, note) = self.selected_note(open)?;
        let by = [note.tagger.as_str(), note.when.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        Some(
            div()
                .id("tag-note")
                .debug_selector(|| "tag-note".into())
                .flex()
                .flex_col()
                .gap_1()
                .p(pt(8.0))
                .rounded(pt(4.0))
                .bg(color(theme.field))
                .max_h(pt(130.0))
                .overflow_y_scroll()
                .child(div().flex().gap_2().text_size(pt(12.0)).child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(name.to_string())).child(div().text_color(color(theme.weak)).child(by)))
                .child(div().text_size(pt(12.0)).child(note.message.clone())),
        )
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.emit(PickerEvent::Closed);
            cx.notify();
        }
    }

    /// Build the rows again; a selected row that is gone gives way to the first one.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let query = self.search.read(cx).text();
        open.rows = if query.trim().is_empty() {
            open.catalog.tree_rows(self.expanded.get(&open.repo).unwrap_or(&HashSet::new()))
        } else {
            open.catalog.search_rows(query)
        };
        if open.selected().is_none() {
            open.pick = step(&open.rows, None, 0).and_then(|i| pick_of(&open.rows, i));
        }
        cx.notify();
    }

    /// The search text changed: select its best match.
    fn searched(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        if !self.search.read(cx).text().trim().is_empty() {
            open.pick = None;
        }
        open.confirm = None;
        open.error = None;
        open.note = None;
        self.arrange(cx);
        self.reveal(ScrollStrategy::Nearest);
        // The best match is the first row, below its header.
        if self.open.as_ref().and_then(Opened::selected) == Some(1) {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn reveal(&self, strategy: ScrollStrategy) {
        if let Some(row) = self.open.as_ref().and_then(Opened::selected) {
            self.scroll.scroll_to_item(row, strategy);
        }
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let pick = pick_of(&open.rows, row);
        if pick.is_none() || open.busy.is_some() {
            return;
        }
        if pick != open.pick {
            open.confirm = None;
            open.error = None;
            open.note = None;
        }
        open.pick = pick;
        self.reveal(ScrollStrategy::Nearest);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(open) = &self.open
            && let Some(row) = step(&open.rows, open.selected(), by)
        {
            self.select(row, cx);
        }
    }

    fn set_expanded(&mut self, key: &str, expand: bool, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let expanded = self.expanded.entry(open.repo.clone()).or_default();
        if expand { expanded.insert(key.to_string()) } else { expanded.remove(key) };
        self.arrange(cx);
    }

    /// Right opens a folder. Left closes it, or goes to the folder a row is in.
    fn fold(&mut self, expand: bool, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(row) = open.selected() else { return };
        match &open.rows[row] {
            Row::Folder { key, expanded, .. } if *expanded != expand => {
                let key = key.clone();
                self.set_expanded(&key, expand, cx);
            }
            _ if !expand => {
                if let Some(parent) = branches::parent(&open.rows, row) {
                    self.select(parent, cx);
                }
            }
            _ => {}
        }
    }

    /// Enter: open or close the folder, or check out the branch or tag.
    fn activate(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(row) = open.selected() else { return };
        match &open.rows[row] {
            Row::Folder { key, expanded, .. } => {
                let (key, expand) = (key.clone(), !expanded);
                self.set_expanded(&key, expand, cx);
            }
            Row::Ref { section, index, .. } => self.checkout(*section, *index, cx),
            Row::Header { .. } => {}
        }
    }

    fn checkout(&mut self, section: usize, index: usize, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let plan = open.catalog.checkout_plan(section, index);
        if open.busy.is_some() || plan == Checkout::AlreadyThere {
            return;
        }
        cx.notify();
        if plan.needs_confirmation() && open.confirm != Some((section, index)) {
            open.confirm = Some((section, index));
            return;
        }
        open.confirm = None;
        let changes = open.changes.clone();
        if changes.as_ref().is_some_and(|changes| !changes.update(cx, |changes, cx| changes.hold(cx))) {
            open.error = Some("Another git command is running.".into());
            return;
        }
        open.error = None;
        open.note = None;
        open.busy = Some("Checking out…");
        let repo = open.repo.clone();
        let job = cx.background_spawn(async move { branches::checkout(&repo, &plan) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            if let Some(changes) = changes {
                changes.update(cx, |changes, cx| changes.release(cx));
            }
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.close(cx);
                        cx.emit(PickerEvent::CheckedOut);
                    }
                    Err(error) => {
                        if let Some(open) = &mut this.open {
                            open.busy = None;
                            open.error = Some(format!("{error:#}"));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn show_in_history(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        if let Some(Pick::Ref(section, index)) = open.pick
            && let (false, Some(id)) = (open.busy.is_some(), open.catalog.get(section, index).target)
        {
            self.close(cx);
            cx.emit(PickerEvent::Show(id));
        }
    }

    /// Esc stops what can be stopped, or clears the search, then closes.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.as_ref().filter(|open| open.busy.is_some()) {
            if let Some(stop) = &open.stop {
                stop.store(true, Ordering::Relaxed);
                cx.notify();
            }
            return;
        }
        if self.search.read(cx).text().is_empty() {
            self.close(cx);
        } else {
            self.search.update(cx, |search, cx| search.clear(cx));
            self.searched(cx);
        }
    }

    fn row(&self, open: &Opened, i: usize, selected: Option<usize>, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let row = open.rows.get(i)?;
        let on = selected == Some(i);
        let base = picker::row(i);
        let indent = |depth: usize| pt(8.0 + depth as f32 * 16.0);
        let small = |text: String| picker::small(text, theme);
        let base = match row {
            Row::Header { section } => return Some(picker::header(base, &open.catalog.sections[*section].title, theme)),
            Row::Folder { name, depth, count, expanded, .. } => base
                .pl(indent(*depth))
                .child(picker::mark().text_color(color(theme.weak)).child(if *expanded { "▾" } else { "▸" }))
                .child(parts::cut("name", format!("{name}/")).flex_1())
                .child(small(count.to_string())),
            Row::Ref { section, index, depth, label, highlight } => {
                let branch = open.catalog.get(*section, *index);
                let name = parts::cut_styled("name", label.clone(), parts::marked(label, highlight, theme))
                    .flex_1()
                    .when(branch.is_head, |el| el.font_weight(gpui::FontWeight::SEMIBOLD));
                let track = [(branch.behind, "↓", "behind"), (branch.ahead, "↑", "ahead of")].into_iter().filter(|(n, _, _)| *n > 0);
                let tip = track.clone().map(|(n, _, word)| format!("{n} {} {word}", if n == 1 { "commit" } else { "commits" })).collect::<Vec<_>>();
                let tip = format!("{} {}, as last fetched", tip.join(", "), branch.upstream.as_deref().unwrap_or_default());
                let track = track.map(|(n, arrow, _)| format!("{arrow}{n}")).collect::<Vec<_>>().join(" ");
                let base = base
                    .pl(indent(*depth))
                    .child(picker::mark().when(branch.is_head, |el| el.text_color(color(theme.palette.badge_current)).child("●")))
                    .child(name)
                    .when(!track.is_empty(), |el| {
                        el.child(
                            picker::small(track, theme)
                                .id(("track", i))
                                .debug_selector(move || format!("track-{i}"))
                                .text_color(color(theme.palette.modified))
                                .tooltip(parts::tip(tip)),
                        )
                    });
                if on {
                    let button = |id, label, enabled| parts::button(id, label, enabled && open.busy.is_none(), theme);
                    base.child(button("checkout", "Checkout", !branch.is_head).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.activate(cx);
                    })).tooltip(parts::tip("Enter")).py_0().text_size(pt(12.0)))
                    .child(button("show", "Show", branch.target.is_some()).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.show_in_history(cx);
                    })).tooltip(parts::tip(format!("Show in the history ({})", shortcuts::cmd("Enter")))).py_0().text_size(pt(12.0)))
                } else if branch.is_head {
                    base.child(small("current".into()))
                } else {
                    let age = branch.time.map(|time| branches::relative_age(open.now, time)).unwrap_or_default();
                    let annotated = branch.kind == RefKind::Tag && open.notes.contains_key(&branch.full);
                    base.child(small(if annotated { format!("annotated · {age}").trim_end_matches(" · ").to_string() } else { age }))
                }
            }
        };
        Some(
            picker::selectable(base, on, theme).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    let is_folder = this.open.as_ref().is_some_and(|open| matches!(open.rows.get(i), Some(Row::Folder { .. })));
                    // The second click of a double click comes after the first one selected the row.
                    if event.click_count() != 2 || is_folder {
                        this.select(i, cx);
                    }
                    if is_folder || event.click_count() == 2 {
                        this.activate(cx);
                    }
                }))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| this.open_menu(i, event.position, window, cx))),
        )
    }

    fn footer(&self, open: &Opened, theme: &'static Theme) -> impl IntoElement + use<> {
        let show = shortcuts::cmd("Enter");
        let (text, text_color) = if open.stop.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            ("Cancelling…".into(), theme.weak)
        } else if let Some(doing) = open.busy {
            (doing.into(), theme.weak)
        } else if let Some(error) = &open.error {
            (error.clone(), theme.palette.deleted)
        } else if open.confirm.is_some() {
            ("This checks out a detached HEAD (no branch). Press Enter again to confirm.".into(), theme.palette.modified)
        } else if let Some(note) = &open.note {
            (format!("✓ {note}"), theme.weak)
        } else {
            (format!("Enter: checkout  ·  {show}: show in history  ·  F2: rename  ·  Del: delete  ·  ←/→: fold  ·  Esc: close"), theme.weak)
        };
        picker::footer(text, color(text_color))
    }
}

impl Render for BranchPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let height = picker::list_height(window, cx);
        let list = if open.rows.is_empty() {
            let key = shortcuts::cmd("N");
            let text = match self.search.read(cx).text().trim() {
                "" => "This repository has no branches.".into(),
                name => format!("No branch matches. {key}: new branch {name}"),
            };
            parts::hint(text, theme).h(height).flex_none()
        } else {
            let rows = uniform_list(
                "branches",
                open.rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let Some(open) = &this.open else { return Vec::new() };
                    let selected = open.selected();
                    range.filter_map(|i| this.row(open, i, selected, theme, cx)).collect()
                }),
            )
            .size_full()
            .track_scroll(&self.scroll);
            let handle = self.scroll.0.borrow().base_handle.clone();
            div().relative().h(height).child(rows).scrollbar("branches-bar", &handle, theme)
        };
        let page = parts::page(&self.scroll, ROW, cx);
        let panel = parts::dialog_panel("Switch branch", theme)
            .w(pt(picker::WIDTH))
            .key_context("Dialog Picker Branches")
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.activate(cx)))
            .on_action(cx.listener(|this, _: &ShowInHistory, _, cx| this.show_in_history(cx)))
            .on_action(cx.listener(|this, _: &ShowMenu, window, cx| this.show_menu(window, cx)))
            .on_action(cx.listener(|this, _: &NewBranch, window, cx| this.ask_for_new(window, cx)))
            .on_action(cx.listener(|this, _: &RenameBranch, window, cx| this.act(Act::Rename, window, cx)))
            .on_action(cx.listener(|this, _: &DeleteBranch, window, cx| this.act(Act::Delete, window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| this.step(-page, cx)))
            .on_action(cx.listener(move |this, _: &PageDown, _, cx| this.step(page, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.step(isize::MIN, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.step(isize::MAX, cx)))
            .on_action(cx.listener(|this, _: &Expand, _, cx| this.fold(true, cx)))
            .on_action(cx.listener(|this, _: &Collapse, _, cx| this.fold(false, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .child(
                        parts::button("new-branch", "New branch…", open.busy.is_none(), theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_for_new(window, cx)))
                            .tooltip(parts::tip(format!("Make a branch from the selected one ({})", shortcuts::cmd("N"))))
                            .debug_selector(|| "new-branch".into()),
                    )
                    .child(
                        parts::button("remotes", "Remotes…", open.busy.is_none(), theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close(cx);
                                cx.emit(PickerEvent::Remotes);
                            }))
                            .tooltip(parts::tip("Add, rename or remove remotes, or change their URLs"))
                            .debug_selector(|| "remotes".into()),
                    ),
            )
            .child(list)
            .children(self.note_box(open, theme))
            .child(self.footer(open, theme));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            if this.open.as_ref().is_some_and(|open| open.busy.is_none()) {
                this.close(cx);
            }
        });
        let over = self.over(open, theme, window, cx);
        div().child(parts::over_window(panel, outside, window)).children(over).into_any_element()
    }
}

impl Focusable for BranchPicker {
    fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.search.focus_handle(cx)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl BranchPicker {
        /// What the rows say, the selected one in brackets, for the window's tests.
        pub fn shown(&self) -> Vec<String> {
            let Some(open) = &self.open else { return Vec::new() };
            let selected = open.selected();
            let text = |row: &Row| match row {
                Row::Header { section } => format!("# {}", open.catalog.sections[*section].title),
                Row::Folder { name, .. } => format!("{name}/"),
                Row::Ref { label, .. } => label.clone(),
            };
            let row = |(i, row)| if selected == Some(i) { format!("[{}]", text(row)) } else { text(row) };
            open.rows.iter().enumerate().map(row).collect()
        }

        /// Where row `i` is in the window, in the middle of its height.
        pub fn place(&self, i: usize) -> gpui::Point<gpui::Pixels> {
            let list = self.scroll.0.borrow().base_handle.clone();
            list.bounds().origin + list.offset() + gpui::point(gpui::px(60.0), gpui::px(ROW * (i as f32 + 0.5)))
        }

        pub fn error(&self) -> Option<&str> {
            self.open.as_ref()?.error.as_deref()
        }

        /// What was done, as the footer says it.
        pub fn note(&self) -> Option<&str> {
            self.open.as_ref()?.note.as_deref()
        }

        /// The selected tag's name and message, when it is annotated.
        pub fn tag_message(&self) -> Option<(String, String)> {
            let open = self.open.as_ref()?;
            self.selected_note(open).map(|(name, note)| (name.to_string(), note.message.clone()))
        }

        /// The menu's choice or the dialog over the window.
        pub fn over_text(&self) -> Option<String> {
            match self.open.as_ref()?.over.as_ref()? {
                Over::Menu { at, .. } => Some(Act::menu_label(*at, self.open.as_ref()?.branch()?.2).into()),
                Over::New { from, checkout } => {
                    let from = from.as_ref().map_or("HEAD", |from| from.full.as_str());
                    Some(format!("New from {from}{}", if *checkout { ", checked out" } else { "" }))
                }
                Over::Rename { from } => Some(format!("Rename {from}")),
                Over::Push(pushing) => Some(pushing.question()),
                Over::Delete(deletion) => Some(deletion.question()),
                Over::Join(joining) => Some(format!("{}{}", joining.question(), if joining.no_ff { " [merge commit]" } else { "" })),
            }
        }

        /// Whether a branch of a remote is selected. Only for the pictures, which a Mac draws.
        #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
        pub fn picks_remote(&self) -> bool {
            self.open.as_ref().and_then(Opened::branch).is_some_and(|(_, _, branch)| branch.kind == crate::git::RefKind::Remote)
        }

        pub fn asks_to_confirm(&self) -> bool {
            self.open.as_ref().is_some_and(|open| open.confirm.is_some())
        }
    }
}
