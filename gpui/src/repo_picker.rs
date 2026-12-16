//! The repository window (Cmd/Ctrl+O): pinned and recent repositories, search,
//! the system folder picker, and opening a typed path. The list itself is
//! kept by `repos.rs`, in the same file as the egui app's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{ClickEvent, Context, Entity, EventEmitter, MouseDownEvent, PathPromptOptions, ScrollStrategy, UniformListScrollHandle, Window, div, prelude::*, uniform_list};

use crate::field::{Changed, Field};
use crate::fuzzy::fuzzy_match;
use crate::keys::{Cancel, Confirm, Down, First, Last, PageDown, PageUp, RemoveRepo, TogglePin, Up};
use crate::look::{self, pt};
use crate::nav;
use crate::parts;
use crate::picker::{self, ROW};
use crate::repos::{self, RepoList};
use crate::shortcuts;
use crate::theme::{Theme, color};
use crate::tray;

pub enum RepoEvent {
    /// The window closed; the keyboard is free.
    Closed,
    Open(PathBuf),
}

/// Reads the list. It is read again before each use and change: the egui app,
/// or another window, may have written to the file.
pub type Source = Box<dyn Fn() -> RepoList>;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Header(&'static str),
    /// The search text is a folder: offer to open it.
    Typed(PathBuf),
    Repo { path: PathBuf, pinned: bool, highlight: Vec<usize> },
}

#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Typed,
    Repo(PathBuf),
}

/// What the disk says of a repository in the list.
#[derive(Debug)]
struct OnDisk {
    exists: bool,
    branch: Option<String>,
}

pub struct RepoPicker {
    source: Source,
    search: Entity<Field>,
    scroll: UniformListScrollHandle,
    /// `None` while the window is closed.
    open: Option<Opened>,
}

struct Opened {
    list: RepoList,
    /// The repository in the main window.
    current: Option<PathBuf>,
    /// For the list and the search text.
    rows: Vec<Row>,
    pick: Option<Pick>,
    /// Read in the background; a repository not in it yet is taken to exist.
    disk: HashMap<PathBuf, OnDisk>,
    error: Option<String>,
}

impl Opened {
    fn exists(&self, path: &Path) -> bool {
        self.disk.get(path).is_none_or(|disk| disk.exists)
    }

    fn step(&self, at: Option<usize>, by: isize) -> Option<usize> {
        nav::step_over(at, self.rows.len(), by, |i| match &self.rows[i] {
            Row::Header(_) => false,
            Row::Typed(_) => true,
            Row::Repo { path, .. } => self.exists(path),
        })
    }

    fn selected(&self) -> Option<usize> {
        let pick = self.pick.as_ref()?;
        self.rows.iter().position(|row| match (row, pick) {
            (Row::Typed(_), Pick::Typed) => true,
            (Row::Repo { path, .. }, Pick::Repo(picked)) => repos::same_path(path, picked),
            _ => false,
        })
    }

    fn pick_of(&self, row: usize) -> Option<Pick> {
        match self.rows.get(row)? {
            Row::Header(_) => None,
            Row::Typed(_) => Some(Pick::Typed),
            Row::Repo { path, .. } => self.exists(path).then(|| Pick::Repo(path.clone())),
        }
    }
}

/// The rows for a search text; `typed` when that is a folder. Best match
/// first, and the list's own order when nothing is typed or on equal matches.
fn rows(list: &RepoList, query: &str, typed: Option<PathBuf>) -> Vec<Row> {
    let mut rows: Vec<Row> = typed.map(Row::Typed).into_iter().collect();
    for (title, paths, pinned) in [("Pinned", &list.pinned, true), ("Recent", &list.recent, false)] {
        let mut hits: Vec<_> = paths.iter().filter_map(|path| Some((path, fuzzy_match(query, &path.to_string_lossy())?))).collect();
        hits.sort_by_key(|(_, found)| std::cmp::Reverse(found.score));
        if !hits.is_empty() {
            rows.push(Row::Header(title));
            rows.extend(hits.into_iter().map(|(path, found)| Row::Repo { path: path.clone(), pinned, highlight: found.positions }));
        }
    }
    rows
}

/// The top folder of the repository that `path` is in.
fn repo_root(path: &Path) -> Result<PathBuf, String> {
    let repo = gix::discover(path).map_err(|_| format!("Not a Git repository: {}", path.display()))?;
    Ok(repos::normalize(repo.workdir().unwrap_or_else(|| repo.git_dir())))
}

