//! The egui front end: toolbar, commit history with graph, and
//! commit details.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Panel, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Vec2,
};
use gix::ObjectId;

use crate::badge_view;
use crate::badges::{BadgeRules, RowBadges};
use crate::branch_picker::{BranchEvent, BranchPicker};
use crate::branches;
use crate::code_view;
use crate::diff::{self, FileChange, FileDiff, LineKind};
use crate::file_tree::{self, TreeRow};
use crate::fonts::{self, Row};
use crate::git::{self, RepoData};
use crate::instance::{Listener, Request};
use crate::graph::{self, Graph, GraphRow, Y};
use crate::palette::Palette;
use crate::icons;
use crate::search::{self, Query};
use crate::search_view::{self, Found, SearchBar, SearchEvent};
use crate::remote_view::RemoteView;
use crate::repo_picker::{RepoEvent, RepoPicker};
use crate::repos::{self, RepoList};
use crate::autostart;
use crate::commit_ops::{self, CommitOp, ResetMode};
use crate::file_history::{self, Blame};
use crate::config::{self, CloseToTray, Config, Theme};
use crate::nav::{self, ListView, NavKeys, Pane, TreeCursor, TreeMove};
use crate::stash_view::StashView;
use crate::presets::{self, Preset};
use crate::shortcuts::{Action, Keymap, Scope};
use crate::tray::{self, Tray, TrayCommand};
use crate::dock;
use crate::watch::{self, GitDirs, RepoWatcher};
use crate::worktree_view::{Event, WorktreeView};

const LANE_WIDTH: f32 = 14.0;
const MAX_GRAPH_LANES: usize = 24;
const DOT_RADIUS: f32 = 4.0;

struct Loaded {
    repo: Arc<RepoData>,
    /// Graph of the full history.
    graph: Graph,
    /// The first-parent line of HEAD, for "Current branch only"; built on demand.
    head_view: Option<HeadView>,
    /// The commits that changed one file, when its history is shown.
    file_view: Option<FileView>,
    /// The commits that match the search, while there is one.
    search: Option<SearchView>,
    /// Badges for every commit that has refs, decided once per load.
    badges: HashMap<ObjectId, RowBadges>,
    took: Duration,
}

/// What the main area shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// History list, commit details and commit diff.
    History,
    /// Working-copy file lists and commit box beside a full-height diff.
    Changes,
    /// Stash list, the selected stash's files and its diff.
    Stashes,
}

/// The history limited to some commits: the first-parent line of HEAD (a
/// single lane), one file's commits, or those a search found.
struct HeadView {
    /// Indices into `repo.commits`, ascending (history order).
    rows: Vec<usize>,
    graph: Graph,
}

/// The commits a search found in the history shown without it.
struct SearchView {
    view: HeadView,
    /// What was looked for, to highlight it.
    query: Query,
}

/// One file's history: its commits as a view, and its path in each.
struct FileView {
    view: HeadView,
    paths: HashMap<ObjectId, String>,
}

impl FileView {
    /// From `git log --follow` entries, keeping the commits in the loaded history.
    fn build(repo: &RepoData, entries: Vec<(ObjectId, String)>) -> Self {
        let mut rows: Vec<usize> = entries.iter().filter_map(|(id, _)| repo.index_of.get(id).copied()).collect();
        rows.sort_unstable();
        rows.dedup();
        let graph = graph::layout_subset(&repo.commits, &rows);
        FileView { view: HeadView { rows, graph }, paths: entries.into_iter().collect() }
    }
}

/// "Show file history" asked for this file, followed back from this commit.
#[derive(Clone, PartialEq, Eq)]
struct FileHistory {
    path: String,
    from: ObjectId,
}

impl HeadView {
    fn build(repo: &RepoData) -> Option<Self> {
        let head = repo.head_id?;
        let rows = graph::first_parent_line(&repo.commits, &repo.index_of, head);
        let graph = graph::layout_subset(&repo.commits, &rows);
        Some(Self { rows, graph })
    }

    /// Row in this view of a commit, by its index in `repo.commits`.
    fn row_of(&self, index: usize) -> Option<usize> {
        self.rows.binary_search(&index).ok()
    }
}

impl Loaded {
    /// The graph, HEAD view and badges for freshly read history.
    fn build(repo: RepoData, head_only: bool, start: Instant) -> Self {
        let graph = graph::layout(&repo.commits);
        let head_view = if head_only { HeadView::build(&repo) } else { None };
        let badges = BadgeRules::new(&repo).all(&repo.labels);
        Loaded { repo: Arc::new(repo), graph, head_view, file_view: None, search: None, badges, took: start.elapsed() }
    }

    /// Rows the history shows: the matches of a search, else `base_view`.
    fn view(&self, head_only: bool) -> (Option<&HeadView>, &Graph, usize) {
        match &self.search {
            Some(search) => (Some(&search.view), &search.view.graph, search.view.rows.len()),
            None => self.base_view(head_only),
        }
    }

    /// Rows to search in: one file's commits when its history is open,
    /// the HEAD view when requested and ready, else everything.
    fn base_view(&self, head_only: bool) -> (Option<&HeadView>, &Graph, usize) {
        if let Some(file) = &self.file_view {
            return (Some(&file.view), &file.view.graph, file.view.rows.len());
        }
        match (&self.head_view, head_only) {
            (Some(v), true) => (Some(v), &v.graph, v.rows.len()),
            _ => (None, &self.graph, self.repo.commits.len()),
        }
    }

    /// Row of a commit in the shown history.
    fn row_of(&self, head_only: bool, id: ObjectId) -> Option<usize> {
        let index = *self.repo.index_of.get(&id)?;
        match self.view(head_only).0 {
            Some(v) => v.row_of(index),
            None => Some(index),
        }
    }
}

/// A choice in a commit file's right-click menu.
enum FileMenu {
    History,
    Blame,
}

/// A choice in the history's right-click menu.
enum MenuPick {
    CopyHash,
    CopyMessage,
    NewBranch,
    NewTag,
    Op(CommitOp),
}

/// A dialog opened from the history's right-click menu.
struct CommitDialog {
    id: ObjectId,
    short: String,
    summary: String,
    is_merge: bool,
    kind: DialogKind,
}

enum DialogKind {
    /// A name for a new branch (`tag` false) or tag.
    Name { tag: bool, name: String, checkout: bool, focused: bool },
    /// Yes or no before a checkout or reset.
    Confirm { op: CommitOp, text: String },
}

enum State {
    Empty,
    Loading { path: PathBuf, rx: Receiver<anyhow::Result<Loaded>> },
    Ready(Box<Loaded>),
    Failed(String),
}

/// Work running on a background thread, tagged with what it was started for.
pub(crate) struct Job<K, T> {
    pub(crate) key: K,
    pub(crate) state: JobState<T>,
}

pub(crate) enum JobState<T> {
    Running(Receiver<anyhow::Result<T>>),
    Done(T),
    Failed(String),
}

impl<K, T: Send + 'static> Job<K, T> {
    pub(crate) fn spawn(key: K, work: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            // The receiver is gone if the user moved on meanwhile.
            let _ = tx.send(work());
        });
        Self { key, state: JobState::Running(rx) }
    }

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        if let JobState::Running(rx) = &self.state {
            match rx.try_recv() {
                Ok(Ok(value)) => self.state = JobState::Done(value),
                Ok(Err(err)) => self.state = JobState::Failed(format!("{err:#}")),
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(30)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    crate::errlog::error("background work", "stopped unexpectedly");
                    self.state = JobState::Failed("background work stopped unexpectedly".into());
                }
            }
        }
    }

    pub(crate) fn done(&self) -> Option<&T> {
        match &self.state {
            JobState::Done(value) => Some(value),
            _ => None,
        }
    }
}

pub struct DoGitApp {
    /// The repository shown (or being loaded); used by Reload.
    current_path: Option<PathBuf>,
    state: State,
    selected: Option<ObjectId>,
    /// Row to bring into view on the next frame.
    scroll_to_row: Option<usize>,
    /// Changed files of the selected commit.
    changes: Option<Job<ObjectId, Vec<FileChange>>>,
    /// Index into the changed files.
    selected_file: Option<usize>,
    /// Diff of the selected file, keyed by (commit, file index).
    file_diff: Option<Job<(ObjectId, usize), FileDiff>>,
    /// Status, staging and committing of local changes.
    worktree: WorktreeView,
    /// History or the working copy.
    mode: Mode,
    /// Window focus in the last frame, to refresh the status when it comes back.
    was_focused: bool,
    /// Fetch, pull and push.
    remote: RemoteView,
    /// Commit to select once a reload finishes, instead of HEAD.
    reselect_after_load: Option<ObjectId>,
    /// An incremental reload running while the current history stays on screen.
    reloading: Option<Receiver<anyhow::Result<Loaded>>>,
    /// "Current branch only": show just the first-parent line of HEAD.
    head_only: bool,
    /// Building the HEAD-only view for the loaded history, keyed by the HEAD commit.
    head_view_job: Option<Job<Option<ObjectId>, Option<HeadView>>>,
    /// Commit the details panel last showed; its folders and Show more reset on change.
    details_for: Option<ObjectId>,
    /// Closed folders in the commit's file tree.
    details_collapsed: HashSet<String>,
    /// Whole message body instead of its first lines.
    show_full_message: bool,
    /// Full message and author email of `details_for`, read when it is selected.
    details_text: Option<git::CommitText>,
    /// The branch window (Ctrl+B).
    branch_picker: BranchPicker,
    /// The repository window (Ctrl+O) and the pinned/recent list.
    repo_picker: RepoPicker,
    /// The config file: theme, zoom and keyboard shortcuts.
    config: Config,
    /// Keys of every action, from the config.
    keymap: Keymap,
    /// Problems in the config file, shown in the shortcuts window.
    config_problems: Vec<String>,
    /// Fonts from the config being looked up (step 24).
    font_loading: Option<fonts::Loading>,
    /// The fonts in use, what they were found for, and the code size they have.
    fonts_found: fonts::Found,
    font_request: fonts::Request,
    code_size: f32,
    /// The list that gets the arrow keys.
    focus: Pane,
    /// Show the focus outline: after a list key, until the next click.
    show_focus: bool,
    /// Keyboard cursor in the commit's file tree, when it is on a folder.
    details_cursor: Option<TreeCursor>,
    /// List keys for the commit's file tree, applied when it is drawn.
    details_nav: NavKeys,
    /// List keys and actions for the working-copy lists, applied when they are drawn.
    worktree_keys: WorktreeKeys,
    /// Scroll positions of the history and the commit's file tree.
    history_view: ListView,
    details_view: ListView,
    /// How many rows the history had when it was last drawn.
    history_rows: usize,
    /// The keyboard shortcuts window (F1).
    show_shortcuts: bool,
    /// List keys taken from the input in `raw_input_hook`, applied one per frame.
    pending_nav: std::collections::VecDeque<NavKeys>,
    /// The tray icon (Windows, macOS); `None` where there is none.
    tray: Option<Tray>,
    /// The window is hidden in the tray.
    hidden: bool,
    /// Frames left in which to hide the window again after a hidden start.
    start_hidden_frames: u8,
    /// Quit asked for (tray, Quit key): let the next close through.
    quitting: bool,
    /// Ask whether closing should keep DoGit in the tray (first close).
    ask_close: bool,
    /// Later launches of DoGit, handed over to this one. The listener is
    /// dropped on exit, which removes its `instance.txt`.
    instance: Option<Listener>,
    requests: Option<std::sync::mpsc::Receiver<Request>>,
    /// The file whose history the History list shows.
    file_history: Option<FileHistory>,
    file_history_job: Option<Job<FileHistory, Vec<(ObjectId, String)>>>,
    /// The search bar above the history (Ctrl+F).
    search: SearchBar,
    /// Looking for the matches of a query.
    search_job: Option<Job<Query, Vec<usize>>>,
    /// The query and `base_version` last searched.
    searched: Option<(Query, u64)>,
    /// Counts changes of the rows to search in, to search them again.
    base_version: u64,
    /// The diff panel shows the blame of the file instead of its diff.
    blame: bool,
    /// Blame of (commit, path).
    blame_job: Option<Job<(ObjectId, String), Blame>>,
    /// The Stashes mode.
    stash: StashView,
    /// List keys for the stash list, taken in `shortcuts`.
    stash_nav: NavKeys,
    /// The history's right-click menu: a dialog waiting for a name or a yes.
    commit_dialog: Option<CommitDialog>,
    /// A commit operation running (with the commit's short id).
    commit_job: Option<Job<(CommitOp, String), ()>>,
    /// The last commit operation's result, shown in the toolbar.
    commit_result: Option<Result<String, String>>,
    /// Watches the open repository's `.git` for changes made elsewhere.
    watch: Option<RepoWatcher>,
    /// Start at sign-in: `None` until the check started in `new` is done.
    sign_in: Option<bool>,
    sign_in_check: Option<std::thread::JoinHandle<bool>>,
}

