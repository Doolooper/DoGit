//! The branch window (Cmd/Ctrl+B): branches and tags as a tree by `/`, fuzzy
//! search, checkout and "show in history". The lists and checkout logic are
//! in `branches.rs`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gix::ObjectId;
use gpui::{ClickEvent, Context, Entity, EventEmitter, Focusable, MouseDownEvent, ScrollStrategy, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list};

use crate::branches::{self, Catalog, Checkout, Row};
use crate::changes::Changes;
use crate::field::{Changed, Field};
use crate::git::RepoData;
use crate::keys::{Cancel, Collapse, Confirm, Down, Expand, First, Last, PageDown, PageUp, ShowInHistory, Up};
use crate::parts;
use crate::theme::{Theme, color};

const ROW: f32 = 24.0;

pub enum PickerEvent {
    /// The window closed; the keyboard is free.
    Closed,
    /// A checkout finished: HEAD moved.
    CheckedOut,
    /// Select this commit in the history.
    Show(ObjectId),
}

/// A row that stays the same row when the list is built again.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pick {
    Folder(String),
    Ref(usize, usize),
}

pub struct BranchPicker {
    search: Entity<Field>,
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
    busy: bool,
    error: Option<String>,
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

/// The row `by` further from `at`, passing over headers; stays when there is none that way.
fn step(rows: &[Row], at: Option<usize>, by: isize) -> Option<usize> {
    let selectable = |&i: &usize| !matches!(rows[i], Row::Header { .. });
    let last = rows.len().checked_sub(1)?;
    let Some(at) = at else { return (0..=last).find(selectable) };
    let to = at.saturating_add_signed(by).min(last);
    if by < 0 {
        (0..=to).rev().find(selectable).or_else(|| (to..=at).find(selectable))
    } else {
        (to..=last).find(selectable).or_else(|| (at..=to).rev().find(selectable))
    }
}

/// The folder that a row is in.
fn parent(rows: &[Row], i: usize) -> Option<usize> {
    let depth = |row: &Row| match row {
        Row::Folder { depth, .. } | Row::Ref { depth, .. } => *depth,
        Row::Header { .. } => 0,
    };
    let above = depth(&rows[i]).checked_sub(1)?;
    (0..i).rev().find(|&j| matches!(&rows[j], Row::Folder { depth, .. } if *depth == above))
}

impl EventEmitter<PickerEvent> for BranchPicker {}

impl BranchPicker {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Search branches and tags", false, cx));
        cx.subscribe(&search, |this, _, _: &Changed, cx| this.searched(cx)).detach();
        Self { search, expanded: HashMap::new(), scroll: UniformListScrollHandle::new(), open: None }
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
            busy: false,
            error: None,
            now: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64),
        });
        self.search.update(cx, |search, cx| {
            search.clear(cx);
            search.take_focus(window, cx);
        });
        self.arrange(cx);
        self.reveal(ScrollStrategy::Center);
        cx.notify();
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
        if pick.is_none() || open.busy {
            return;
        }
        if pick != open.pick {
            open.confirm = None;
            open.error = None;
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
                if let Some(parent) = parent(&open.rows, row) {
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
        if open.busy || plan == Checkout::AlreadyThere {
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
        open.busy = true;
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
                            open.busy = false;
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
            && let (false, Some(id)) = (open.busy, open.catalog.get(section, index).target)
        {
            self.close(cx);
            cx.emit(PickerEvent::Show(id));
        }
    }

    /// Esc clears the search, then closes.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|open| open.busy) {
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
        let (weak, hover) = (color(theme.weak), color(theme.hover));
        let base = div().id(i).flex().items_center().gap_1().w_full().h(px(ROW)).pr_4();
        let indent = |depth: usize| px(8.0 + depth as f32 * 16.0);
        let small = |text: String| div().flex_shrink_0().text_size(px(12.0)).text_color(weak).child(text);
        let mark = || div().w(px(14.0)).flex_shrink_0().text_center();
        let base = match row {
            Row::Header { section } => {
                let title = open.catalog.sections[*section].title.to_uppercase();
                return Some(base.items_end().pl_2().pb_1().child(small(title).text_size(px(11.0))));
            }
            Row::Folder { name, depth, count, expanded, .. } => base
                .pl(indent(*depth))
                .child(mark().text_color(weak).child(if *expanded { "▾" } else { "▸" }))
                .child(div().flex_1().min_w_0().truncate().child(format!("{name}/")))
                .child(small(count.to_string())),
            Row::Ref { section, index, depth, label, highlight } => {
                let branch = open.catalog.get(*section, *index);
                let name = div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(branch.is_head, |el| el.font_weight(gpui::FontWeight::SEMIBOLD))
                    .child(parts::marked(label, highlight, theme));
                let base = base
                    .pl(indent(*depth))
                    .child(mark().when(branch.is_head, |el| el.text_color(color(theme.badge_current)).child("●")))
                    .child(name);
                if on {
                    let button = |id, label, enabled| parts::button(id, label, enabled && !open.busy, theme);
                    base.child(button("checkout", "Checkout", !branch.is_head).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.activate(cx);
                    })).py_0().text_size(px(12.0)))
                    .child(button("show", "Show", branch.target.is_some()).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.show_in_history(cx);
                    })).py_0().text_size(px(12.0)))
                } else if branch.is_head {
                    base.child(small("current".into()))
                } else {
                    base.child(small(branch.time.map(|time| branches::relative_age(open.now, time)).unwrap_or_default()))
                }
            }
        };
        Some(
            base.rounded(px(3.0))
                .map(|el| if on { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    let is_folder = this.open.as_ref().is_some_and(|open| matches!(open.rows.get(i), Some(Row::Folder { .. })));
                    // The second click of a double click comes after the first one selected the row.
                    if event.click_count() != 2 || is_folder {
                        this.select(i, cx);
                    }
                    if is_folder || event.click_count() == 2 {
                        this.activate(cx);
                    }
                })),
        )
    }

    fn footer(&self, open: &Opened, theme: &'static Theme) -> impl IntoElement + use<> {
        let show = if cfg!(target_os = "macos") { "⌘↩" } else { "Ctrl+Enter" };
        let (text, text_color) = if open.busy {
            ("Checking out…".into(), theme.weak)
        } else if let Some(error) = &open.error {
            (error.clone(), theme.deleted)
        } else if open.confirm.is_some() {
            ("This checks out a detached HEAD (no branch). Press Enter again to confirm.".into(), theme.modified)
        } else {
            (format!("Enter: checkout  ·  {show}: show in history  ·  ←/→: fold  ·  Esc: close"), theme.weak)
        };
        div().id("footer").max_h(px(110.0)).overflow_y_scroll().text_size(px(12.0)).text_color(color(text_color)).child(text)
    }
}

