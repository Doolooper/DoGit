//! The repository window (Cmd/Ctrl+O): the open repository's worktrees,
//! pinned and recent repositories, search, the system folder picker, opening
//! a typed path, and the forms to clone a repository, to make a new one and
//! to add a worktree. The list itself is kept by `repos.rs`, the git work is
//! in `cloning.rs` and `worktrees.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use gpui::{ClickEvent, Context, Entity, EventEmitter, Focusable, MouseDownEvent, PathPromptOptions, ScrollStrategy, Task, UniformListScrollHandle, Window, div, prelude::*, uniform_list};

use crate::cloning;
use crate::field::{Changed, Field};
use crate::fuzzy::fuzzy_match;
use crate::keys::{Cancel, Confirm, Down, First, Last, NextList, PageDown, PageUp, RemoveRepo, TogglePin, Up};
use crate::look::{self, pt};
use crate::nav;
use crate::parts;
use crate::parts::WithScrollbar;
use crate::picker::{self, ROW};
use crate::remote;
use crate::repos::{self, RepoList};
use crate::shortcuts;
use crate::theme::{Theme, color};
use crate::tray;
use crate::worktrees::{self, Worktree};

pub enum RepoEvent {
    /// The window closed; the keyboard is free.
    Closed,
    Open(PathBuf),
}

/// Reads the list. It is read again before each use and change: something
/// else may have written to the file.
pub type Source = Box<dyn Fn() -> RepoList>;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Header(&'static str),
    /// The search text is a folder: offer to open it.
    Typed(PathBuf),
    Repo { path: PathBuf, pinned: bool, highlight: Vec<usize> },
    /// A worktree of the open repository.
    Worktree { worktree: Worktree, highlight: Vec<usize> },
}