impl DoGitApp {
    /// Opens `initial_path`, else the last repository used, else shows the repository window.
    pub fn new(ctx: &egui::Context, config: Config, fonts: fonts::Loading, initial_path: Option<PathBuf>, instance: Option<Listener>, hidden: bool) -> Self {
        dock::watch_reopen(ctx);
        let tray_wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let wake = ctx.clone();
        let requests = instance.as_ref().and_then(|l| l.serve(move || wake.request_repaint()));
        let (keymap, key_problems) = Keymap::new(&config.keys, cfg!(target_os = "macos"));
        let config_problems = config.problems.iter().cloned().chain(key_problems).collect();
        apply_config(ctx, &config);
        // The built-in fonts and the icons until the config's fonts are found.
        ctx.set_fonts(fonts::definitions(&fonts::Found::default(), config.code_size));
        let font_request = fonts.request.clone();
        let code_size = config.code_size;
        let list = RepoList::load();
        let initial_path = initial_path.or_else(|| list.startup());
        let mut app = Self {
            current_path: None,
            state: State::Empty,
            selected: None,
            scroll_to_row: None,
            changes: None,
            selected_file: None,
            file_diff: None,
            worktree: WorktreeView::default(),
            mode: Mode::History,
            was_focused: true,
            remote: RemoteView::default(),
            reselect_after_load: None,
            reloading: None,
            head_only: false,
            head_view_job: None,
            details_for: None,
            details_collapsed: HashSet::new(),
            show_full_message: false,
            details_text: None,
            branch_picker: BranchPicker::default(),
            repo_picker: RepoPicker::new(list),
            config,
            keymap,
            config_problems,
            font_loading: Some(fonts),
            fonts_found: fonts::Found::default(),
            font_request,
            code_size,
            focus: Pane::History,
            show_focus: false,
            details_cursor: None,
            details_nav: NavKeys::default(),
            worktree_keys: WorktreeKeys::default(),
            history_view: ListView::default(),
            history_rows: 0,
            details_view: ListView::default(),
            show_shortcuts: false,
            pending_nav: Default::default(),
            tray: Tray::new(tray_wake, decode_png),
            hidden: false,
            start_hidden_frames: 0,
            quitting: false,
            ask_close: false,
            instance,
            requests,
            file_history: None,
            file_history_job: None,
            search: SearchBar::default(),
            search_job: None,
            searched: None,
            base_version: 0,
            blame: false,
            blame_job: None,
            stash: StashView::default(),
            stash_nav: NavKeys::default(),
            commit_dialog: None,
            commit_job: None,
            commit_result: None,
            watch: None,
            sign_in: None,
            // Off the main thread: on Windows it runs reg.exe.
            sign_in_check: autostart::supported().then(|| std::thread::spawn(autostart::refresh)),
        };
        match initial_path {
            Some(path) => app.open(path),
            None => app.repo_picker.open(None),
        }
        // Fonts named in the config: wait a little for them (the lookup started
        // with the window), so the first frame mostly has them already.
        app.poll_fonts(ctx, Duration::from_millis(500));
        // Started at sign-in: stay in the tray; with no tray, show the window after all.
        if hidden {
            app.hidden = true;
            app.start_hidden_frames = 2;
            if app.tray.is_none() {
                app.show_window(ctx);
            }
        }
        app
    }

    /// Read everything again (F5): the way out if anything ever looks stale.
    fn reload(&mut self) {
        if let Some(path) = self.current_path.clone() {
            self.open(path);
        }
    }