impl EventEmitter<RepoEvent> for RepoPicker {}

impl RepoPicker {
    pub fn new(source: Source, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Search, or paste a folder path", false, cx));
        cx.subscribe(&search, |this, _, _: &Changed, cx| this.searched(cx)).detach();
        Self { source, search, scroll: UniformListScrollHandle::new(), open: None }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// A repository opened: it goes to the top of Recent and is the one to start with.
    pub fn record_open(&self, path: &Path) {
        (self.source)().record_open(path);
    }

    pub fn open(&mut self, current: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let list = (self.source)();
        let paths: Vec<PathBuf> = list.pinned.iter().chain(&list.recent).cloned().collect();
        let pick = current.as_deref().map(|path| Pick::Repo(repos::normalize(path)));
        self.open = Some(Opened { list, current, rows: Vec::new(), pick, disk: HashMap::new(), error: None });
        self.search.update(cx, |search, cx| {
            search.clear(cx);
            search.take_focus(window, cx);
        });
        self.arrange(cx);
        self.reveal();
        let job = cx.background_spawn(async move {
            let read = |path: PathBuf| {
                let disk = OnDisk { exists: path.is_dir(), branch: repos::current_branch(&path) };
                (path, disk)
            };
            paths.into_iter().map(read).collect::<HashMap<_, _>>()
        });
        cx.spawn(async move |this, cx| {
            let disk = job.await;
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.open {
                    open.disk = disk;
                    this.arrange(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.emit(RepoEvent::Closed);
            cx.notify();
        }
    }

    /// Build the rows again; a selection that is gone gives way to the first row.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let query = self.search.read(cx).text().trim();
        let typed = Some(PathBuf::from(query)).filter(|path| path.is_absolute() && path.is_dir());
        open.rows = rows(&open.list, query, typed);
        if open.selected().and_then(|row| open.pick_of(row)).is_none() {
            open.pick = open.step(None, 0).and_then(|row| open.pick_of(row));
        }
        cx.notify();
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.error = None;
        // Select the best match.
        if !self.search.read(cx).text().trim().is_empty() {
            open.pick = None;
        }
        self.arrange(cx);
        self.reveal();
    }

    fn reveal(&self) {
        if let Some(row) = self.open.as_ref().and_then(Opened::selected) {
            // With the header above the first row.
            self.scroll.scroll_to_item(if row == 1 { 0 } else { row }, ScrollStrategy::Nearest);
        }
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(pick) = open.pick_of(row) else { return };
        open.pick = Some(pick);
        open.error = None;
        self.reveal();
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(row) = self.open.as_ref().and_then(|open| open.step(open.selected(), by)) {
            self.select(row, cx);
        }
    }

    /// The repositories for the tray's menu.
    pub fn known(&self) -> Vec<PathBuf> {
        let list = (self.source)();
        tray::recent_entries(&list.pinned, &list.recent)
    }

    /// Open the repository that `folder` is in, asked for outside the window.
    /// When there is none, this window opens and says so.
    pub fn open_from_outside(&mut self, folder: &Path, current: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        match repo_root(folder) {
            Ok(root) if current.as_deref().is_some_and(|current| repos::same_path(current, &root)) => {}
            Ok(root) => {
                self.close(cx);
                cx.emit(RepoEvent::Open(root));
            }
            Err(_) => {
                self.open(current, window, cx);
                self.open_folder(folder, cx);
            }
        }
    }

    /// Open the repository that `folder` is in, or say that there is none.
    fn open_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        match repo_root(folder) {
            Ok(root) => {
                self.close(cx);
                cx.emit(RepoEvent::Open(root));
            }
            Err(error) => {
                if let Some(open) = &mut self.open {
                    open.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    fn activate(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        if let Some(Row::Typed(path) | Row::Repo { path, .. }) = open.selected().map(|row| &open.rows[row]) {
            let path = path.clone();
            self.open_folder(&path, cx);
        }
    }

    /// Ask for a folder with the system's dialog.
    pub fn add(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Add".into()) };
        let paths = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let answer = paths.await;
            this.update(cx, |this, cx| match answer {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.first() {
                        this.open_folder(path, cx);
                    }
                }
                Ok(Err(error)) => {
                    if let Some(open) = &mut this.open {
                        open.error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
                _ => {}
            })
            .ok();
        })
        .detach();
    }

    /// Change the list as it is on disk now.
    fn change(&mut self, change: impl FnOnce(&mut RepoList), cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.list = (self.source)();
        change(&mut open.list);
        self.arrange(cx);
    }

    fn toggle_pin(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.change(|list| if list.is_pinned(path) { list.unpin(path) } else { list.pin(path) }, cx);
        self.reveal();
    }

    /// Take a repository out of Recent; nothing on disk is touched.
    fn remove(&mut self, path: &Path, cx: &mut Context<Self>) {
        let row = self.open.as_ref().and_then(Opened::selected);
        let selected = self.selected_repo().is_some_and(|(picked, _)| repos::same_path(&picked, path));
        self.change(|list| list.remove(path), cx);
        // The row that moved into its place is next, or the one above.
        if let (true, Some(row), Some(open)) = (selected, row, &mut self.open) {
            let at = Some(row.min(open.rows.len().saturating_sub(1)));
            open.pick = open.step(at, 0).or_else(|| open.step(at, -1)).and_then(|row| open.pick_of(row));
            self.reveal();
        }
    }

    fn selected_repo(&self) -> Option<(PathBuf, bool)> {
        let open = self.open.as_ref()?;
        match &open.rows[open.selected()?] {
            Row::Repo { path, pinned, .. } => Some((path.clone(), *pinned)),
            _ => None,
        }
    }

    fn row(&self, open: &Opened, i: usize, selected: Option<usize>, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let on = selected == Some(i);
        let base = picker::row(i);
        let base = match open.rows.get(i)? {
            Row::Header(title) => return Some(picker::header(base, title, theme)),
            Row::Typed(path) => base.pl_2().child(picker::mark()).child(parts::cut("typed", format!("Open {}", path.display())).flex_1()),
            Row::Repo { path, pinned, highlight } => {
                let exists = open.exists(path);
                let group = format!("repository-{i}");
                // Shown on the selected row and the one under the mouse.
                let on_hover = |el: gpui::Stateful<gpui::Div>| {
                    let hover = color(theme.line);
                    let el = el.flex_shrink_0().w(pt(18.0)).text_center().rounded(pt(3.0)).text_color(color(theme.weak)).hover(move |el| el.bg(hover));
                    if on { el } else { el.invisible().group_hover(group.clone(), |el| el.visible()) }
                };
                let pin_tip = format!("{} ({})", if *pinned { "Unpin" } else { "Pin to the top" }, shortcuts::cmd("P"));
                let star = div().id("pin").tooltip(parts::tip(pin_tip)).child(if *pinned { "★" } else { "☆" });
                let star = if *pinned { star.flex_shrink_0().w(pt(18.0)).text_center().text_color(color(theme.palette.modified)) } else { on_hover(star) };
                let (pin_path, remove_path) = (path.clone(), path.clone());
                let is_current = open.current.as_ref().is_some_and(|current| repos::same_path(current, path));
                let state = match open.disk.get(path) {
                    Some(disk) if !disk.exists => "not found".into(),
                    Some(disk) => disk.branch.clone().unwrap_or_default(),
                    None => String::new(),
                };
                let full = path.to_string_lossy();
                let base = base
                    .group(group.clone())
                    .pl_2()
                    .child(star.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.toggle_pin(&pin_path, cx);
                    })))
                    .child(parts::cut("name", repos::display_name(path)).flex_shrink_0().max_w(pt(220.0)).when(!exists, |el| el.text_color(color(theme.weak))))
                    .child(parts::cut_styled("path", full.to_string(), parts::marked(&full, highlight, theme)).flex_1().pl_2().text_size(pt(12.0)).text_color(color(theme.weak)))
                    .child(parts::cut("state", state).flex_shrink_0().max_w(pt(160.0)).text_size(pt(12.0)).text_color(color(theme.weak)))
                    .when(is_current, |el| el.child(picker::mark().text_color(color(theme.palette.badge_current)).child("●")))
                    // As wide as the × of the others.
                    .when(*pinned, |el| el.child(div().flex_shrink_0().w(pt(18.0))))
                    .when(!pinned, |el| {
                        el.child(on_hover(div().id("remove").tooltip(parts::tip("Remove from the list (Del)")).child("×")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.remove(&remove_path, cx);
                        })))
                    });
                if !exists {
                    return Some(base);
                }
                base
            }
        };
        Some(picker::selectable(base, on, theme).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            // The second click of a double click comes after the first one selected the row.
            if event.click_count() == 2 {
                this.activate(cx);
            } else {
                this.select(i, cx);
            }
        })))
    }
}