impl Render for BranchPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        // The whole window is about 70 % of the main one.
        let height = (window.viewport_size().height * 0.7 - px(130.0)).max(px(ROW * 5.0));
        let list = if open.rows.is_empty() {
            let searching = !self.search.read(cx).text().trim().is_empty();
            parts::hint(if searching { "No branch matches." } else { "This repository has no branches." }, theme).h(height).flex_none()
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
            div().relative().h(height).child(rows).child(parts::scrollbar("branches-bar", &handle, theme))
        };
        let page = parts::page(&self.scroll, ROW);
        let panel = parts::dialog_panel("Switch branch", theme)
            .w(px(620.0))
            .key_context("Dialog Picker")
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.activate(cx)))
            .on_action(cx.listener(|this, _: &ShowInHistory, _, cx| this.show_in_history(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| this.step(-page, cx)))
            .on_action(cx.listener(move |this, _: &PageDown, _, cx| this.step(page, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.step(isize::MIN, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.step(isize::MAX, cx)))
            .on_action(cx.listener(|this, _: &Expand, _, cx| this.fold(true, cx)))
            .on_action(cx.listener(|this, _: &Collapse, _, cx| this.fold(false, cx)))
            .child(self.search.clone())
            .child(list)
            .child(self.footer(open, theme));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            if this.open.as_ref().is_some_and(|open| !open.busy) {
                this.close(cx);
            }
        });
        parts::over_window(panel, outside, window).into_any_element()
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
        pub fn is_open(&self) -> bool {
            self.open.is_some()
        }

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
            list.bounds().origin + list.offset() + gpui::point(px(60.0), px(ROW * (i as f32 + 0.5)))
        }

        pub fn error(&self) -> Option<&str> {
            self.open.as_ref()?.error.as_deref()
        }

        pub fn asks_to_confirm(&self) -> bool {
            self.open.as_ref().is_some_and(|open| open.confirm.is_some())
        }
    }

    fn rows() -> Vec<Row> {
        let leaf = |depth| Row::Ref { section: 0, index: 0, depth, label: String::new(), highlight: Vec::new() };
        let folder = |depth| Row::Folder { section: 0, key: String::new(), name: String::new(), depth, count: 1, expanded: true };
        // 0 header, 1 folder, 2 folder inside, 3 leaf in that, 4 leaf in 1, 5 leaf, 6 header, 7 leaf.
        vec![Row::Header { section: 0 }, folder(0), folder(1), leaf(2), leaf(1), leaf(0), Row::Header { section: 1 }, leaf(0)]
    }

    #[test]
    fn steps_pass_over_headers_and_stop_at_the_ends() {
        let rows = rows();
        assert_eq!(step(&rows, None, 0), Some(1));
        assert_eq!(step(&rows, Some(5), 1), Some(7));
        assert_eq!(step(&rows, Some(7), -1), Some(5));
        assert_eq!(step(&rows, Some(1), -1), Some(1));
        assert_eq!(step(&rows, Some(7), 1), Some(7));
        assert_eq!(step(&rows, Some(4), isize::MIN), Some(1));
        assert_eq!(step(&rows, Some(4), isize::MAX), Some(7));
        assert_eq!(step(&rows, Some(4), 2), Some(7));
        assert_eq!(step(&[], None, 1), None);
    }

    #[test]
    fn finds_the_folder_a_row_is_in() {
        let rows = rows();
        assert_eq!(parent(&rows, 3), Some(2));
        assert_eq!(parent(&rows, 4), Some(1));
        assert_eq!(parent(&rows, 2), Some(1));
        assert_eq!(parent(&rows, 5), None);
    }
}