    /// Bring the history up to date after a commit, fetch, pull, push or checkout:
    /// only new commits are read, and the current history stays on screen meanwhile.
    /// Keeps the selected commit when `keep_selection` and it still exists, else selects HEAD.
    fn refresh_history(&mut self, keep_selection: bool) {
        let State::Ready(loaded) = &self.state else {
            self.reload();
            return;
        };
        let prev = Arc::clone(&loaded.repo);
        let head_only = self.head_only;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let start = Instant::now();
            let _ = tx.send(git::reload(&prev).map(|repo| Loaded::build(repo, head_only, start)));
        });
        self.reloading = Some(rx);
        self.reselect_after_load = if keep_selection { self.selected } else { None };
    }

    fn can_switch(&self) -> bool {
        // Don't switch or reload repositories while git is talking to a remote.
        !self.remote.is_running()
    }

    /// Load a repository on a background thread so the window stays responsive.
    fn open(&mut self, path: PathBuf) {
        let (tx, rx) = channel();
        let thread_path = path.clone();
        let head_only = self.head_only;
        std::thread::spawn(move || {
            let start = Instant::now();
            let result = git::load(&thread_path).map(|repo| Loaded::build(repo, head_only, start));
            // The receiver is gone if another repository was opened meanwhile.
            let _ = tx.send(result);
        });
        self.current_path = Some(repos::normalize(&path));
        self.head_view_job = None;
        self.watch = None;
        self.commit_dialog = None;
        self.commit_result = None;
        self.stash.clear();
        self.file_history = None;
        self.file_history_job = None;
        self.search = SearchBar::default();
        self.blame_job = None;
        if self.mode == Mode::Stashes {
            self.mode = Mode::History;
        }
        self.state = State::Loading { path, rx };
        self.reloading = None;
        self.selected = None;
        self.reselect_after_load = None;
        self.scroll_to_row = None;
        self.changes = None;
        self.selected_file = None;
        self.file_diff = None;
    }

    /// Start or finish loading the changed files and the file diff so they
    /// always match the current selection.
    fn sync_changes(&mut self, ctx: &egui::Context) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let Some(commit) = self.selected else {
            self.changes = None;
            self.file_diff = None;
            return;
        };

        if self.changes.as_ref().is_none_or(|job| job.key != commit) {
            let handle = loaded.repo.handle.clone();
            self.changes = Some(Job::spawn(commit, move || {
                diff::commit_changes(&handle.to_thread_local(), commit)
            }));
            self.selected_file = None;
            self.details_cursor = None;
            self.file_diff = None;
        }
        let changes = self.changes.as_mut().expect("set above");
        changes.poll(ctx);
        let Some(files) = changes.done() else {
            return;
        };

        if self.selected_file.is_none() && !files.is_empty() {
            // In a file's history, open that file (under its name in this commit).
            let followed = loaded.file_view.as_ref().and_then(|f| f.paths.get(&commit));
            let at = followed.and_then(|p| files.iter().position(|f| &f.path == p || f.old_path.as_ref() == Some(p)));
            self.selected_file = Some(at.unwrap_or(0));
        }
        let Some(file_index) = self.selected_file else {
            return;
        };
        if self.blame
            && let Some(file) = files.get(file_index).filter(|f| f.new_id.is_some() && !f.is_submodule)
        {
            let key = (commit, file.path.clone());
            if self.blame_job.as_ref().is_none_or(|job| job.key != key) {
                let repo = self.worktree.repo_path().map_or_else(|| loaded.repo.path.clone(), Path::to_path_buf);
                let path = file.path.clone();
                self.blame_job = Some(Job::spawn(key, move || file_history::blame(&repo, commit, &path)));
            }
            if let Some(job) = self.blame_job.as_mut() {
                job.poll(ctx);
            }
        }
        let key = (commit, file_index);
        if self.file_diff.as_ref().is_none_or(|job| job.key != key) {
            let handle = loaded.repo.handle.clone();
            let file = files[file_index].clone();
            self.file_diff = Some(Job::spawn(key, move || diff::file_diff(&handle.to_thread_local(), &file)));
        }
        if let Some(job) = self.file_diff.as_mut() {
            job.poll(ctx);
        }
    }

    /// Show a loaded or reloaded history.
    fn finish_load(&mut self, ctx: &egui::Context, loaded: Loaded) {
        let dirs = GitDirs::of(&loaded.repo.handle.to_thread_local());
        if self.watch.as_ref().is_none_or(|w| *w.dirs() != dirs) {
            let wake = ctx.clone();
            self.watch = RepoWatcher::new(dirs, move |after| wake.request_repaint_after(after));
        }
        // Keep the working-copy view (and its messages) when reloading the same repository.
        let workdir = loaded.repo.handle.to_thread_local().workdir().map(Path::to_path_buf);
        if workdir.is_some() && self.worktree.repo_path() == workdir.as_deref() {
            self.worktree.refresh();
        } else {
            self.worktree.open(workdir);
        }
        self.stash.refresh(&loaded.repo.handle.to_thread_local());
        let root = repos::normalize(&loaded.repo.path);
        self.repo_picker.list.record_open(&root);
        self.current_path = Some(root);
        // After a fetch, keep the commit the user was looking at if it still exists.
        let keep = self.reselect_after_load.take().filter(|id| loaded.repo.index_of.contains_key(id));
        self.selected = keep.or(loaded.repo.head_id);
        self.scroll_to_row = Some(keep.and_then(|id| loaded.row_of(self.head_only, id)).unwrap_or(0));
        // The HEAD view job belongs to the old history.
        self.head_view_job = None;
        self.base_version += 1;
        self.state = State::Ready(Box::new(loaded));
        // A shown file history is read again for the new history.
        if let Some(request) = self.file_history.take() {
            self.show_file_history(request.path, request.from);
        }
    }

    /// Show only the commits that changed `path` (following renames), from `from` back.
    fn show_file_history(&mut self, path: String, from: ObjectId) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let from = if loaded.repo.index_of.contains_key(&from) { from } else { loaded.repo.head_id.unwrap_or(from) };
        let repo = self.worktree.repo_path().map_or_else(|| loaded.repo.path.clone(), Path::to_path_buf);
        let request = FileHistory { path, from };
        let job = request.clone();
        self.file_history_job = Some(Job::spawn(request.clone(), move || file_history::log(&repo, job.from, &job.path)));
        self.file_history = Some(request);
        self.mode = Mode::History;
    }

    /// Back to the whole history, keeping the selected commit.
    fn close_file_history(&mut self) {
        self.file_history = None;
        self.file_history_job = None;
        self.base_version += 1;
        if let State::Ready(loaded) = &mut self.state {
            loaded.file_view = None;
        }
        self.scroll_to_selected();
    }

    fn poll_file_history(&mut self, ctx: &egui::Context) {
        let Some(job) = self.file_history_job.as_mut() else {
            return;
        };
        job.poll(ctx);
        if matches!(job.state, JobState::Running(_)) {
            return;
        }
        let job = self.file_history_job.take().expect("checked above");
        let State::Ready(loaded) = &mut self.state else {
            return;
        };
        match job.state {
            JobState::Done(entries) => {
                let view = FileView::build(&loaded.repo, entries);
                let first = view.view.rows.first().map(|&i| loaded.repo.commits[i].id);
                let index = self.selected.and_then(|id| loaded.repo.index_of.get(&id).copied());
                let keep = self.selected.filter(|_| index.is_some_and(|i| view.view.row_of(i).is_some()));
                loaded.file_view = Some(view);
                loaded.search = None;
                self.base_version += 1;
                self.selected = keep.or(first);
                // The diff should open on this file in the selected commit.
                self.selected_file = None;
                self.changes = None;
                self.scroll_to_selected();
            }
            JobState::Failed(err) => {
                self.commit_result = Some(Err(err));
                self.file_history = None;
            }
            JobState::Running(_) => {}
        }
    }

    /// The bar above the history while it shows one file's commits.
    fn file_history_bar(&mut self, ui: &mut egui::Ui) {
        let Some(request) = &self.file_history else {
            return;
        };
        let count = match &self.state {
            State::Ready(loaded) => loaded.file_view.as_ref().map(|f| f.view.rows.len()),
            _ => None,
        };
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label("History of");
            ui.strong(&request.path).on_hover_text("Following renames, from the commit it was opened on back");
            match count {
                Some(n) => {
                    ui.weak(if n == 1 { "· 1 commit".to_string() } else { format!("· {n} commits") });
                }
                None => {
                    ui.spinner();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button(format!("{} All commits", icons::CLOSE)).on_hover_text("Show the whole history again (Esc)").clicked();
            });
        });
        if !self.window_open() && !self.search.is_open() && !ui.ctx().text_edit_focused() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        ui.separator();
        if close {
            self.close_file_history();
        }
    }

    /// A window with its own keys is open over the main area.
    fn window_open(&self) -> bool {
        self.repo_picker.is_open() || self.branch_picker.is_open() || self.show_shortcuts || self.commit_dialog.is_some() || self.stash.dialog_open()
    }

    /// The search bar above the history, and what its keys do.
    fn search_bar(&mut self, ui: &mut egui::Ui) {
        let found = match &self.state {
            State::Ready(_) if self.search_job.is_some() => Found::Searching,
            State::Ready(loaded) => match &loaded.search {
                Some(search) => Found::Matches {
                    at: self.selected.and_then(|id| loaded.row_of(self.head_only, id)),
                    count: search.view.rows.len(),
                },
                None => Found::Nothing,
            },
            _ => return,
        };
        let blocked = self.window_open();
        match self.search.show(ui, &found, blocked) {
            Some(SearchEvent::Step { back }) => {
                if let State::Ready(loaded) = &self.state {
                    let at = self.selected.and_then(|id| loaded.row_of(self.head_only, id));
                    if let Some(row) = search::step(at, loaded.view(self.head_only).2, back) {
                        self.select_row(ui.ctx(), row);
                    }
                }
            }
            Some(SearchEvent::Move(nav)) => self.history_keys(ui.ctx(), &nav),
            None => {}
        }
    }

    /// Keep the matches shown in step with the search bar and the history:
    /// search again when either changed, at once or on a background thread.
    fn sync_search(&mut self, ctx: &egui::Context) {
        let State::Ready(loaded) = &mut self.state else {
            return;
        };
        let Some(query) = self.search.query() else {
            self.search_job = None;
            self.searched = None;
            if loaded.search.take().is_some() {
                self.scroll_to_selected();
            }
            return;
        };
        let wanted = (query, self.base_version);
        if self.searched.as_ref() != Some(&wanted) {
            let query = wanted.0.clone();
            let (base, _, count) = loaded.base_view(self.head_only);
            let rows = base.map(|v| v.rows.clone());
            self.search_job = Some(if count <= search::INLINE_ROWS {
                let found = query.run(&loaded.repo, rows.as_deref());
                Job { key: query, state: JobState::Done(found) }
            } else {
                let repo = Arc::clone(&loaded.repo);
                Job::spawn(query.clone(), move || Ok(query.run(&repo, rows.as_deref())))
            });
            self.searched = Some(wanted);
        }
        let Some(job) = self.search_job.as_mut() else {
            return;
        };
        job.poll(ctx);
        if matches!(job.state, JobState::Running(_)) {
            return;
        }
        let job = self.search_job.take().expect("checked above");
        let JobState::Done(rows) = job.state else {
            return;
        };
        let first = rows.first().map(|&i| loaded.repo.commits[i].id);
        loaded.search = Some(SearchView { view: HeadView { graph: Graph::dots(rows.len()), rows }, query: job.key });
        // Keep the selected commit if it matches, else take the first that does.
        let row = self.selected.and_then(|id| loaded.row_of(self.head_only, id));
        if row.is_none() && first.is_some() {
            self.selected = first;
        }
        self.scroll_to_row = Some(row.unwrap_or(0));
        // The toolbar and the details were drawn before this.
        ctx.request_repaint();
    }

    fn poll_reloading(&mut self, ctx: &egui::Context) {
        // Says which repository could not be read, for the error log.
        let path = self.current_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let load_failed = |message: String| {
            crate::errlog::error(&format!("loading {path}"), &message);
            State::Failed(message)
        };
        let Some(rx) = &self.reloading else {
            return;
        };
        match rx.try_recv() {
            Ok(result) => {
                self.reloading = None;
                match result {
                    Ok(loaded) => self.finish_load(ctx, loaded),
                    Err(err) => self.state = load_failed(format!("{err:#}")),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.reloading = None;
                self.state = load_failed("reloading stopped unexpectedly".into());
            }
        }
    }

    fn poll_loading(&mut self, ctx: &egui::Context) {
        let path = self.current_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let load_failed = |message: String| {
            crate::errlog::error(&format!("loading {path}"), &message);
            State::Failed(message)
        };
        if let State::Loading { rx, .. } = &self.state {
            match rx.try_recv() {
                Ok(Ok(loaded)) => self.finish_load(ctx, loaded),
                Ok(Err(err)) => self.state = load_failed(format!("{err:#}")),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.state = load_failed("loading stopped unexpectedly".into());
                }
            }
        }
    }

    fn select(&mut self, id: ObjectId) {
        self.selected = Some(id);
        self.mode = Mode::History;
        if let State::Ready(loaded) = &mut self.state {
            // A commit the search leaves out: back to the whole history to show it.
            if loaded.search.is_some() && loaded.row_of(self.head_only, id).is_none() {
                self.search.close();
                loaded.search = None;
            }
            self.scroll_to_row = loaded.row_of(self.head_only, id);
        }
    }

    /// The top bar; it starts at `left` from the window's edge when that is
    /// past the panel's margin (macOS window buttons).
    fn toolbar(&mut self, ui: &mut egui::Ui, left: f32) {
        ui.horizontal(|ui| {
            ui.add_space((left - ui.cursor().left()).max(0.0));
            let idle = self.can_switch();

            // Repository button: folder name, full path on hover.
            let (repo_text, repo_tip) = match &self.current_path {
                Some(path) => (
                    format!("{} {}", icons::FOLDER, repos::display_name(path)),
                    format!("{}\n{}", path.display(), self.keymap.tip("Switch repository", Action::OpenRepo)),
                ),
                None => (format!("{} Open a repository", icons::FOLDER), self.keymap.tip("Open a repository", Action::OpenRepo)),
            };
            if crate::picker::dropdown_button(ui, idle, &repo_text).on_hover_text(repo_tip).clicked() {
                self.open_repo_picker();
            }

            if let State::Ready(loaded) = &self.state {
                let branch = match (&loaded.repo.head_branch, loaded.repo.head_id) {
                    (Some(name), _) => name.clone(),
                    (None, Some(id)) => format!("detached at {}", id.to_hex_with_len(8)),
                    (None, None) => "no commits yet".to_string(),
                };
                if crate::picker::dropdown_button(ui, idle, &format!("{} {branch}", icons::BRANCH)).on_hover_text(self.keymap.tip("Switch branch", Action::SwitchBranch)).clicked() {
                    self.open_branch_picker();
                }
            }

            let can_reload = self.can_reload();
            if ui.add_enabled(can_reload, egui::Button::new(icons::RELOAD)).on_hover_text(self.keymap.tip("Reload", Action::Reload)).clicked() {
                self.reload();
            }

            if matches!(self.state, State::Ready(_)) && self.worktree.repo_path().is_some() {
                ui.separator();
                self.mode_switch(ui);
            }

            if matches!(self.state, State::Ready(_))
                && let Some(path) = self.worktree.repo_path().map(Path::to_path_buf)
            {
                ui.separator();
                self.remote.controls(ui, &path, self.worktree.status(), &self.keymap);
            }

            ui.separator();
            if let Some(job) = &self.commit_job {
                ui.spinner();
                ui.label(job.key.0.running(&job.key.1));
                ui.separator();
            } else if let Some(result) = &self.commit_result {
                let shown = match result {
                    Ok(done) => ui.label(format!("{} {done}", icons::CHECK)),
                    Err(err) => ui.colored_label(ui.visuals().error_fg_color, err.lines().next().unwrap_or_default()).on_hover_text(err),
                };
                if shown.interact(Sense::click()).on_hover_text("Click to dismiss").clicked() {
                    self.commit_result = None;
                }
                ui.separator();
            }
            match &self.state {
                State::Empty => {
                    ui.weak("No repository open.");
                }
                State::Loading { path, .. } => {
                    ui.spinner();
                    ui.label(format!("Loading {}", path.display()));
                }
                State::Ready(loaded) => {
                    let (_, _, shown) = loaded.view(self.head_only);
                    let total = loaded.repo.commits.len();
                    let count = if shown == total { format!("{total} commits") } else { format!("{shown} of {total} commits") };
                    if self.reloading.is_some() {
                        ui.spinner();
                        ui.weak(format!("{count} · updating…"));
                    } else {
                        ui.weak(format!("{count} · loaded in {} ms", loaded.took.as_millis()));
                    }
                }
                State::Failed(err) => {
                    ui.colored_label(ui.visuals().error_fg_color, err);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.settings_menu(ui);
                if self.can_limit() {
                    self.head_only_toggle(ui);
                }
                if self.mode == Mode::History && matches!(self.state, State::Ready(_)) {
                    let button = egui::Button::selectable(self.search.is_open(), icons::SEARCH);
                    if ui.add(button).on_hover_text(self.keymap.tip("Search the history", Action::Search)).clicked() {
                        if self.search.is_open() { self.search.close() } else { self.search.open() }
                    }
                }
            });
        });
    }

    fn open_repo_picker(&mut self) {
        if self.can_switch() {
            let current = self.current_path.clone();
            self.repo_picker.open(current.as_deref());
        }
    }

    fn open_branch_picker(&mut self) {
        if let State::Ready(loaded) = &self.state
            && self.can_switch()
        {
            self.branch_picker.open(&loaded.repo);
        }
    }

    fn can_reload(&self) -> bool {
        self.can_switch() && self.current_path.is_some() && !matches!(self.state, State::Loading { .. }) && self.reloading.is_none()
    }

    fn stashes_mode(&self) -> bool {
        self.mode == Mode::Stashes && matches!(self.state, State::Ready(_)) && self.worktree.repo_path().is_some()
    }

    fn changes_mode(&self) -> bool {
        self.mode == Mode::Changes && matches!(self.state, State::Ready(_)) && self.worktree.repo_path().is_some()
    }

    /// Keyboard: configurable actions (`shortcuts.rs`) and the fixed list keys
    /// (`nav.rs`), when no window is open. Plain keys are left to a text box
    /// that has the cursor.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        self.worktree_keys = WorktreeKeys::default();
        if self.window_open() {
            self.pending_nav.clear();
            return;
        }
        let nav = self.pending_nav.pop_front().unwrap_or_default();
        if !self.pending_nav.is_empty() {
            ctx.request_repaint();
        }
        let typing = ctx.text_edit_focused();
        let changes_mode = self.changes_mode();
        if !Pane::cycle(changes_mode).contains(&self.focus) {
            self.focus = Pane::cycle(changes_mode)[0];
        }
        let focus = self.focus;
        let listening = |action: Action| match action.scope() {
            Scope::Everywhere => true,
            Scope::UnstagedList => changes_mode && focus == Pane::Unstaged,
            Scope::StagedList => changes_mode && focus == Pane::Staged,
        };
        let keymap = &self.keymap;
        let pressed: Vec<Action> =
            ctx.input_mut(|i| Action::ALL.into_iter().filter(|&a| listening(a) && keymap.take(&mut i.events, a, typing)).collect());

        for action in pressed {
            match action {
                Action::OpenRepo => self.open_repo_picker(),
                Action::SwitchBranch => self.open_branch_picker(),
                Action::History => self.set_mode(Mode::History),
                Action::Changes if self.worktree.repo_path().is_some() && matches!(self.state, State::Ready(_)) => self.set_mode(Mode::Changes),
                Action::Stashes if self.worktree.repo_path().is_some() && matches!(self.state, State::Ready(_)) => self.set_mode(Mode::Stashes),
                Action::Search if matches!(self.state, State::Ready(_)) => {
                    self.set_mode(Mode::History);
                    self.search.open();
                }
                Action::CurrentBranch if self.can_limit() => self.set_head_only(!self.head_only),
                Action::Reload if self.can_reload() => self.reload(),
                Action::Fetch | Action::Pull | Action::Push if matches!(self.state, State::Ready(_)) => {
                    if let Some(path) = self.worktree.repo_path().map(Path::to_path_buf) {
                        self.remote.shortcut(&path, self.worktree.status(), action);
                    }
                }
                Action::Stage | Action::Unstage | Action::StageAll | Action::UnstageAll | Action::Commit if changes_mode => {
                    self.worktree_keys.actions.push(action);
                }
                Action::ZoomIn | Action::ZoomOut | Action::ZoomReset => self.zoom(ctx, action),
                Action::Shortcuts => self.show_shortcuts = true,
                Action::Quit => self.quit(ctx),
                _ => {}
            }
        }

        if nav.is_empty() {
            return;
        }
        self.show_focus = true;
        if self.stashes_mode() {
            self.stash_nav = nav;
            return;
        }
        let changes_mode = self.changes_mode();
        if nav.tab != 0 {
            self.focus = self.focus.next(changes_mode, nav.tab < 0);
        }
        if !Pane::cycle(changes_mode).contains(&self.focus) {
            self.focus = Pane::cycle(changes_mode)[0];
        }
        match self.focus {
            Pane::History => self.history_keys(ctx, &nav),
            Pane::CommitFiles => self.details_nav = nav,
            Pane::Unstaged | Pane::Staged => self.worktree_keys.nav = nav,
        }
    }

    /// Up/Down/Page/Home/End in the history select the commit there.
    fn history_keys(&mut self, ctx: &egui::Context, nav: &NavKeys) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let row_height = fonts::row_height(ctx, Row::History);
        let count = loaded.view(self.head_only).2;
        let at = self.selected.and_then(|id| loaded.row_of(self.head_only, id));
        if let Some(row) = nav::list_target(at, count, nav, self.history_view.page(row_height))
            && Some(row) != at
        {
            self.select_row(ctx, row);
        }
    }

    /// Select the commit in a row of the shown history and bring it into view.
    fn select_row(&mut self, ctx: &egui::Context, row: usize) {
        if let State::Ready(loaded) = &self.state {
            let view = loaded.view(self.head_only).0;
            self.selected = Some(loaded.repo.commits[view.map_or(row, |v| v.rows[row])].id);
            self.history_view.reveal(row, fonts::row_height(ctx, Row::History));
        }
    }

    /// Show the branch, repository and shortcuts windows and act on what they return.
    fn pickers(&mut self, ctx: &egui::Context) {
        self.shortcuts_window(ctx);
        self.close_to_tray_window(ctx);
        self.commit_dialog_window(ctx);
        let can_write = self.can_write();
        self.stash.dialogs(ctx, can_write);
        match self.branch_picker.show(ctx, self.keymap.label(Action::SwitchBranch)) {
            Some(BranchEvent::CheckedOut) => self.refresh_history(false),
            Some(BranchEvent::Show(id)) => self.select(id),
            None => {}
        }
        let current = self.current_path.clone();
        if let Some(RepoEvent::Open(path)) = self.repo_picker.show(ctx, current.as_deref(), self.keymap.label(Action::OpenRepo)) {
            self.open(path);
        }
    }

    /// The main area when no repository is loaded.
    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            ui.heading("No repository open");
            ui.add_space(8.0);
            if ui.button(self.keymap.tip("Open a repository", Action::OpenRepo)).clicked() {
                self.open_repo_picker();
            }
        });
    }

    fn history(&mut self, ui: &mut egui::Ui) {
        self.file_history_bar(ui);
        self.search_bar(ui);
        self.sync_search(ui.ctx());
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let repo = &loaded.repo;
        let (head_view, graph, row_count) = loaded.view(self.head_only);
        let graph_lanes = graph.max_width().clamp(1, MAX_GRAPH_LANES);
        let graph_width = graph_lanes as f32 * LANE_WIDTH + LANE_WIDTH / 2.0;
        let row_height = fonts::row_height(ui.ctx(), Row::History);

        let mut scroll = ScrollArea::vertical().auto_shrink(false);
        if self.scroll_to_row.is_some() && self.history_rows != row_count {
            // egui checks an offset against the length of the last pass, and would
            // spring back from a row past the end of a shorter list. Draw the new
            // length first, unseen, and scroll in the next pass.
            ui.ctx().request_discard("the history has another length");
            ui.ctx().request_repaint();
        } else if let Some(row) = self.scroll_to_row.take() {
            // Keep the row a few lines below the top edge so its context is visible.
            let offset = (row.saturating_sub(3)) as f32 * row_height;
            scroll = scroll.vertical_scroll_offset(offset);
        } else if let Some(offset) = self.history_view.pending.take() {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        self.history_rows = row_count;

        ui.spacing_mut().item_spacing.y = 0.0;
        let mut open_folded = None;
        let mut clicked = None;
        let font = FontId::proportional(13.0);
        let mono = FontId::monospace(12.0);
        let text_color = ui.visuals().text_color();
        let weak_color = ui.visuals().weak_text_color();
        let strong_color = ui.visuals().strong_text_color();
        let query = loaded.search.as_ref().map(|s| &s.query);
        let marks = |text: &str| query.map_or(Vec::new(), |q| q.marks(text));
        let selection = ui.visuals().selection.bg_fill;
        let hover = ui.visuals().widgets.hovered.weak_bg_fill;
        let palette = Palette::of(ui.visuals());

        let mut menu_pick = None;
        let writable = self.can_write();
        let output = scroll.show_rows(ui, row_height, row_count, |ui, range| {
            for i in range {
                let commit = &repo.commits[head_view.map_or(i, |v| v.rows[i])];
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), row_height), Sense::click());
                if response.clicked() || response.secondary_clicked() {
                    clicked = Some(commit.id);
                }
                response.context_menu(|ui| {
                    if let Some(pick) = commit_menu(ui, repo.head_id == Some(commit.id), writable) {
                        menu_pick = Some((commit.id, pick));
                    }
                });
                let painter = ui.painter_at(rect);
                if self.selected == Some(commit.id) {
                    painter.rect_filled(rect, CornerRadius::ZERO, selection);
                } else if response.hovered() {
                    painter.rect_filled(rect, CornerRadius::ZERO, hover);
                }

                paint_graph_row(&painter, rect, &graph.row(i), palette);

                // Right-hand columns: author, date, short hash.
                let hash_w = 64.0;
                let date_w = 120.0;
                let author_w = 150.0;
                let right = rect.right() - 8.0;
                let hash_x = right - hash_w;
                let date_x = hash_x - date_w;
                let author_x = date_x - author_w;
                let cy = rect.center().y;

                let hash_marks = query.map_or(Vec::new(), |q| q.hash_marks(commit.id, 8));
                let hash = commit.id.to_hex_with_len(8).to_string();
                search_view::paint_marked(&painter, Pos2::new(hash_x, cy), &hash, &hash_marks, &mono, weak_color, strong_color);
                painter.text(
                    Pos2::new(date_x, cy),
                    Align2::LEFT_CENTER,
                    git::format_time(commit.time_seconds, commit.time_offset),
                    font.clone(),
                    weak_color,
                );
                let author_rect = Rect::from_x_y_ranges(author_x..=date_x - 8.0, rect.y_range());
                let author = &commit.author_name;
                search_view::paint_marked(&painter.with_clip_rect(author_rect), Pos2::new(author_x, cy), author, &marks(author), &font, text_color, strong_color);

                // Summary, preceded by branch and tag badges.
                let summary_rect = Rect::from_x_y_ranges(rect.left() + graph_width..=author_x - 12.0, rect.y_range());
                let summary_painter = painter.with_clip_rect(summary_rect);
                let mut x = summary_rect.left();
                if let Some(row) = loaded.badges.get(&commit.id) {
                    let (end, folded_click) = badge_view::paint_row(ui, &summary_painter, x, cy, row, i);
                    x = end;
                    if folded_click.is_some() {
                        open_folded = folded_click;
                    }
                }
                let summary = &commit.summary;
                search_view::paint_marked(&summary_painter, Pos2::new(x, cy), summary, &marks(summary), &font, text_color, strong_color);
            }
        });
        self.history_view.offset = output.state.clamped_offset().y;
        self.history_view.height = output.inner_rect.height();
        if self.show_focus && self.focus == Pane::History {
            focus_outline(ui, output.inner_rect);
        }

        if let Some(id) = clicked {
            self.selected = Some(id);
            self.focus = Pane::History;
            self.show_focus = false;
        }
        if let Some(name) = open_folded
            && self.can_switch()
        {
            self.branch_picker.open_at(&loaded.repo, &name);
        }
        if let Some((id, pick)) = menu_pick {
            self.menu_picked(ui.ctx(), id, pick);
        }
    }

    /// Git writes from the history menu: not while loading or while git runs.
    fn can_write(&self) -> bool {
        matches!(self.state, State::Ready(_))
            && !self.remote.is_running()
            && !self.worktree.is_busy()
            && self.commit_job.is_none()
            && !self.stash.is_busy()
    }

    fn menu_picked(&mut self, ctx: &egui::Context, id: ObjectId, pick: MenuPick) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let Some(&index) = loaded.repo.index_of.get(&id) else {
            return;
        };
        let commit = &loaded.repo.commits[index];
        let short = id.to_hex_with_len(8).to_string();
        let is_merge = commit.parents.len() > 1;
        let dialog = |kind| CommitDialog { id, short: short.clone(), summary: commit.summary.clone(), is_merge, kind };
        match pick {
            MenuPick::CopyHash => ctx.copy_text(id.to_string()),
            MenuPick::CopyMessage => {
                if let Ok(text) = git::commit_text(&loaded.repo.handle.to_thread_local(), id) {
                    ctx.copy_text(text.message.trim_end().to_string());
                }
            }
            MenuPick::NewBranch => self.commit_dialog = Some(dialog(DialogKind::Name { tag: false, name: String::new(), checkout: true, focused: false })),
            MenuPick::NewTag => self.commit_dialog = Some(dialog(DialogKind::Name { tag: true, name: String::new(), checkout: false, focused: false })),
            MenuPick::Op(op) => match op.confirmation(&short, loaded.repo.head_branch.as_deref()) {
                Some(text) => self.commit_dialog = Some(dialog(DialogKind::Confirm { op, text })),
                None => self.start_commit_op(op, id, is_merge, short),
            },
        }
    }

    fn start_commit_op(&mut self, op: CommitOp, id: ObjectId, is_merge: bool, short: String) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let path = self.worktree.repo_path().map_or_else(|| loaded.repo.path.clone(), Path::to_path_buf);
        self.commit_result = None;
        let job_op = op.clone();
        self.commit_job = Some(Job::spawn((op, short), move || commit_ops::run(&path, &job_op, id, is_merge)));
    }

    /// A finished commit operation: show its result and read the history again.
    fn poll_commit_op(&mut self, ctx: &egui::Context) {
        let Some(job) = self.commit_job.as_mut() else {
            return;
        };
        job.poll(ctx);
        let (op, short) = &job.key;
        let keep_selection = match &job.state {
            JobState::Running(_) => return,
            JobState::Done(()) => {
                self.commit_result = Some(Ok(op.done(short)));
                !op.moves_head()
            }
            JobState::Failed(err) => {
                self.commit_result = Some(Err(err.clone()));
                true // a failed cherry-pick may still have changed files
            }
        };
        self.commit_job = None;
        self.refresh_history(keep_selection);
    }

    /// A name for a new branch or tag, or a yes before a checkout or reset.
    fn commit_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.commit_dialog.as_mut() else {
            return;
        };
        let mut confirmed = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("commit_dialog")).show(ctx, |ui| {
            ui.set_width(420.0);
            match &mut dialog.kind {
                DialogKind::Name { tag, name, checkout, focused } => {
                    ui.heading(if *tag { "New tag" } else { "New branch" });
                    ui.add_space(4.0);
                    ui.weak(format!("At {} {}", dialog.short, dialog.summary));
                    ui.add_space(8.0);
                    let edit = ui.add(egui::TextEdit::singleline(name).hint_text(if *tag { "v1.0.0" } else { "feature/name" }).desired_width(f32::INFINITY));
                    if !*focused {
                        edit.request_focus();
                        *focused = true;
                    }
                    let check = commit_ops::check_name(name.trim());
                    if !*tag {
                        ui.checkbox(checkout, "Check out the new branch");
                    }
                    match check {
                        Err(problem) if !name.is_empty() => {
                            ui.colored_label(ui.visuals().warn_fg_color, problem);
                        }
                        _ => {
                            ui.label("");
                        }
                    }
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let create = ui.add_enabled(check.is_ok(), egui::Button::new("Create")).clicked();
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                        confirmed = check.is_ok() && (create || enter);
                    });
                }
                DialogKind::Confirm { op, text } => {
                    ui.heading(match op {
                        CommitOp::Reset(mode) => format!("Reset ({})", mode.name().to_lowercase()),
                        _ => "Check out a commit".to_string(),
                    });
                    ui.add_space(6.0);
                    ui.label(text.as_str());
                    if matches!(op, CommitOp::Reset(ResetMode::Hard)) {
                        ui.add_space(4.0);
                        ui.colored_label(ui.visuals().warn_fg_color, "Uncommitted changes cannot be recovered.");
                    }
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if matches!(op, CommitOp::Reset(_)) { "Reset" } else { "Check out" };
                        confirmed = ui.button(label).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                }
            }
        });
        if modal.should_close() || cancel {
            self.commit_dialog = None;
            return;
        }
        if confirmed && self.can_write() {
            let dialog = self.commit_dialog.take().expect("checked above");
            let op = match dialog.kind {
                DialogKind::Name { tag: true, name, .. } => CommitOp::NewTag { name: name.trim().to_string() },
                DialogKind::Name { tag: false, name, checkout, .. } => CommitOp::NewBranch { name: name.trim().to_string(), checkout },
                DialogKind::Confirm { op, .. } => op,
            };
            self.start_commit_op(op, dialog.id, dialog.is_merge, dialog.short);
        }
    }

    /// "Current branch only" is for the history, but not for one file's.
    fn can_limit(&self) -> bool {
        self.mode == Mode::History && matches!(self.state, State::Ready(_)) && self.file_history.is_none()
    }

    /// Switch between the whole history and the first-parent line of HEAD.
    fn set_head_only(&mut self, on: bool) {
        self.head_only = on;
        self.base_version += 1;
        let State::Ready(loaded) = &self.state else {
            return;
        };
        if on && loaded.head_view.is_none() {
            let repo = Arc::clone(&loaded.repo);
            self.head_view_job = Some(Job::spawn(repo.head_id, move || Ok(HeadView::build(&repo))));
        }
        self.scroll_to_selected();
    }

    /// Bring the selected commit into view, or select HEAD when the view no longer has it.
    fn scroll_to_selected(&mut self) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        match self.selected.and_then(|id| loaded.row_of(self.head_only, id)) {
            Some(row) => self.scroll_to_row = Some(row),
            // Nothing matches a search: keep the selection for when it closes.
            None if loaded.search.is_some() => {}
            None => {
                self.selected = loaded.repo.head_id;
                self.scroll_to_row = Some(0);
            }
        }
    }

    /// Finish building the HEAD-only view in the background.
    fn poll_head_view(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.head_view_job else {
            return;
        };
        job.poll(ctx);
        if matches!(job.state, JobState::Running(_)) {
            return;
        }
        let job = self.head_view_job.take().expect("checked above");
        if let (State::Ready(loaded), JobState::Done(view)) = (&mut self.state, job.state)
            && loaded.repo.head_id == job.key
        {
            loaded.head_view = view;
            self.base_version += 1;
            self.scroll_to_selected();
        }
    }

    /// The "Uncommitted changes" row above the history. Clicking it shows the
    /// working copy in the details and diff panels.
    fn set_mode(&mut self, mode: Mode) {
        if mode == Mode::Changes && self.mode != Mode::Changes {
            self.worktree.refresh();
        }
        if mode == Mode::Stashes
            && self.mode != Mode::Stashes
            && let State::Ready(loaded) = &self.state
        {
            self.stash.refresh(&loaded.repo.handle.to_thread_local());
        }
        self.mode = mode;
    }

    /// History | Changes N | Stashes N switch in the toolbar: icons, with
    /// the counts beside them and the names in the tooltips.
    fn mode_switch(&mut self, ui: &mut egui::Ui) {
        let changed = self.worktree.status().map(|s| s.entries.len()).unwrap_or(0);
        let conflicts = self.worktree.status().map_or(0, |s| s.conflicted().count());
        let in_progress = self.worktree.status().is_some_and(|s| s.operation.is_some());
        let changes = if changed == 0 { icons::CHANGES.to_string() } else { format!("{} {changed}", icons::CHANGES) };
        let changes = if conflicts > 0 || in_progress {
            egui::RichText::new(changes).color(ui.visuals().warn_fg_color)
        } else {
            egui::RichText::new(changes)
        };
        let mut picked = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if ui.add(egui::Button::selectable(self.mode == Mode::History, icons::HISTORY)).on_hover_text(self.keymap.tip("History", Action::History)).clicked() {
                picked = Some(Mode::History);
            }
            let about = self.worktree.status().map_or("working copy clean".into(), |s| s.about());
            let tip = self.keymap.tip(&format!("Changes: {about}"), Action::Changes);
            if ui.add(egui::Button::selectable(self.mode == Mode::Changes, changes)).on_hover_text(tip).clicked() {
                picked = Some(Mode::Changes);
            }
            let stashes = self.stash.count();
            let (text, tip) = match stashes {
                0 => (icons::STASHES.to_string(), "Stashes: none".to_string()),
                1 => (format!("{} 1", icons::STASHES), "Stashes: 1 stash".to_string()),
                n => (format!("{} {n}", icons::STASHES), format!("Stashes: {n} stashes")),
            };
            if ui.add(egui::Button::selectable(self.mode == Mode::Stashes, text)).on_hover_text(self.keymap.tip(&tip, Action::Stashes)).clicked() {
                picked = Some(Mode::Stashes);
            }
        });
        if let Some(mode) = picked {
            self.set_mode(mode);
        }
    }

    /// Settings menu at the right end of the toolbar.
    fn settings_menu(&mut self, ui: &mut egui::Ui) {
        let mut theme = self.config.theme;
        let mut light = self.config.light_theme;
        let mut dark = self.config.dark_theme;
        let mut accent = self.config.accent;
        let mut open_shortcuts = false;
        let mut open_file = false;
        let mut open_log = false;
        let mut keep_in_tray = self.config.close_to_tray == CloseToTray::Yes;
        if self.sign_in_check.as_ref().is_some_and(|check| check.is_finished()) {
            self.sign_in = self.sign_in_check.take().and_then(|check| check.join().ok());
        }
        let mut sign_in = self.sign_in.unwrap_or(false);
        let has_tray = self.tray.is_some();
        let problems = self.config_problems.len();
        let text = if problems > 0 { format!("{} {problems}", icons::SETTINGS) } else { icons::SETTINGS.to_string() };
        // Clicks inside keep the menu open, to try themes and accents.
        let menu = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        egui::containers::menu::MenuButton::new(text).config(menu).ui(ui, |ui| {
            ui.weak("Theme");
            for choice in Theme::ALL {
                ui.radio_value(&mut theme, choice, choice.name());
            }
            ui.add_space(4.0);
            ui.weak("Light and dark colours");
            let mut picked = None;
            for (slot, is_dark) in [(&mut light, false), (&mut dark, true)] {
                ui.horizontal(|ui| picked = preset_swatches(ui, slot, is_dark).or(picked));
            }
            // A preset of the mode not showing: switch to it, so the click shows.
            if let Some(preset) = picked
                && theme != Theme::System
            {
                theme = if preset.is_dark() { Theme::Dark } else { Theme::Light };
            }
            ui.add_space(4.0);
            ui.weak("Accent colour");
            ui.horizontal(|ui| accent_swatches(ui, &mut accent));
            if has_tray {
                ui.separator();
                ui.checkbox(&mut keep_in_tray, format!("Keep running in the {} when closed", tray::place()));
                if autostart::supported() {
                    ui.add_enabled(self.sign_in.is_some(), egui::Checkbox::new(&mut sign_in, autostart::label()))
                        .on_hover_text(format!("Start DoGit in the {} when you sign in, without opening a window", tray::place()));
                }
            }
            ui.separator();
            let label = self.keymap.tip(&format!("{} Keyboard shortcuts", icons::KEYBOARD), Action::Shortcuts);
            open_shortcuts = ui.button(label).clicked();
            open_file = ui.button("Edit config file").on_hover_text(self.config_path_text()).clicked();
            if let Some(dir) = crate::errlog::folder() {
                let tip = format!("Failed git commands, load failures and crashes are written to {}", dir.join(crate::errlog::FILE).display());
                open_log = ui.button("Open log folder").on_hover_text(tip).clicked();
            }
            if open_shortcuts || open_file || open_log {
                ui.close();
            }
            if problems > 0 {
                ui.colored_label(ui.visuals().warn_fg_color, format!("{problems} problem{} in the config file", if problems == 1 { "" } else { "s" }));
            }
        })
        .0
        .on_hover_text(if problems > 0 { "Settings: the config file has problems; see Keyboard shortcuts" } else { "Settings" });
        if theme != self.config.theme || light != self.config.light_theme || dark != self.config.dark_theme || accent != self.config.accent {
            self.config.set_theme(theme);
            self.config.set_preset(light);
            self.config.set_preset(dark);
            self.config.set_accent(accent);
            apply_config(ui.ctx(), &self.config);
        }
        if open_shortcuts {
            self.show_shortcuts = true;
        }
        if open_file {
            self.open_config_file();
        }
        if open_log && let Err(err) = crate::errlog::open_folder() {
            self.commit_result = Some(Err(format!("Could not open the log folder: {err}")));
        }
        if self.sign_in.is_some_and(|on| on != sign_in) {
            match autostart::set(sign_in) {
                Ok(()) => self.sign_in = Some(sign_in),
                Err(err) => self.config_problems.push(format!("Could not change {}: {err}", autostart::label())),
            }
        }
        if has_tray && keep_in_tray != (self.config.close_to_tray == CloseToTray::Yes) {
            self.config.set_close_to_tray(if keep_in_tray { CloseToTray::Yes } else { CloseToTray::No });
        }
    }

    /// Menu clicks on the tray icon; runs in `logic`, so also while hidden.
    fn tray_commands(&mut self, ctx: &egui::Context) {
        let Some(tray) = self.tray.as_mut() else {
            return;
        };
        tray.set_repos(tray::recent_entries(&self.repo_picker.list.pinned, &self.repo_picker.list.recent));
        tray.set_tooltip(&match &self.current_path {
            Some(path) => format!("DoGit · {}", repos::display_name(path)),
            None => "DoGit".to_string(),
        });
        for command in tray.poll() {
            match command {
                TrayCommand::Show => self.show_window(ctx),
                TrayCommand::Open(path) => self.open_from_outside(ctx, path),
                TrayCommand::Fetch => {
                    if matches!(self.state, State::Ready(_))
                        && let Some(path) = self.worktree.repo_path().map(Path::to_path_buf)
                    {
                        self.remote.shortcut(&path, self.worktree.status(), Action::Fetch);
                    }
                }
                TrayCommand::Quit => self.quit(ctx),
            }
        }
    }

    /// Changes made to the repository elsewhere (terminal, editor): reload
    /// the history or re-read the status once `.git` is quiet, and not while
    /// DoGit is loading or running its own git command.
    fn watched_changes(&mut self, ctx: &egui::Context) {
        let Some(watch) = &self.watch else {
            return;
        };
        let can_act = self.can_write() && self.reloading.is_none();
        match watch.poll(can_act) {
            watch::Poll::Idle => {}
            watch::Poll::Wait(after) => ctx.request_repaint_after(after),
            watch::Poll::Ready(changes) => {
                if changes.stash
                    && let State::Ready(loaded) = &self.state
                {
                    self.stash.refresh(&loaded.repo.handle.to_thread_local());
                }
                if changes.history {
                    self.refresh_history(true); // re-reads the status when done
                } else if changes.status {
                    self.worktree.refresh();
                }
            }
        }
    }

    /// A later launch of DoGit: come forward, and open its repository.
    fn launch_requests(&mut self, ctx: &egui::Context) {
        let Some(requests) = &self.requests else {
            return;
        };
        let pending: Vec<Request> = requests.try_iter().collect();
        for request in pending {
            match request {
                Request::Show => self.show_window(ctx),
                Request::Open(path) => self.open_from_outside(ctx, path),
            }
        }
    }

    /// Show the window and open `path` (tray menu, later launch), unless it
    /// is already open or a fetch, pull or push is running.
    fn open_from_outside(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.show_window(ctx);
        let current = self.current_path.as_deref().is_some_and(|c| repos::same_path(c, &path));
        if !current && self.can_switch() {
            self.open(path);
        }
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.hidden) {
            dock::set_in_dock(true);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        dock::set_in_dock(false);
        self.hidden = true;
    }

    /// Quit for real, even where closing hides the window.
    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The window's close button: hide to the tray, ask the first time, or quit.
    fn on_close_requested(&mut self, ctx: &egui::Context) {
        if self.quitting || self.tray.is_none() {
            return;
        }
        match self.config.close_to_tray {
            CloseToTray::No => {}
            CloseToTray::Yes => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_window(ctx);
            }
            CloseToTray::Ask => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.ask_close = true;
            }
        }
    }

    /// First close: keep DoGit in the tray, or quit? The answer is saved.
    fn close_to_tray_window(&mut self, ctx: &egui::Context) {
        if !self.ask_close {
            return;
        }
        let place = tray::place();
        let quit_key = self.keymap.label(Action::Quit).map(|k| format!(", or with {k}")).unwrap_or_default();
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("close_to_tray")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(format!("Keep DoGit in the {place}?"));
            ui.add_space(6.0);
            ui.label(format!(
                "Closing the window can leave DoGit running in the {place}, ready to open again at once. Quit it from the {place} icon{quit_key}."
            ));
            ui.add_space(4.0);
            ui.weak("You can change this later in the settings menu.");
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Keep running").clicked() {
                    choice = Some(CloseToTray::Yes);
                }
                if ui.button("Quit").clicked() {
                    choice = Some(CloseToTray::No);
                }
            });
        });
        if modal.should_close() {
            self.ask_close = false; // Esc: keep the window open, ask again next time
        }
        if let Some(choice) = choice {
            self.ask_close = false;
            self.config.set_close_to_tray(choice);
            if choice == CloseToTray::Yes {
                self.hide_window(ctx);
            } else {
                self.quit(ctx);
            }
        }
    }

    fn config_path_text(&self) -> String {
        self.config.path().map_or_else(|| "No config folder (HOME is not set)".to_string(), |p| p.display().to_string())
    }

    fn open_config_file(&mut self) {
        if let Some(path) = self.config.path()
            && let Err(err) = config::open_in_editor(path)
        {
            self.config_problems.push(format!("Could not open {}: {err}", path.display()));
        }
    }

    /// Read the config file again if it changed, and apply it.
    fn reload_config(&mut self, ctx: &egui::Context) {
        if self.config.reload_if_changed() {
            let (keymap, key_problems) = Keymap::new(&self.config.keys, cfg!(target_os = "macos"));
            self.keymap = keymap;
            self.config_problems = self.config.problems.iter().cloned().chain(key_problems).chain(self.fonts_found.problems.iter().cloned()).collect();
            apply_config(ctx, &self.config);
            self.config_fonts(ctx);
        }
    }

    /// Look the fonts up again when the config names others, or resize the code font.
    fn config_fonts(&mut self, ctx: &egui::Context) {
        let request = fonts::Request::of(&self.config);
        if request != self.font_request {
            self.font_request = request;
            self.font_loading = Some(fonts::Loading::start(&self.config));
            self.poll_fonts(ctx, Duration::ZERO);
        } else if self.code_size != self.config.code_size && self.font_loading.is_none() {
            self.code_size = self.config.code_size;
            ctx.set_fonts(fonts::definitions(&self.fonts_found, self.code_size));
        }
    }

    /// Use the config's fonts once they are found, waiting up to `wait`.
    fn poll_fonts(&mut self, ctx: &egui::Context, wait: Duration) {
        let Some(loading) = &mut self.font_loading else {
            return;
        };
        let Some(found) = loading.take(wait) else {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        };
        self.font_loading = None;
        let old = std::mem::take(&mut self.fonts_found.problems);
        self.config_problems.retain(|problem| !old.contains(problem));
        self.config_problems.extend(found.problems.iter().cloned());
        self.fonts_found = found;
        self.code_size = self.config.code_size;
        ctx.set_fonts(fonts::definitions(&self.fonts_found, self.code_size));
    }

    fn zoom(&mut self, ctx: &egui::Context, action: Action) {
        let zoom = match action {
            Action::ZoomIn => self.config.zoom + 0.1,
            Action::ZoomOut => self.config.zoom - 0.1,
            _ => 1.0,
        };
        self.config.set_zoom((zoom * 10.0).round() / 10.0);
        ctx.set_zoom_factor(self.config.zoom);
    }

    /// The keyboard shortcuts window: every action with its keys, the fixed
    /// list keys, and any problems in the config file.
    fn shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut close = false;
        let mut open_file = false;
        let modal = egui::Modal::new(egui::Id::unique("shortcuts")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.heading("Keyboard shortcuts");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(key) = self.keymap.label(Action::Shortcuts) {
                        ui.weak(key);
                    }
                });
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.7).show(ui, |ui| {
                egui::Grid::new("actions").num_columns(2).spacing([24.0, 6.0]).striped(true).show(ui, |ui| {
                    for action in Action::ALL {
                        ui.label(action.description());
                        let keys: Vec<String> = self.keymap.bindings(action).iter().map(|b| b.label(cfg!(target_os = "macos"))).collect();
                        if keys.is_empty() {
                            ui.weak("none");
                        } else {
                            ui.strong(keys.join("   "));
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(8.0);
                ui.strong("In lists (fixed)");
                egui::Grid::new("lists").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                    for (what, keys) in [
                        ("Previous / next row", "Up / Down"),
                        ("One screen up / down", "Page Up / Page Down"),
                        ("First / last row", "Home / End"),
                        ("Close / open a folder, go to its parent", "Left / Right"),
                        ("Next / previous list", "Tab / Shift+Tab"),
                        ("Next / previous match, in the search box", "Enter / Shift+Enter"),
                    ] {
                        ui.label(what);
                        ui.strong(keys);
                        ui.end_row();
                    }
                });
                if !self.config_problems.is_empty() {
                    ui.add_space(8.0);
                    ui.colored_label(ui.visuals().warn_fg_color, "Problems in the config file");
                    for problem in &self.config_problems {
                        ui.label(problem);
                    }
                }
            });
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.weak(format!("Change keys in {}", self.config_path_text()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                    if self.config.path().is_some() && ui.button("Edit config file").clicked() {
                        open_file = true;
                    }
                });
            });
            let keymap = &self.keymap;
            if ui.input_mut(|i| keymap.take(&mut i.events, Action::Shortcuts, false)) {
                close = true;
            }
        });
        if close || modal.should_close() {
            self.show_shortcuts = false;
        }
        if open_file {
            self.open_config_file();
        }
    }

    /// "Current branch only" toggle, at the right end of the toolbar in History mode.
    fn head_only_toggle(&mut self, ui: &mut egui::Ui) {
        let building = self.head_only && self.head_view_job.is_some();
        let label = if building { "Current branch only…" } else { "Current branch only" };
        let tip = "Show only the checked-out branch as a single line: its own commits, each merge as one row (git log --first-parent)";
        let toggle = ui.add(egui::Button::selectable(self.head_only, label)).on_hover_text(self.keymap.tip(tip, Action::CurrentBranch));
        if toggle.clicked() {
            self.set_head_only(!self.head_only);
        }
    }

    /// Diff area of Changes mode when nothing has changed.
    fn clean_state(&self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 3.0);
            ui.heading("Working copy clean");
            if let State::Ready(loaded) = &self.state
                && let Some(head) = loaded.repo.head_id
                && let Some(&i) = loaded.repo.index_of.get(&head)
            {
                let commit = &loaded.repo.commits[i];
                ui.add_space(6.0);
                ui.weak(format!("Last commit {} · {}", head.to_hex_with_len(8), commit.summary));
            }
        });
    }

    fn details(&mut self, ui: &mut egui::Ui) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let Some(id) = self.selected else {
            ui.weak("Select a commit.");
            return;
        };
        let Some(&row) = loaded.repo.index_of.get(&id) else {
            return;
        };
        // Closed folders and "Show more" belong to one commit.
        if self.details_for != Some(id) {
            self.details_for = Some(id);
            self.details_collapsed.clear();
            self.show_full_message = false;
            self.details_text = git::commit_text(&loaded.repo.handle.to_thread_local(), id).ok();
        }
        let commit = &loaded.repo.commits[row];
        let (message, email) = match &self.details_text {
            Some(text) => (text.message.as_str(), text.author_email.as_str()),
            None => ("", ""),
        };
        let mut clicked_parent = None;
        let mut clicked_file = None;
        let mut file_menu = None;
        let mut clicked_folder = None;
        let mut flip_folder = None;

        // Header: summary, author and age, hash and parents.
        ui.add(egui::Label::new(egui::RichText::new(&commit.summary).strong().size(15.0)).wrap());
        ui.add_space(2.0);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(&commit.author_name).on_hover_text(email);
            ui.weak("·");
            ui.weak(format!("{} ago", branches::relative_age(now, commit.time_seconds)))
                .on_hover_text(git::format_time(commit.time_seconds, commit.time_offset));
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let hash = egui::RichText::new(commit.id.to_hex_with_len(8).to_string()).monospace().weak();
            let hash = ui.add(egui::Label::new(hash).sense(Sense::click())).on_hover_text(format!("{}\nClick to copy", commit.id));
            if hash.clicked() {
                ui.ctx().copy_text(commit.id.to_string());
            }
            if !commit.parents.is_empty() {
                ui.weak(if commit.parents.len() == 1 { "· parent" } else { "· parents" });
                for (i, parent) in commit.parents.iter().enumerate() {
                    if i > 0 {
                        ui.weak(",");
                    }
                    let link = ui.link(egui::RichText::new(parent.to_hex_with_len(8).to_string()).monospace());
                    if link.clicked() {
                        clicked_parent = Some(*parent);
                    }
                }
            }
        });

        // Message body: the summary is already the title.
        let body = git::message_body(message);
        if !body.is_empty() {
            ui.add_space(6.0);
            const SHORT_LINES: usize = 4;
            let long = body.lines().count() > SHORT_LINES;
            if long && !self.show_full_message {
                let short: Vec<&str> = body.lines().take(SHORT_LINES).collect();
                ui.add(egui::Label::new(format!("{}…", short.join("\n"))).wrap());
                if ui.link("Show more").clicked() {
                    self.show_full_message = true;
                }
            } else {
                ScrollArea::vertical()
                    .id_salt("commit_body")
                    .max_height(ui.available_height() / 3.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(body).wrap());
                    });
                if long && ui.link("Show less").clicked() {
                    self.show_full_message = false;
                }
            }
        }
        ui.add_space(4.0);
        ui.separator();

        // Changed files as a folder tree; the only part that scrolls.
        match self.changes.as_ref().map(|job| &job.state) {
            None | Some(JobState::Running(_)) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Finding changed files…");
                });
            }
            Some(JobState::Failed(err)) => {
                ui.colored_label(ui.visuals().error_fg_color, err);
            }
            Some(JobState::Done(files)) => {
                ui.horizontal(|ui| {
                    ui.strong("Files");
                    ui.weak(files.len().to_string());
                    if commit.parents.len() > 1 {
                        ui.weak("· vs first parent")
                            .on_hover_text("A merge commit: its changes are shown against its first parent, the branch it was merged into.");
                    }
                });
                if files.is_empty() {
                    ui.weak("No file changes.");
                }
                let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
                let rows = file_tree::rows(&paths, &self.details_collapsed);
                let row_height = fonts::row_height(ui.ctx(), Row::File { base: ui.spacing().interact_size.y });
                let indent = 14.0;

                let nav = std::mem::take(&mut self.details_nav);
                let cursor = self.details_cursor.clone().or(self.selected_file.map(TreeCursor::File));
                match nav::tree_move(&rows, cursor.as_ref(), &nav, self.details_view.page(row_height)) {
                    TreeMove::Select(to) => {
                        if let Some(row) = to.row_in(&rows) {
                            self.details_view.reveal(row, row_height);
                        }
                        if let TreeCursor::File(i) = to {
                            self.selected_file = Some(i);
                        }
                        self.details_cursor = Some(to);
                    }
                    TreeMove::Toggle(key) => flip_folder = Some(key),
                    TreeMove::None => {}
                }
                let cursor = self.details_cursor.clone().or(self.selected_file.map(TreeCursor::File));

                let mut scroll = ScrollArea::vertical().id_salt("commit_files").auto_shrink(false);
                if let Some(offset) = self.details_view.pending.take() {
                    scroll = scroll.vertical_scroll_offset(offset);
                }
                let output = scroll.show_rows(ui, row_height, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        ui.horizontal(|ui| match row {
                            TreeRow::Folder { key, name, depth, files: below, expanded } => {
                                ui.add_space(*depth as f32 * indent);
                                let (rect, arrow) = ui.allocate_exact_size(Vec2::new(12.0, row_height), Sense::click());
                                crate::picker::paint_arrow(ui.painter(), rect.center(), 8.0, *expanded, ui.visuals().weak_text_color());
                                let on_cursor = cursor.as_ref() == Some(&TreeCursor::Folder(key.clone()));
                                let label = ui.selectable_label(on_cursor, format!("{} {name}", icons::FOLDER));
                                ui.weak(below.len().to_string());
                                if arrow.clicked() || label.clicked() {
                                    flip_folder = Some(key.clone());
                                    clicked_folder = Some(key.clone());
                                }
                            }
                            TreeRow::File { index, depth, name } => {
                                let file = &files[*index];
                                ui.add_space(*depth as f32 * indent + 12.0);
                                ui.colored_label(Palette::of(ui.visuals()).change(file.kind), egui::RichText::new(file.kind.letter()).monospace());
                                let label = match &file.old_path {
                                    Some(old) => format!("{name} ← {old}"),
                                    None => name.clone(),
                                };
                                let on_cursor = cursor.as_ref() == Some(&TreeCursor::File(*index));
                                let response = ui.selectable_label(on_cursor, label).on_hover_text(&file.path);
                                if response.clicked() || response.secondary_clicked() {
                                    clicked_file = Some(*index);
                                }
                                response.context_menu(|ui| {
                                    if ui.button("Show file history").clicked() {
                                        file_menu = Some((file.path.clone(), FileMenu::History));
                                        ui.close();
                                    }
                                    let can_blame = file.new_id.is_some() && !file.is_submodule;
                                    if ui.add_enabled(can_blame, egui::Button::new("Blame")).clicked() {
                                        file_menu = Some((file.path.clone(), FileMenu::Blame));
                                        ui.close();
                                    }
                                    if ui.button("Copy path").clicked() {
                                        ui.ctx().copy_text(file.path.clone());
                                        ui.close();
                                    }
                                });
                            }
                        });
                    }
                });
                self.details_view.offset = output.state.clamped_offset().y;
                self.details_view.height = output.inner_rect.height();
                if self.show_focus && self.focus == Pane::CommitFiles {
                    focus_outline(ui, output.inner_rect);
                }
            }
        }
        if let Some(key) = clicked_folder {
            self.details_cursor = Some(TreeCursor::Folder(key));
            self.focus = Pane::CommitFiles;
            self.show_focus = false;
        }
        if let Some(key) = flip_folder
            && !self.details_collapsed.remove(&key)
        {
            self.details_collapsed.insert(key);
        }
        if let Some(parent) = clicked_parent {
            self.select(parent);
        }
        match file_menu {
            Some((path, FileMenu::History)) => {
                self.search.close();
                self.show_file_history(path, id);
            }
            Some((_, FileMenu::Blame)) => self.blame = true,
            None => {}
        }
        if let Some(i) = clicked_file {
            self.selected_file = Some(i);
            self.details_cursor = Some(TreeCursor::File(i));
            self.focus = Pane::CommitFiles;
            self.show_focus = false;
        }
    }


    fn diff_view(&mut self, ui: &mut egui::Ui) {
        let files = self.changes.as_ref().and_then(Job::done);
        let (Some(files), Some(i)) = (files, self.selected_file) else {
            ui.weak("Select a commit and a file to see its diff.");
            return;
        };
        let file = &files[i];
        let label = match &file.old_path {
            Some(old) => format!("{old} → {}", file.path),
            None => file.path.clone(),
        };
        let state = self.file_diff.as_ref().map(|job| &job.state);
        diff_header(ui, file.kind.letter(), Palette::of(ui.visuals()).change(file.kind), &label, state, Some(&mut self.blame));
        if !self.blame {
            diff_body(ui, state, ("diff", self.selected, i));
            return;
        }
        if file.new_id.is_none() || file.is_submodule {
            ui.weak(if file.is_submodule { "A submodule has no blame." } else { "The file was deleted in this commit." });
            return;
        }
        let jump = match self.blame_job.as_ref().map(|job| &job.state) {
            None | Some(JobState::Running(_)) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Running git blame…");
                });
                None
            }
            Some(JobState::Failed(err)) => {
                ui.colored_label(ui.visuals().error_fg_color, err);
                None
            }
            Some(JobState::Done(blame)) => crate::blame_view::show(ui, blame, self.selected, ("blame", &file.path)),
        };
        if let Some(id) = jump {
            self.select(id);
        }
    }
}