impl Render for RepoPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        // As high as the whole list needs, whatever the search leaves of it.
        let all = open.list.pinned.len() + open.list.recent.len() + 3;
        let height = look::scaled(ROW * all.max(5) as f32, cx).min(picker::list_height(window, cx));
        let list = if open.rows.is_empty() {
            let searching = !self.search.read(cx).text().trim().is_empty();
            let text = if searching { "No repository matches." } else { "No repositories yet. Use Add… or paste a folder path above." };
            parts::hint(text, theme).h(height).flex_none()
        } else {
            let rows = uniform_list(
                "repositories",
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
            div().relative().h(height).child(rows).child(parts::scrollbar("repositories-bar", &handle, theme))
        };
        let pin = shortcuts::cmd("P");
        let footer = match &open.error {
            Some(error) => picker::footer(error.clone(), color(theme.palette.deleted)),
            None => picker::footer(format!("Enter: open  ·  {pin}: pin  ·  Del: remove from the list  ·  Esc: close"), color(theme.weak)),
        };
        let page = parts::page(&self.scroll, ROW, cx);
        let panel = parts::dialog_panel("Repositories", theme)
            .w(pt(picker::WIDTH))
            .key_context("Dialog Picker Repositories")
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.activate(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                // Esc clears the search, then closes.
                if this.search.read(cx).text().is_empty() {
                    this.close(cx);
                } else {
                    this.search.update(cx, |search, cx| search.clear(cx));
                    this.searched(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TogglePin, _, cx| {
                if let Some((path, _)) = this.selected_repo() {
                    this.toggle_pin(&path, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RemoveRepo, _, cx| {
                if let Some((path, false)) = this.selected_repo() {
                    this.remove(&path, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| this.step(-page, cx)))
            .on_action(cx.listener(move |this, _: &PageDown, _, cx| this.step(page, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.step(isize::MIN, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.step(isize::MAX, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .child(parts::button("add", "Add…", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add(cx))).tooltip(parts::tip("Choose a folder with a Git repository"))),
            )
            .child(list)
            .child(footer);
        parts::over_window(panel, cx.listener(|this, _: &MouseDownEvent, _, cx| this.close(cx)), window).into_any_element()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl RepoPicker {
        /// What the rows say, the selected one in brackets, for the window's tests.
        pub fn shown(&self) -> Vec<String> {
            let Some(open) = &self.open else { return Vec::new() };
            let selected = open.selected();
            let text = |row: &Row| match row {
                Row::Header(title) => format!("# {title}"),
                Row::Typed(_) => "Open".into(),
                Row::Repo { path, .. } if !open.exists(path) => format!("{} (not found)", repos::display_name(path)),
                Row::Repo { path, .. } => repos::display_name(path),
            };
            let row = |(i, row)| if selected == Some(i) { format!("[{}]", text(row)) } else { text(row) };
            open.rows.iter().enumerate().map(row).collect()
        }

        pub fn error(&self) -> Option<&str> {
            self.open.as_ref()?.error.as_deref()
        }

        /// A point in row `i`, `x` from the list's left edge.
        pub fn place(&self, i: usize, x: f32) -> gpui::Point<gpui::Pixels> {
            let list = self.scroll.0.borrow().base_handle.clone();
            list.bounds().origin + list.offset() + gpui::point(gpui::px(x), gpui::px(ROW * (i as f32 + 0.5)))
        }
    }

    #[test]
    fn rows_keep_the_lists_order_until_searched() {
        let list = RepoList::parse("pinned\t/code/zeta\nrecent\t/code/one/app\nrecent\t/code/app\nrecent\t/code/lib\n");
        let names = |rows: Vec<Row>| {
            let name = |row| match row {
                Row::Header(title) => title.to_string(),
                Row::Typed(path) | Row::Repo { path, .. } => path.display().to_string(),
            };
            rows.into_iter().map(name).collect::<Vec<_>>()
        };
        assert_eq!(names(rows(&list, "", None)), ["Pinned", "/code/zeta", "Recent", "/code/one/app", "/code/app", "/code/lib"]);
        // Sections without a match are left out; equal matches stay newest first.
        assert_eq!(names(rows(&list, "lib", None)), ["Recent", "/code/lib"]);
        assert_eq!(names(rows(&list, "/code/app", Some("/code/app".into())))[..3], ["/code/app", "Recent", "/code/app"]);
        assert!(rows(&list, "nothing", None).is_empty());
    }
}