#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Typed,
    Repo(PathBuf),
    Worktree(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Making {
    Clone,
    /// A new, empty repository (`git init`).
    New,
    /// A worktree of the open repository, on a branch.
    Worktree,
}

/// The form to clone or to make a repository, in place of the list.
struct Form {
    making: Making,
    /// The folder a clone goes into, as the folder field was last set.
    base: PathBuf,
    /// The folder field's text as it was last set here: while it is still
    /// that, a new URL changes it.
    suggested: String,
    running: Option<Running>,
}

/// A clone on its way.
struct Running {
    progress: Receiver<String>,
    cancel: Arc<AtomicBool>,
    line: String,
    percent: Option<f32>,
}

const PROGRESS: Duration = Duration::from_millis(100);

/// What the disk says of a repository in the list.
#[derive(Debug)]
struct OnDisk {
    exists: bool,
    branch: Option<String>,
}

pub struct RepoPicker {
    source: Source,
    search: Entity<Field>,
    /// The form's fields.
    url: Entity<Field>,
    branch: Entity<Field>,
    folder: Entity<Field>,
    scroll: UniformListScrollHandle,
    /// `None` while the window is closed.
    open: Option<Opened>,
    /// Reads a clone's progress.
    watching: Task<()>,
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
    /// Cloning or making a repository, in place of the list.
    form: Option<Form>,
    /// The open repository's worktrees, the main one first; read in the background.
    worktrees: Vec<Worktree>,
    /// The worktree that Del asked about: Del again removes it.
    asking: Option<PathBuf>,
}

impl Opened {
    fn exists(&self, path: &Path) -> bool {
        self.disk.get(path).is_none_or(|disk| disk.exists)
    }

    fn step(&self, at: Option<usize>, by: isize) -> Option<usize> {
        nav::step_over(at, self.rows.len(), by, |i| match &self.rows[i] {
            Row::Header(_) => false,
            Row::Typed(_) | Row::Worktree { .. } => true,
            Row::Repo { path, .. } => self.exists(path),
        })
    }

    fn selected(&self) -> Option<usize> {
        let pick = self.pick.as_ref()?;
        self.rows.iter().position(|row| match (row, pick) {
            (Row::Typed(_), Pick::Typed) => true,
            (Row::Repo { path, .. }, Pick::Repo(picked)) => repos::same_path(path, picked),
            (Row::Worktree { worktree, .. }, Pick::Worktree(picked)) => repos::same_path(&worktree.path, picked),
            _ => false,
        })
    }

    fn pick_of(&self, row: usize) -> Option<Pick> {
        match self.rows.get(row)? {
            Row::Header(_) => None,
            Row::Typed(_) => Some(Pick::Typed),
            Row::Repo { path, .. } => self.exists(path).then(|| Pick::Repo(path.clone())),
            Row::Worktree { worktree, .. } => Some(Pick::Worktree(worktree.path.clone())),
        }
    }
}

/// The rows for a search text; `typed` when that is a folder. Best match
/// first, and the list's own order when nothing is typed or on equal matches.
/// The worktrees come first, when the repository has others than its own.
fn rows(list: &RepoList, worktrees: &[Worktree], query: &str, typed: Option<PathBuf>) -> Vec<Row> {
    let mut rows: Vec<Row> = typed.map(Row::Typed).into_iter().collect();
    if worktrees.len() > 1 {
        let hits: Vec<Row> = worktrees
            .iter()
            .filter_map(|worktree| Some(Row::Worktree { worktree: worktree.clone(), highlight: fuzzy_match(query, &worktree.path.to_string_lossy())?.positions }))
            .collect();
        if !hits.is_empty() {
            rows.push(Row::Header("Worktrees"));
            rows.extend(hits);
        }
    }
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
        let url = cx.new(|cx| Field::new("https://… or git@…", false, cx));
        cx.subscribe(&url, |this, _, _: &Changed, cx| this.url_changed(cx)).detach();
        let branch = cx.new(|cx| Field::new("A branch, or the name of a new one", false, cx));
        cx.subscribe(&branch, |this, _, _: &Changed, cx| this.branch_changed(cx)).detach();
        let folder = cx.new(|cx| Field::new("Folder", false, cx));
        cx.subscribe(&folder, |this, _, _: &Changed, cx| {
            if let Some(open) = &mut this.open {
                open.error = None;
            }
            cx.notify();
        })
        .detach();
        Self { source, search, url, branch, folder, scroll: UniformListScrollHandle::new(), open: None, watching: Task::ready(()) }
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
        let repo = current.clone();
        self.open = Some(Opened { list, current, rows: Vec::new(), pick, disk: HashMap::new(), error: None, form: None, worktrees: Vec::new(), asking: None });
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
            let worktrees = repo.and_then(|repo| worktrees::list(&repo).ok()).unwrap_or_default();
            (paths.into_iter().map(read).collect::<HashMap<_, _>>(), worktrees)
        });
        cx.spawn(async move |this, cx| {
            let (disk, worktrees) = job.await;
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.open {
                    open.disk = disk;
                    // The open repository is picked among its worktrees, when they are listed.
                    if worktrees.len() > 1
                        && let (Some(Pick::Repo(picked)), Some(current)) = (&open.pick, &open.current)
                        && repos::same_path(picked, current)
                    {
                        open.pick = Some(Pick::Worktree(repos::normalize(current)));
                    }
                    open.worktrees = worktrees;
                    this.arrange(cx);
                    this.reveal();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Read the open repository's worktrees again, after one changed.
    fn read_worktrees(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.open.as_ref().and_then(|open| open.current.clone()) else { return };
        let job = cx.background_spawn(async move { worktrees::list(&repo) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                if let (Some(open), Ok(worktrees)) = (&mut this.open, result) {
                    open.worktrees = worktrees;
                    this.arrange(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Del on a worktree asks first; Del again takes it away, folder and all.
    fn remove_worktree(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(worktree) = open.worktrees.iter().find(|worktree| repos::same_path(&worktree.path, path)).cloned() else { return };
        if let Some(why) = worktree.cannot_remove() {
            open.error = Some(format!("{why}."));
            return cx.notify();
        }
        if open.current.as_deref().is_some_and(|current| repos::same_path(current, path)) {
            open.error = Some("This worktree is open: open another one first.".into());
            return cx.notify();
        }
        if !open.asking.as_deref().is_some_and(|asked| repos::same_path(asked, path)) {
            open.pick = Some(Pick::Worktree(worktree.path.clone()));
            open.asking = Some(worktree.path.clone());
            open.error = None;
            return cx.notify();
        }
        open.asking = None;
        let Some(repo) = open.current.clone() else { return };
        let job = cx.background_spawn(async move { worktrees::remove(&repo, &worktree) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                if let (Some(open), Err(error)) = (&mut this.open, &result) {
                    open.error = Some(parts::git_said(&format!("{error:#}")));
                }
                this.read_worktrees(cx);
            })
            .ok();
        })
        .detach();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        // A clone stops, and takes its folder away.
        if let Some(running) = self.open.as_ref().and_then(|open| open.form.as_ref()?.running.as_ref()) {
            running.cancel.store(true, Ordering::Relaxed);
        }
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
        open.rows = rows(&open.list, &open.worktrees, query, typed);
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
        open.asking = None;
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
        match open.selected().map(|row| &open.rows[row]) {
            Some(Row::Typed(path) | Row::Repo { path, .. }) => {
                let path = path.clone();
                self.open_folder(&path, cx);
            }
            Some(Row::Worktree { worktree, .. }) if worktree.prunable => {
                if let Some(open) = &mut self.open {
                    open.error = Some("Its folder is gone: Del forgets it (git worktree prune).".into());
                }
                cx.notify();
            }
            Some(Row::Worktree { worktree, .. }) => {
                let path = worktree.path.clone();
                self.open_folder(&path, cx);
            }
            _ => {}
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

    /// Show the form to clone, or to make a new repository, with the folder
    /// beside the one open.
    fn open_form(&mut self, making: Making, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let base = cloning::default_parent(open.current.as_deref());
        let suggested = match (making, &open.current) {
            (Making::Worktree, Some(current)) => worktrees::suggested_folder(current, "").to_string_lossy().into_owned(),
            (Making::Worktree, None) => return,
            _ => in_folder(&base),
        };
        open.error = None;
        open.asking = None;
        open.form = Some(Form { making, base, suggested: suggested.clone(), running: None });
        self.folder.update(cx, |folder, cx| folder.set_text(&suggested, cx));
        match making {
            Making::Clone => self.url.update(cx, |url, cx| {
                url.clear(cx);
                url.take_focus(window, cx);
            }),
            // The name is typed after the folder.
            Making::New => self.folder.focus_handle(cx).focus(window, cx),
            Making::Worktree => self.branch.update(cx, |branch, cx| {
                branch.clear(cx);
                branch.take_focus(window, cx);
            }),
        }
        cx.notify();
    }

    /// The folder follows the branch's name, until it is changed by hand.
    fn branch_changed(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let (Some(form), Some(current)) = (&mut open.form, &open.current) else { return };
        open.error = None;
        if self.folder.read(cx).text() == form.suggested {
            let folder = worktrees::suggested_folder(current, self.branch.read(cx).text());
            let folder = match form.base == cloning::default_parent(Some(current)) {
                true => folder,
                false => form.base.join(folder.file_name().unwrap_or_default()),
            };
            form.suggested = folder.to_string_lossy().into_owned();
            let text = form.suggested.clone();
            self.folder.update(cx, |field, cx| field.set_text(&text, cx));
        }
        cx.notify();
    }

    /// Back to the list.
    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.form = None;
        open.error = None;
        self.search.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// The folder follows the URL's name, until it is changed by hand.
    fn url_changed(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(form) = &mut open.form else { return };
        open.error = None;
        if self.folder.read(cx).text() == form.suggested {
            let name = cloning::name_from_url(self.url.read(cx).text());
            form.suggested = match name {
                Some(name) => form.base.join(name).to_string_lossy().into_owned(),
                None => in_folder(&form.base),
            };
            let text = form.suggested.clone();
            self.folder.update(cx, |folder, cx| folder.set_text(&text, cx));
        }
        cx.notify();
    }

    /// Choose the folder with the system's dialog: a clone goes inside it.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) };
        let paths = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(chosen) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                let Some(form) = this.open.as_mut().and_then(|open| open.form.as_mut()) else { return };
                form.base = chosen.clone();
                let name = match form.making {
                    Making::Clone => cloning::name_from_url(this.url.read(cx).text()),
                    Making::Worktree => this.open.as_ref().and_then(|open| open.current.as_deref()).map(|current| {
                        worktrees::suggested_folder(current, this.branch.read(cx).text()).file_name().unwrap_or_default().to_string_lossy().into_owned()
                    }),
                    Making::New => None,
                };
                let Some(form) = this.open.as_mut().and_then(|open| open.form.as_mut()) else { return };
                form.suggested = match name {
                    Some(name) => chosen.join(name).to_string_lossy().into_owned(),
                    None if form.making == Making::Clone => in_folder(&chosen),
                    None => chosen.to_string_lossy().into_owned(),
                };
                let text = form.suggested.clone();
                this.folder.update(cx, |folder, cx| folder.set_text(&text, cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// What is wrong with the form, or the folder it is for.
    fn check(&self, making: Making, cx: &Context<Self>) -> Result<PathBuf, String> {
        let folder = self.folder.read(cx).text();
        match making {
            Making::Clone => cloning::check_clone(self.url.read(cx).text(), folder),
            Making::New => cloning::check_init(folder),
            Making::Worktree => worktrees::check_add(self.branch.read(cx).text(), folder),
        }
    }

    /// Clone, or make the repository, then open it.
    fn make(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(form) = open.form.as_ref().filter(|form| form.running.is_none()) else { return };
        let making = form.making;
        let folder = match self.check(making, cx) {
            Ok(folder) => folder,
            Err(problem) => {
                if let Some(open) = &mut self.open {
                    open.error = Some(problem);
                }
                return cx.notify();
            }
        };
        let (sender, progress) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let url = self.url.read(cx).text().to_string();
        let (branch, current) = (self.branch.read(cx).text().to_string(), open.current.clone());
        let job = {
            let cancel = Arc::clone(&cancel);
            cx.background_spawn(async move {
                match (making, current) {
                    (Making::Clone, _) => cloning::clone(&url, &folder, &sender, &cancel),
                    (Making::New, _) => cloning::init(&folder),
                    (Making::Worktree, Some(current)) => worktrees::add(&current, &branch, &folder),
                    (Making::Worktree, None) => anyhow::bail!("No repository is open"),
                }
            })
        };
        if let Some(form) = self.open.as_mut().and_then(|open| open.form.as_mut()) {
            form.running = Some(Running { progress, cancel, line: String::new(), percent: None });
        }
        if let Some(open) = &mut self.open {
            open.error = None;
        }
        self.watching = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS).await;
                if this.update(cx, |this, cx| this.read_progress(cx)).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                this.watching = Task::ready(());
                let Some(open) = &mut this.open else { return };
                let cancelled = open.form.as_mut().and_then(|form| form.running.take()).is_some_and(|running| running.cancel.load(Ordering::Relaxed));
                match result {
                    Ok(path) => {
                        this.close(cx);
                        cx.emit(RepoEvent::Open(path));
                    }
                    Err(_) if cancelled => open.error = Some("Cancelled.".into()),
                    Err(error) => open.error = Some(parts::git_said(&format!("{error:#}"))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn read_progress(&mut self, cx: &mut Context<Self>) {
        let Some(running) = self.open.as_mut().and_then(|open| open.form.as_mut()?.running.as_mut()) else { return };
        if let Some(line) = running.progress.try_iter().last() {
            running.percent = remote::parse_percent(&line);
            running.line = line;
            cx.notify();
        }
    }

    /// Esc stops a clone, or goes back to the list.
    fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.open.as_ref().and_then(|open| open.form.as_ref()) else { return };
        match &form.running {
            Some(running) => running.cancel.store(true, Ordering::Relaxed),
            None => self.close_form(window, cx),
        }
        cx.notify();
    }

    /// The form to clone or make a repository.
    fn form(&self, form: &Form, error: Option<&String>, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let running = form.running.is_some();
        let label = |text: &'static str| div().w(pt(56.0)).flex_shrink_0().text_color(color(theme.weak)).child(text);
        let choose = parts::button("choose-folder", "Choose…", !running, theme)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.choose_folder(cx)))
            .tooltip(parts::tip("Choose the folder with the system's dialog"));
        let problem = self.check(form.making, cx).err();
        // Said only once something is typed: an empty form is not wrong yet.
        let typed = match form.making {
            Making::Clone => !self.url.read(cx).text().trim().is_empty(),
            Making::New => self.folder.read(cx).text() != form.suggested,
            Making::Worktree => !self.branch.read(cx).text().trim().is_empty(),
        };
        let (status, hue) = match (&form.running, error) {
            (Some(running), _) => {
                let line = if running.line.is_empty() { "Starting git…".to_string() } else { running.line.clone() };
                (line, theme.weak)
            }
            (None, Some(error)) => (error.clone(), theme.palette.deleted),
            (None, None) => match &problem {
                Some(problem) if typed => (problem.clone(), theme.palette.modified),
                _ => (String::new(), theme.weak),
            },
        };
        let (yes, about) = match form.making {
            Making::Clone => ("Clone", "Clones it with git into the folder, then opens it. The folder has to be new or empty."),
            Making::New => ("Create", "Makes the folder if it is not there and a new, empty repository in it (git init), then opens it."),
            Making::Worktree => ("Add", "Checks out the branch in a new folder (git worktree add), then opens it. A branch that is not there yet is made at the current commit."),
        };
        let percent = form.running.as_ref().and_then(|running| running.percent);
        let making_worktree = form.making == Making::Worktree;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .key_context("TwoFields")
            .on_action(cx.listener(move |this, _: &NextList, window, cx| {
                let first = if making_worktree { &this.branch } else { &this.url };
                let to = if first.focus_handle(cx).is_focused(window) { &this.folder } else { first };
                to.focus_handle(cx).focus(window, cx);
            }))
            .child(div().text_color(color(theme.weak)).child(about))
            .when(making_worktree, |el| el.child(div().flex().items_center().gap_2().child(label("Branch")).child(div().flex_1().min_w_0().debug_selector(|| "worktree-branch".into()).child(self.branch.clone()))))
            .when(form.making == Making::Clone, |el| el.child(div().flex().items_center().gap_2().child(label("URL")).child(div().flex_1().min_w_0().debug_selector(|| "clone-url".into()).child(self.url.clone()))))
            .child(div().flex().items_center().gap_2().child(label("Folder")).child(div().flex_1().min_w_0().debug_selector(|| "clone-folder".into()).child(self.folder.clone())).child(choose))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_h(pt(20.0))
                    .child(parts::cut("form-status", status).flex_1().text_color(color(hue)))
                    .when_some(percent, |el, percent| el.child(div().flex_shrink_0().text_color(color(theme.weak)).child(format!("{percent:.0}%")))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        parts::button("form-cancel", if running { "Stop" } else { "Back" }, true, theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.cancel_form(window, cx)))
                            .debug_selector(|| "form-cancel".into()),
                    )
                    .child(
                        parts::button("form-make", yes, !running && problem.is_none(), theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.make(cx)))
                            .debug_selector(|| "form-make".into()),
                    ),
            )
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

    fn selected_worktree(&self) -> Option<PathBuf> {
        let open = self.open.as_ref()?;
        match &open.rows[open.selected()?] {
            Row::Worktree { worktree, .. } => Some(worktree.path.clone()),
            _ => None,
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
            Row::Worktree { worktree, highlight } => {
                let group = format!("worktree-{i}");
                let hover = color(theme.line);
                let is_current = open.current.as_ref().is_some_and(|current| repos::same_path(current, &worktree.path));
                let asked = open.asking.as_ref().is_some_and(|asked| repos::same_path(asked, &worktree.path));
                let full = worktree.path.to_string_lossy();
                let removable = worktree.cannot_remove().is_none() && !is_current;
                let path = worktree.path.clone();
                let remove = div()
                    .id("remove-worktree")
                    .flex_shrink_0()
                    .w(pt(18.0))
                    .text_center()
                    .rounded(pt(3.0))
                    .text_color(color(if asked { theme.palette.deleted } else { theme.weak }))
                    .hover(move |el| el.bg(hover))
                    .tooltip(parts::tip("Remove the worktree: its folder, not its branch (Del)"))
                    .child("×")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.remove_worktree(&path, cx);
                    }));
                let remove = if on || asked { remove } else { remove.invisible().group_hover(group.clone(), |el| el.visible()) };
                let name_hue = if worktree.prunable { theme.weak } else { theme.text };
                base.group(group.clone())
                    .pl_2()
                    .child(div().flex_shrink_0().w(pt(18.0)).text_center().text_color(color(theme.weak)).child(if worktree.main { "◆" } else { "◇" }))
                    .child(parts::cut("name", repos::display_name(&worktree.path)).flex_shrink_0().max_w(pt(220.0)).text_color(color(name_hue)))
                    .child(parts::cut_styled("path", full.to_string(), parts::marked(&full, highlight, theme)).flex_1().pl_2().text_size(pt(12.0)).text_color(color(theme.weak)))
                    .child(parts::cut("state", worktree.state()).flex_shrink_0().max_w(pt(160.0)).text_size(pt(12.0)).text_color(color(theme.weak)))
                    .when(is_current, |el| el.child(picker::mark().text_color(color(theme.palette.badge_current)).child("●")))
                    .when(removable, |el| el.child(remove))
                    .when(!removable, |el| el.child(div().flex_shrink_0().w(pt(18.0))))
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

/// A folder's path with the separator after it, for a name to be typed.
fn in_folder(folder: &Path) -> String {
    let text = folder.to_string_lossy();
    if text.is_empty() || text.ends_with(std::path::MAIN_SEPARATOR) { text.into_owned() } else { format!("{text}{}", std::path::MAIN_SEPARATOR) }
}

impl Render for RepoPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        if let Some(form) = &open.form {
            let title = match form.making {
                Making::Clone => "Clone a repository",
                Making::New => "New repository",
                Making::Worktree => "New worktree",
            };
            let body = self.form(form, open.error.as_ref(), theme, cx);
            let panel = parts::dialog_panel(title, theme)
                .w(pt(picker::WIDTH))
                .key_context("Dialog")
                .debug_selector(|| "repo-form".into())
                .on_action(cx.listener(|this, _: &Confirm, _, cx| this.make(cx)))
                .on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel_form(window, cx)))
                .child(body);
            // A click outside does not drop a clone on its way.
            let running = form.running.is_some();
            let outside = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                if !running {
                    this.close(cx);
                }
            });
            return parts::over_window(panel, outside, window).into_any_element();
        }
        // As high as the whole list needs, whatever the search leaves of it.
        let all = open.list.pinned.len() + open.list.recent.len() + 3 + if open.worktrees.len() > 1 { open.worktrees.len() + 1 } else { 0 };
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
            div().relative().h(height).child(rows).scrollbar("repositories-bar", &handle, theme)
        };
        let pin = shortcuts::cmd("P");
        let footer = match (&open.error, &open.asking) {
            (Some(error), _) => picker::footer(error.clone(), color(theme.palette.deleted)),
            (None, Some(asked)) => picker::footer(format!("Remove the worktree {}? Its folder is deleted; its branch stays.  Del: remove  ·  Esc: keep", asked.display()), color(theme.palette.modified)),
            (None, None) => picker::footer(format!("Enter: open  ·  {pin}: pin  ·  Del: remove from the list  ·  Esc: close"), color(theme.weak)),
        };
        let page = parts::page(&self.scroll, ROW, cx);
        let panel = parts::dialog_panel("Repositories", theme)
            .w(pt(picker::WIDTH))
            .key_context("Dialog Picker Repositories")
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.activate(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                // Esc keeps a worktree that Del asked about, clears the search, then closes.
                if let Some(open) = this.open.as_mut().filter(|open| open.asking.is_some()) {
                    open.asking = None;
                    cx.notify();
                } else if this.search.read(cx).text().is_empty() {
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
                if let Some(path) = this.selected_worktree() {
                    this.remove_worktree(&path, cx);
                } else if let Some((path, false)) = this.selected_repo() {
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
                    .child(parts::button("add", "Add…", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add(cx))).tooltip(parts::tip("Choose a folder with a Git repository")))
                    .child(
                        parts::button("clone", "Clone…", true, theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_form(Making::Clone, window, cx)))
                            .debug_selector(|| "repo-clone".into())
                            .tooltip(parts::tip("Clone a repository from a URL")),
                    )
                    .child(
                        parts::button("new", "New…", true, theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_form(Making::New, window, cx)))
                            .debug_selector(|| "repo-new".into())
                            .tooltip(parts::tip("Make a new, empty repository")),
                    )
                    .child(
                        parts::button("worktree", "Worktree…", open.current.is_some(), theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_form(Making::Worktree, window, cx)))
                            .debug_selector(|| "repo-worktree".into())
                            .tooltip(parts::tip("Check out a branch of this repository in another folder (git worktree)")),
                    ),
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
                Row::Worktree { worktree, .. } => format!("{} · {}", repos::display_name(&worktree.path), worktree.state()),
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
                Row::Worktree { worktree, .. } => worktree.path.display().to_string(),
            };
            rows.into_iter().map(name).collect::<Vec<_>>()
        };
        // A repository's own folder alone is not a list of worktrees.
        let own = worktrees::parse("worktree /code/app\nbranch refs/heads/main\n");
        assert_eq!(rows(&list, &own, "", None), rows(&list, &[], "", None));
        let two = worktrees::parse("worktree /code/app\nbranch refs/heads/main\n\nworktree /code/app-x\nbranch refs/heads/x\n");
        assert_eq!(names(rows(&list, &two, "app-x", None))[..2], ["Worktrees", &*repos::normalize(Path::new("/code/app-x")).display().to_string()]);
        assert_eq!(names(rows(&list, &[], "", None)), ["Pinned", "/code/zeta", "Recent", "/code/one/app", "/code/app", "/code/lib"]);
        // Sections without a match are left out; equal matches stay newest first.
        assert_eq!(names(rows(&list, &[], "lib", None)), ["Recent", "/code/lib"]);
        assert_eq!(names(rows(&list, &[], "/code/app", Some("/code/app".into())))[..3], ["/code/app", "Recent", "/code/app"]);
        assert!(rows(&list, &two, "nothing", None).is_empty());
    }
}