impl eframe::App for DoGitApp {
    /// List keys are taken here, before egui sees them, so Tab and the arrows
    /// move through our lists instead of egui's focus between buttons. A text
    /// box with the cursor and the windows (which have their own list) keep them.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if self.window_open() || ctx.text_edit_focused() {
            return;
        }
        self.pending_nav.extend(NavKeys::take(&mut raw_input.events));
    }

    /// Runs before every `ui`, and also while the window is hidden in the tray
    /// whenever something asks for a repaint (a tray click, a running fetch).
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Here, not in `ui`, so a reload also finishes while hidden in the tray.
        self.poll_loading(ctx);
        self.poll_fonts(ctx, Duration::ZERO);
        self.poll_reloading(ctx);
        self.poll_commit_op(ctx);
        self.poll_file_history(ctx);
        if self.stash.poll(ctx) {
            self.worktree.refresh();
            if let State::Ready(loaded) = &self.state {
                self.stash.refresh(&loaded.repo.handle.to_thread_local());
            }
        }
        self.watched_changes(ctx);
        // Here and not in `ui`: when the window is fully covered eframe runs
        // only `logic`, and closes unless `logic` sends CancelClose.
        if ctx.input(|i| i.viewport().close_requested()) {
            self.on_close_requested(ctx);
        }
        // After fetch, pull or push: branches and the working copy may have changed.
        if let Some(finished) = self.remote.poll(ctx) {
            self.worktree.refresh();
            if finished.ok && matches!(self.state, State::Ready(_)) {
                self.refresh_history(true);
            }
        }
        self.tray_commands(ctx);
        self.launch_requests(ctx);
        // macOS: opened again from Finder or the Dock while hidden in the menu bar.
        if dock::take_reopen() && self.hidden {
            self.show_window(ctx);
        }
    }

    /// macOS ends the process after this without returning from `main`.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.instance = None;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Started hidden (at sign-in): eframe shows the window after its first
        // frame anyway, so hide it again on the first two frames.
        if self.start_hidden_frames > 0 {
            self.start_hidden_frames -= 1;
            if self.hidden {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                ctx.request_repaint();
            }
        }
        self.sync_changes(&ctx);
        self.poll_head_view(&ctx);

        if let State::Ready(loaded) = &self.state
            && let Some(Event::Committed) = self.worktree.poll(&ctx, &loaded.repo.handle)
        {
            // Add the new commit to the history and select it; stay in Changes.
            self.refresh_history(false);
        }

        // Files may have changed in an editor while the window was in the background.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused && !self.was_focused {
            self.worktree.refresh();
            self.reload_config(&ctx);
        }
        self.was_focused = focused;
        self.shortcuts(&ctx);

        Panel::top("toolbar").show(ui, |ui| {
            let room = title_bar(ui);
            let above = room.map_or(4.0, |room| room.above);
            ui.add_space(above);
            self.toolbar(ui, room.map_or(0.0, |room| room.left));
            ui.add_space(above);
        });
        if matches!(self.state, State::Empty | State::Failed(_)) {
            egui::CentralPanel::default_margins().show(ui, |ui| self.empty_state(ui));
            self.pickers(&ctx);
            return;
        }
        // egui stores a resizable panel's size from the area its content used,
        // so each panel claims its full area first. Otherwise short content
        // (a spinner while loading) would shrink the panel the user resized.
        if self.mode == Mode::Changes && matches!(self.state, State::Ready(_)) && self.worktree.repo_path().is_some() {
            Panel::left("changes_files").resizable(true).default_size(380.0).show(ui, |ui| {
                fill_panel(ui);
                let focus = match self.focus {
                    Pane::Unstaged => Some(false),
                    Pane::Staged => Some(true),
                    _ => None,
                };
                let keys = std::mem::take(&mut self.worktree_keys);
                if let Some(staged_side) = self.worktree.panel(ui, &keys, focus, self.show_focus, &self.keymap) {
                    self.focus = if staged_side { Pane::Staged } else { Pane::Unstaged };
                    self.show_focus = false;
                }
            });
            if let Some(path) = self.worktree.take_history_request()
                && let State::Ready(loaded) = &self.state
                && let Some(head) = loaded.repo.head_id
            {
                self.search.close();
                self.show_file_history(path, head);
            }
            let clean = self.worktree.status().is_some_and(|s| s.entries.is_empty());
            egui::CentralPanel::default_margins().show(ui, |ui| {
                if clean {
                    self.clean_state(ui);
                } else {
                    self.worktree.diff_view(ui);
                }
            });
            self.pickers(&ctx);
            return;
        }
        if self.stashes_mode()
            && let State::Ready(loaded) = &self.state
        {
            let handle = loaded.repo.handle.clone();
            self.stash.sync(&ctx, &handle);
            let can_write = self.can_write();
            let has_changes = self.worktree.status().is_some_and(|s| !s.entries.is_empty());
            Panel::right("details").resizable(true).default_size(360.0).show(ui, |ui| {
                fill_panel(ui);
                self.stash.details(ui, can_write);
            });
            Panel::bottom("diff").resizable(true).default_size(340.0).show(ui, |ui| {
                fill_panel(ui);
                self.stash.diff_view(ui);
            });
            let nav = std::mem::take(&mut self.stash_nav);
            let show_focus = self.show_focus;
            egui::CentralPanel::default_margins().show(ui, |ui| self.stash.list(ui, &nav, can_write, has_changes, show_focus));
            self.pickers(&ctx);
            return;
        }
        Panel::right("details").resizable(true).default_size(360.0).show(ui, |ui| {
            fill_panel(ui);
            self.details(ui);
        });
        if matches!(self.state, State::Ready(_)) {
            Panel::bottom("diff").resizable(true).default_size(340.0).show(ui, |ui| {
                fill_panel(ui);
                self.diff_view(ui);
            });
        }
        egui::CentralPanel::default_margins().show(ui, |ui| self.history(ui));
        self.pickers(&ctx);
    }
}

/// The presets of light or dark mode in the settings menu, each drawn in
/// its own colours. Returns the one clicked.
fn preset_swatches(ui: &mut egui::Ui, chosen: &mut Preset, dark: bool) -> Option<Preset> {
    let mut clicked = None;
    ui.spacing_mut().item_spacing.x = 6.0;
    for preset in Preset::of_mode(dark) {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(64.0, 24.0), Sense::click());
        let visuals = preset.visuals();
        let painter = ui.painter();
        painter.rect(rect, CornerRadius::same(5), preset.panel(), Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color), StrokeKind::Inside);
        painter.text(rect.center(), Align2::CENTER_CENTER, preset.name(), FontId::proportional(12.5), visuals.text_color());
        if *chosen == preset {
            painter.rect_stroke(rect.expand(2.0), CornerRadius::same(7), Stroke::new(1.5, ui.visuals().text_color()), StrokeKind::Inside);
        } else if response.hovered() {
            painter.rect_stroke(rect.expand(2.0), CornerRadius::same(7), Stroke::new(1.0, ui.visuals().weak_text_color()), StrokeKind::Inside);
        }
        let mode = if dark { "dark" } else { "light" };
        if response.on_hover_text(format!("{}: {}. Used when the theme is {mode}.", preset.name(), preset.description())).clicked() {
            *chosen = preset;
            clicked = Some(preset);
        }
    }
    clicked
}

/// The accent choices in the settings menu: the theme's own, the presets,
/// and a colour from the config file when it is none of them.
fn accent_swatches(ui: &mut egui::Ui, accent: &mut Option<[u8; 3]>) {
    let custom = accent.filter(|rgb| !presets::ACCENTS.iter().any(|(_, preset)| preset == rgb));
    let choices = std::iter::once(("Theme default", None))
        .chain(presets::ACCENTS.iter().map(|&(name, rgb)| (name, Some(rgb))))
        .chain(custom.map(|rgb| ("From the config file", Some(rgb))));
    ui.spacing_mut().item_spacing.x = 4.0;
    for (name, choice) in choices {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
        let fill = match choice {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            // The theme's selection colour, which "no accent" keeps.
            None => Preset::of(ui.visuals()).visuals().selection.bg_fill,
        };
        let painter = ui.painter();
        painter.circle_filled(rect.center(), 7.0, fill);
        if *accent == choice {
            painter.circle_stroke(rect.center(), 8.5, Stroke::new(1.5, ui.visuals().text_color()));
        } else if response.hovered() {
            painter.circle_stroke(rect.center(), 8.5, Stroke::new(1.0, ui.visuals().weak_text_color()));
        }
        let tip = match choice {
            Some(rgb) => format!("{name} {}", config::color_text(rgb)),
            None => name.to_string(),
        };
        if response.on_hover_text(tip).clicked() {
            *accent = choice;
        }
    }
}

/// macOS: the toolbar is the title bar (step 23). Its empty space moves the
/// window and a double-click zooms it, as a title bar does. Returns the room
/// to leave for the window buttons, or `None` where the system draws the title bar.
fn title_bar(ui: &mut egui::Ui) -> Option<crate::title_bar::Room> {
    let (fullscreen, maximized) = ui.input(|i| (i.viewport().fullscreen.unwrap_or(false), i.viewport().maximized.unwrap_or(false)));
    // The toolbar row's height and the panel's top margin, measured.
    let room = crate::title_bar::room(cfg!(target_os = "macos"), fullscreen, ui.ctx().zoom_factor(), 20.0, 2.0)?;
    // Sensed before the buttons, so they stay on top of it.
    let response = ui.interact(ui.clip_rect(), ui.scope_id().with("title_bar"), Sense::click_and_drag());
    if response.double_clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    } else if response.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    Some(room)
}

/// Mark the whole panel as used, so its size is kept whatever the content.
fn fill_panel(ui: &mut egui::Ui) {
    let full = ui.max_rect();
    ui.expand_to_include_rect(full);
}

/// For the tray's icon.
fn decode_png(png: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let image = eframe::icon_data::from_png_bytes(png).ok()?;
    Some((image.rgba, image.width, image.height))
}

/// Theme, its light and dark presets, accent and zoom from the config.
/// egui's own zoom keys are turned off: zooming is an action with keys from
/// the config, and its level is saved.
fn apply_config(ctx: &egui::Context, config: &Config) {
    ctx.set_theme(match config.theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
    crate::palette::set_accent(config.accent);
    for (theme, preset) in [(egui::Theme::Dark, config.dark_theme), (egui::Theme::Light, config.light_theme)] {
        let visuals = preset.visuals();
        ctx.set_visuals_of(theme, config.accent.map_or(visuals.clone(), |accent| crate::palette::with_accent(visuals, accent)));
    }
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.set_zoom_factor(config.zoom);
}

/// A thin outline around the list that has the arrow keys.
pub(crate) fn focus_outline(ui: &egui::Ui, rect: Rect) {
    let color = ui.visuals().selection.stroke.color;
    ui.painter().rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, color), StrokeKind::Inside);
}

/// Keys for the working-copy lists this frame: actions and list keys.
#[derive(Default)]
pub struct WorktreeKeys {
    pub actions: Vec<Action>,
    pub nav: NavKeys,
}

fn paint_graph_row(painter: &egui::Painter, rect: Rect, row: &GraphRow, palette: &Palette) {
    let x = |lane: u16| rect.left() + LANE_WIDTH / 2.0 + usize::from(lane).min(MAX_GRAPH_LANES) as f32 * LANE_WIDTH;
    let y = |y: Y| match y {
        Y::Top => rect.top(),
        Y::Center => rect.center().y,
        Y::Bottom => rect.bottom(),
    };
    for s in &row.segments {
        painter.line_segment(
            [Pos2::new(x(s.from_lane), y(s.from_y)), Pos2::new(x(s.to_lane), y(s.to_y))],
            Stroke::new(1.5, palette.lane(s.color_lane.into())),
        );
    }
    let center = Pos2::new(x(row.lane as u16), rect.center().y);
    painter.circle_filled(center, DOT_RADIUS, palette.lane(row.lane));
}


/// Header (change letter, path, +/− counts) and the virtualized diff lines.
/// Used for commit diffs and working-copy diffs alike.
pub(crate) fn show_diff(
    ui: &mut egui::Ui,
    letter: &str,
    letter_color: Color32,
    label: &str,
    state: Option<&JobState<FileDiff>>,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
) {
    diff_header(ui, letter, letter_color, label, state, None);
    diff_body(ui, state, id_salt);
}

/// The line above a diff: change letter, file, +/− counts, and with `blame`
/// a Diff | Blame switch at the right.
fn diff_header(ui: &mut egui::Ui, letter: &str, letter_color: Color32, label: &str, state: Option<&JobState<FileDiff>>, blame: Option<&mut bool>) {
    ui.horizontal(|ui| {
        ui.colored_label(letter_color, egui::RichText::new(letter).monospace().strong());
        let label = ui.strong(label);
        if let Some(JobState::Done(FileDiff { lang: Some(lang), .. })) = state {
            label.on_hover_text(format!("Highlighted as {}", lang.name));
        }
        if let Some(JobState::Done(diff)) = state
            && diff.note.is_none()
        {
            let palette = Palette::of(ui.visuals());
            ui.colored_label(palette.added, format!("+{}", diff.additions));
            ui.colored_label(palette.deleted, format!("−{}", diff.deletions));
        }
        if let Some(blame) = blame {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if ui.add(egui::Button::selectable(*blame, "Blame")).on_hover_text("Who last changed each line").clicked() {
                    *blame = true;
                }
                if ui.add(egui::Button::selectable(!*blame, "Diff")).on_hover_text("What this commit changed").clicked() {
                    *blame = false;
                }
            });
        }
    });
    ui.separator();
}

fn diff_body(ui: &mut egui::Ui, state: Option<&JobState<FileDiff>>, id_salt: impl std::hash::Hash + std::fmt::Debug) {
    let diff = match state {
        None | Some(JobState::Running(_)) => {
            ui.spinner();
            return;
        }
        Some(JobState::Failed(err)) => {
            ui.colored_label(ui.visuals().error_fg_color, err);
            return;
        }
        Some(JobState::Done(diff)) => diff,
    };
    if let Some(note) = &diff.note {
        ui.weak(note);
        return;
    }

    let font = FontId::monospace(12.5);
    let char_width = ui.painter().layout_no_wrap("0".repeat(10), font.clone(), Color32::WHITE).size().x / 10.0;
    let last_number = diff.lines.iter().filter_map(|l| l.old_no.max(l.new_no)).max().unwrap_or(1);
    let number_width = (last_number.to_string().len() as f32 + 1.0) * char_width;
    let text_x = number_width * 2.0 + char_width * 3.0;
    let content_width = text_x + (diff.max_chars as f32 + 2.0) * char_width;

    let visuals = ui.visuals();
    let text_color = visuals.text_color();
    let weak_color = visuals.weak_text_color();
    let palette = Palette::of(visuals);
    let row_height = fonts::row_height(ui.ctx(), Row::Code);

    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::both()
        .auto_shrink(false)
        .id_salt(id_salt)
        .show_rows(ui, row_height, diff.lines.len(), |ui, range| {
            let width = content_width.max(ui.available_width());
            ui.set_min_width(width);
            for line in &diff.lines[range] {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, row_height), Sense::hover());
                let painter = ui.painter_at(rect);
                let (background, marker) = match line.kind {
                    LineKind::Added => (Some(palette.diff_added_bg), "+"),
                    LineKind::Removed => (Some(palette.diff_removed_bg), "-"),
                    LineKind::Hunk => (Some(palette.diff_hunk_bg), ""),
                    LineKind::Context => (None, " "),
                };
                if let Some(fill) = background {
                    painter.rect_filled(rect, CornerRadius::ZERO, fill);
                }
                let cy = rect.center().y;
                let left = rect.left();
                for (number, right) in [(line.old_no, left + number_width), (line.new_no, left + number_width * 2.0)] {
                    if let Some(n) = number {
                        painter.text(Pos2::new(right, cy), Align2::RIGHT_CENTER, n.to_string(), font.clone(), weak_color);
                    }
                }
                painter.text(
                    Pos2::new(left + number_width * 2.0 + char_width, cy),
                    Align2::LEFT_CENTER,
                    marker,
                    font.clone(),
                    weak_color,
                );
                let at = Pos2::new(left + text_x, cy);
                if line.kind == LineKind::Hunk {
                    painter.text(at, Align2::LEFT_CENTER, &line.text, font.clone(), weak_color);
                } else {
                    code_view::paint_line(&painter, at, &line.text, diff.lang, line.state, &font, text_color, palette);
                }
            }
        });
}

/// The history's right-click menu for one commit. `is_head`: the commit is
/// HEAD (nothing to check out, cherry-pick or reset to); `writable`: no git
/// command is running.
fn commit_menu(ui: &mut egui::Ui, is_head: bool, writable: bool) -> Option<MenuPick> {
    let mut pick = None;
    if ui.button("Copy hash").clicked() {
        pick = Some(MenuPick::CopyHash);
    }
    if ui.button("Copy message").clicked() {
        pick = Some(MenuPick::CopyMessage);
    }
    ui.separator();
    ui.add_enabled_ui(writable, |ui| {
        if ui.add_enabled(!is_head, egui::Button::new("Check out…")).on_hover_text("A detached HEAD at this commit").clicked() {
            pick = Some(MenuPick::Op(CommitOp::Checkout));
        }
        if ui.button("New branch here…").clicked() {
            pick = Some(MenuPick::NewBranch);
        }
        if ui.button("New tag here…").clicked() {
            pick = Some(MenuPick::NewTag);
        }
        ui.separator();
        if ui.add_enabled(!is_head, egui::Button::new("Cherry-pick")).on_hover_text("Apply this commit on the current branch").clicked() {
            pick = Some(MenuPick::Op(CommitOp::CherryPick));
        }
        if ui.button("Revert").on_hover_text("A new commit that undoes this one").clicked() {
            pick = Some(MenuPick::Op(CommitOp::Revert));
        }
        ui.separator();
        ui.add_enabled_ui(!is_head, |ui| {
            ui.menu_button("Reset current branch to here", |ui| {
                for mode in ResetMode::ALL {
                    if ui.button(format!("{}…", mode.name())).on_hover_text(format!("Later commits {}", mode.keeps())).clicked() {
                        pick = Some(MenuPick::Op(CommitOp::Reset(mode)));
                    }
                }
            });
        });
    });
    if pick.is_some() {
        ui.close();
    }
    pick
}
