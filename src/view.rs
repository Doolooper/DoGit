//! The window: toolbar, the History mode (history with search, one file's
//! history, commit details and the diff or blame of one file), and the Changes (`changes.rs`) and
//! Stashes (`stashes.rs`) modes. Git work runs on GPUI's background threads.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gix::ObjectId;
use gpui::{
    AnyWindowHandle, App, ClickEvent, ClipboardItem, Context, DragMoveEvent, Entity, FocusHandle, Focusable, MouseButton, MouseDownEvent, Pixels, Point, ScrollHandle, ScrollStrategy,
    PathPromptOptions, SharedString, Task, UniformListScrollHandle, Window, anchored, deferred, div, prelude::*, px, relative, uniform_list,
};

use crate::badges::{BadgeRules, RowBadges};
use crate::blame_view;
use crate::branch_picker::{BranchPicker, PickerEvent};
use crate::changes::{Changes, Committed, ShowCommit, Stashed};
use crate::closing::{self, Closing};
use crate::commit_menu::{self, CommitEvent, CommitMenu};
use crate::compare::{self, Asked, Compared, Side, Way};
use crate::config::Config;
use crate::diff::{self, FileChange};
use crate::bisecting;
use crate::diff_view;
use crate::difftool;
use crate::field::{Changed, Field};
use crate::file_history;
use crate::find;
use crate::code_select::{self, CodeSelect, Selected as TextSelected};
use crate::find_bar::{self, FindBar};
use crate::files::{self, Files};
use crate::hotkey::Hotkey;
use crate::file_menu::{Ask, FileMenu, MenuEvent, Target};
use crate::git::{self, CommitText, RepoData};
use crate::graph::{self, Graph};
use crate::icons::{self, Icon};
use crate::instance::Request;
use crate::keys::{self, *};
use crate::look::{self, pt};
use crate::nav::{self, TreeCursor};
use crate::parts::{self, EdgeAt, WithScrollbar};
use crate::patches;
use crate::remote_view::{FetchEvent, Remote, Synced};
use crate::repos;
use crate::repo_picker::{RepoEvent, RepoPicker, Source};
use crate::filters;
use crate::search::{self, Query};
use crate::suggest::{self, Sources, Suggestion};
use crate::settings::{self, Settings, SettingsEvent};
use crate::gitlog_view::{Docking, GitLogView};
use crate::log_view::LogView;
use crate::rebase_view::{RebaseEvent, RebaseView};
use crate::reflog_view::{ReflogEvent, ReflogView};
use crate::remotes_view::{RemotesEvent, RemotesView};
use crate::shortcut_list::{Closed, ShortcutList};
use crate::shortcuts::{self, Action};
use crate::stashes::Stashes;
use crate::stop::Stop;
use crate::theme::{Theme, color};
use crate::title_bar;
use crate::tray::{Tray, TrayCommand};
use crate::watch::{self, GitDirs, Poll, RepoWatcher};

const ROW: f32 = 24.0;
/// The opacity of commits that do not match a search, when they are shown.
const DIMMED: f32 = 0.4;

struct Loaded {
    repo: Arc<RepoData>,
    graph: Graph,
    badges: HashMap<ObjectId, RowBadges>,
    /// The checked-out branch alone, shown instead of the whole history.
    line: Option<View>,
    /// One file's commits, shown instead of the whole history.
    file: Option<FileView>,
    /// The matches of a search, shown instead of what it searched.
    found: Option<Found>,
    /// How far the bisect in progress is.
    bisect: Option<bisecting::Progress>,
}

/// Part of the history.
struct View {
    /// Indices of the commits, ascending.
    commits: Vec<usize>,
    graph: Graph,
}

impl View {
    /// HEAD, its first parent, that one's, and so on: a single lane.
    fn line(repo: &RepoData) -> Option<Self> {
        let commits = graph::first_parent_line(&repo.commits, &repo.index_of, repo.head_id?);
        Some(Self { graph: graph::layout_subset(&repo.commits, &commits), commits })
    }
}

struct FileView {
    view: View,
    /// The commits that changed the file, with its path in each.
    paths: HashMap<ObjectId, String>,
}

impl FileView {
    /// Of those commits, the ones in the history that was read.
    fn new(repo: &RepoData, paths: HashMap<ObjectId, String>) -> Self {
        let mut commits: Vec<usize> = paths.keys().filter_map(|id| repo.index_of.get(id).copied()).collect();
        commits.sort_unstable();
        let graph = graph::layout_subset(&repo.commits, &commits);
        Self { view: View { commits, graph }, paths }
    }
}

struct Found {
    query: Query,
    /// The matches, as shown when only they are.
    view: View,
    /// The others are shown too, dimmed, and Enter goes from match to match.
    dim: bool,
}

impl Found {
    fn new(query: Query, commits: Vec<usize>, dim: bool) -> Self {
        Self { query, view: View { graph: Graph::dots(commits.len()), commits }, dim }
    }

    fn has(&self, commit: usize) -> bool {
        self.view.commits.binary_search(&commit).is_ok()
    }

    /// The same commits where they are in `new`, until the search has run again.
    fn moved(self, old: &RepoData, new: &RepoData) -> Self {
        let mut commits: Vec<usize> = self.view.commits.iter().filter_map(|&i| new.index_of.get(&old.commits[i].id).copied()).collect();
        commits.sort_unstable();
        Self::new(self.query, commits, self.dim)
    }
}

/// What is at the top of the history: the commit, and the row it is on.
type Place = (ObjectId, usize);

/// The file whose history is shown, or being read.
struct Following {
    path: String,
    /// The commits that changed a file below the folder `path`.
    folder: bool,
    /// Back from this commit, or from HEAD wherever it goes.
    from: Option<ObjectId>,
    error: Option<String>,
    /// The commits of its older names are still being read.
    more: bool,
}

impl Loaded {
    fn new(repo: RepoData, head_only: bool) -> Self {
        let graph = graph::layout(&repo.commits);
        let badges = BadgeRules::new(&repo).all(&repo.labels);
        let line = head_only.then(|| View::line(&repo)).flatten();
        let bisect = repo.bisect.as_ref().map(|state| bisecting::progress(state, &repo.commits, &repo.index_of));
        Self { repo: Arc::new(repo), graph, badges, line, file: None, found: None, bisect }
    }

    /// How many rows the history shows.
    fn rows(&self) -> usize {
        self.view().map_or(self.repo.commits.len(), |view| view.commits.len())
    }

    /// What is shown, if not the whole history.
    fn view(&self) -> Option<&View> {
        self.found.as_ref().filter(|found| !found.dim).map(|found| &found.view).or(self.unsearched())
    }

    /// What a search looks in, if not the whole history.
    fn unsearched(&self) -> Option<&View> {
        self.file.as_ref().map(|file| &file.view).or(self.line.as_ref())
    }

    /// The commit on a row.
    fn commit_at(&self, row: usize) -> Option<usize> {
        match self.view() {
            Some(view) => view.commits.get(row).copied(),
            None => (row < self.repo.commits.len()).then_some(row),
        }
    }

    /// The row a commit is on, if it is shown.
    fn row_of(&self, commit: usize) -> Option<usize> {
        match self.view() {
            Some(view) => view.commits.binary_search(&commit).ok(),
            None => Some(commit),
        }
    }

    fn graph(&self) -> &Graph {
        self.view().map_or(&self.graph, |view| &view.graph)
    }
}

enum State {
    Empty,
    Loading(PathBuf),
    Failed(String),
    Ready(Box<Loaded>),
}

/// The selected commit; its parts fill in as they are read.
struct Selected {
    /// Index into the repository's commits.
    commit: usize,
    text: Option<CommitText>,
    /// `None` until read.
    files: Option<Result<Files, String>>,
    diff: Option<diff_view::Read>,
    /// Read only while the blame is shown.
    blame: Option<blame_view::Read>,
    /// The files are those between two commits, not of `commit`: what was
    /// compared, without its files. `commit` is the newer side.
    compare: Option<Arc<Compared>>,
}

impl Selected {
    fn change(&self) -> Option<&FileChange> {
        self.files.as_ref()?.as_ref().ok()?.open()
    }
}

/// Selecting one commit after another blames only the one that is stayed on.
const BLAME_DELAY: Duration = Duration::from_millis(120);

fn can_blame(file: &FileChange) -> bool {
    file.new_id.is_some() && !file.is_submodule
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    History,
    Changes,
    Stashes,
}

/// The borders that can be dragged in the History mode.
#[derive(Clone, Copy)]
enum Split {
    Details,
    Diff,
}

pub struct DoGit {
    window: AnyWindowHandle,
    focus: FocusHandle,
    /// The file tree of the selected commit.
    files_focus: FocusHandle,
    /// In the History mode the keyboard is, or will be again, in that tree.
    in_files: bool,
    state: State,
    mode: Mode,
    /// The working copy; `None` without a repository, or for a bare one.
    changes: Option<Entity<Changes>>,
    /// There when `changes` is.
    stashes: Option<Entity<Stashes>>,
    /// There when `changes` is.
    remote: Option<Entity<Remote>>,
    branch_picker: Entity<BranchPicker>,
    repo_picker: Entity<RepoPicker>,
    file_menu: Entity<FileMenu>,
    commit_menu: Entity<CommitMenu>,
    settings: Entity<Settings>,
    shortcuts: Entity<ShortcutList>,
    log: Entity<LogView>,
    git_log: Entity<GitLogView>,
    rebase: Entity<RebaseView>,
    reflog: Entity<ReflogView>,
    remotes: Entity<RemotesView>,
    closing: Entity<Closing>,
    /// The icon in the menu bar or tray, where there is one.
    tray: Option<Tray>,
    hotkey: Option<Hotkey>,
    /// Waits for clicks there and for later launches.
    serving: Task<()>,
    /// The mouse was pressed on the empty part of the toolbar: moving it moves the window.
    /// On Windows the system does that itself.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    bar_pressed: bool,
    /// Select the commit HEAD is at when the history is read: a checkout moved it.
    to_head: bool,
    /// "Current branch only"; `Loaded::line` follows when it is worked out.
    head_only: bool,
    selected: Option<Selected>,
    search_open: bool,
    search_field: Entity<Field>,
    /// Search whole messages, not only their first line.
    search_messages: bool,
    /// What is typed must be found in the same case.
    search_case: bool,
    /// Show only the matches; else every commit, the others dimmed.
    only_matches: bool,
    history: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    /// The diff or blame, once it was clicked.
    diff_focus: FocusHandle,
    find: Entity<FindBar>,
    /// The text selected in the diff or blame.
    select: Entity<CodeSelect>,
    following: Option<Following>,
    /// The diff panel shows the file's blame instead.
    blame: bool,
    /// The file blamed last, whose place in the list is kept.
    blamed: Option<String>,
    blame_scroll: UniformListScrollHandle,
    /// The line of the blame the keys are on, while it has the keyboard.
    blame_at: Option<usize>,
    details_scroll: ScrollHandle,
    files_scroll: UniformListScrollHandle,
    /// In points at zoom 1.0.
    details_width: f32,
    diff_height: f32,
    places: look::Places,
    /// The jobs that read a repository, the line of its HEAD, the selection, a file's history, a
    /// blame, and that search. Replacing one drops its answer.
    loading: Task<()>,
    is_loading: bool,
    /// The running reload is for changes made elsewhere: nobody asked for it.
    by_itself: bool,
    /// The git folders that are watched, and the job that waits for changes there.
    watching: Option<(GitDirs, Task<()>)>,
    lining: Task<()>,
    reading: Task<()>,
    tracing: Task<()>,
    blaming: Task<()>,
    /// Counts the lines of the commit's files.
    counting: Task<()>,
    searching: Option<Task<()>>,
    /// While a search looks in the changes: how many commits it looked at, of how many.
    search_progress: Option<(usize, usize)>,
    /// Offered under the search box: the bytes a picked row replaces, and the rows.
    suggestions: (Range<usize>, Vec<Suggestion>),
    /// The row of them chosen with the arrows.
    suggested: Option<usize>,
    /// Esc put them away until the text changes.
    suggestions_closed: bool,
    /// What they are taken from, and the repository that was for.
    sources: Sources,
    sources_of: Option<usize>,
    reading_paths: Task<()>,
    started: Instant,
    timings: bool,
}

impl DoGit {
    /// `repos` reads the list of known repositories. Without a `path` the
    /// window to choose one opens.
    pub fn new(path: Option<PathBuf>, repos: Source, config: Config, started: Instant, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let diff_focus = cx.focus_handle();
        let search_field = cx.new(|cx| Field::new("Search, or author:, after:, before:, path:", false, cx));
        cx.subscribe(&search_field, |this, _, _: &Changed, cx| {
            this.suggestions_closed = false;
            this.suggest(cx);
            this.search(cx);
        })
        .detach();
        // Files change while another program has the keyboard.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_files(cx);
                this.settings.update(cx, Settings::refresh);
            }
        })
        .detach();
        // What had the keyboard is gone (a field, or the files of another repository):
        // without this, no shortcut would work until a click.
        cx.on_focus_lost(window, |this, window, cx| this.focus_mode(window, cx)).detach();
        let branch_picker = cx.new(BranchPicker::new);
        cx.subscribe_in(&branch_picker, window, |this, _, event: &PickerEvent, window, cx| match event {
            PickerEvent::Closed => this.picker_closed(window, cx),
            PickerEvent::CheckedOut => {
                this.to_head = true;
                this.close_file_history(cx);
                this.reload_history(cx);
            }
            PickerEvent::Changed => this.reload_history(cx),
            PickerEvent::Stopped => {
                this.to_head = true;
                this.reload_history(cx);
                this.show_mode(Mode::Changes, window, cx);
            }
            PickerEvent::Show(id) => this.show_commit(*id, None, window, cx),
            PickerEvent::Remotes => this.open_remotes(&ShowRemotes, window, cx),
            PickerEvent::Compare { id, name } => {
                let State::Ready(loaded) = &this.state else { return };
                let Some(head) = loaded.repo.head_id else { return };
                let current = Side::named(head, loaded.repo.head_branch.clone().unwrap_or_else(|| "HEAD".into()));
                this.compare(Asked { from: current, to: Side::named(*id, name.clone()), way: Way::Branch }, window, cx);
            }
        })
        .detach();
        let repo_picker = cx.new(|cx| RepoPicker::new(repos, cx));
        cx.subscribe_in(&repo_picker, window, |this, _, event: &RepoEvent, window, cx| match event {
            RepoEvent::Closed => this.picker_closed(window, cx),
            RepoEvent::Open(path) => this.load(path.clone(), cx),
        })
        .detach();
        let file_menu = cx.new(FileMenu::new);
        cx.subscribe_in(&file_menu, window, |this, _, event: &MenuEvent, window, cx| match event {
            MenuEvent::Closed => this.picker_closed(window, cx),
            MenuEvent::Blame if this.mode == Mode::Changes => this.with_changes(cx, |changes, cx| changes.show_blame(true, cx)),
            MenuEvent::Blame => this.show_blame(true, cx),
            MenuEvent::Discard => this.with_changes(cx, |changes, cx| changes.discard(window, cx)),
            MenuEvent::Ignore(pattern) => this.with_changes(cx, |changes, cx| changes.ignore(pattern.clone(), cx)),
            MenuEvent::CopyPatch if this.mode == Mode::Changes => this.with_changes(cx, |changes, cx| changes.copy_patch(cx)),
            MenuEvent::CopyPatch => this.copy_file_patch(cx),
            MenuEvent::DiffTool => this.open_in_diff_tool(&OpenDiffTool, window, cx),
            MenuEvent::History(path, folder) => {
                // From the commit it was asked in, or from HEAD in Changes.
                let from = if this.mode == Mode::History { this.selected_id() } else { None };
                this.show_history_of(path.clone(), *folder, from, window, cx);
            }
        })
        .detach();
        let commit_menu = cx.new(CommitMenu::new);
        cx.subscribe_in(&commit_menu, window, |this, _, event: &CommitEvent, window, cx| match event {
            CommitEvent::Closed => this.picker_closed(window, cx),
            CommitEvent::Done { moved } => {
                if *moved {
                    this.to_head = true;
                    this.close_file_history(cx);
                }
                this.reload_history(cx);
            }
            CommitEvent::Rebase { repo, base, changes } => {
                let (repo, base, changes) = (repo.clone(), base.clone(), changes.clone());
                this.rebase.update(cx, |rebase, cx| rebase.open(repo, base, changes, window, cx));
            }
            CommitEvent::Compare(asked) => this.compare(asked.clone(), window, cx),
        })
        .detach();
        let rebase = cx.new(RebaseView::new);
        cx.subscribe_in(&rebase, window, |this, _, event: &RebaseEvent, window, cx| match event {
            RebaseEvent::Closed => this.picker_closed(window, cx),
            RebaseEvent::Done => {
                this.to_head = true;
                this.close_file_history(cx);
                this.reload_history(cx);
            }
            RebaseEvent::Stopped => {
                this.to_head = true;
                this.close_file_history(cx);
                this.reload_history(cx);
                this.show_mode(Mode::Changes, window, cx);
            }
        })
        .detach();
        let reflog = cx.new(ReflogView::new);
        cx.subscribe_in(&reflog, window, |this, _, event: &ReflogEvent, window, cx| match event {
            ReflogEvent::Closed => this.picker_closed(window, cx),
            ReflogEvent::Show(id) => this.show_commit(*id, None, window, cx),
            ReflogEvent::Moved => {
                this.to_head = true;
                this.close_file_history(cx);
                this.reload_history(cx);
            }
            ReflogEvent::Branched => this.reload_history(cx),
        })
        .detach();
        let remotes = cx.new(RemotesView::new);
        cx.subscribe_in(&remotes, window, |this, _, event: &RemotesEvent, window, cx| match event {
            RemotesEvent::Closed => this.picker_closed(window, cx),
            // Its branches, to see and follow.
            RemotesEvent::Added => this.with_remote(cx, Remote::fetch),
            RemotesEvent::Changed => this.reload_history(cx),
        })
        .detach();
        let settings = cx.new(|cx| Settings::new(config, cx));
        cx.subscribe_in(&settings, window, |this, _, event: &SettingsEvent, window, cx| match event {
            SettingsEvent::Closed => this.picker_closed(window, cx),
            SettingsEvent::Shortcuts => this.show_shortcuts(&ShowShortcuts, window, cx),
            SettingsEvent::Log => this.show_log(window, cx),
            SettingsEvent::GitCommands => this.show_git_commands(&ShowGitCommands, window, cx),
            SettingsEvent::DiffOptions => this.reread_diffs(cx),
        })
        .detach();
        let shortcuts = cx.new(|cx| ShortcutList::new(settings.clone(), cx));
        cx.subscribe_in(&shortcuts, window, |this, _, _: &Closed, window, cx| this.picker_closed(window, cx)).detach();
        let log = cx.new(LogView::new);
        cx.subscribe_in(&log, window, |this, _, _: &Closed, window, cx| this.picker_closed(window, cx)).detach();
        let git_log = cx.new(GitLogView::new);
        cx.subscribe_in(&git_log, window, |this, _, _: &Closed, window, cx| this.picker_closed(window, cx)).detach();
        cx.subscribe_in(&git_log, window, |this, git_log, Docking(on): &Docking, window, cx| {
            this.settings.update(cx, |settings, cx| settings.set_dock_git_commands(*on, cx));
            git_log.update(cx, |log, cx| log.open(window, cx));
        })
        .detach();
        if look::dock_git_commands(cx) {
            git_log.update(cx, GitLogView::show);
        }
        let closing = cx.new(|cx| Closing::new(settings.clone(), cx));
        cx.subscribe_in(&closing, window, |this, _, closing::Closed(before): &closing::Closed, window, cx| match before {
            Some(before) => before.focus(window, cx),
            None => this.focus_mode(window, cx),
        })
        .detach();
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| this.closing.update(cx, |closing, cx| closing.may_close(window, cx))).unwrap_or(true)
        });
        // The tray's menu has the list.
        cx.observe(&repo_picker, |this, _, cx| this.update_tray(cx)).detach();
        // Its button has the number of problems.
        cx.observe_in(&settings, window, |_, _, window, cx| {
            // With another zoom the toolbar has another height.
            place_window_buttons(window, cx);
            cx.notify();
        })
        .detach();
        // The toolbar says what it does and did.
        cx.observe(&commit_menu, |_, _, cx| cx.notify()).detach();
        let window_handle = window.window_handle();
        let (focus, files_focus) = (cx.focus_handle(), cx.focus_handle());
        cx.on_focus(&focus, window, |this, _, _| this.in_files = false).detach();
        cx.on_focus(&files_focus, window, |this, _, _| this.in_files = true).detach();
        let select = cx.new(|cx| CodeSelect::new(diff_focus.clone(), false, cx));
        cx.observe(&select, |_, _, cx| cx.notify()).detach();
        // It would not stand out on the line of the blame, which has the same colour.
        cx.subscribe(&select, |this, _, _: &TextSelected, _| this.blame_at = None).detach();
        // The line of the blame is shown while the keys are there.
        cx.on_blur(&diff_focus, window, |this, _, cx| {
            this.blame_at = None;
            cx.notify();
        })
        .detach();
        focus.focus(window, cx);
        let mut this = Self {
            focus,
            files_focus,
            in_files: false,
            state: State::Empty,
            mode: Mode::History,
            changes: None,
            stashes: None,
            remote: None,
            branch_picker,
            repo_picker,
            file_menu,
            commit_menu,
            settings,
            shortcuts,
            log,
            git_log,
            rebase,
            reflog,
            remotes,
            closing,
            tray: None,
            hotkey: None,
            serving: Task::ready(()),
            bar_pressed: false,
            window: window_handle,
            to_head: false,
            head_only: false,
            selected: None,
            search_open: false,
            search_messages: false,
            search_case: false,
            only_matches: true,
            search_field,
            history: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            find: cx.new(|cx| FindBar::new(diff_focus.clone(), cx)),
            select,
            diff_focus,
            following: None,
            blame: false,
            blamed: None,
            blame_scroll: UniformListScrollHandle::new(),
            blame_at: None,
            details_scroll: ScrollHandle::new(),
            files_scroll: UniformListScrollHandle::new(),
            details_width: 380.0,
            diff_height: 300.0,
            places: look::Places::new(cx),
            loading: Task::ready(()),
            is_loading: false,
            by_itself: false,
            watching: None,
            lining: Task::ready(()),
            reading: Task::ready(()),
            tracing: Task::ready(()),
            blaming: Task::ready(()),
            counting: Task::ready(()),
            searching: None,
            search_progress: None,
            suggestions: (0..0, Vec::new()),
            suggested: None,
            suggestions_closed: false,
            sources: Sources::default(),
            sources_of: None,
            reading_paths: Task::ready(()),
            started,
            timings: std::env::var_os("DOGIT_TIMINGS").is_some(),
        };
        match path {
            Some(path) => this.load(path, cx),
            None => this.open(&Open, window, cx),
        }
        this
    }

    /// Take on the tray, the key for any app and what later launches ask; `woken` tells when there is something.
    #[allow(clippy::too_many_arguments)]
    pub fn serve(&mut self, tray: Option<Tray>, hotkey: Option<Hotkey>, requests: Option<Receiver<Request>>, woken: async_channel::Receiver<()>, window: &mut Window, cx: &mut Context<Self>) {
        self.closing.update(cx, |closing, cx| closing.set_tray(tray.is_some(), cx));
        self.tray = tray;
        self.update_tray(cx);
        self.hotkey = hotkey;
        self.update_hotkey(cx);
        // The config may have another key now.
        cx.observe(&self.settings, |this, _, cx| this.update_hotkey(cx)).detach();
        self.serving = cx.spawn_in(window, async move |this, cx| {
            while woken.recv().await.is_ok() {
                let looked = this.update_in(cx, |this, window, cx| {
                    let mut asked = this.tray.as_mut().map_or(Vec::new(), Tray::poll);
                    asked.extend(requests.iter().flat_map(Receiver::try_iter).map(|request| match request {
                        Request::Show => TrayCommand::Show,
                        Request::Open(path) => TrayCommand::Open(path),
                    }));
                    if this.hotkey.as_ref().is_some_and(Hotkey::poll) {
                        asked.push(TrayCommand::Show);
                    }
                    for command in asked {
                        this.asked_outside(command, window, cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        });
    }

    /// Started at sign-in, without showing the window.
    pub fn started_hidden(&self, cx: &mut Context<Self>) {
        self.closing.update(cx, |closing, _| closing.started_hidden());
    }

    /// Let the settings menu change whether DoGit starts at sign-in, once `now` says whether it does.
    pub fn offer_sign_in(&self, now: Task<bool>, set: impl Fn(bool) -> Result<(), String> + 'static, cx: &mut Context<Self>) {
        let settings = self.settings.downgrade();
        cx.spawn(async move |_, cx| {
            let now = now.await;
            settings.update(cx, |settings, cx| settings.offer_sign_in(now, set, cx)).ok();
        })
        .detach();
    }

    /// The menu of the tray, or a later launch, wants something.
    fn asked_outside(&mut self, command: TrayCommand, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            TrayCommand::Show => self.come_forward(window, cx),
            TrayCommand::Open(path) => {
                self.come_forward(window, cx);
                // As its button in the toolbar, not during a fetch, pull or push.
                if !self.is_syncing(cx) {
                    let current = self.path().map(Path::to_path_buf);
                    self.repo_picker.update(cx, |picker, cx| picker.open_from_outside(&path, current, window, cx));
                }
            }
            TrayCommand::Fetch => self.with_remote(cx, Remote::fetch),
            TrayCommand::Quit => cx.quit(),
        }
    }

    /// Show the window, from the tray or behind others.
    pub fn come_forward(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.closing.update(cx, |closing, cx| closing.show(window, cx));
    }

    /// The repository shown or being read.
    fn path(&self) -> Option<&Path> {
        match &self.state {
            State::Ready(loaded) => Some(&loaded.repo.path),
            State::Loading(path) => Some(path),
            State::Empty | State::Failed(_) => None,
        }
    }

    fn update_hotkey(&mut self, cx: &mut Context<Self>) {
        let bindings = keys::bindings(Action::ShowWindow, cx);
        if let Some(problems) = self.hotkey.as_mut().and_then(|hotkey| hotkey.set(bindings)) {
            self.settings.update(cx, |settings, cx| settings.set_hotkey_problems(problems, cx));
        }
    }

    fn update_tray(&mut self, cx: &mut Context<Self>) {
        let name = self.path().map_or("DoGit".into(), |path| format!("DoGit · {}", repos::display_name(path)));
        if let Some(tray) = &mut self.tray {
            tray.set_repos(self.repo_picker.read(cx).known());
            tray.set_tooltip(&name);
        }
    }

    fn timing(&self, what: &str) {
        if self.timings {
            eprintln!("{what}: {:.0} ms", self.started.elapsed().as_secs_f64() * 1000.0);
        }
    }

    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // Keep showing the history while it is read again, and reuse its commits.
        let previous = match &self.state {
            State::Ready(loaded) if loaded.repo.path == path => Some(Arc::clone(&loaded.repo)),
            _ => None,
        };
        if previous.is_none() {
            self.state = State::Loading(path.clone());
            self.selected = None;
            self.changes = None;
            self.stashes = None;
            self.remote = None;
            self.watching = None;
            self.search_open = false;
            self.following = None;
            self.tracing = Task::ready(());
            self.to_head = false;
            self.close_pickers(cx);
            self.commit_menu.update(cx, |menu, cx| menu.forget(cx));
        }
        self.is_loading = true;
        self.by_itself = false;
        let head_only = self.head_only;
        let job = cx.background_spawn(async move {
            let repo = match previous {
                Some(previous) => git::reload(&previous),
                None => git::load(&path),
            };
            repo.map(|repo| Loaded::new(repo, head_only))
        });
        self.loading = cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                this.loaded(result, cx);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn loaded(&mut self, result: anyhow::Result<Loaded>, cx: &mut Context<Self>) {
        self.is_loading = false;
        let previous = self.selected_id();
        let mut loaded = match result {
            Ok(loaded) => loaded,
            // Perhaps in the middle of what git does there. Keep what is shown:
            // a message may be half written, and the next change reads it again.
            Err(_) if std::mem::take(&mut self.by_itself) => return,
            Err(error) => {
                self.state = State::Failed(format!("{error:#}"));
                self.selected = None;
                self.changes = None;
                self.stashes = None;
                self.remote = None;
                self.watching = None;
                return;
            }
        };
        self.timing("history ready");
        if matches!(self.state, State::Loading(_)) {
            self.repo_picker.read(cx).record_open(&loaded.repo.path);
        }
        let commit = previous.and_then(|id| loaded.repo.index_of.get(&id).copied());
        if self.changes.is_none() && loaded.repo.handle.to_thread_local().workdir().is_some() {
            let (path, handle) = (loaded.repo.path.clone(), loaded.repo.handle.clone());
            let changes = cx.new(|cx| Changes::new(path.clone(), handle.clone(), cx));
            cx.subscribe(&changes, |this, _, _: &Committed, cx| this.reload_history(cx)).detach();
            cx.subscribe(&changes, |this, _, _: &Stashed, cx| this.with_stashes(cx, |stashes, cx| stashes.refresh(cx))).detach();
            // Opening the menu takes the keyboard, which needs the window.
            cx.subscribe(&changes, |this, _, Ask(target, position): &Ask, cx| {
                let (menu, target, position) = (this.file_menu.clone(), target.clone(), *position);
                this.window.update(cx, |_, window, cx| menu.update(cx, |menu, cx| menu.open(target, position, window, cx))).ok();
            })
            .detach();
            // After this update, as switching the mode needs the window.
            cx.subscribe(&changes, |this, _, ShowCommit(id, path): &ShowCommit, cx| {
                let (window, view, id, path) = (this.window, cx.entity(), *id, path.clone());
                cx.defer(move |cx| {
                    window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.show_commit(id, Some(path), window, cx))).ok();
                });
            })
            .detach();
            let remote = cx.new(|cx| Remote::new(path.clone(), changes.clone(), cx));
            cx.subscribe(&remote, |this, _, event: &FetchEvent, cx| match event {
                FetchEvent::Default(kind) => this.settings.update(cx, |settings, cx| settings.set_fetch(*kind, cx)),
                FetchEvent::MenuClosed => {
                    let (window, view) = (this.window, cx.entity());
                    cx.defer(move |cx| {
                        window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.picker_closed(window, cx))).ok();
                    });
                }
            })
            .detach();
            cx.subscribe(&remote, |this, _, _: &Synced, cx| {
                this.reload_history(cx);
                // A pull may have stashed changes (`pull.autostash`) and kept them.
                this.with_stashes(cx, |stashes, cx| stashes.refresh(cx));
            })
            .detach();
            // Why it failed is shown here, and no other repository opens while it runs.
            cx.observe(&remote, |_, _, cx| cx.notify()).detach();
            self.remote = Some(remote);
            let stashes = cx.new(|cx| {
                let mut stashes = Stashes::new(path, handle, changes.clone(), cx);
                stashes.set_visible(self.mode == Mode::Stashes, cx);
                stashes
            });
            // The toolbar shows how many files are changed and how many stashes there are.
            cx.observe(&changes, |_, _, cx| cx.notify()).detach();
            cx.observe(&stashes, |_, _, cx| cx.notify()).detach();
            self.changes = Some(changes);
            self.stashes = Some(stashes);
        }
        let place = self.place(cx);
        // Show what is known of the file's history and the search until they are read again.
        if let State::Ready(old) = &mut self.state {
            if self.following.is_some() {
                loaded.file = old.file.take().map(|file| FileView::new(&loaded.repo, file.paths));
            }
            loaded.found = old.found.take().map(|found| found.moved(&old.repo, &loaded.repo));
        }
        // It may have been switched while the history was read.
        if !self.head_only {
            loaded.line = None;
        }
        let no_line = loaded.line.is_none();
        self.state = State::Ready(Box::new(loaded));
        self.update_tray(cx);
        self.lining = Task::ready(());
        self.keep_place(place, cx);
        match (&mut self.selected, commit) {
            // The same commit, perhaps further down: what was read of it still holds.
            (Some(selected), Some(commit)) => selected.commit = commit,
            _ => self.selected = None,
        }
        if std::mem::take(&mut self.to_head)
            && let Some(head) = self.head_commit()
        {
            self.select(head, cx);
        }
        self.select_one(place, cx);
        self.search_again(cx);
        self.read_file_history(false, cx);
        self.watch(cx);
        if self.head_only && no_line {
            self.read_line(cx);
        }
    }

    /// "Current branch only" is for the history, but not for one file's.
    fn can_limit(&self) -> bool {
        self.mode == Mode::History && self.following.is_none() && matches!(self.state, State::Ready(_))
    }

    fn toggle_head_only(&mut self, cx: &mut Context<Self>) {
        if self.can_limit() {
            self.set_head_only(!self.head_only, cx);
        }
    }

    /// Show the checked-out branch alone, or the whole history again.
    fn set_head_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.head_only = on;
        if on {
            self.read_line(cx);
        } else {
            self.lining = Task::ready(());
            self.show_line(None, cx);
        }
        cx.notify();
    }

    fn read_line(&mut self, cx: &mut Context<Self>) {
        // Else it comes with the history.
        let State::Ready(loaded) = &self.state else { return };
        let repo = Arc::clone(&loaded.repo);
        let job = cx.background_spawn(async move { View::line(&repo) });
        self.lining = cx.spawn(async move |this, cx| {
            let line = job.await;
            this.update(cx, |this, cx| this.show_line(line, cx)).ok();
        });
    }

    fn show_line(&mut self, line: Option<View>, cx: &mut Context<Self>) {
        let place = self.place(cx);
        let State::Ready(loaded) = &mut self.state else { return };
        loaded.line = line;
        self.other_commits(place, cx);
    }

    /// The history shows other commits than before: search in those, and keep
    /// the selected one in view, or what was at the top. Takes HEAD when the
    /// selected commit is not among them.
    fn other_commits(&mut self, place: Option<Place>, cx: &mut Context<Self>) {
        cx.notify();
        self.search(cx);
        let State::Ready(loaded) = &self.state else { return };
        if self.searching.is_some() || loaded.found.is_some() {
            return;
        }
        let was_at = place.and_then(|(id, _)| loaded.repo.index_of.get(&id).copied());
        if self.selected.is_some() {
            self.show_selected(cx);
        } else if was_at.is_some_and(|commit| loaded.row_of(commit).is_some()) {
            self.keep_place(place, cx);
        } else {
            self.history.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    /// Scroll to the selected commit, or select HEAD when the history does not show that commit.
    fn show_selected(&mut self, cx: &mut Context<Self>) {
        let (State::Ready(loaded), Some(selected)) = (&self.state, &self.selected) else { return };
        if loaded.row_of(selected.commit).is_some() {
            self.scroll_to_selected();
        } else if let Some(head) = self.head_commit() {
            self.select(head, cx);
        }
    }

    /// Select a commit if none is, as in a repository just opened, or when the
    /// selected one is gone: the first in view, which is `place` or the newest.
    fn select_one(&mut self, place: Option<Place>, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        if self.selected.is_some() {
            return;
        }
        let in_view = place.and_then(|(id, _)| loaded.repo.index_of.get(&id).copied()).filter(|&commit| loaded.row_of(commit).is_some());
        if let Some(commit) = in_view.or_else(|| loaded.commit_at(0)) {
            self.select(commit, cx);
        }
    }

    /// What is at the top of the history, unless that is its start: new commits show there.
    fn place(&self, cx: &App) -> Option<Place> {
        let State::Ready(loaded) = &self.state else { return None };
        let down = -self.history.0.borrow().base_handle.offset().y;
        let row = (down / look::scaled(ROW, cx)) as usize;
        let commit = loaded.commit_at(row).filter(|_| down > px(0.0))?;
        Some((loaded.repo.commits[commit].id, row))
    }

    /// Scroll so that what was at the top is there again, if it is still shown.
    fn keep_place(&self, place: Option<Place>, cx: &App) {
        let (State::Ready(loaded), Some((id, before))) = (&self.state, place) else { return };
        let Some(row) = loaded.repo.index_of.get(&id).and_then(|&commit| loaded.row_of(commit)) else { return };
        let list = self.history.0.borrow().base_handle.clone();
        let offset = list.offset();
        list.set_offset(Point::new(offset.x, offset.y - look::scaled(ROW, cx) * (row as f32 - before as f32)));
    }

    /// Watch the git folder, to show what is done in a terminal or an editor.
    fn watch(&mut self, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let dirs = GitDirs::of(&loaded.repo.handle.to_thread_local());
        // GPUI's tests allow no other threads: they bring their own changes to `follow`.
        if cfg!(test) || self.watching.as_ref().is_some_and(|(watched, _)| *watched == dirs) {
            return;
        }
        let (wake, woken) = async_channel::bounded(1);
        // When it is full, the window has yet to look.
        let watcher = RepoWatcher::new(dirs.clone(), move |_| {
            let _ = wake.try_send(());
        });
        self.watching = watcher.map(|watcher| (dirs, self.follow(move |can_act| watcher.poll(can_act), woken, cx)));
    }

    /// Look at what `poll` has collected whenever `woken`, once that is ready.
    fn follow(&self, poll: impl Fn(bool) -> Poll + 'static, woken: async_channel::Receiver<()>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while woken.recv().await.is_ok() {
                let mut wait = Some(watch::QUIET);
                while let Some(time) = wait {
                    cx.background_executor().timer(time).await;
                    let next = this.update(cx, |this, cx| match poll(this.can_refresh(cx)) {
                        Poll::Idle => None,
                        Poll::Wait(time) => Some(time),
                        Poll::Ready(changes) => {
                            this.changed_elsewhere(changes, cx);
                            None
                        }
                    });
                    let Ok(next) = next else { return };
                    wait = next;
                }
            }
        })
    }

    /// Not while a repository is read or a git command runs here, which is followed by a reload.
    fn can_refresh(&self, cx: &App) -> bool {
        let busy = self.changes.as_ref().is_some_and(|changes| changes.read(cx).is_busy());
        !(self.is_loading || busy || self.is_syncing(cx) || self.commit_menu.read(cx).is_running())
    }

    fn changed_elsewhere(&mut self, changes: watch::Changes, cx: &mut Context<Self>) {
        if changes.history {
            self.reload_history(cx);
            self.by_itself = true;
        }
        if changes.history || changes.status {
            self.with_changes(cx, |changes, cx| changes.refresh(cx));
        }
        if changes.stash {
            self.with_stashes(cx, |stashes, cx| stashes.refresh(cx));
        }
    }

    fn head_commit(&self) -> Option<usize> {
        let State::Ready(loaded) = &self.state else { return None };
        loaded.repo.index_of.get(&loaded.repo.head_id?).copied()
    }

    /// Show a commit in the history, out of a search that hides it, with the
    /// file at `path` open.
    fn show_commit(&mut self, id: ObjectId, path: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(&commit) = loaded.repo.index_of.get(&id) else { return };
        self.show_mode(Mode::History, window, cx);
        self.go_to(commit, path, cx);
        self.scroll_to_selected();
    }

    /// Select a commit, out of a search, a file's history or the checked-out
    /// branch when that leaves it out, with the file at `path` open.
    fn go_to(&mut self, commit: usize, path: Option<String>, cx: &mut Context<Self>) {
        let hidden = |this: &Self| matches!(&this.state, State::Ready(loaded) if loaded.row_of(commit).is_none());
        let was_hidden = hidden(self);
        if was_hidden && self.search_open {
            self.search_open = false;
            self.search(cx);
        }
        if hidden(self) {
            self.close_file_history(cx);
        }
        if hidden(self) {
            self.set_head_only(false, cx);
        }
        self.select_at(commit, path, cx);
        if was_hidden {
            self.scroll_to_selected();
        }
    }

    /// Show only the commits that changed the file at `path`, across renames,
    /// or with `folder` those that changed a file below it.
    fn show_history_of(&mut self, path: String, folder: bool, from: Option<ObjectId>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_mode(Mode::History, window, cx);
        if self.search_open {
            self.search_open = false;
            self.search(cx);
        }
        self.in_files = false;
        self.focus_mode(window, cx);
        self.following = Some(Following { path, folder, from, error: None, more: false });
        self.read_file_history(true, cx);
        cx.notify();
    }

    /// `opened` when it was just asked for, not read again after a reload.
    fn read_file_history(&mut self, opened: bool, cx: &mut Context<Self>) {
        let (State::Ready(loaded), Some(following)) = (&self.state, &self.following) else { return };
        let Some(from) = following.from.or(loaded.repo.head_id) else { return };
        let (repo, path, folder) = (loaded.repo.path.clone(), following.path.clone(), following.folder);
        // The newer names' commits come first, while the older names are read.
        let (parts, arrive) = async_channel::unbounded();
        let job = cx.background_spawn(async move {
            if folder {
                drop(parts);
                return file_history::folder_log(&repo, from, &path);
            }
            file_history::log_in_parts(&repo, from, &path, |so_far| parts.try_send(so_far.to_vec()).is_ok())
        });
        self.tracing = cx.spawn(async move |this, cx| {
            let mut opened = opened;
            while let Ok(part) = arrive.recv().await {
                if this.update(cx, |this, cx| this.file_history_read(Ok(part), opened, true, cx)).is_err() {
                    return;
                }
                opened = false;
            }
            let result = job.await;
            this.update(cx, |this, cx| this.file_history_read(result, opened, false, cx)).ok();
        });
    }

    /// `more` when these are the commits of its newer names only.
    fn file_history_read(&mut self, result: anyhow::Result<Vec<(ObjectId, String)>>, opened: bool, more: bool, cx: &mut Context<Self>) {
        let (State::Ready(loaded), Some(following)) = (&mut self.state, &mut self.following) else { return };
        cx.notify();
        following.more = more;
        let paths = match result {
            Ok(commits) => commits.into_iter().collect(),
            Err(error) => {
                following.error = Some(format!("{error:#}"));
                return;
            }
        };
        following.error = None;
        let file = FileView::new(&loaded.repo, paths);
        let place = self.place(cx);
        let State::Ready(loaded) = &mut self.state else { return };
        let file = loaded.file.insert(file);
        if self.search_open {
            return if opened { self.search(cx) } else { self.search_again(cx) };
        }
        // Keep the selected commit if it changed the file, else take the first that did.
        let kept = self.selected.as_ref().map(|s| s.commit).filter(|commit| file.view.commits.binary_search(commit).is_ok());
        let first = file.view.commits.first().copied();
        // Selecting opens the file in the commit.
        if let Some(commit) = kept.filter(|_| opened).or(first.filter(|_| kept.is_none())) {
            self.select(commit, cx);
        }
        if opened {
            self.scroll_to_selected();
        } else {
            self.keep_place(place, cx);
        }
    }

    /// Back to the history it was opened from, with the same commit selected.
    fn close_file_history(&mut self, cx: &mut Context<Self>) {
        if self.following.take().is_none() {
            return;
        }
        self.tracing = Task::ready(());
        let place = self.place(cx);
        if let State::Ready(loaded) = &mut self.state {
            loaded.file = None;
        }
        self.other_commits(place, cx);
    }

    fn show_blame(&mut self, blame: bool, cx: &mut Context<Self>) {
        self.blame = blame;
        if blame && self.selected.as_ref().is_some_and(|s| s.blame.is_none()) {
            self.read_blame(Duration::ZERO, cx);
        }
        cx.notify();
    }

    /// Read the blame of the selected file, as it is in the selected commit.
    fn read_blame(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let (State::Ready(loaded), Some(selected)) = (&self.state, &self.selected) else { return };
        let Some(file) = selected.change().filter(|file| can_blame(file)) else { return };
        let (repo, at, path) = (loaded.repo.path.clone(), loaded.repo.commits[selected.commit].id, file.path.clone());
        if self.blamed.as_ref() != Some(&path) {
            self.blame_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
            self.blamed = Some(path.clone());
            self.blame_at = None;
        }
        self.blaming = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let result = cx.background_spawn(async move { file_history::blame(&repo, Some(at), &path) }).await;
            this.update(cx, |this, cx| {
                if let Some(selected) = &mut this.selected {
                    selected.blame = Some(result.map(Arc::new).map_err(|e| format!("{e:#}")));
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// The blame that is shown, once read.
    fn shown_blame(&self) -> Option<Arc<file_history::Blame>> {
        match &self.selected.as_ref()?.blame {
            Some(Ok(blame)) if self.blame => Some(Arc::clone(blame)),
            _ => None,
        }
    }

    /// Move the blame's line `by` lines.
    fn step_blame(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(blame) = self.shown_blame() {
            self.blame_at = blame_view::step(&blame, self.blame_at, by, &self.blame_scroll);
            cx.notify();
        }
    }

    /// Enter in the blame: the commit that last changed the line.
    fn open_blame_line(&mut self, cx: &mut Context<Self>) {
        let (Some(blame), State::Ready(loaded)) = (self.shown_blame(), &self.state) else { return };
        let path = self.blamed.clone();
        if let Some(&commit) = blame_view::commit_of(&blame, self.blame_at).and_then(|id| loaded.repo.index_of.get(&id)) {
            self.go_to(commit, path, cx);
        }
    }

    /// The menu of a commit, which is selected.
    fn open_commit_menu(&mut self, commit: usize, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.select(commit, cx);
        let State::Ready(loaded) = &self.state else { return };
        let target = commit_menu::Target { repo: Arc::clone(&loaded.repo), commit, changes: self.changes.clone() };
        self.commit_menu.update(cx, |menu, cx| menu.open(target, position, window, cx));
    }

    /// The branch window, at the ref `at` or the current branch.
    fn open_branches(&mut self, at: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let (repo, changes) = (Arc::clone(&loaded.repo), self.changes.clone());
        self.close_open(cx);
        self.close_pickers(cx);
        self.branch_picker.update(cx, |picker, cx| picker.open(&repo, changes, at, window, cx));
    }

    /// Close the dialogs and menus of the modes.
    fn close_open(&self, cx: &mut Context<Self>) {
        self.with_changes(cx, |changes, _| changes.close_open());
        self.with_stashes(cx, |stashes, _| stashes.close_open());
        self.with_remote(cx, Remote::close_open);
    }

    /// Ask what to stash: in the Stashes mode there, from elsewhere in Changes.
    fn ask_stash(&mut self, _: &StashChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.close_open(cx);
        self.close_pickers(cx);
        if self.mode == Mode::History {
            self.show_mode(Mode::Changes, window, cx);
        }
        // Once the one that closed has given the keyboard back.
        cx.defer_in(window, |this, window, cx| match this.mode {
            Mode::Stashes => this.with_stashes(cx, |stashes, cx| stashes.ask_push(window, cx)),
            _ => this.with_changes(cx, |changes, cx| changes.ask_stash(window, cx)),
        });
    }

    fn choose_push(&mut self, _: &PushTo, window: &mut Window, cx: &mut Context<Self>) {
        self.close_open(cx);
        self.close_pickers(cx);
        // Once the one that closed has given the keyboard back.
        cx.defer_in(window, |this, window, cx| this.with_remote(cx, |remote, cx| remote.choose(window, cx)));
    }

    fn close_pickers(&self, cx: &mut Context<Self>) {
        self.branch_picker.update(cx, |picker, cx| picker.close(cx));
        self.repo_picker.update(cx, |picker, cx| picker.close(cx));
        self.file_menu.update(cx, |menu, cx| menu.close(cx));
        self.commit_menu.update(cx, |menu, cx| menu.close(cx));
        self.settings.update(cx, Settings::close);
        self.shortcuts.update(cx, ShortcutList::close);
        self.log.update(cx, LogView::close);
        self.git_log.update(cx, GitLogView::close);
        self.rebase.update(cx, RebaseView::close);
        self.reflog.update(cx, ReflogView::close);
        self.remotes.update(cx, RemotesView::close);
    }

    fn open_remotes(&mut self, _: &ShowRemotes, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let path = loaded.repo.path.clone();
        self.close_open(cx);
        self.close_pickers(cx);
        self.remotes.update(cx, |remotes, cx| remotes.open(path, window, cx));
    }

    /// Ask for a patch file, then apply it in the working copy.
    fn apply_patch(&mut self, _: &ApplyPatch, window: &mut Window, cx: &mut Context<Self>) {
        let Some(changes) = self.changes.clone() else { return };
        self.close_open(cx);
        self.close_pickers(cx);
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Apply".into()) };
        let paths = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(file) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| {
                // Its result shows in Changes.
                this.show_mode(Mode::Changes, window, cx);
                changes.update(cx, |changes, cx| changes.apply_patch(file, cx));
            })
            .ok();
        })
        .detach();
    }

    fn open_reflog(&mut self, _: &UndoHistory, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let repo = Arc::clone(&loaded.repo);
        self.close_open(cx);
        self.close_pickers(cx);
        let changes = self.changes.clone();
        self.reflog.update(cx, |reflog, cx| reflog.open(repo, changes, window, cx));
    }

    fn show_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_open(cx);
        self.close_pickers(cx);
        self.log.update(cx, |log, cx| log.open(window, cx));
    }

    fn show_git_commands(&mut self, _: &ShowGitCommands, window: &mut Window, cx: &mut Context<Self>) {
        // The docked panel: shown and given the keyboard, or hidden when it has it.
        if look::dock_git_commands(cx) {
            let log = self.git_log.read(cx);
            if log.is_shown() && log.has_focus(window, cx) {
                self.git_log.update(cx, GitLogView::hide);
            } else {
                self.git_log.update(cx, |log, cx| log.open(window, cx));
            }
            return;
        }
        self.close_open(cx);
        self.close_pickers(cx);
        self.git_log.update(cx, |log, cx| log.open(window, cx));
    }

    fn show_shortcuts(&mut self, _: &ShowShortcuts, window: &mut Window, cx: &mut Context<Self>) {
        self.close_open(cx);
        self.close_pickers(cx);
        self.shortcuts.update(cx, |list, cx| list.open(window, cx));
    }

    fn zoom(&self, steps: Option<f32>, cx: &mut Context<Self>) {
        self.settings.update(cx, |settings, cx| settings.zoom(steps, cx));
    }

    fn toggle_whitespace(&self, cx: &mut Context<Self>) {
        let on = !look::diff_options(cx).ignore_space;
        self.settings.update(cx, |settings, cx| settings.set_ignore_whitespace(on, cx));
    }

    fn toggle_whole_file(&self, cx: &mut Context<Self>) {
        let on = !look::diff_options(cx).whole;
        self.settings.update(cx, |settings, cx| settings.set_whole_file(on, cx));
    }

    fn toggle_side_by_side(&self, cx: &mut Context<Self>) {
        let on = !look::side_by_side(cx);
        self.settings.update(cx, |settings, cx| settings.set_side_by_side(on, cx));
    }

    fn toggle_word_wrap(&self, cx: &mut Context<Self>) {
        let on = !look::word_wrap(cx);
        self.settings.update(cx, |settings, cx| settings.set_word_wrap(on, cx));
    }

    /// Whitespace is ignored now, or no more, or the whole file is shown or
    /// not: the diffs shown are read again.
    fn reread_diffs(&mut self, cx: &mut Context<Self>) {
        let open = self.selected.as_ref().and_then(|selected| selected.files.as_ref()?.as_ref().ok()?.open().cloned());
        if let Some(change) = open {
            self.read_diff(change, cx);
        }
        if let Some(changes) = &self.changes {
            changes.update(cx, |changes, cx| changes.reread_diff(cx));
        }
        if let Some(stashes) = &self.stashes {
            stashes.update(cx, |stashes, cx| stashes.reread_diff(cx));
        }
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.close_open(cx);
        self.close_pickers(cx);
        self.settings.update(cx, |settings, cx| settings.open(window, cx));
    }

    /// Take the keyboard back, unless the other window opened in its place.
    fn picker_closed(&self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.branch_picker.read(cx).is_open() || self.repo_picker.read(cx).is_open() || self.file_menu.read(cx).is_open();
        if !open && !self.commit_menu.read(cx).is_open() && !self.settings.read(cx).is_open() && !self.shortcuts.read(cx).is_open() && !self.log.read(cx).is_open() && !self.git_log.read(cx).is_open(cx) && !self.rebase.read(cx).is_open() && !self.reflog.read(cx).is_open() && !self.remotes.read(cx).is_open() {
            self.focus_mode(window, cx);
        }
    }

    fn selected_id(&self) -> Option<ObjectId> {
        let State::Ready(loaded) = &self.state else { return None };
        Some(loaded.repo.commits.get(self.selected.as_ref()?.commit)?.id)
    }

    fn select(&mut self, commit: usize, cx: &mut Context<Self>) {
        self.select_at(commit, None, cx);
    }

    /// Select a commit and open its file at `path`, or the one whose history
    /// is shown, or its first.
    fn select_at(&mut self, commit: usize, path: Option<String>, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(info) = loaded.repo.commits.get(commit) else { return };
        let (id, handle) = (info.id, loaded.repo.handle.clone());
        if let Some(row) = loaded.row_of(commit) {
            self.history.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.selected = Some(Selected { commit, text: None, files: None, diff: None, blame: None, compare: None });
        self.details_scroll.set_offset(Point::default());
        self.files_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.blaming = Task::ready(());
        self.counting = Task::ready(());
        let job = cx.background_spawn(async move {
            let repo = handle.to_thread_local();
            (git::commit_text(&repo, id), diff::commit_changes(&repo, id))
        });
        self.reading = cx.spawn(async move |this, cx| {
            let (text, files) = job.await;
            this.update(cx, |this, cx| {
                let (State::Ready(loaded), Some(selected)) = (&this.state, &mut this.selected) else { return };
                selected.text = text.ok();
                selected.files = Some(files.map(Files::new).map_err(|e| format!("{e:#}")));
                let path = path.as_ref().or_else(|| loaded.file.as_ref()?.paths.get(&id));
                let is_it = |file: &FileChange| path == Some(&file.path) || path.is_some() && path == file.old_path.as_ref();
                if let Some(Ok(files)) = &selected.files
                    && !files.all().is_empty()
                {
                    let at = files.all().iter().position(is_it).unwrap_or(0);
                    this.select_file(at, cx);
                    this.count_lines(cx);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Show the files and diffs between two commits in place of a commit's,
    /// with the newer one selected.
    fn compare(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(&commit) = loaded.repo.index_of.get(&asked.to.id) else { return };
        let handle = loaded.repo.handle.clone();
        self.show_mode(Mode::History, window, cx);
        self.go_to(commit, None, cx);
        self.scroll_to_selected();
        let job = cx.background_spawn(async move { compare::read(&handle.to_thread_local(), asked) });
        self.reading = cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                let State::Ready(loaded) = &this.state else { return };
                let Some(selected) = &mut this.selected else { return };
                match result {
                    Ok(mut compared) => {
                        // The newer side, which an older first may have changed.
                        if let Some(&commit) = loaded.repo.index_of.get(&compared.asked.to.id) {
                            selected.commit = commit;
                        }
                        selected.files = Some(Ok(Files::new(std::mem::take(&mut compared.files))));
                        selected.compare = Some(Arc::new(compared));
                    }
                    Err(error) => selected.files = Some(Err(format!("{error:#}"))),
                }
                selected.diff = None;
                selected.blame = None;
                if selected.files.as_ref().is_some_and(|files| files.as_ref().is_ok_and(|files| !files.all().is_empty())) {
                    this.select_file(0, cx);
                    this.count_lines(cx);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// The two sides the other way round.
    fn swap_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(compared) = self.selected.as_ref().and_then(|selected| selected.compare.clone()) {
            self.compare(compared.asked.swapped(), window, cx);
        }
    }

    /// Back to the newer commit's own files. Whether there was a comparison.
    fn end_compare(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(selected) = self.selected.as_ref().filter(|selected| selected.compare.is_some()) else { return false };
        self.select(selected.commit, cx);
        true
    }

    fn count_lines(&mut self, cx: &mut Context<Self>) {
        let (State::Ready(loaded), Some(selected)) = (&self.state, &self.selected) else { return };
        let Some(Ok(files)) = &selected.files else { return };
        let stop = Stop::default();
        let on_drop = stop.on_drop();
        let count = files.count(loaded.repo.handle.clone(), stop);
        let job = cx.background_spawn(async move { count() });
        self.counting = cx.spawn(async move |this, cx| {
            let _on_drop = on_drop;
            let lines = job.await;
            this.update(cx, |this, cx| {
                if let Some(Ok(files)) = this.selected.as_mut().and_then(|selected| selected.files.as_mut()) {
                    files.show_lines(lines);
                    cx.notify();
                }
            })
            .ok();
        });
    }

    fn select_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(selected) = &mut self.selected else { return };
        let Some(Ok(files)) = &mut selected.files else { return };
        let Some(change) = files.open_file(index).cloned() else { return };
        if let Some(row) = files.cursor_row() {
            self.files_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        selected.diff = None;
        selected.blame = None;
        self.blaming = Task::ready(());
        self.diff_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.read_diff(change, cx);
        if self.blame {
            self.read_blame(BLAME_DELAY, cx);
        }
        cx.notify();
    }

    /// Copy the changes of the selected commit's open file as a patch.
    fn copy_file_patch(&mut self, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(change) = self.selected.as_ref().and_then(Selected::change) else { return };
        let repo = loaded.repo.handle.to_thread_local();
        if let Ok(Some(patch)) = diff::sides(&repo, change).map(|(old, new)| patches::of_change(change, &old, &new)) {
            cx.write_to_clipboard(ClipboardItem::new_string(patch));
        }
    }

    /// The diff tool from the repository's git config.
    fn diff_tool(&self) -> Option<String> {
        let State::Ready(loaded) = &self.state else { return None };
        difftool::tool(&loaded.repo.handle.to_thread_local())
    }

    /// Show the open file's changes in the diff tool: in Changes, the shown
    /// file; in the history, the selected commit's (or comparison's) file.
    fn open_in_diff_tool(&mut self, _: &OpenDiffTool, _: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Changes {
            return self.with_changes(cx, |changes, cx| changes.open_in_diff_tool(cx));
        }
        let State::Ready(loaded) = &self.state else { return };
        let Some(selected) = &self.selected else { return };
        let Some(change) = selected.change().filter(|change| !change.is_submodule) else { return };
        let Some(tool) = self.diff_tool() else { return };
        let (from, to) = match &selected.compare {
            Some(compared) => (if compared.asked.way == Way::Commits { Some(compared.asked.from.id) } else { compared.base }, compared.asked.to.id),
            None => {
                let commit = &loaded.repo.commits[selected.commit];
                (commit.parents.first().copied(), commit.id)
            }
        };
        let ask = difftool::Ask::Commits { from, to, path: change.path.clone(), old_path: change.old_path.clone() };
        let repo = loaded.repo.path.clone();
        let menu = self.commit_menu.clone();
        let name = tool.clone();
        let job = cx.background_spawn(async move { difftool::run(&repo, &name, &ask) });
        cx.spawn(async move |_, cx| {
            if let Err(error) = job.await {
                menu.update(cx, |menu, cx| menu.report_error(&tool, parts::git_said(&format!("{error:#}")), cx));
            }
        })
        .detach();
    }

    /// Read the diff of `change`, a file of the selected commit.
    fn read_diff(&mut self, change: FileChange, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let (handle, options) = (loaded.repo.handle.clone(), look::diff_options(cx));
        let job = cx.background_spawn(async move { diff::file_diff(&handle.to_thread_local(), &change, options) });
        self.reading = cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                if let Some(selected) = &mut this.selected {
                    selected.diff = Some(result.map(Arc::new).map_err(|e| format!("{e:#}")));
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Move the cursor of the current mode's list by `by` rows.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        match self.mode {
            Mode::History => {}
            Mode::Changes => return self.with_changes(cx, |changes, cx| changes.step(by, cx)),
            Mode::Stashes => return self.with_stashes(cx, |stashes, cx| stashes.step(by, cx)),
        }
        let State::Ready(loaded) = &self.state else { return };
        let at = self.selected.as_ref().and_then(|s| loaded.row_of(s.commit));
        if let Some(commit) = nav::step(at, loaded.rows(), by).and_then(|row| loaded.commit_at(row)) {
            self.select(commit, cx);
        }
    }

    /// Move or fold in the file tree; `act` gets the rows of a page and says
    /// which file to open.
    fn move_in_files(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Files, isize) -> Option<usize>) {
        let page = parts::page(&self.files_scroll, files::ROW, cx);
        let Some(Ok(files)) = self.selected.as_mut().and_then(|s| s.files.as_mut()) else { return };
        match act(files, page) {
            Some(index) => self.select_file(index, cx),
            None => {
                if let Some(row) = files.cursor_row() {
                    self.files_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                }
                cx.notify();
            }
        }
    }

    /// Tab: from the history to the files of the commit, and back.
    fn next_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::History {
            // The history, its files, and the blame when it is shown.
            if self.in_files && !self.diff_focus.is_focused(window) && self.shown_blame().is_some() {
                self.diff_focus.focus(window, cx);
                self.step_blame(0, cx);
                return;
            }
            if self.diff_focus.is_focused(window) {
                self.blame_at = None;
                self.in_files = false;
            } else {
                self.in_files = !self.in_files;
            }
            self.focus_mode(window, cx);
        } else if self.mode == Mode::Changes {
            self.with_changes(cx, |changes, cx| changes.next_list(window, cx));
        } else {
            self.with_stashes(cx, |stashes, cx| stashes.next_list(window, cx));
        }
    }

    /// How far Page Up and Page Down go in the current mode's list.
    fn page(&self, cx: &App) -> isize {
        match (self.mode, &self.changes, &self.stashes) {
            (Mode::Changes, Some(changes), _) => changes.read(cx).page(cx),
            (Mode::Stashes, _, Some(stashes)) => stashes.read(cx).page(cx),
            _ => parts::page(&self.history, ROW, cx),
        }
    }

    fn scroll_to_selected(&self) {
        if let (State::Ready(loaded), Some(selected)) = (&self.state, &self.selected)
            && let Some(row) = loaded.row_of(selected.commit)
        {
            self.history.scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    /// Show the commits that match what is typed, or all when there is nothing to look for.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.run_search(false, cx);
    }

    /// The same search, after a reload: the list stays where it is.
    fn search_again(&mut self, cx: &mut Context<Self>) {
        self.run_search(true, cx);
    }

    fn run_search(&mut self, again: bool, cx: &mut Context<Self>) {
        self.searching = None;
        self.search_progress = None;
        let query = if self.search_open { Query::parse_case(self.search_field.read(cx).text(), self.search_messages, self.search_case) } else { None };
        let State::Ready(loaded) = &mut self.state else { return };
        let Some(query) = query else {
            if loaded.found.take().is_some() {
                self.show_selected(cx);
            }
            cx.notify();
            return;
        };
        let rows = loaded.unsearched().map(|view| &view.commits[..]);
        if !query.reads() && rows.map_or(loaded.repo.commits.len(), <[usize]>::len) <= search::INLINE_ROWS {
            let mut query = query;
            let commits = query.run(&loaded.repo, rows, &Stop::default());
            self.show_found(query, commits, again, cx);
            return;
        }
        let (repo, mut query, rows) = (Arc::clone(&loaded.repo), query, rows.map(<[usize]>::to_vec));
        let stop = Stop::default();
        let on_drop = stop.on_drop();
        // A search in the changes takes seconds: what it found so far is shown meanwhile.
        let (parts, arrive) = async_channel::unbounded();
        let shown = query.clone();
        if query.looks_in_changes() {
            self.search_progress = Some((0, 0));
        }
        let job = cx.background_spawn(async move {
            let commits = query.run_in_parts(&repo, rows.as_deref(), &stop, &|found, looked, total| {
                parts.try_send((found.to_vec(), looked, total)).ok();
            });
            (query, commits)
        });
        self.searching = Some(cx.spawn(async move |this, cx| {
            // Typing on drops this task, and then the search stops too.
            let _on_drop = on_drop;
            while let Ok((found, looked, total)) = arrive.recv().await {
                let shown = shown.clone();
                let updated = this.update(cx, |this, cx| {
                    this.search_progress = Some((looked, total));
                    this.show_found(shown, found, again, cx);
                });
                if updated.is_err() {
                    return;
                }
            }
            let (query, commits) = job.await;
            this.update(cx, |this, cx| {
                this.searching = None;
                this.search_progress = None;
                this.show_found(query, commits, again, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn show_found(&mut self, query: Query, commits: Vec<usize>, again: bool, cx: &mut Context<Self>) {
        let place = self.place(cx);
        let State::Ready(loaded) = &mut self.state else { return };
        let first = commits.first().copied();
        loaded.found = Some(Found::new(query, commits, !self.only_matches));
        // Keep the selected commit if it matches, else take the first that does.
        let kept = self.selected.as_ref().is_some_and(|s| loaded.found.as_ref().is_some_and(|found| found.has(s.commit)));
        match first {
            Some(first) if !kept => self.select(first, cx),
            _ if again => self.keep_place(place, cx),
            _ => self.scroll_to_selected(),
        }
        cx.notify();
    }

    /// Hide the commits that do not match, or show them dimmed, at the same commit.
    fn show_only_matches(&mut self, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &mut self.state else { return };
        let Some(found) = &mut loaded.found else { return };
        found.dim = !self.only_matches;
        // A commit that does not match is hidden now: the first that does instead.
        let first = found.view.commits.first().copied();
        let hidden = self.selected.as_ref().is_some_and(|s| !found.has(s.commit));
        match first {
            Some(first) if self.only_matches && hidden => self.select(first, cx),
            _ => self.show_selected(cx),
        }
        cx.notify();
    }

    fn open_search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        self.show_mode(Mode::History, window, cx);
        self.search_open = true;
        self.search_field.update(cx, |field, cx| field.take_focus(window, cx));
        self.suggestions_closed = false;
        self.suggest(cx);
        self.search(cx);
    }

    /// What to offer under the search box for the word at its cursor. The
    /// authors are counted, and the files read, when first asked for.
    fn suggest(&mut self, cx: &mut Context<Self>) {
        self.suggested = None;
        let State::Ready(loaded) = &self.state else {
            // Nothing to offer from: none of the old rows may stay for a text that changed.
            self.suggestions = (0..0, Vec::new());
            return;
        };
        let (text, at) = {
            let field = self.search_field.read(cx);
            (field.text().to_string(), field.cursor())
        };
        let repo = Arc::as_ptr(&loaded.repo) as usize;
        if self.sources_of != Some(repo) {
            self.sources = Sources::default();
            self.sources_of = Some(repo);
            self.reading_paths = Task::ready(());
        }
        let days = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64 / 86_400);
        self.sources.today = days;
        match filters::at_cursor(&text, at).filter {
            Some("author") if self.sources.authors.is_empty() => self.sources.authors = suggest::authors(&loaded.repo.commits),
            Some("path") if self.sources.paths.is_none() && self.reading_paths.is_ready() => {
                if let Some(head) = loaded.repo.head_id {
                    let handle = loaded.repo.handle.clone();
                    let job = cx.background_spawn(async move { git::tree_files(&handle, head).map(suggest::with_folders).unwrap_or_default() });
                    self.reading_paths = cx.spawn(async move |this, cx| {
                        let paths = job.await;
                        this.update(cx, |this, cx| {
                            if this.sources_of == Some(repo) {
                                this.sources.paths = Some(paths);
                                this.suggest(cx);
                            }
                        })
                        .ok();
                    });
                } else {
                    self.sources.paths = Some(Vec::new());
                }
            }
            _ => {}
        }
        self.suggestions = suggest::suggest(&text, at, &self.sources);
        cx.notify();
    }

    /// Put the row's filter or value in the box in place of the word.
    fn pick_suggestion(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (range, rows) = &self.suggestions;
        let Some(insert) = rows.get(row).and_then(|row| row.insert.clone()) else { return };
        let range = range.clone();
        // Only for the text they were made for: else offer again for this one.
        let current = {
            let field = self.search_field.read(cx);
            filters::at_cursor(field.text(), field.cursor()).range
        };
        if current != range {
            self.suggest(cx);
            return;
        }
        self.search_field.update(cx, |field, cx| field.replace(range, &insert, window, cx));
    }

    /// Up or down the rows that can be picked; up from the first leaves them.
    fn move_suggestion(&mut self, back: bool, cx: &mut Context<Self>) {
        let pickable: Vec<usize> = self.suggestions.1.iter().enumerate().filter(|(_, row)| row.insert.is_some()).map(|(i, _)| i).collect();
        let at = self.suggested.and_then(|row| pickable.iter().position(|&i| i == row));
        self.suggested = match (at, back) {
            (None, false) => pickable.first().copied(),
            (None, true) => None,
            (Some(0), true) => None,
            (Some(at), true) => Some(pickable[at - 1]),
            (Some(at), false) => Some(pickable[(at + 1).min(pickable.len() - 1)]),
        };
        cx.notify();
    }

    /// The one of the current mode.
    fn find_bar(&self, cx: &App) -> Option<Entity<FindBar>> {
        match (self.mode, &self.changes, &self.stashes) {
            _ if !matches!(self.state, State::Ready(_)) => None,
            (Mode::History, ..) => Some(self.find.clone()),
            (Mode::Changes, Some(changes), _) => Some(changes.read(cx).find().clone()),
            (Mode::Stashes, _, Some(stashes)) => Some(stashes.read(cx).find().clone()),
            _ => None,
        }
    }

    fn close_search(&mut self, _: &CloseSearch, window: &mut Window, cx: &mut Context<Self>) {
        let find = self.find_bar(cx).filter(|find| find.read(cx).is_open());
        if let Some(find) = find {
            find.update(cx, |find, cx| find.close(window, cx));
        } else if self.search_open {
            self.search_open = false;
            self.focus.focus(window, cx);
            self.search(cx);
        } else if self.mode == Mode::History && !self.end_compare(cx) {
            self.close_file_history(cx);
        }
    }

    /// Go to the next match, or the previous with `back`, around the ends.
    fn next_match(&mut self, back: bool, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(found) = &loaded.found else { return };
        let matches = &found.view.commits;
        // From a commit that is not a match (shown dimmed), to the next one down or up.
        let to = match self.selected.as_ref().map(|s| matches.binary_search(&s.commit)) {
            Some(Err(below)) if !matches.is_empty() => Some(if back { below.checked_sub(1).unwrap_or(matches.len() - 1) } else { below % matches.len() }),
            Some(Err(_)) => None,
            at => search::step(at.and_then(Result::ok), matches.len(), back),
        };
        if let Some(row) = to {
            self.select(matches[row], cx);
        }
    }

    fn show_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.in_files = false;
            self.close_open(cx);
            self.close_pickers(cx);
            self.focus_mode(window, cx);
            if mode != Mode::History {
                self.with_changes(cx, |changes, cx| changes.refresh(cx));
            }
            self.with_stashes(cx, |stashes, cx| stashes.set_visible(mode == Mode::Stashes, cx));
            cx.notify();
        }
    }

    /// Give the keyboard to the current mode's list.
    fn focus_mode(&self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.mode, &self.changes, &self.stashes) {
            (Mode::Changes, Some(changes), _) => changes.focus_handle(cx).focus(window, cx),
            (Mode::Stashes, _, Some(stashes)) => stashes.focus_handle(cx).focus(window, cx),
            _ if self.in_files && self.selected.is_some() => self.files_focus.focus(window, cx),
            _ => self.focus.focus(window, cx),
        }
    }

    /// Do something with the working copy, from any mode.
    fn with_changes(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Changes, &mut Context<Changes>)) {
        if let Some(changes) = &self.changes {
            changes.update(cx, act);
        }
    }

    fn with_stashes(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Stashes, &mut Context<Stashes>)) {
        if let Some(stashes) = &self.stashes {
            stashes.update(cx, act);
        }
    }

    fn with_remote(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Remote, &mut Context<Remote>)) {
        if let Some(remote) = &self.remote {
            remote.update(cx, act);
        }
    }

    /// A fetch, pull or push runs.
    fn is_syncing(&self, cx: &App) -> bool {
        self.remote.as_ref().is_some_and(|remote| remote.read(cx).is_running())
    }

    /// Read the status and the stash list again.
    fn refresh_files(&self, cx: &mut Context<Self>) {
        self.with_changes(cx, |changes, cx| changes.refresh(cx));
        self.with_stashes(cx, |stashes, cx| stashes.refresh(cx));
    }

    /// The repository window. Not during a fetch, pull or push, which could
    /// then not be seen or cancelled.
    fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_syncing(cx) {
            return;
        }
        let current = match &self.state {
            State::Ready(loaded) => Some(loaded.repo.path.clone()),
            State::Loading(path) => Some(path.clone()),
            State::Empty | State::Failed(_) => None,
        };
        self.close_open(cx);
        self.close_pickers(cx);
        self.repo_picker.update(cx, |picker, cx| picker.open(current, window, cx));
    }

    fn reload(&mut self, _: &Reload, _: &mut Window, cx: &mut Context<Self>) {
        self.reload_history(cx);
        self.refresh_files(cx);
    }

    fn reload_history(&mut self, cx: &mut Context<Self>) {
        if let State::Ready(loaded) = &self.state {
            self.load(loaded.repo.path.clone(), cx);
        }
    }

    fn toolbar(&self, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let name_of = |path: &Path| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let mut branch = None;
        let path = self.path();
        let repository_tip = keys::tip(if path.is_some() { "Switch repository" } else { "Open a repository" }, Action::OpenRepo, cx);
        let repository_tip = path.map_or(repository_tip.clone(), |path| format!("{}\n{repository_tip}", path.display()));
        let (name, detail) = match &self.state {
            State::Ready(loaded) => {
                branch = Some(match (&loaded.repo.head_branch, loaded.repo.head_id) {
                    (Some(branch), _) => branch.clone(),
                    (None, Some(id)) => format!("detached at {}", id.to_hex_with_len(8)),
                    (None, None) => "no branch".into(),
                });
                let shown = loaded.unsearched().map_or(String::new(), |view| format!("{} of ", view.commits.len()));
                (name_of(&loaded.repo.path), format!("{shown}{} commits", loaded.repo.commits.len()))
            }
            State::Loading(path) => (name_of(path), "Loading…".into()),
            State::Empty | State::Failed(_) => ("Repositories".into(), String::new()),
        };
        let changed = self.changes.as_ref().and_then(|changes| changes.read(cx).count()).filter(|&n| n > 0);
        let stashed = self.stashes.as_ref().map(|stashes| stashes.read(cx).count()).filter(|&n| n > 0);
        let problems = self.settings.read(cx).problems().len();
        let attention = self.changes.as_ref().is_some_and(|changes| changes.read(cx).needs_attention());
        // An icon that shows whether it is on.
        let switch = |id: &'static str, icon: Icon, hue: u32, on: bool| {
            let hover = color(theme.hover);
            div()
                .id(id)
                .debug_selector(|| id.into())
                // Or a press would move the window.
                .occlude()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .px_2()
                .py(pt(2.0))
                .rounded(pt(4.0))
                .map(|el| if on { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .text_color(color(hue))
                .child(parts::icon(icon, hue))
        };
        let tab = |id: &'static str, icon: Icon, count: Option<usize>, tip: String, mode: Mode, cx: &mut Context<Self>| {
            let hue = if attention && mode == Mode::Changes { theme.palette.modified } else { theme.text };
            switch(id, icon, hue, self.mode == mode)
                .children(count.map(|n| n.to_string()))
                .tooltip(parts::tip(tip))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.show_mode(mode, window, cx)))
        };
        let bar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(pt(title_bar::HEIGHT))
            .px_3()
            .id("toolbar")
            .debug_selector(|| "toolbar".into())
            .map(|el| as_title_bar(el, window, cx));
        bar
            .border_b_1()
            .border_color(color(theme.line))
            .child(
                parts::button("repository", format!("{name} ▾"), !self.is_syncing(cx), theme)
                    .icon(icons::FOLDER)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open(&Open, window, cx)))
                    .occlude()
                    .flex_shrink(1.0)
                    .min_w_0()
                    .max_w(pt(260.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .debug_selector(|| "repository".into())
                    .tooltip(parts::tip(repository_tip)),
            )
            .when_some(branch, |el, branch| {
                // The name is in it too: it may be cut off.
                let tip = format!("{branch}\n{}", keys::tip("Switch branch", Action::SwitchBranch, cx));
                el.child(
                    parts::button("branch", format!("{branch} ▾"), true, theme)
                        .icon(icons::BRANCH)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_branches(None, window, cx)))
                        .occlude()
                        .flex_shrink(1.0)
                        .min_w_0()
                        .max_w(pt(320.0))
                        .debug_selector(|| "branch".into())
                        .tooltip(parts::tip(tip)),
                )
            })
            .children(self.remote.clone())
            .child(match self.commit_menu.read(cx).status() {
                // What the menu of a commit does or did, until it is clicked.
                Some(status) => parts::cut("commit-status", status)
                    .flex_1()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.commit_menu.update(cx, CommitMenu::dismiss)))
                    .occlude()
                    .into_any_element(),
                None => parts::cut("detail", detail).flex_1().text_color(color(theme.weak)).into_any_element(),
            })
            // Before the modes, which stay where they are when it goes.
            .when(self.can_limit(), |el| {
                let tip = "Current branch only: its own commits as a single line, each merge as one row (git log --first-parent)";
                let tip = keys::tip(tip, Action::CurrentBranch, cx);
                el.child(
                    switch("head-only", icons::LINE, theme.text, self.head_only)
                        .mr_2()
                        .tooltip(parts::tip(tip))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_head_only(cx))),
                )
            })
            .child(tab("history-mode", icons::HISTORY, None, keys::tip("History", Action::History, cx), Mode::History, cx))
            .when(self.changes.is_some(), |el| {
                let about = self.changes.as_ref().and_then(|changes| changes.read(cx).status()).map(|status| format!("Changes: {}", status.about()));
                let changes_tip = keys::tip(&about.unwrap_or("Changes".into()), Action::Changes, cx);
                let stashes = stashed.map_or("none".into(), |n| format!("{n} stash{}", if n == 1 { "" } else { "es" }));
                let stashes_tip = keys::tip(&format!("Stashes: {stashes}"), Action::Stashes, cx);
                el.child(tab("changes-mode", icons::CHANGES, changed, changes_tip, Mode::Changes, cx))
                    .child(tab("stashes-mode", icons::STASHES, stashed, stashes_tip, Mode::Stashes, cx))
            })
            .child(
                parts::button("search", "", true, theme)
                    .icon(icons::SEARCH)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_search(&Search, window, cx)))
                    .occlude()
                    .debug_selector(|| "search".into())
                    .tooltip(parts::tip(keys::tip("Search the history", Action::Search, cx))),
            )
            .child(
                parts::button("undo-history", "", true, theme)
                    .icon(icons::REVERT)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_reflog(&UndoHistory, window, cx)))
                    .occlude()
                    .debug_selector(|| "undo-history".into())
                    .tooltip(parts::tip(keys::tip("Undo history: go back to where HEAD was (reflog)", Action::Reflog, cx))),
            )
            .child(
                parts::button("reload", "", true, theme)
                    .icon(icons::RELOAD)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.reload(&Reload, window, cx)))
                    .occlude()
                    .debug_selector(|| "reload".into())
                    .tooltip(parts::tip(keys::tip("Reload", Action::Reload, cx))),
            )
            .child(
                parts::button("settings", settings::label(problems), true, theme)
                    .icon(icons::SETTINGS)
                    .hue(if problems > 0 { theme.palette.modified } else { theme.text })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_settings(&OpenSettings, window, cx)))
                    .occlude()
                    .debug_selector(|| "settings".into())
                    .tooltip(parts::tip(match problems {
                        0 => format!("Settings ({})", shortcuts::cmd(",")),
                        _ => "Settings: the config file has problems; see Keyboard shortcuts".into(),
                    })),
            )
            .children(window_buttons(window, theme))
    }

    /// Why the last fetch, pull or push failed, and the last command from the
    /// menu of a commit, in git's words.
    fn errors(&self, theme: &'static Theme, cx: &mut Context<Self>) -> Vec<gpui::Stateful<gpui::Div>> {
        let remote = self.remote.as_ref().and_then(|remote| remote.read(cx).error()).map(|(name, error)| (format!("{name} failed"), error.to_string()));
        let commit = self.commit_menu.read(cx).error().map(|(name, error)| (format!("{name} failed"), error.to_string()));
        let bar = |id: &'static str, (title, error): (String, String), more: Option<gpui::Stateful<gpui::Div>>, close: gpui::Stateful<gpui::Div>| {
            div()
                .id(id)
                .flex()
                .flex_shrink_0()
                .items_start()
                .gap_3()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(color(theme.line))
                .child(div().flex_shrink_0().font_weight(gpui::FontWeight::SEMIBOLD).text_color(color(theme.palette.deleted)).child(title))
                .child(div().id("error").flex_1().min_w_0().max_h(pt(120.0)).overflow_y_scroll().child(error))
                .children(more)
                .child(close.debug_selector(|| "dismiss".into()).tooltip(parts::tip("Dismiss")))
        };
        let close = || parts::button("dismiss", "", true, theme).icon(icons::CLOSE);
        let remote = remote.map(|error| {
            let force = self.remote.as_ref().and_then(|remote| remote.update(cx, |remote, cx| remote.force_button(theme, cx)));
            bar("sync-error", error, force, close().on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.with_remote(cx, Remote::dismiss))))
        });
        let commit = commit.map(|error| {
            let dismiss = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.commit_menu.update(cx, CommitMenu::dismiss));
            bar("commit-error", error, None, close().on_click(dismiss))
        });
        remote.into_iter().chain(commit).collect()
    }

    fn no_repository(&self, why: String, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = parts::button("choose", "Open a repository", true, theme);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(div().max_w(pt(600.0)).text_color(color(theme.weak)).child(why))
            .child(open.on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open(&Open, window, cx))))
    }

    /// The bar above the history.
    fn search_bar(&self, loaded: &Loaded, typing: bool, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Which match is selected, counted among the matches.
        let at = self.selected.as_ref().zip(loaded.found.as_ref()).and_then(|(s, found)| found.view.commits.binary_search(&s.commit).ok());
        let found = match (&self.searching, &loaded.found, self.search_progress) {
            (Some(_), found, Some((looked, total))) if total > 0 => {
                let count = found.as_ref().map_or(0, |found| found.view.commits.len());
                format!("Looking in the changes… {}%, {count} found", looked * 100 / total)
            }
            (Some(_), _, Some(_)) => "Looking in the changes…".into(),
            (Some(_), _, None) => "Searching…".into(),
            (None, None, _) => String::new(),
            (None, Some(found), _) => match (found.view.commits.len(), at) {
                (0, _) => "No matches".into(),
                (n, Some(at)) => format!("{} of {n}", at + 1),
                (1, None) => "1 match".into(),
                (n, None) => format!("{n} matches"),
            },
        };
        let by_letters = loaded.found.as_ref().filter(|found| self.searching.is_none() && !found.view.commits.is_empty()).map(|found| found.query.by_letters());
        let similar = by_letters.filter(|words| !words.is_empty()).map(|words| format!("  ·  similar, as nothing has “{}”", words.join("” or “")));
        let found = found + &similar.unwrap_or_default();
        div()
            .key_context("Search")
            .on_action(cx.listener(|this, _: &NextMatch, _, cx| this.next_match(false, cx)))
            .on_action(cx.listener(|this, _: &PreviousMatch, _, cx| this.next_match(true, cx)))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(color(theme.line))
            .child(self.search_box(typing, theme, cx))
            .child(div().flex_1().min_w_0().truncate().text_color(color(theme.weak)).child(found))
            .child(
                parts::check("search-case", "Match case", self.search_case, true, theme)
                    .debug_selector(|| "search-case".into())
                    .tooltip(parts::tip("Find what is typed only in the same case"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.search_case = !this.search_case;
                        this.search(cx);
                        this.search_field.focus_handle(cx).focus(window, cx);
                    })),
            )
            .child(
                parts::check("only-matches", "Only matches", self.only_matches, true, theme)
                    .debug_selector(|| "only-matches".into())
                    .tooltip(parts::tip("Show only the commits that match; else all of them, the others dimmed"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.only_matches = !this.only_matches;
                        this.show_only_matches(cx);
                        this.search_field.focus_handle(cx).focus(window, cx);
                    })),
            )
            .child(
                parts::check("search-messages", "Full messages", self.search_messages, true, theme)
                    .debug_selector(|| "search-messages".into())
                    .tooltip(parts::tip("Search the whole commit messages, not only their first line"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.search_messages = !this.search_messages;
                        this.search(cx);
                        // Typing goes on where it was.
                        this.search_field.focus_handle(cx).focus(window, cx);
                    })),
            )
            .child(
                parts::button("close-search", "", true, theme)
                    .icon(icons::CLOSE)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_search(&CloseSearch, window, cx)))
                    .debug_selector(|| "close-search".into())
                    .tooltip(parts::tip("Back to the history (Esc)")),
            )
    }

    /// The search field, with what it offers under it while typing.
    fn search_box(&self, typing: bool, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rows = &self.suggestions.1;
        let shown = typing && !self.suggestions_closed && !rows.is_empty();
        let hover = color(theme.hover);
        let list = rows.iter().enumerate().map(|(i, row)| {
            let pickable = row.insert.is_some();
            div()
                .id(("suggestion", i))
                .debug_selector(move || format!("suggestion-{i}"))
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .h(pt(24.0))
                .px_2()
                .rounded(pt(3.0))
                .when(!pickable, |el| el.text_color(color(theme.weak)))
                .when(pickable && self.suggested == Some(i), |el| el.bg(color(theme.selection)))
                .when(pickable && self.suggested != Some(i), |el| el.hover(move |el| el.bg(hover)).cursor_pointer())
                .child(div().min_w_0().truncate().child(row.label.clone()))
                .child(div().flex_shrink_0().text_color(color(theme.weak)).child(row.hint.clone()))
                .when(pickable, |el| el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.pick_suggestion(i, window, cx))))
        });
        let panel = div()
            .occlude()
            .flex()
            .flex_col()
            .w(pt(420.0))
            .mt_1()
            .p_1()
            .rounded(pt(6.0))
            .border_1()
            .border_color(color(theme.line))
            .bg(color(theme.panel))
            .shadow_lg()
            .children(list);
        div()
            .relative()
            .flex_1()
            .max_w(pt(420.0))
            .when(shown, |el| {
                el.key_context("Suggesting")
                    .on_action(cx.listener(|this, _: &Up, _, cx| this.move_suggestion(true, cx)))
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.move_suggestion(false, cx)))
                    .on_action(cx.listener(|this, _: &NextList, window, cx| {
                        let first = this.suggestions.1.iter().position(|row| row.insert.is_some());
                        if let Some(row) = this.suggested.or(first) {
                            this.pick_suggestion(row, window, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &Confirm, window, cx| match this.suggested {
                        Some(row) => this.pick_suggestion(row, window, cx),
                        None => this.next_match(false, cx),
                    }))
                    .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                        // Over an empty box the list only explains: Esc goes on as without it.
                        if this.search_field.read(cx).text().trim().is_empty() {
                            this.close_search(&CloseSearch, window, cx);
                        } else {
                            this.suggestions_closed = true;
                            cx.notify();
                        }
                    }))
            })
            .child(self.search_field.clone())
            .when(shown, |el| el.child(div().absolute().top_full().left_0().child(deferred(anchored().child(panel)))))
    }

    /// Mark the checked-out commit in the bisect, or end it (`None`).
    fn bisect_head(&mut self, mark: Option<bisecting::Mark>, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(commit) = loaded.repo.head_id.and_then(|id| loaded.repo.index_of.get(&id)).copied() else { return };
        let target = commit_menu::Target { repo: Arc::clone(&loaded.repo), commit, changes: self.changes.clone() };
        self.commit_menu.update(cx, |menu, cx| menu.bisect(mark, target, cx));
    }

    /// The bar above the history while a bisect runs: what is tested and
    /// what is left, the marks for the checked-out commit, and Stop.
    fn bisect_bar(&self, progress: &bisecting::Progress, loaded: &Loaded, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use bisecting::{Mark, Progress};
        let free = !self.commit_menu.read(cx).is_running();
        let head = loaded.repo.head_id.and_then(|id| loaded.repo.index_of.get(&id)).map(|&i| &loaded.repo.commits[i]);
        let short = |id: ObjectId| id.to_hex_with_len(8).to_string();
        let (text, found) = match progress {
            Progress::NeedsBad => ("Mark a commit where it is broken: right-click it, or Bad here for the checked-out one.".to_string(), None),
            Progress::NeedsGood => ("Now mark a commit from before it broke: right-click it, Bisect: mark good.".to_string(), None),
            Progress::Testing { left, steps } => {
                let testing = head.map_or_else(String::new, |commit| format!("Testing {} {}  ·  ", short(commit.id), commit.summary));
                let steps = if *steps == 1 { "1 step".to_string() } else { format!("about {steps} steps") };
                (format!("{testing}{left} commit{} left, {steps}", if *left == 1 { "" } else { "s" }), None)
            }
            Progress::Found(id) => {
                let summary = loaded.repo.index_of.get(id).map(|&i| loaded.repo.commits[i].summary.clone()).unwrap_or_default();
                (format!("The first bad commit is {} {summary}", short(*id)), Some(*id))
            }
            Progress::OnlySkipped(n) => (format!("Only skipped commits are left: the first bad one is the bad commit or one of the {n} skipped."), None),
            Progress::Unknown => ("Bisecting; the marked commits are not in the history.".to_string(), None),
        };
        let testing = matches!(progress, Progress::NeedsBad | Progress::NeedsGood | Progress::Testing { .. });
        let mark = |id: &'static str, label: &'static str, mark: Mark, tip: &'static str| {
            parts::button(id, label, free, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.bisect_head(Some(mark), cx)))
                .debug_selector(move || id.into())
                .tooltip(parts::tip(tip))
                .py_0()
                .text_size(pt(12.0))
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(color(theme.line))
            .debug_selector(|| "bisect-bar".into())
            .child(div().flex_shrink_0().font_weight(gpui::FontWeight::SEMIBOLD).child("Bisect"))
            .child(parts::cut("bisect-state", text).flex_1().text_color(color(if found.is_some() { theme.palette.deleted } else { theme.weak })))
            .when(testing && head.is_some(), |el| {
                el.child(mark("bisect-good", "Good", Mark::Good, "The checked-out commit works"))
                    .child(mark("bisect-bad", "Bad", Mark::Bad, "The checked-out commit is broken"))
                    .child(mark("bisect-skip", "Skip", Mark::Skip, "The checked-out commit cannot be tested"))
            })
            .when_some(found, |el, id| {
                el.child(
                    parts::button("bisect-show", "Show", true, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.show_commit(id, None, window, cx)))
                        .debug_selector(|| "bisect-show".into())
                        .py_0()
                        .text_size(pt(12.0)),
                )
            })
            .child(
                parts::button("bisect-stop", if found.is_some() { "Done" } else { "Stop" }, free, theme)
                    .icon(icons::CLOSE)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.bisect_head(None, cx)))
                    .debug_selector(|| "bisect-stop".into())
                    .tooltip(parts::tip("End the bisect and go back to what was checked out before (git bisect reset)"))
                    .py_0()
                    .text_size(pt(12.0)),
            )
    }

    /// The bar above the history while it is one file's.
    fn file_history_bar(&self, following: &Following, loaded: &Loaded, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = color(theme.weak);
        let (state, state_color) = match (&following.error, &loaded.file) {
            (Some(error), _) => (error.clone(), color(theme.palette.deleted)),
            (None, None) => ("Reading…".into(), weak),
            (None, Some(file)) if file.view.commits.len() == 1 => ("1 commit".into(), weak),
            (None, Some(file)) => (format!("{} commits", file.view.commits.len()), weak),
        };
        let state = if following.more && following.error.is_none() { format!("{state} · following renames…") } else { state };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(color(theme.line))
            .child(div().flex_shrink_0().child("History of"))
            .child(parts::cut("followed", if following.folder { format!("{}/", following.path) } else { following.path.clone() }).font_weight(gpui::FontWeight::SEMIBOLD))
            .child(parts::cut("state", format!("·  {state}")).flex_1().text_color(state_color))
            .child(
                parts::button("all-commits", "All commits", true, theme)
                    .icon(icons::CLOSE)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_file_history(cx)))
                    .debug_selector(|| "all-commits".into())
                    .tooltip(parts::tip("Back to the history (Esc)")),
            )
    }

    fn history(&self, loaded: &Loaded, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let graph_width = parts::graph_width(loaded.graph().max_width());
        let rows = uniform_list(
            "history",
            loaded.rows(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let State::Ready(loaded) = &this.state else { return Vec::new() };
                let selected = this.selected.as_ref().map(|s| s.commit);
                range.filter_map(|row| history_row(loaded, row, selected, graph_width, theme, cx)).collect()
            }),
        )
        .size_full()
        .track_scroll(&self.history);
        let handle = self.history.0.borrow().base_handle.clone();
        div().relative().flex_1().min_h_0().child(rows).scrollbar("history-bar", &handle, theme)
    }

    fn details(&self, loaded: &Loaded, selected: &Selected, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let commit = &loaded.repo.commits[selected.commit];
        let weak = color(theme.weak);
        let files = match &selected.files {
            None => div(),
            Some(Err(error)) => div().px_3().text_color(color(theme.palette.deleted)).child(error.clone()),
            Some(Ok(files)) => {
                let rows = uniform_list(
                    "files",
                    files.rows(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.filter_map(|row| this.file_row(row, theme, cx)).collect()),
                )
                .size_full()
                .track_scroll(&self.files_scroll);
                let handle = self.files_scroll.0.borrow().base_handle.clone();
                let title = match files.all().len() {
                    0 => "No file changes".into(),
                    n => format!("Files ({n})"),
                };
                let merge = commit.parents.len() > 1 && selected.compare.is_none();
                let about = "A merge: its changes are shown against its first parent, the branch it was merged into.";
                let compared = div().id("compared").text_color(weak).child("vs first parent").tooltip(parts::tip(about));
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(div().flex().gap_2().px_3().pt_2().pb_1().child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title)).when(merge, |el| el.child(compared)))
                    .child(div().relative().flex_1().min_h_0().child(rows).scrollbar("files-bar", &handle, theme))
            }
        };
        let about = div()
            .id("details")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.details_scroll)
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_3();
        let about = match &selected.compare {
            Some(compared) => about.child(self.compared(loaded, compared, theme, cx)),
            None => self.about_commit(about, loaded, selected, theme, cx),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(pt(self.details_width))
            .max_w(relative(parts::MOST_WIDTH))
            .h_full()
            .border_l_1()
            .border_color(color(theme.line))
            // A long message scrolls, so that it leaves room for the files.
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .max_h(relative(0.5))
                    .border_b_1()
                    .border_color(color(theme.line))
                    .child(about)
                    .scrollbar("details-bar", &self.details_scroll, theme),
            )
            .child(self.files_box(files, theme, cx))
            .child(parts::splitter("details-edge", EdgeAt::Left, || Split::Details))
    }

    /// What two commits are compared, how far apart, and the buttons to swap
    /// them and to go back.
    fn compared(&self, loaded: &Loaded, compared: &Compared, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = color(theme.weak);
        let side = |n: usize, label: &'static str, side: &Side, cx: &mut Context<Self>| {
            let target = loaded.repo.index_of.get(&side.id).copied();
            let summary = target.map(|at| loaded.repo.commits[at].summary.clone()).unwrap_or_default();
            div()
                .flex()
                .gap_2()
                .child(div().w(pt(52.0)).flex_shrink_0().text_color(weak).child(label))
                .child(
                    div()
                        .id(("side", n))
                        .flex_shrink_0()
                        .font(look::code_font(cx))
                        .text_size(look::code_size(cx))
                        .text_color(color(theme.palette.renamed))
                        .cursor_pointer()
                        .child(side.id.to_hex_with_len(8).to_string())
                        .tooltip(parts::tip("Select this commit"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(target) = target {
                                this.go_to(target, None, cx);
                            }
                        })),
                )
                .child(parts::cut(("side-summary", n), summary))
        };
        let can_swap = compared.asked.way == Way::Branch || compared.behind > 0;
        let swap = parts::button("compare-swap", "Swap", true, theme)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.swap_compare(window, cx)))
            .debug_selector(|| "compare-swap".into())
            .tooltip(parts::tip("Compare the other way round"));
        let close = parts::button("compare-close", "Close", true, theme)
            .icon(icons::CLOSE)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.end_compare(cx);
            }))
            .debug_selector(|| "compare-close".into())
            .tooltip(parts::tip("Back to the commit (Esc)"));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .debug_selector(|| "compared".into())
            // Two commits on one line are always shown older first.
            .child(div().flex().items_center().gap_2().child(div().flex_1().min_w_0().font_weight(gpui::FontWeight::SEMIBOLD).child(compared.title())).when(can_swap, |el| el.child(swap)).child(close))
            .child(side(0, "From", &compared.asked.from, cx))
            .child(side(1, "To", &compared.asked.to, cx))
            .child(div().text_color(weak).child(compared.about()))
    }

    /// The commit's summary, hash, author, date, parents and message.
    fn about_commit(&self, about: gpui::Stateful<gpui::Div>, loaded: &Loaded, selected: &Selected, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let commit = &loaded.repo.commits[selected.commit];
        let email = selected.text.as_ref().map(|t| format!(" <{}>", t.author_email)).unwrap_or_default();
        let body: SharedString = selected.text.as_ref().map(|t| git::message_body(&t.message).to_owned()).unwrap_or_default().into();
        let marks = loaded.found.as_ref().map(|found| found.query.message_marks(&body)).unwrap_or_default();
        let weak = color(theme.weak);
        let field = |name: &'static str, value: String| div().flex().gap_2().child(div().w(pt(52.0)).flex_shrink_0().text_color(weak).child(name)).child(value);
        let parents = commit.parents.iter().enumerate().map(|(n, parent)| {
            let target = loaded.repo.index_of.get(parent).copied();
            div()
                .id(("parent", n))
                .font(look::code_font(cx))
                .text_size(look::code_size(cx))
                .text_color(color(theme.palette.renamed))
                .cursor_pointer()
                .child(parent.to_hex_with_len(8).to_string())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(target) = target {
                        this.go_to(target, None, cx);
                    }
                }))
        });
        about
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(commit.summary.clone()))
            .child(field("Commit", commit.id.to_string()))
            .child(field("Author", format!("{}{email}", commit.author_name)))
            .child(field("Date", git::format_time(commit.time_seconds, commit.time_offset)))
            .child(div().flex().gap_2().child(div().w(pt(52.0)).text_color(weak).child("Parents")).children(parents))
            .when(!body.is_empty(), |el| el.child(parts::marked(&body, &marks, theme)))
    }

    /// The changed files, with the keys that move in them.
    fn files_box(&self, files: gpui::Div, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
                div()
                    .debug_selector(|| "files".into())
                    .key_context("Files")
                    .track_focus(&self.files_focus)
                    .on_action(cx.listener(|this, _: &Up, _, cx| this.move_in_files(cx, |files, _| files.step(-1))))
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.move_in_files(cx, |files, _| files.step(1))))
                    .on_action(cx.listener(|this, _: &PageUp, _, cx| this.move_in_files(cx, |files, page| files.step(-page))))
                    .on_action(cx.listener(|this, _: &PageDown, _, cx| this.move_in_files(cx, |files, page| files.step(page))))
                    .on_action(cx.listener(|this, _: &First, _, cx| this.move_in_files(cx, |files, _| files.step(isize::MIN))))
                    .on_action(cx.listener(|this, _: &Last, _, cx| this.move_in_files(cx, |files, _| files.step(isize::MAX))))
                    .on_action(cx.listener(|this, _: &Expand, _, cx| this.move_in_files(cx, |files, _| files.fold(true))))
                    .on_action(cx.listener(|this, _: &Collapse, _, cx| this.move_in_files(cx, |files, _| files.fold(false))))
                    .flex_1()
                    .min_h_0()
                    // An outline while the keyboard is used here: else it is in the history.
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|el| el.border_color(color(theme.weak)))
                    .child(files)
    }

    /// What the menu of a file or folder of the commit is about, and which file it is.
    fn file_target(&self, target: &TreeCursor) -> Option<(Option<usize>, Target)> {
        let files = self.selected.as_ref()?.files.as_ref()?.as_ref().ok()?;
        Some(match target {
            TreeCursor::File(index) => {
                let file = &files.all()[*index];
                let patch = !file.is_submodule;
                (Some(*index), Target { path: file.path.clone(), folder: false, history: Some(file.path.clone()), blame: can_blame(file), discard: None, ignore: false, patch, difftool: None })
            }
            TreeCursor::Folder(key) => (None, Target { path: key.clone(), folder: true, history: Some(key.clone()), blame: false, discard: None, ignore: false, patch: false, difftool: None }),
        })
    }

    fn open_file_menu(&mut self, mut target: Target, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // The keyboard comes back here after the menu.
        self.in_files = true;
        if target.patch {
            target.difftool = self.diff_tool();
        }
        self.file_menu.update(cx, |menu, cx| menu.open(target, position, window, cx));
    }

    /// The right-click menu of what the keyboard is on.
    fn show_menu(&mut self, _: &ShowMenu, window: &mut Window, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Changes => self.with_changes(cx, |changes, cx| changes.ask_menu(window, cx)),
            Mode::Stashes => self.with_stashes(cx, |stashes, cx| stashes.show_menu(window, cx)),
            Mode::History if self.in_files => {
                let files = self.selected.as_ref().and_then(|selected| selected.files.as_ref()?.as_ref().ok());
                let Some((row, at)) = files.and_then(Files::at_cursor) else { return };
                if let Some((_, target)) = self.file_target(&at) {
                    let position = parts::under_row(&self.files_scroll, row, files::ROW, cx);
                    self.open_file_menu(target, position, window, cx);
                }
            }
            Mode::History => {
                let (State::Ready(loaded), Some(selected)) = (&self.state, &self.selected) else { return };
                let commit = selected.commit;
                if let Some(row) = loaded.row_of(commit) {
                    let position = parts::under_row(&self.history, row, ROW, cx);
                    self.open_commit_menu(commit, position, window, cx);
                }
            }
        }
    }

    /// To the commit message, from any mode.
    fn write_message(&mut self, _: &WriteMessage, window: &mut Window, cx: &mut Context<Self>) {
        self.show_mode(Mode::Changes, window, cx);
        self.with_changes(cx, |changes, cx| changes.write_message(window, cx));
    }

    /// The blame in place of the diff, or the diff again.
    fn toggle_blame(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            Mode::History if self.selected.is_some() => self.show_blame(!self.blame, cx),
            Mode::Changes => self.with_changes(cx, Changes::toggle_blame),
            _ => {}
        }
    }

    fn file_row(&self, row: usize, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let files = self.selected.as_ref()?.files.as_ref()?.as_ref().ok()?;
        let (el, target) = files.row(row, theme)?;
        let menu = self.file_target(&target)?;
        let el = el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match &target {
            TreeCursor::Folder(key) => this.move_in_files(cx, |files, _| {
                files.press(key);
                None
            }),
            TreeCursor::File(index) => this.select_file(*index, cx),
        }));
        let (index, target) = menu;
        Some({
            el.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(index) = index {
                        this.select_file(index, cx);
                    }
                    this.open_file_menu(target.clone(), event.position, window, cx);
                }),
            )
        })
    }

    /// The diff of the selected file, or its blame.
    fn diff(&self, loaded: &Loaded, selected: &Selected, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let file = selected.change();
        let name = file.map(|file| match &file.old_path {
            Some(old) => format!("{old} → {}", file.path),
            None => file.path.clone(),
        });
        let label = file.zip(name.as_deref()).map(|(file, name)| (file.kind.letter(), theme.change(file.kind), name));
        let side = |id: &'static str, label, blame: bool, cx: &mut Context<Self>| {
            let hover = color(theme.hover);
            div()
                .id(id)
                .debug_selector(|| id.into())
                .px_2()
                .rounded(pt(4.0))
                .map(|el| if self.blame == blame { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.show_blame(blame, cx)))
        };
        let switch = div().flex().flex_1().flex_shrink_0().justify_end().gap_1();
        let switch = switch
            .child(side("show-diff", "Diff", false, cx).tooltip(parts::tip("What this commit changed")))
            .child(side("show-blame", "Blame", true, cx).tooltip(parts::tip(keys::tip("Who last changed each line", Action::Blame, cx))));
        let weak = color(theme.weak);
        let (text, scroll) = match (self.blame, &selected.blame) {
            (false, _) => (diff_view::text(selected.diff.as_ref()), &self.diff_scroll),
            (true, Some(Ok(blame))) => (Some(find::Text::Blame(Arc::clone(blame))), &self.blame_scroll),
            (true, _) => (None, &self.blame_scroll),
        };
        let select = self.select.update(cx, |select, cx| select.look_in(text.clone(), scroll, cx));
        let marks = self.find.update(cx, |find, cx| find.look_in(text, scroll, cx));
        let body = match (self.blame, file, &selected.blame) {
            (false, ..) => diff_view::body(selected.diff.as_ref(), &self.diff_scroll, None, marks, select, theme, cx),
            (true, None, _) => gpui::Empty.into_any_element(),
            (true, Some(file), _) if file.is_submodule => diff_view::note("A submodule has no blame.", weak),
            (true, Some(file), _) if !can_blame(file) => diff_view::note("The file was deleted in this commit.", weak),
            (true, _, None) => diff_view::note("Running git blame…", weak),
            (true, _, Some(Err(error))) => diff_view::note(error, color(theme.palette.deleted)),
            (true, Some(file), Some(Ok(blame))) => {
                let (this, path) = (cx.weak_entity(), file.path.clone());
                let pick = move |id: ObjectId, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        let State::Ready(loaded) = &this.state else { return };
                        if let Some(&commit) = loaded.repo.index_of.get(&id) {
                            this.go_to(commit, Some(path.clone()), cx);
                        }
                    })
                    .ok();
                };
                let this = cx.weak_entity();
                let press = move |line: usize, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        this.diff_focus.focus(window, cx);
                        this.blame_at = Some(line);
                        cx.notify();
                    })
                    .ok();
                };
                let current = loaded.repo.commits[selected.commit].id;
                blame_view::body(blame, current, &self.blame_scroll, marks, select, self.blame_at, theme, Rc::new(pick), Rc::new(press))
            }
        };
        code_select::on_keys(div(), &self.select)
            .key_context(if self.blame { "Blame Code" } else { "Code" })
            .flex()
            .flex_col()
            .child(diff_view::header(label, selected.diff.as_ref(), theme).child(switch).when(!self.blame, |el| el.child(diff_view::switches(theme, cx))).child(find_bar::switch(&self.find, theme, cx)))
            .child(self.find.clone())
            .child(self.select.clone())
            .child(div().flex_1().min_h_0().child(body))
            // Where the keyboard is, so is what is searched.
            .track_focus(&self.diff_focus)
            .on_action(cx.listener(|this, _: &Search, window, cx| this.find.update(cx, |find, cx| find.open(window, cx))))
            // In the blame the keys go through its lines, and Enter shows a line's commit.
            .when(self.blame, |el| {
                el.on_action(cx.listener(|this, _: &Up, _, cx| this.step_blame(-1, cx)))
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.step_blame(1, cx)))
                    .on_action(cx.listener(|this, _: &PageUp, _, cx| this.step_blame(-parts::page(&this.blame_scroll, diff_view::ROW, cx), cx)))
                    .on_action(cx.listener(|this, _: &PageDown, _, cx| this.step_blame(parts::page(&this.blame_scroll, diff_view::ROW, cx), cx)))
                    .on_action(cx.listener(|this, _: &First, _, cx| this.step_blame(isize::MIN, cx)))
                    .on_action(cx.listener(|this, _: &Last, _, cx| this.step_blame(isize::MAX, cx)))
                    .on_action(cx.listener(|this, _: &Confirm, _, cx| this.open_blame_line(cx)))
            })
            .relative()
            .flex_shrink_0()
            .h(pt(self.diff_height))
            .max_h(relative(parts::MOST_HEIGHT))
            .border_t_1()
            .border_color(color(theme.line))
            .child(parts::splitter("diff-edge", EdgeAt::Top, || Split::Diff))
    }

    fn history_mode(&self, loaded: &Loaded, typing: bool, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex()
            .size_full()
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Split>, _, cx| {
                let (at, bounds) = (event.event.position, event.bounds);
                match event.drag(cx) {
                    Split::Details => this.details_width = look::points((bounds.right() - at.x).min(bounds.size.width * parts::MOST_WIDTH), cx).max(240.0),
                    Split::Diff => this.diff_height = look::points((bounds.bottom() - at.y).min(bounds.size.height * parts::MOST_HEIGHT), cx).max(80.0),
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .when_some(loaded.bisect.as_ref(), |el, progress| el.child(self.bisect_bar(progress, loaded, theme, cx)))
                    .when_some(self.following.as_ref(), |el, following| el.child(self.file_history_bar(following, loaded, theme, cx)))
                    .when(self.search_open, |el| el.child(self.search_bar(loaded, typing, theme, cx)))
                    .child(self.history(loaded, theme, cx))
                    .when_some(self.selected.as_ref(), |el, selected| el.child(self.diff(loaded, selected, theme, cx))),
            )
            .when_some(self.selected.as_ref(), |el, selected| el.child(self.details(loaded, selected, theme, cx)))
    }
}

fn history_row(
    loaded: &Loaded,
    row: usize,
    selected: Option<usize>,
    graph_width: f32,
    theme: &'static Theme,
    cx: &mut Context<DoGit>,
) -> Option<impl IntoElement + use<>> {
    let index = loaded.commit_at(row)?;
    let commit = &loaded.repo.commits[index];
    let query = loaded.found.as_ref().map(|found| &found.query);
    let dimmed = loaded.found.as_ref().is_some_and(|found| found.dim && !found.has(index));
    let marked = |text: &str| parts::marked(text, &query.map_or(Vec::new(), |q| q.marks(text)), theme);
    let hash = commit.id.to_hex_with_len(8).to_string();
    let hash = parts::marked(&hash, &query.map_or(Vec::new(), |q| q.hash_marks(commit.id, 8)), theme);
    let (weak, hover) = (color(theme.weak), color(theme.hover));
    Some(
        div()
            .id(row)
            .flex()
            .items_center()
            .w_full()
            .h(pt(ROW))
            .map(|el| if selected == Some(index) { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
            .when(dimmed, |el| el.opacity(DIMMED))
            .child(parts::graph_cell(loaded.graph().row(row), graph_width, theme))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap_2()
                    .items_center()
                    .when_some(loaded.badges.get(&commit.id), |el, badges| {
                        let marks = |name: &str| query.map_or(Vec::new(), |q| q.marks(name));
                        // A folded one that matches lights up the chip.
                        let found = badges.folded.iter().any(|name| !marks(name).is_empty());
                        el.child(parts::badges(badges, &marks, theme)).when_some(badges.folded.first().cloned(), |el, first| {
                            let more = div().id("folded").debug_selector(|| "folded".into()).flex_shrink_0().px_1().rounded(pt(3.0)).text_color(weak).cursor_pointer();
                            let more = more.when(found, |el| el.font_weight(gpui::FontWeight::BOLD).bg(color(theme.palette.modified).opacity(0.35)));
                            el.child(more.hover(move |el| el.bg(color(theme.line))).child(format!("+{}", badges.folded.len())).tooltip(parts::tip(badges.about_folded())).on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_branches(Some(&first), window, cx);
                                },
                            )))
                        })
                    })
                    .child(parts::cut_styled("summary", commit.summary.to_string(), marked(&commit.summary)).flex_1()),
            )
            .child(parts::cut_styled("author", commit.author_name.to_string(), marked(&commit.author_name)).w(pt(150.0)).pl_3().flex_shrink_0())
            .child(div().w(pt(130.0)).pl_2().flex_shrink_0().text_color(weak).child(git::format_time(commit.time_seconds, commit.time_offset)))
            .child(div().w(pt(look::for_code(80.0, cx))).flex_shrink_0().font(look::code_font(cx)).text_size(look::code_size(cx)).text_color(weak).child(hash))
            .debug_selector(|| format!("row-{row}"))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| this.open_commit_menu(index, event.position, window, cx)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                this.select(index, cx);
            })),
    )
}

impl Focusable for DoGit {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DoGit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        look::set_zoom(window, cx);
        let [history, files, diff, blame] = [&self.history, &self.files_scroll, &self.diff_scroll, &self.blame_scroll].map(look::of_list);
        self.places.keep([history, files, diff, blame, self.details_scroll.clone()], cx);
        let theme = Theme::of(window, cx);
        self.timing("drawing");
        let centered = |text: String| div().size_full().flex().items_center().justify_center().text_color(color(theme.weak)).child(text).into_any_element();
        let working_copy = self.changes.as_ref().zip(self.stashes.as_ref());
        let typing = self.search_field.focus_handle(cx).is_focused(window);
        let body = match (&self.state, self.mode, working_copy) {
            (State::Empty, ..) => self.no_repository("No repository open".into(), theme, cx).into_any_element(),
            (State::Loading(_), ..) => centered("Reading the history…".into()),
            (State::Failed(error), ..) => self.no_repository(error.clone(), theme, cx).into_any_element(),
            (State::Ready(loaded), Mode::History, _) => self.history_mode(loaded, typing, theme, cx).into_any_element(),
            (State::Ready(_), _, None) => centered("This repository has no working copy.".into()),
            (State::Ready(_), Mode::Changes, Some((changes, _))) => changes.clone().into_any_element(),
            (State::Ready(_), Mode::Stashes, Some((_, stashes))) => stashes.clone().into_any_element(),
        };
        div()
            .id("dogit")
            .key_context("DoGit")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::reload))
            .on_action(cx.listener(Self::open_search))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                if let Some(find) = this.find_bar(cx) {
                    find.update(cx, |find, cx| find.open(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &CurrentBranch, _, cx| this.toggle_head_only(cx)))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::show_shortcuts))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom(Some(1.0), cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom(Some(-1.0), cx)))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| this.zoom(None, cx)))
            .on_action(cx.listener(|this, _: &IgnoreWhitespace, _, cx| this.toggle_whitespace(cx)))
            .on_action(cx.listener(|this, _: &WholeFile, _, cx| this.toggle_whole_file(cx)))
            .on_action(cx.listener(|this, _: &SideBySide, _, cx| this.toggle_side_by_side(cx)))
            .on_action(cx.listener(|this, _: &WordWrap, _, cx| this.toggle_word_wrap(cx)))
            .on_action(cx.listener(Self::show_menu))
            .on_action(cx.listener(Self::write_message))
            .on_action(cx.listener(|this, _: &ToggleBlame, _, cx| this.toggle_blame(cx)))
            .on_action(cx.listener(Self::open_reflog))
            .on_action(cx.listener(Self::open_remotes))
            .on_action(cx.listener(Self::show_git_commands))
            .on_action(cx.listener(Self::apply_patch))
            .on_action(cx.listener(Self::open_in_diff_tool))
            .on_action(cx.listener(Self::close_search))
            .on_action(cx.listener(|this, _: &SwitchBranch, window, cx| this.open_branches(None, window, cx)))
            .on_action(cx.listener(|this, _: &ShowHistory, window, cx| this.show_mode(Mode::History, window, cx)))
            .on_action(cx.listener(|this, _: &ShowChanges, window, cx| this.show_mode(Mode::Changes, window, cx)))
            .on_action(cx.listener(|this, _: &ShowStashes, window, cx| this.show_mode(Mode::Stashes, window, cx)))
            .on_action(cx.listener(|this, _: &StageAll, _, cx| this.with_changes(cx, Changes::stage_all)))
            .on_action(cx.listener(|this, _: &UnstageAll, _, cx| this.with_changes(cx, Changes::unstage_all)))
            .on_action(cx.listener(|this, _: &Fetch, _, cx| this.with_remote(cx, Remote::fetch)))
            .on_action(cx.listener(|this, _: &Pull, _, cx| this.with_remote(cx, Remote::pull)))
            .on_action(cx.listener(|this, _: &Push, _, cx| this.with_remote(cx, Remote::push)))
            .on_action(cx.listener(Self::choose_push))
            .on_action(cx.listener(Self::ask_stash))
            .on_action(cx.listener(|this, _: &Commit, _, cx| {
                // Only where the message can be seen.
                if this.mode == Mode::Changes {
                    this.with_changes(cx, Changes::commit);
                }
            }))
            .on_action(cx.listener(|this, _: &Amend, window, cx| {
                this.show_mode(Mode::Changes, window, cx);
                this.with_changes(cx, Changes::toggle_amend);
            }))
            .on_action(cx.listener(|this, _: &NextList, window, cx| this.next_list(window, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.step(-this.page(cx), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.step(this.page(cx), cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.step(isize::MIN, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.step(isize::MAX, cx)))
            .flex()
            .flex_col()
            .size_full()
            .bg(color(theme.panel))
            .text_color(color(theme.text))
            .text_size(pt(13.0))
            .when_some(look::ui_font(cx), |el, font| el.font_family(font))
            .child(self.toolbar(theme, window, cx))
            .children(self.errors(theme, cx))
            .child(div().flex_1().min_h_0().child(body))
            // Docked, a panel under the mode; else a window over it.
            .child(self.git_log.clone())
            .child(self.branch_picker.clone())
            .child(self.repo_picker.clone())
            .child(self.file_menu.clone())
            .child(self.commit_menu.clone())
            .child(self.settings.clone())
            .child(self.shortcuts.clone())
            .child(self.log.clone())
            .child(self.rebase.clone())
            .child(self.reflog.clone())
            .child(self.remotes.clone())
            // Over the others, which stay open.
            .child(self.closing.clone())
    }
}

/// In the middle of the toolbar, where that is the title bar.
#[cfg(target_os = "macos")]
fn place_window_buttons(window: &Window, cx: &App) {
    let (x, y) = title_bar::buttons_at(look::scaled(title_bar::HEIGHT, cx).into());
    window.set_traffic_light_position(gpui::point(px(x), px(y)));
}

/// The system's title bar has them. GPUI can move them on macOS only.
#[cfg(not(target_os = "macos"))]
fn place_window_buttons(_: &Window, _: &App) {}

/// The toolbar as the title bar: room for the window buttons, its empty part
/// moves the window, and a double click there does what the system is set to.
/// What can be clicked in it blocks the mouse, so that it does neither.
/// In full screen the system takes the window buttons away.
#[cfg(target_os = "macos")]
fn as_title_bar(bar: gpui::Stateful<gpui::Div>, window: &Window, cx: &mut Context<DoGit>) -> gpui::Stateful<gpui::Div> {
    bar.when(!window.is_fullscreen(), |el| el.pl(px(title_bar::room())))
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, _| this.bar_pressed = true))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.bar_pressed = false))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.bar_pressed = false))
        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, window, _| {
            // The system has the mouse from here on, also its release. GPUI's test platform cannot move.
            if std::mem::take(&mut this.bar_pressed) && event.dragging() && !cfg!(test) {
                window.start_window_move();
            }
        }))
        .on_click(|event: &ClickEvent, window, _| {
            if event.click_count() == 2 {
                window.titlebar_double_click();
            }
        })
}

/// The toolbar as the title bar, where the system moves the window from its
/// empty part, maximises it on a double click and has its menu on a right
/// click. What can be clicked in it blocks the mouse, so that it does none of
/// them: with `occlude`, as `block_mouse_except_scroll` still lets the system
/// find the toolbar's area under a button, and take the press to move the
/// window. Our own window buttons end it (`window_buttons`).
#[cfg(windows)]
fn as_title_bar(bar: gpui::Stateful<gpui::Div>, window: &Window, _: &mut Context<DoGit>) -> gpui::Stateful<gpui::Div> {
    bar.window_control_area(gpui::WindowControlArea::Drag).when(!window.is_fullscreen(), |el| el.pr_0())
}

/// The system's title bar is above the toolbar.
#[cfg(not(any(target_os = "macos", windows)))]
fn as_title_bar(bar: gpui::Stateful<gpui::Div>, _: &Window, _: &mut Context<DoGit>) -> gpui::Stateful<gpui::Div> {
    bar
}

/// Windows: minimise, maximise and close, at the end of the toolbar.
#[cfg(windows)]
fn window_buttons(window: &Window, theme: &'static Theme) -> Option<gpui::Div> {
    crate::caption::buttons(window, theme)
}

/// The system draws them: in the title bar, or on macOS in the toolbar.
#[cfg(not(windows))]
fn window_buttons(_: &Window, _: &'static Theme) -> Option<gpui::Div> {
    None
}

/// The window driven with simulated input, drawn without a screen.
#[cfg(test)]
mod tests {
    use gpui::{Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, size};

    use super::*;
    use crate::changes::Side;
    use crate::config::CloseToTray;
    use crate::presets::{ACCENTS, Preset};
    use crate::remote_view::Ended;
    use crate::repos::RepoList;
    use crate::stash::StashOp;
    use crate::worktree::tests_support::{TempDir, git, temp_dir, temp_repo};

    /// The window on `repo`, with no list of repositories.
    fn open(repo: &Path, cx: &mut TestAppContext) -> (Entity<DoGit>, VisualTestContext) {
        open_window(Some(repo), Box::new(RepoList::default), cx)
    }

    /// The window on `repo`, or on none. Never with the user's own list: opening writes to it.
    fn open_window(repo: Option<&Path>, repos: Source, cx: &mut TestAppContext) -> (Entity<DoGit>, VisualTestContext) {
        open_with(repo, repos, Config::default(), cx)
    }

    /// Nor with the user's own config: the settings write to it.
    fn open_with(repo: Option<&Path>, repos: Source, config: Config, cx: &mut TestAppContext) -> (Entity<DoGit>, VisualTestContext) {
                let (view, cx) = cx.add_window_view(|window, cx| DoGit::new(repo.map(Path::to_path_buf), repos, config, Instant::now(), window, cx));
        cx.simulate_resize(size(px(1280.0), px(800.0)));
        cx.run_until_parked();
        (view, cx.clone())
    }

    /// 60 commits that each add a file; row 0 is commit 59.
    fn sixty() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        for i in 0..60 {
            std::fs::write(repo.join(format!("f{i}.rs")), "let a = 1;\n").unwrap();
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", &format!("commit {i}")]);
        }
        (tmp, repo)
    }

    fn keys(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    /// Cmd on macOS, Ctrl elsewhere, with `key`.
    fn cmd(key: &str) -> String {
        format!("{}-{key}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
    }

    fn selected(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Option<usize> {
        view.read_with(cx, |view, _| view.selected.as_ref().map(|s| s.commit))
    }

    fn rows(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> usize {
        view.read_with(cx, |view, _| if let State::Ready(loaded) = &view.state { loaded.rows() } else { 0 })
    }

    #[gpui::test]
    fn click_and_keys_select_a_commit_and_read_its_diff(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        assert_eq!(selected(view, cx), Some(0));
        // The second row, below the toolbar.
        cx.simulate_click(point(px(400.0), px(title_bar::HEIGHT + ROW * 1.5)), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(selected(view, cx), Some(1));
        keys(cx, "down down up");
        assert_eq!(selected(view, cx), Some(2));
        view.read_with(cx, |view, _| {
            let selected = view.selected.as_ref().unwrap();
            assert_eq!(selected.files.as_ref().unwrap().as_ref().unwrap().all()[0].path, "f57.rs");
            assert_eq!(selected.diff.as_ref().unwrap().as_ref().unwrap().additions, 1);
        });
        keys(cx, "end");
        assert_eq!(selected(view, cx), Some(59));
        keys(cx, "home");
        assert_eq!(selected(view, cx), Some(0));
    }

    #[gpui::test]
    fn wheel_scrolls_the_history(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        let offset = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.history.0.borrow().base_handle.offset().y);
        let at = point(px(400.0), px(300.0));
        for delta in [ScrollDelta::Lines(point(0.0, -3.0)), ScrollDelta::Pixels(point(px(0.0), px(-50.0)))] {
            let before = offset(cx);
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.simulate_event(ScrollEvent { position: at, delta, ..Default::default() });
            cx.run_until_parked();
            assert!(offset(cx) < before, "{delta:?} moved nothing");
        }
    }

    #[gpui::test]
    fn each_edge_resizes_its_own_panel(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, "home");
        let sizes = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| (view.details_width, view.diff_height));
        let drag = |from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(from + (to - from) * 0.5, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        };
        assert_eq!(sizes(cx), (380.0, 300.0));
        drag(point(px(1280.0 - 378.0), px(600.0)), point(px(800.0), px(600.0)), cx);
        assert_eq!(sizes(cx), (480.0, 300.0));
        drag(point(px(400.0), px(502.0)), point(px(400.0), px(400.0)), cx);
        assert_eq!(sizes(cx), (480.0, 400.0));
    }

    #[gpui::test]
    fn search_filters_steps_and_closes(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("f"));
        cx.simulate_input("commit 5");
        cx.run_until_parked();
        // 50 to 59, 45, 35, 25, 15 and 5, newest first; nothing was selected, so the first is.
        assert_eq!((rows(view, cx), selected(view, cx)), (15, Some(0)));
        keys(cx, "enter enter");
        assert_eq!(selected(view, cx), Some(2));
        keys(cx, "shift-enter shift-enter shift-enter");
        assert_eq!(selected(view, cx), Some(54)); // around the top, to commit 5
        // The arrow keys move in the history while typing.
        keys(cx, "up");
        assert_eq!(selected(view, cx), Some(44));
        keys(cx, "escape");
        assert_eq!((rows(view, cx), selected(view, cx)), (60, Some(44)));
        // The text is kept, and selected: typing replaces it.
        keys(cx, &cmd("f"));
        assert_eq!(rows(view, cx), 15);
        cx.simulate_input("nothing like it");
        cx.run_until_parked();
        assert_eq!(rows(view, cx), 0);
        // "Cmt" is nowhere, so it finds the words with its letters; "5" is as before.
        keys(cx, &cmd("a"));
        cx.simulate_input("Cmt 5");
        cx.run_until_parked();
        let by_letters = |cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| match &view.state {
                State::Ready(loaded) => loaded.found.as_ref().map(|found| found.query.by_letters().join(" ")),
                _ => None,
            })
        };
        assert_eq!((rows(view, cx), by_letters(cx).as_deref()), (15, Some("cmt")));
        keys(cx, "enter");
        assert!(selected(view, cx).is_some());
        // Once a commit has it as typed, only that one is left.
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "cmt 5"]);
        cx.update(|_, cx| view.update(cx, |view, cx| view.reload_history(cx)));
        cx.run_until_parked();
        assert_eq!((rows(view, cx), by_letters(cx).as_deref()), (1, Some("")));
    }

    #[gpui::test]
    fn searches_whole_messages_when_ticked(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "first\n\nAbout the gearbox."]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "second"]);
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("f"));
        cx.simulate_input("gearbox");
        cx.run_until_parked();
        assert_eq!(rows(view, cx), 0);
        press_on("search-messages", MouseButton::Left, cx);
        assert_eq!((rows(view, cx), selected(view, cx)), (1, Some(1)));
        // The keyboard is still in the field, and typing on searches messages too.
        cx.simulate_input("es");
        cx.run_until_parked();
        assert_eq!(rows(view, cx), 0);
        keys(cx, "backspace backspace");
        assert_eq!(rows(view, cx), 1);
        // It stays ticked while the bar is closed.
        keys(cx, "escape");
        assert_eq!(rows(view, cx), 2);
        keys(cx, &cmd("f"));
        assert_eq!(rows(view, cx), 1);
        press_on("search-messages", MouseButton::Left, cx);
        assert_eq!(rows(view, cx), 0);
    }

    fn search_text(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, cx| view.search_field.read(cx).text().to_string())
    }

    fn suggestions(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Vec<String> {
        view.read_with(cx, |view, _| view.suggestions.1.iter().map(|row| row.label.clone()).collect())
    }

    #[gpui::test]
    fn search_filters_are_offered_and_picked(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let commit = |summary: &str, author: &str, file: &str| {
            std::fs::create_dir_all(repo.join(file).parent().unwrap()).unwrap();
            std::fs::write(repo.join(file), summary).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", summary, &format!("--author={author}")]);
        };
        commit("one", "Ada Lovelace <ada@x.invalid>", "src/a.rs");
        commit("two", "Grace <grace@y.invalid>", "docs/b.md");
        commit("three", "Grace <grace@y.invalid>", "src/c.rs");
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("f"));
        // An empty box: every filter, under it.
        assert_eq!(suggestions(view, cx), ["author:", "after:", "before:", "path:", "code:", "regex:"]);
        assert!(cx.debug_bounds("suggestion-0").is_some());
        // Esc over the empty box leaves the search, as without the list.
        keys(cx, "escape");
        assert!(!view.read_with(cx, |view, _| view.search_open));
        keys(cx, &cmd("f"));
        cx.simulate_input("au");
        cx.run_until_parked();
        assert_eq!(suggestions(view, cx), ["author:"]);
        // Tab takes the first; then the authors, most commits first.
        keys(cx, "tab");
        assert_eq!(search_text(view, cx), "author:");
        assert_eq!(suggestions(view, cx), ["Grace", "Ada Lovelace"]);
        keys(cx, "down down enter");
        cx.run_until_parked();
        assert_eq!(search_text(view, cx), "author:\"Ada Lovelace\" ");
        assert_eq!(shown(view, cx), ["one"]);
        assert!(suggestions(view, cx).is_empty(), "between words");
        // A folder leads on to what is in it; a click picks.
        keys(cx, "backspace");
        cx.simulate_input(" path:");
        cx.run_until_parked();
        assert_eq!(suggestions(view, cx), ["docs/", "src/"]);
        press_on("suggestion-1", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!((search_text(view, cx).as_str(), suggestions(view, cx)), ("author:\"Ada Lovelace\" path:src/", vec!["src/a.rs".to_string(), "src/c.rs".to_string()]));
        assert_eq!(shown(view, cx), ["one"]);
        // Esc puts the list away, and only the next Esc leaves the search.
        keys(cx, "escape");
        assert!(cx.debug_bounds("suggestion-0").is_none());
        assert_eq!(shown(view, cx), ["one"]);
        // A list made for another text picks nothing in this one.
        view.read_with(cx, |view, _| view.search_field.clone()).update(cx, |field, cx| field.set_text("x", cx));
        view.update_in(cx, |view, window, cx| view.pick_suggestion(0, window, cx));
        assert_eq!(search_text(view, cx), "x");
        view.read_with(cx, |view, _| view.search_field.clone()).update(cx, |field, cx| field.set_text("author:\"Ada Lovelace\" path:src/", cx));
        // Words and filters together.
        cx.simulate_input("x");
        cx.run_until_parked();
        assert_eq!(rows(view, cx), 0);
        keys(cx, "escape escape");
        assert_eq!(rows(view, cx), 3);
    }

    #[gpui::test]
    fn search_matches_case_and_dims_the_rest(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        for summary in ["Fix a", "other", "fix b"] {
            git(&repo, &["commit", "-q", "--allow-empty", "-m", summary]);
        }
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("f"));
        cx.simulate_input("Fix");
        cx.run_until_parked();
        assert_eq!(shown(view, cx), ["fix b", "Fix a"]);
        press_on("search-case", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), ["Fix a"]);
        press_on("search-case", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), ["fix b", "Fix a"]);
        // Every commit, the others dimmed; Enter goes from match to match.
        press_on("only-matches", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), ["fix b", "other", "Fix a"]);
        assert_eq!(selected_message(view, cx), "Fix a", "still the one chosen");
        keys(cx, "enter");
        assert_eq!(selected_message(view, cx), "fix b", "around the top");
        keys(cx, "down");
        assert_eq!(selected_message(view, cx), "other", "one that does not match can be chosen");
        keys(cx, "enter");
        assert_eq!(selected_message(view, cx), "Fix a");
        keys(cx, "up shift-enter");
        assert_eq!(selected_message(view, cx), "fix b");
        // Back to the matches only: a commit that does not match gives way to the first that does.
        keys(cx, "down");
        press_on("only-matches", MouseButton::Left, cx);
        assert_eq!((shown(view, cx), selected_message(view, cx)), (vec!["fix b".to_string(), "Fix a".to_string()], "fix b".to_string()));
        // A new search keeps showing them all while it is off.
        press_on("only-matches", MouseButton::Left, cx);
        keys(cx, "backspace");
        cx.run_until_parked();
        assert_eq!(shown(view, cx).len(), 3);
    }

    #[gpui::test]
    fn searches_the_changes_for_a_text(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let commit = |summary: &str, text: &str| {
            std::fs::write(repo.join("a.txt"), text).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "--allow-empty", "-m", summary]);
        };
        commit("start", "x\n");
        commit("add it", "x\nlet total = 1;\n");
        commit("fix total", "x\nlet total = 2;\n");
        commit("drop it", "x\n");
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("f"));
        cx.simulate_input("code:\"total = \"");
        cx.run_until_parked();
        // Both lines have it once: only adding and removing it count, as with git log -S.
        assert_eq!(shown(view, cx), ["drop it", "add it"]);
        assert_eq!(view.read_with(cx, |view, _| view.search_progress), None);
        // With a word, among what that leaves.
        keys(cx, "end");
        cx.simulate_input(" drop");
        cx.run_until_parked();
        assert_eq!(shown(view, cx), ["drop it"]);
        // A regular expression: every change of a line that matches, as with git log -G.
        keys(cx, &cmd("a"));
        cx.simulate_input("regex:\"^let total = \\d;$\"");
        cx.run_until_parked();
        assert_eq!(shown(view, cx), ["drop it", "fix total", "add it"]);
    }

    /// The line of the match that was gone to, and how many there are.
    fn finds(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> (Option<usize>, usize) {
        view.read_with(cx, |view, cx| view.find_bar(cx).unwrap().read(cx).shown())
    }

    fn finding(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> bool {
        view.read_with(cx, |view, cx| view.find_bar(cx).unwrap().read(cx).is_open())
    }

    #[gpui::test]
    fn finds_text_in_a_diff_and_a_blame(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let lines = |from: u32, word: &str| (from..from + 200).map(|i| format!("line {i}{}\n", if i % 50 == 0 { word } else { "" })).collect::<String>();
        std::fs::write(repo.join("a.txt"), lines(1, "")).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        // Far to the right, after a tab and wide characters.
        let far = format!("{}\t{} Needle", " far".repeat(60), "界".repeat(40));
        std::fs::write(repo.join("a.txt"), lines(1, &far)).unwrap();
        git(&repo, &["commit", "-q", "-am", "second"]);
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("alt-f"));
        assert!(finding(view, cx));
        cx.simulate_input("needle");
        cx.run_until_parked();
        // Four hunks of a header, three lines before and after, a removed and an added line.
        assert_eq!(finds(view, cx), (Some(5), 4));
        // It is far to the right, and is scrolled to.
        let offset = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| look::of_list(&view.diff_scroll).offset());
        assert!(offset(cx).x < px(-1000.0), "{:?}", offset(cx));
        // Measured as the line is laid out, the match is in view.
        let shown = format!("line 50{}", far.replace('\t', "    "));
        let (left, right, width) = cx.update(|window, cx| {
            let run = gpui::TextRun { len: shown.len(), font: look::code_font(cx), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            let layout = window.text_system().layout_line(shown.as_str(), look::code_pixels(cx), &[run], None);
            let start = look::scaled(look::for_code(diff_view::GUTTER, cx), cx);
            let width = view.read(cx).diff_scroll.0.borrow().base_handle.bounds().size.width;
            (start + layout.x_for_index(shown.len() - 6), start + layout.x_for_index(shown.len()), width)
        });
        let x = offset(cx).x;
        assert!(left + x >= px(0.0) && right + x <= width, "{left:?} {right:?} {x:?} {width:?}");
        keys(cx, "enter down");
        assert_eq!(finds(view, cx), (Some(23), 4));
        keys(cx, "shift-enter shift-enter shift-enter");
        let (last, _) = finds(view, cx);
        assert!(last > Some(23), "around the top");
        assert!(offset(cx).y < px(0.0), "{:?}", offset(cx));
        // Neither moved the history, and ⌘F here is still about the diff.
        assert_eq!((selected(view, cx), rows(view, cx)), (Some(0), 2));
        keys(cx, &cmd("f"));
        assert!(!view.read_with(cx, |view, _| view.search_open));
        cx.simulate_input("line 1");
        cx.run_until_parked();
        assert!(finds(view, cx).1 > 4);
        // The same words in the blame, which is another text.
        view.update(cx, |view, cx| view.show_blame(true, cx));
        wait_for_blame(cx);
        assert_eq!(finds(view, cx), (None, 111));
        keys(cx, "enter enter");
        assert_eq!(finds(view, cx), (Some(9), 111));
        // Esc closes it; the keyboard is in the diff then, where ⌘F opens it again.
        keys(cx, "escape");
        assert!(!finding(view, cx));
        keys(cx, &cmd("f"));
        assert!(finding(view, cx));
        // From the history, ⌘F searches that, and Esc closes one after the other.
        view.update_in(cx, |view, window, cx| view.focus.focus(window, cx));
        keys(cx, &cmd("f"));
        assert!(view.read_with(cx, |view, _| view.search_open));
        keys(cx, "escape");
        assert!(!finding(view, cx) && view.read_with(cx, |view, _| view.search_open));
        keys(cx, "escape");
        assert!(!view.read_with(cx, |view, _| view.search_open));
    }

    #[gpui::test]
    fn every_file_list_counts_lines(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let write = |name: &str, text: &str| std::fs::write(repo.join(name), text).unwrap();
        write("a.txt", "one\ntwo\n");
        write("b.txt", "one\ntwo\n");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        write("a.txt", "one\n2\n3\n");
        git(&repo, &["rm", "-q", "b.txt"]);
        git(&repo, &["commit", "-q", "-am", "second"]);
        let (view, cx) = &mut open(&repo, cx);
        let counted = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.selected.as_ref().unwrap().files.as_ref().unwrap().as_ref().unwrap().counted());
        assert_eq!(counted(cx), ["a.txt +2 -1", "b.txt +0 -2"]);
        keys(cx, "down");
        assert_eq!(counted(cx), ["a.txt +2 -0", "b.txt +2 -0"]);

        // The same file staged and changed again, and one git does not know.
        write("a.txt", "one\n2\n3\n4\n");
        git(&repo, &["add", "."]);
        write("a.txt", "2\n3\n4\n");
        write("new.txt", "a\nb\nc");
        keys(cx, &cmd("2"));
        keys(cx, "f5");
        cx.run_until_parked();
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let of = |side, path: &str, cx: &mut VisualTestContext| changes.read_with(cx, |changes, _| changes.counted(side, path));
        assert_eq!((of(Side::Unstaged, "a.txt", cx), of(Side::Staged, "a.txt", cx)), (Some((0, 1)), Some((1, 0))));
        assert_eq!(of(Side::Unstaged, "new.txt", cx), Some((3, 0)));
        // Counted again when they are read again.
        write("new.txt", "a\n");
        git(&repo, &["add", "."]);
        keys(cx, "f5");
        cx.run_until_parked();
        assert_eq!((of(Side::Unstaged, "new.txt", cx), of(Side::Staged, "new.txt", cx)), (None, Some((1, 0))));

        git(&repo, &["stash", "-q"]);
        keys(cx, &cmd("3"));
        cx.run_until_parked();
        let stashes = view.read_with(cx, |view, _| view.stashes.clone().unwrap());
        assert_eq!(stashes.read_with(cx, |stashes, _| stashes.files().counted()), ["a.txt +1 -1", "new.txt +1 -0"], "against the commit it was made on");
    }

    #[gpui::test]
    fn blames_the_working_copy(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "second"]);
        std::fs::write(repo.join("a.txt"), "one\nTWO\nthree\n").unwrap();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("2"));
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let blamed = |cx: &mut VisualTestContext| {
            let lines = changes.read_with(cx, |changes, _| changes.blamed());
            lines.into_iter().map(|(by, text)| format!("{by}:{text}")).collect::<Vec<_>>().join(" ")
        };
        press_on("changes-blame", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(blamed(cx), "first:one -:TWO -:three");
        // The find bar looks in it.
        keys(cx, &cmd("alt-f"));
        cx.simulate_input("t");
        cx.run_until_parked();
        assert_eq!(finds(view, cx).1, 2);
        keys(cx, "escape");
        // A file git does not know yet: all of it.
        std::fs::write(repo.join("new.txt"), "x\ny\n").unwrap();
        changes.update(cx, |changes, cx| changes.refresh(cx));
        cx.run_until_parked();
        changes.update(cx, |changes, cx| changes.step(1, cx));
        cx.run_until_parked();
        assert_eq!(blamed(cx), "-:x -:y");
        // Back to the diff, and to the blame of the first file from its menu.
        press_on("changes-diff", MouseButton::Left, cx);
        assert!(changes.read_with(cx, |changes, _| changes.blamed().is_empty()));
        changes.update(cx, |changes, cx| changes.step(-1, cx));
        press_on("Unstaged-0", MouseButton::Right, cx);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Show file history", "Blame", "Copy path", "Copy diff as patch", "Discard changes…"]);
        keys(cx, "down enter");
        cx.run_until_parked();
        assert_eq!(blamed(cx), "first:one -:TWO -:three");
        // Tab goes to its lines; Enter on one not committed does nothing, Tab goes back.
        keys(cx, "tab down enter");
        assert_eq!((changes.read_with(cx, |changes, _| changes.blame_at()), view.read_with(cx, |view, _| view.mode)), (Some(1), Mode::Changes));
        keys(cx, "tab");
        assert_eq!(changes.read_with(cx, |changes, _| changes.blame_at()), None);
        // A committed line shows its commit in the history; one not committed does nothing.
        press_on("blame-1", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
        press_on("blame-0", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
        assert_eq!(selected_message(view, cx), "first");
    }

    #[gpui::test]
    fn finds_text_in_changes_and_stashes(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        std::fs::write(repo.join("a.txt"), "one two\ntwo\nTwo\n").unwrap();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("2"));
        keys(cx, &cmd("alt-f"));
        // A letter or Space in the field is text, not a shortcut of the list.
        cx.simulate_input("e two");
        cx.run_until_parked();
        assert_eq!(finds(view, cx).1, 1);
        keys(cx, &cmd("a"));
        cx.simulate_input("two");
        cx.run_until_parked();
        // Read again without a change, it stays where it is.
        keys(cx, "enter");
        let at = finds(view, cx);
        assert_eq!(at.1, 3);
        keys(cx, "f5");
        cx.run_until_parked();
        assert_eq!(finds(view, cx), at);
        // Esc goes on to the diff, whose lines are staged with the keys.
        keys(cx, "escape");
        assert!(!finding(view, cx));
        keys(cx, "down space");
        assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]).trim(), "a.txt");

        git(&repo, &["stash", "-q"]);
        keys(cx, &cmd("3"));
        assert!(!finding(view, cx), "each mode has its own");
        let button = cx.debug_bounds("find").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        cx.simulate_input("two");
        cx.run_until_parked();
        assert_eq!(finds(view, cx).1, 3);
        // Not Two; the keyboard stays in the field, where tw is in no whole word.
        press_on("find-case", MouseButton::Left, cx);
        assert_eq!(finds(view, cx).1, 2);
        press_on("find-case", MouseButton::Left, cx);
        press_on("find-words", MouseButton::Left, cx);
        assert_eq!(finds(view, cx).1, 3);
        keys(cx, "backspace");
        cx.run_until_parked();
        assert_eq!(finds(view, cx).1, 0);
        let close = cx.debug_bounds("close-find").unwrap().center();
        cx.simulate_click(close, Modifiers::none());
        cx.run_until_parked();
        assert!(!finding(view, cx));
    }

    #[gpui::test]
    fn stages_and_commits_with_the_keyboard(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        for file in ["a.txt", "b.txt"] {
            std::fs::write(repo.join(file), "one\n").unwrap();
        }
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        for file in ["a.txt", "b.txt"] {
            std::fs::write(repo.join(file), "one\ntwo\n").unwrap();
        }
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("2"));
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let lists = |cx: &mut VisualTestContext| {
            changes.read_with(cx, |c, _| [Side::Unstaged, Side::Staged].map(|side| c.paths(side).join(" ")))
        };
        assert_eq!(lists(cx), ["a.txt b.txt", ""]);
        keys(cx, "space");
        assert_eq!(lists(cx), ["b.txt", "a.txt"]);
        // The cursor stayed in the unstaged list, and its file's diff is shown.
        assert_eq!(changes.read_with(cx, |c, _| c.shown().map(String::from)).as_deref(), Some("b.txt"));
        // Down goes on into the staged files; Space there unstages.
        keys(cx, "down space");
        assert_eq!(lists(cx), ["a.txt b.txt", ""]);
        keys(cx, "home space");

        // Nothing to commit without a message.
        keys(cx, &cmd("enter"));
        assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).trim(), "1");
        let message = changes.read_with(cx, |c, _| c.message().clone());
        cx.update(|window, cx| message.update(cx, |message, cx| message.take_focus(window, cx)));
        // A long summary is pointed out beside the button.
        cx.simulate_input(&"x".repeat(51));
        cx.run_until_parked();
        assert!(cx.debug_bounds("summary-hint").is_some());
        keys(cx, &cmd("a"));
        cx.simulate_input("Second commit");
        cx.run_until_parked();
        assert!(cx.debug_bounds("summary-hint").is_none());
        keys(cx, "enter enter");
        cx.simulate_input("With details.");
        keys(cx, &cmd("enter"));
        assert_eq!(changes.read_with(cx, |c, _| c.error().map(String::from)), None);
        assert_eq!(git(&repo, &["log", "-1", "--format=%B"]).trim(), "Second commit\n\nWith details.");
        assert_eq!(git(&repo, &["show", "--name-only", "--format="]).trim(), "a.txt");
        assert_eq!(lists(cx), ["b.txt", ""]);
        assert_eq!(message.read_with(cx, |m, _| m.text().to_string()), "");
        // The history has the new commit.
        assert_eq!(rows(view, cx), 2);
    }

    #[gpui::test]
    fn the_commit_box_has_the_template_and_names_coauthors(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["-c", "user.name=Ann Lee", "-c", "user.email=ann@example.com", "commit", "-q", "-m", "one"]);
        git(&repo, &["-c", "user.name=Bo Berg", "-c", "user.email=bo@example.com", "commit", "-q", "--allow-empty", "-m", "two"]);
        let template = "\n\n# Why was it needed?\n";
        std::fs::write(repo.join(".git").join("message.txt"), template).unwrap();
        git(&repo, &["config", "commit.template", ".git/message.txt"]);
        std::fs::write(repo.join("a.txt"), "b\n").unwrap();
        git(&repo, &["add", "a.txt"]);

        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        assert_eq!(message(changes, cx), template);
        // Untouched, it is not a message.
        keys(cx, &cmd("enter"));
        assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).trim(), "2");
        // Typed at the top, above the template's lines.
        let message_field = changes.read_with(cx, |c, _| c.message().clone());
        cx.update(|window, cx| message_field.update(cx, |field, cx| field.focus_handle(cx).focus(window, cx)));
        cx.simulate_input("Fix the crash");
        cx.run_until_parked();
        assert_eq!(message(changes, cx), "Fix the crash\n\n# Why was it needed?\n");

        // Co-author…: the people of the recent commits, searched.
        press_on("coauthor", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(cx.debug_bounds("coauthor-menu").is_some());
        assert!(cx.debug_bounds("coauthor-1").is_some(), "Ann and Bo");
        cx.simulate_input("bo");
        cx.run_until_parked();
        assert!(cx.debug_bounds("coauthor-1").is_none());
        keys(cx, "enter");
        assert!(cx.debug_bounds("coauthor-menu").is_none());
        assert_eq!(message(changes, cx), "Fix the crash\n\nCo-authored-by: Bo Berg <bo@example.com>\n\n# Why was it needed?");
        // Writing goes on at the end of the summary.
        cx.simulate_input(" on start");
        cx.run_until_parked();
        assert!(message(changes, cx).starts_with("Fix the crash on start\n\nCo-authored-by"));
        // Esc leaves it as it was.
        press_on("coauthor", MouseButton::Left, cx);
        cx.run_until_parked();
        keys(cx, "escape");
        assert!(cx.debug_bounds("coauthor-menu").is_none());

        keys(cx, &cmd("enter"));
        cx.run_until_parked();
        assert_eq!(git(&repo, &["log", "-1", "--format=%B"]).trim(), "Fix the crash on start\n\nCo-authored-by: Bo Berg <bo@example.com>");
        // The template again for the next one.
        assert_eq!(message(changes, cx), template);
    }

    /// The text in the message field.
    fn message(changes: &Entity<Changes>, cx: &mut VisualTestContext) -> String {
        changes.read_with(cx, |c, cx| c.message().read(cx).text().to_string())
    }

    fn write_message(text: &str, changes: &Entity<Changes>, cx: &mut VisualTestContext) {
        let message = changes.read_with(cx, |c, _| c.message().clone());
        cx.update(|window, cx| message.update(cx, |message, cx| message.take_focus(window, cx)));
        cx.simulate_input(text);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn discards_changes_after_asking(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let write = |file: &str, text: &str| std::fs::write(repo.join(file), text).unwrap();
        let read = |file: &str| std::fs::read_to_string(repo.join(file)).unwrap_or_default();
        std::fs::create_dir(repo.join("src")).unwrap();
        for file in ["a.txt", "b.txt", "src/c.txt"] {
            write(file, "one\n");
        }
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        write("a.txt", "staged\n");
        git(&repo, &["add", "."]);
        for file in ["a.txt", "b.txt", "new.txt", "src/c.txt", "src/new.txt"] {
            write(file, "two\n");
        }
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let asked = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.asks_to_discard()).unwrap_or_default();
        // Rows: src, c.txt, new.txt, a.txt, b.txt, new.txt.
        assert_eq!(lists(changes, cx), ["", "a.txt b.txt new.txt src/c.txt src/new.txt", "a.txt"]);
        keys(cx, "home down down down");
        assert_eq!(changes.read_with(cx, |c, _| c.cursor_name()), "a.txt");

        // Escape changes nothing; Enter does it, and what is staged stays.
        keys(cx, "delete");
        assert!(asked(cx).starts_with("Discard the changes to a.txt? What is staged stays."), "{}", asked(cx));
        keys(cx, "escape");
        assert_eq!((asked(cx), read("a.txt")), (String::new(), "two\n".into()));
        keys(cx, &cmd("backspace"));
        keys(cx, "enter");
        assert_eq!(read("a.txt").replace('\r', ""), "staged\n");
        assert_eq!(lists(changes, cx), ["", "b.txt new.txt src/c.txt src/new.txt", "a.txt"]);
        assert_eq!(changes.read_with(cx, |c, _| c.info().map(String::from)).as_deref(), Some("Discarded the changes to a.txt"));
        // The next file has the cursor, and the list the keyboard.
        assert_eq!(changes.read_with(cx, |c, _| c.cursor_name()), "b.txt");

        // By the menu of a folder.
        press_on("Unstaged-0", MouseButton::Right, cx);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Show folder history", "Copy path", "Discard changes…"]);
        keys(cx, "down down enter");
        assert!(asked(cx).starts_with("Discard the changes to src/c.txt and delete src/new.txt?"), "{}", asked(cx));
        keys(cx, "enter");
        assert_eq!((read("src/c.txt").replace('\r', ""), repo.join("src/new.txt").exists()), ("one\n".into(), false));

        // Not what became something else while it was asked.
        press_on("discard-all", MouseButton::Left, cx);
        assert!(asked(cx).starts_with("Discard the changes to b.txt and delete new.txt?"), "{}", asked(cx));
        git(&repo, &["add", "new.txt"]);
        changed(view, HISTORY, cx);
        assert!(asked(cx).starts_with("Discard the changes to b.txt? "), "{}", asked(cx));
        keys(cx, "enter");
        assert_eq!((lists(changes, cx), read("new.txt")), (["".into(), "".into(), "a.txt new.txt".into()], "two\n".into()));

        // In the list of staged files, and in the message, the keys do nothing of the kind.
        write("b.txt", "three\n");
        changed(view, HISTORY, cx);
        keys(cx, "end delete");
        assert_eq!(asked(cx), "");
        write_message("text", changes, cx);
        keys(cx, "backspace");
        keys(cx, "home delete");
        assert_eq!((asked(cx), message(changes, cx)), (String::new(), "ex".into()));
    }

    /// A file with two hunks, changed: a and b at its start, y and z at its end.
    fn two_hunks() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        let middle: String = (0..10).map(|i| format!("{i}\n")).collect();
        for file in ["one.txt", "two.txt"] {
            std::fs::write(repo.join(file), format!("a\nb\n{middle}y\nz\n")).unwrap();
        }
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        std::fs::write(repo.join("one.txt"), format!("A\nB\n{middle}Y\nZ\n")).unwrap();
        std::fs::write(repo.join("two.txt"), format!("a\nb\n{middle}y\nZ\n")).unwrap();
        (tmp, repo)
    }

    /// The lines that are staged, as "-old +new".
    fn staged_lines(repo: &Path) -> String {
        let diff = git(repo, &["diff", "--cached", "-U0"]);
        diff.lines().filter(|line| line.starts_with(['+', '-']) && line.len() == 2).collect::<Vec<_>>().join(" ")
    }

    #[gpui::test]
    fn stages_hunks_and_lines_with_the_keyboard(cx: &mut TestAppContext) {
        let (_tmp, repo) = two_hunks();
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        let picked = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.picked());
        assert_eq!(picked(cx), "");
        // Tab goes to the first hunk, the arrows to the others.
        keys(cx, "tab");
        assert_eq!(picked(cx), "-a -b +A +B");
        keys(cx, "down");
        assert_eq!(picked(cx), "-y -z +Y +Z");
        keys(cx, "up shift-down");
        assert_eq!(picked(cx), "-a -b +A +B -y -z +Y +Z");
        // Right: line by line. Left: the hunk again.
        keys(cx, "up right down shift-down");
        assert_eq!(picked(cx), "-b +A");
        keys(cx, "left");
        assert_eq!(picked(cx), "-a -b +A +B");

        // Space stages it, and goes on with the next.
        keys(cx, "space");
        assert_eq!(staged_lines(&repo), "-a -b +A +B");
        assert_eq!((lists(changes, cx), picked(cx)), (["".into(), "one.txt two.txt".into(), "one.txt".into()], "-y -z +Y +Z".into()));
        // The last of a file: the next file.
        keys(cx, "space");
        assert_eq!(lists(changes, cx), ["", "two.txt", "one.txt"]);
        assert_eq!((changes.read_with(cx, |c, _| c.shown().map(String::from)).as_deref(), picked(cx)), (Some("two.txt"), "-z +Z".into()));
        // After the last of all, nothing is unstaged by the same key.
        keys(cx, "space");
        assert_eq!((lists(changes, cx), picked(cx)), (["".into(), "".into(), "one.txt two.txt".into()], "".into()));

        // Unstaging a line of the staged diff. Tab and Esc go back to the files.
        keys(cx, "tab home tab right");
        assert_eq!((changes.read_with(cx, |c, _| c.shown().map(String::from)).as_deref(), picked(cx)), (Some("one.txt"), "-a".into()));
        keys(cx, "space");
        assert_eq!(staged_lines(&repo), "-b +A +B -y -z +Y +Z -z +Z");
        assert_eq!(picked(cx), "-b");
        keys(cx, "escape");
        assert_eq!(picked(cx), "");
        keys(cx, "end");
        assert_eq!(changes.read_with(cx, |c, _| c.cursor_name()), "two.txt");
        assert_eq!(changes.read_with(cx, |c, _| c.error().map(String::from)), None);
    }

    #[gpui::test]
    fn changes_are_copied_as_patches_whole_or_by_lines(cx: &mut TestAppContext) {
        let (_tmp, repo) = two_hunks();
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let info = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.info().map(String::from));
        // Applied to what is staged, a copied patch stages what it has.
        let stage = |cx: &mut VisualTestContext| {
            std::fs::write(repo.join(".git/copied.diff"), clipboard(cx)).unwrap();
            git(&repo, &["apply", "--cached", ".git/copied.diff"]);
            let staged = staged_lines(&repo);
            git(&repo, &["reset", "-q"]);
            staged
        };
        // The whole file, from its menu.
        press_on("Unstaged-0", MouseButton::Right, cx);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown())[3], "Copy diff as patch");
        keys(cx, "down down down enter");
        assert_eq!(info(cx).as_deref(), Some("Copied one.txt as a patch"));
        assert_eq!(stage(cx), "-a -b +A +B -y -z +Y +Z");
        changed(view, HISTORY, cx);
        // Picked lines, with the button and with the keys.
        press_on("copy-lines", MouseButton::Left, cx);
        assert_eq!(info(cx).as_deref(), Some("Copied one.txt as a patch"), "nothing is picked yet");
        press_on("line-1", MouseButton::Left, cx);
        press_on("copy-lines", MouseButton::Left, cx);
        assert_eq!(info(cx).as_deref(), Some("Copied 1 line as a patch"));
        assert_eq!(stage(cx), "-a");
        keys(cx, "down");
        let picked = changes.read_with(cx, |c, _| c.picked());
        keys(cx, &cmd("c"));
        assert_eq!(stage(cx).split(' ').count(), picked.split(' ').count());
    }

    #[gpui::test]
    fn files_open_in_the_diff_tool(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        for text in ["one\n", "two\n"] {
            std::fs::write(repo.join("a.txt"), text).unwrap();
            git(&repo, &["add", "a.txt"]);
            git(&repo, &["commit", "-q", "-m", text.trim()]);
        }
        std::fs::write(repo.join("a.txt"), "three\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();
        // A tool that writes down the two files it is given.
        let seen = repo.join(".git").join("seen.txt");
        let seen_arg = seen.to_string_lossy().replace('\\', "/");
        // As a GUI tool, which `git difftool` alone would not run.
        git(&repo, &["config", "diff.guitool", "probe"]);
        git(&repo, &["config", "difftool.probe.cmd", &format!("cat \"$LOCAL\" \"$REMOTE\" > '{seen_arg}'")]);
        let read = || std::fs::read_to_string(&seen).unwrap_or_default();

        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        // Not for a new file: there is nothing to compare it with.
        press_on("Unstaged-1", MouseButton::Right, cx);
        assert!(!menu.read_with(cx, |menu, _| menu.shown()).iter().any(|act| act.starts_with("Open in")));
        keys(cx, "escape");
        press_on("Unstaged-0", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown())[..3], ["Show file history", "Blame", "Open in probe"]);
        keys(cx, "down down enter");
        cx.run_until_parked();
        assert_eq!(read(), "two\nthree\n");
        assert_eq!(changes.read_with(cx, |c, _| c.info().map(String::from)).as_deref(), Some("Opened a.txt in probe"));

        // In the history, the selected commit's file against its parent.
        keys(cx, &cmd("1"));
        cx.run_until_parked();
        keys(cx, "tab");
        cx.run_until_parked();
        keys(cx, &cmd("shift-d"));
        cx.run_until_parked();
        assert_eq!(read(), "one\ntwo\n");
        // A first commit, against nothing.
        keys(cx, "tab down tab");
        cx.run_until_parked();
        keys(cx, &cmd("shift-d"));
        cx.run_until_parked();
        assert_eq!(read(), "one\n");
    }

    #[gpui::test]
    fn picks_lines_with_the_mouse(cx: &mut TestAppContext) {
        let (_tmp, repo) = two_hunks();
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let picked = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.picked());
        let at = |row: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(row).unwrap().origin + point(px(100.0), px(9.0));
        // Header, -a -b +A +B, three lines; header, three lines, -y -z +Y +Z.
        press_on("line-1", MouseButton::Left, cx);
        assert_eq!(picked(cx), "-a");
        let secondary = cx.update(|_, cx| Modifiers::secondary_key(cx));
        for (row, modifiers, now) in [
            ("line-3", secondary, "-a +A"),
            ("line-1", secondary, "+A"),
            ("line-13", Modifiers::shift(), "-a -b +A +B -y -z"),
            ("line-6", Modifiers::none(), ""),
            ("line-8", Modifiers::none(), "-y -z +Y +Z"),
        ] {
            let at = at(row, cx);
            cx.simulate_click(at, modifiers);
            assert_eq!(picked(cx), now, "{row}");
        }
        // Dragging, also over lines that are not changed. Moving after it picks nothing.
        let (from, to, past) = (at("line-2", cx), at("line-6", cx), at("line-12", cx));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        assert_eq!(picked(cx), "-b +A +B");
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(past, None, Modifiers::none());
        assert_eq!(picked(cx), "-b +A +B");

        // What is picked stays when the same is read again.
        changed(view, HISTORY, cx);
        assert_eq!(picked(cx), "-b +A +B");
        press_on("stage-lines", MouseButton::Left, cx);
        assert_eq!(staged_lines(&repo), "-b +A +B");

        // The buttons of a hunk: no line is picked by them. Rows: header, -a, six lines, ...
        let header = at("line-0", cx);
        cx.simulate_click(header, Modifiers::none());
        assert_eq!(picked(cx), "-a");
        keys(cx, "escape");
        let second = changes.read_with(cx, |c, _| c.diff_rows()) - 8;
        let button: &'static str = format!("discard-hunk-{second}").leak();
        press_on(button, MouseButton::Left, cx);
        let asked = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.asks_to_discard()).unwrap_or_default();
        assert_eq!((asked(cx), picked(cx)), ("Discard 4 lines of the changes to one.txt? This cannot be undone.".into(), "".into()));
        keys(cx, "enter");
        assert!(std::fs::read_to_string(repo.join("one.txt")).unwrap().replace('\r', "").ends_with("9\ny\nz\n"));
        press_on("stage-hunk-0", MouseButton::Left, cx);
        assert_eq!(staged_lines(&repo), "-a -b +A +B");
        assert_eq!(lists(changes, cx), ["", "two.txt", "one.txt"]);
    }

    /// Drag from the start of the code of a line to the end of another's, or the other way round.
    fn drag_code(from: &'static str, to: &'static str, back: bool, cx: &mut VisualTestContext) {
        let [first, last] = [from, to].map(|row| cx.debug_bounds(row).unwrap_or_else(|| panic!("no {row} on the screen")));
        let ends = [point(first.left() + px(1.0), first.center().y), point(last.right() - px(20.0), last.center().y)];
        let [from, to] = if back { [ends[1], ends[0]] } else { ends };
        cx.simulate_mouse_move(from, None, Modifiers::none());
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }

    fn copied_text(cx: &mut VisualTestContext) -> String {
        keys(cx, &cmd("c"));
        cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default()
    }

    fn click_times(at: gpui::Point<gpui::Pixels>, click_count: usize, cx: &mut VisualTestContext) {
        for click_count in 1..=click_count {
            cx.simulate_event(gpui::MouseDownEvent { position: at, button: MouseButton::Left, modifiers: Modifiers::none(), click_count, first_mouse: false });
            cx.simulate_event(gpui::MouseUpEvent { position: at, button: MouseButton::Left, modifiers: Modifiers::none(), click_count });
        }
        cx.run_until_parked();
    }

    #[gpui::test]
    fn text_of_a_changed_files_diff_is_selected_and_copied(cx: &mut TestAppContext) {
        let (_tmp, repo) = two_hunks();
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        let picked = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.picked());
        // Header, -a -b +A +B, three lines; header, three lines, -y -z +Y +Z.
        drag_code("code-2", "code-5", false, cx);
        assert_eq!((copied_text(cx), picked(cx)), ("b\nA\nB\n0".into(), "".into()), "without signs, and no lines picked");
        drag_code("code-6", "code-9", true, cx);
        assert_eq!(copied_text(cx), "1\n2\n7", "a hunk's header is not text");
        // A click still picks the line, and Ctrl+C is then its patch.
        press_on("line-1", MouseButton::Left, cx);
        assert_eq!(picked(cx), "-a");
        assert!(copied_text(cx).contains("@@"));
        // The keys pick lines again too.
        drag_code("code-2", "code-3", false, cx);
        assert_eq!(copied_text(cx), "b\nA");
        keys(cx, "down");
        assert_ne!(picked(cx), "");
        assert!(copied_text(cx).contains("@@"));
        keys(cx, &cmd("a"));
        assert_eq!((copied_text(cx), picked(cx)), ("a\nb\nA\nB\n0\n1\n2\n7\n8\n9\ny\nz\nY\nZ".into(), "".into()));

        // Side by side only the side it began on.
        press_on("side-by-side-switch", MouseButton::Left, cx);
        drag_code("code-1", "code-2", false, cx);
        assert_eq!(copied_text(cx), "a\nb");
        drag_code("code-3", "code-5", false, cx);
        assert_eq!(copied_text(cx), "A\nB\n0");
        // Going over the other side goes on in its own.
        drag_code("code-1", "code-4", false, cx);
        assert_eq!(copied_text(cx), "a\nb");
    }

    #[gpui::test]
    fn text_of_a_commits_diff_and_blame_is_selected_and_copied(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let long: String = (0..200).map(|i| format!("\tlet größe = {i};\n")).collect();
        std::fs::write(repo.join("one.rs"), long).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        let (view, cx) = &mut open(&repo, cx);
        cx.run_until_parked();
        drag_code("code-1", "code-2", false, cx);
        assert_eq!(copied_text(cx), "\tlet größe = 0;\n\tlet größe = 1;");
        // Two clicks take a word, three a line; Shift goes on from there.
        let first = cx.debug_bounds("code-1").unwrap();
        let word = view.update_in(cx, |_, window, cx| {
            let text = "    let größe";
            let run = gpui::TextRun { len: text.len(), font: look::code_font(cx), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            window.text_system().layout_line(text, look::code_pixels(cx), &[run], None).x_for_index(text.len() - 1)
        });
        let word = point(first.left() + word, first.center().y);
        click_times(word, 2, cx);
        assert_eq!(copied_text(cx), "größe");
        click_times(word, 3, cx);
        assert_eq!(copied_text(cx), "\tlet größe = 0;");
        let third = cx.debug_bounds("code-3").unwrap().center();
        cx.simulate_click(third, Modifiers::shift());
        assert_eq!(copied_text(cx).lines().count(), 3);

        // The right-click menu: what is selected, or else the line, and the keyboard goes back.
        drag_code("code-1", "code-2", false, cx);
        let menu = |cx: &mut VisualTestContext| view.read_with(cx, |view, cx| view.select.read(cx).menu());
        let clipboard = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        press_on("code-2", MouseButton::Right, cx);
        assert_eq!(menu(cx), ["Copy", "Select all"]);
        keys(cx, "enter");
        assert_eq!((clipboard(cx).lines().count(), menu(cx).len()), (2, 0));
        press_on("code-3", MouseButton::Right, cx);
        press_on("code-menu-1", MouseButton::Left, cx);
        assert_eq!(copied_text(cx).lines().count(), 200);
        press_on("code-3", MouseButton::Left, cx);
        press_on("code-3", MouseButton::Right, cx);
        assert_eq!(menu(cx), ["Copy line", "Select all"]);
        press_on("code-menu-0", MouseButton::Left, cx);
        assert_eq!(clipboard(cx), "\tlet größe = 2;");
        press_on("code-3", MouseButton::Right, cx);
        keys(cx, "escape");
        assert!(menu(cx).is_empty());

        // Held below the diff, it scrolls on to the end.
        let from = point(first.left() + px(1.0), first.center().y);
        let below = point(from.x, px(5000.0));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::none());
        for _ in 0..200 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
        }
        cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::none());
        assert_eq!(copied_text(cx).lines().count(), 200);

        press_on("show-blame", MouseButton::Left, cx);
        wait_for_blame(cx);
        drag_code("code-0", "code-1", false, cx);
        assert_eq!(copied_text(cx), "\tlet größe = 0;\n\tlet größe = 1;");
        // Another text: nothing is selected of it.
        press_on("show-diff", MouseButton::Left, cx);
        assert_eq!(view.read_with(cx, |view, cx| view.select.read(cx).selected()), "");
    }

    #[gpui::test]
    fn dragging_the_scrollbar_of_a_diff_selects_no_text(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        // Longer than the panel is wide, so that there is code under the scrollbar.
        let long: String = (0..200).map(|i| format!("{i} {}\n", "word ".repeat(100))).collect();
        std::fs::write(repo.join("one.txt"), long).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        let (view, cx) = &mut open(&repo, cx);
        cx.run_until_parked();
        let offset = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.diff_scroll.0.borrow().base_handle.offset().y);
        let selected = |cx: &mut VisualTestContext| view.read_with(cx, |view, cx| (view.select.read(cx).selected(), view.select.read(cx).is_dragging()));
        let bar = cx.debug_bounds("diff-bar").expect("the diff has a scrollbar");
        // Where a line of code is under it, not the hunk's header.
        let code = cx.debug_bounds("code-1").unwrap();
        let thumb = point(bar.center().x, code.center().y);
        assert!(code.contains(&thumb));
        cx.simulate_mouse_move(thumb, None, Modifiers::none());
        cx.simulate_mouse_down(thumb, MouseButton::Left, Modifiers::none());
        // Down, and off the bar onto the code.
        for (left, down) in [(0.0, 20.0), (0.0, 60.0), (80.0, 100.0)] {
            cx.simulate_mouse_move(thumb + point(px(-left), px(down)), MouseButton::Left, Modifiers::none());
            assert_eq!(selected(cx), (String::new(), false));
            assert_eq!(cx.update(|_, cx| cx.active_drag_cursor_style()), Some(gpui::CursorStyle::Arrow));
        }
        let dragged = offset(cx);
        assert!(dragged < px(0.0), "it scrolled");
        cx.simulate_mouse_up(thumb + point(px(-80.0), px(100.0)), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(selected(cx), (String::new(), false));
        // The wheel over the bar still scrolls the text under it.
        cx.simulate_event(ScrollEvent { position: thumb, delta: ScrollDelta::Pixels(point(px(0.0), px(-50.0))), ..Default::default() });
        cx.run_until_parked();
        assert!(offset(cx) < dragged);
    }

    #[gpui::test]
    fn the_track_and_the_arrows_of_a_scrollbar_scroll(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let long: String = (0..400).map(|i| format!("{i} {}\n", "word ".repeat(100))).collect();
        std::fs::write(repo.join("one.txt"), long).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        let (view, cx) = &mut open(&repo, cx);
        cx.run_until_parked();
        let handle = view.read_with(cx, |view, _| view.diff_scroll.0.borrow().base_handle.clone());
        let share = || -handle.offset().y / handle.max_offset().y;
        let bar = cx.debug_bounds("diff-bar").expect("it is there as soon as the diff is");
        assert!(handle.bounds().right() <= bar.left(), "with room of its own");

        // A press on the track goes there, and a drag goes on from it.
        let [middle, low] = [0.5, 0.75].map(|part| point(bar.center().x, bar.top() + bar.size.height * part));
        cx.simulate_mouse_move(middle, None, Modifiers::none());
        cx.simulate_mouse_down(middle, MouseButton::Left, Modifiers::none());
        assert!((share() - 0.5).abs() < 0.01, "{}", share());
        cx.simulate_mouse_move(middle + point(px(0.0), px(4.0)), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(low, MouseButton::Left, Modifiers::none());
        assert!((0.74..0.8).contains(&share()), "{}", share());
        cx.simulate_mouse_up(low, MouseButton::Left, Modifiers::none());
        // One on the thumb leaves it where it is.
        let before = share();
        cx.simulate_click(low + point(px(0.0), px(6.0)), Modifiers::none());
        assert_eq!(share(), before);

        // An arrow scrolls a little, and goes on while it is held.
        let up = cx.debug_bounds("diff-bar-up").unwrap().center();
        cx.simulate_click(up, Modifiers::none());
        let once = share();
        assert!(once < before);
        let wait = |cx: &mut VisualTestContext| {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        };
        wait(cx);
        assert_eq!(share(), once, "not after it is let go");
        let down = cx.debug_bounds("diff-bar-down").unwrap().center();
        cx.simulate_mouse_move(down, None, Modifiers::none());
        cx.simulate_mouse_down(down, MouseButton::Left, Modifiers::none());
        for _ in 0..200 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
        }
        assert_eq!(share(), 1.0);
        // Let go somewhere else.
        cx.simulate_mouse_up(middle, MouseButton::Left, Modifiers::none());
        cx.simulate_click(up, Modifiers::none());
        assert!(share() < 1.0);
    }

    #[gpui::test]
    fn text_of_a_stashs_diff_is_selected_and_copied(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["work"]);
        let (_view, _stashes, cx) = &mut open_stashes(&repo, cx);
        cx.run_until_parked();
        drag_code("code-1", "code-1", false, cx);
        let copied = copied_text(cx);
        assert!(!copied.is_empty() && !copied.contains("@@"), "{copied:?}");
    }

    #[gpui::test]
    fn lines_that_changed_since_are_not_taken(cx: &mut TestAppContext) {
        let (_tmp, repo) = two_hunks();
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let text = std::fs::read_to_string(repo.join("one.txt")).unwrap();
        // Not seen yet when Space is pressed.
        keys(cx, "tab");
        std::fs::write(repo.join("one.txt"), text.replace("B\n", "other\n")).unwrap();
        keys(cx, "space");
        assert!(changes.read_with(cx, |c, _| c.error().unwrap().contains("has changed since")));
        assert_eq!((staged_lines(&repo), changes.read_with(cx, |c, _| c.picked())), (String::new(), String::new()));
        // A question about lines closes when they are others.
        keys(cx, "down delete");
        assert!(changes.read_with(cx, |c, _| c.asks_to_discard().is_some()));
        std::fs::write(repo.join("one.txt"), text.replace("Y\n", "why\n")).unwrap();
        changed(view, HISTORY, cx);
        assert_eq!(changes.read_with(cx, |c, _| c.asks_to_discard()), None);
        keys(cx, &cmd("1"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
    }

    #[gpui::test]
    fn amends_the_last_commit(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let log = |format: &str| git(&repo, &["log", &format!("--format={format}")]).trim().to_string();
        let write = |file: &str| std::fs::write(repo.join(file), "one\n").unwrap();
        write("a.txt");
        git(&repo, &["add", "."]);
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let amending = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.is_amending());
        // There is nothing to amend yet.
        keys(cx, &cmd("shift-a"));
        assert!(!amending(cx));
        write_message("first", changes, cx);
        keys(cx, &cmd("enter"));
        write_message("a draft", changes, cx);

        // Its message comes into the field; the draft is back when it is switched off.
        press_on("amend", MouseButton::Left, cx);
        assert_eq!((amending(cx), message(changes, cx)), (true, "first".into()));
        keys(cx, &cmd("enter"));
        assert!(amending(cx), "nothing is staged and the message is the same");
        press_on("amend", MouseButton::Left, cx);
        assert_eq!((amending(cx), message(changes, cx)), (false, "a draft".into()));

        // With a file, and another message; from the history too.
        write("b.txt");
        changed(view, HISTORY, cx);
        keys(cx, &cmd("shift-s"));
        keys(cx, &cmd("1"));
        keys(cx, &cmd("shift-a"));
        assert!(amending(cx) && view.read_with(cx, |view, _| view.mode == Mode::Changes));
        write_message("better", changes, cx);
        keys(cx, &cmd("enter"));
        assert_eq!(changes.read_with(cx, |c, _| c.error().map(String::from)), None);
        assert_eq!((log("%s").as_str(), git(&repo, &["show", "--name-only", "--format="]).trim()), ("better", "a.txt\nb.txt"));
        assert_eq!((amending(cx), message(changes, cx), rows(view, cx)), (false, "a draft".into(), 1));
        assert_eq!(selected_message(view, cx), "better");

        // When a commit is made elsewhere, it is not amended with this message.
        keys(cx, &cmd("shift-a"));
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "elsewhere"]);
        changed(view, HISTORY, cx);
        assert_eq!((amending(cx), message(changes, cx)), (false, "a draft".into()));
        keys(cx, &cmd("shift-a"));
        write_message("my words", changes, cx);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "again"]);
        changed(view, HISTORY, cx);
        assert_eq!((amending(cx), message(changes, cx)), (false, "my words".into()));
        assert_eq!(log("%s"), "again\nelsewhere\nbetter");
    }

    #[gpui::test]
    fn a_merge_in_progress_is_not_amended(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        keys(cx, &cmd("shift-a"));
        press_on("amend", MouseButton::Left, cx);
        assert!(!changes.read_with(cx, |c, _| c.is_amending()));
    }

    #[gpui::test]
    fn arrows_go_through_the_folders_of_the_changes(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        std::fs::create_dir_all(repo.join("src/ui")).unwrap();
        for file in ["src/ui/list.rs", "src/app.rs", "top.rs"] {
            std::fs::write(repo.join(file), "x\n").unwrap();
        }
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        let mut go = |to: &str| {
            keys(cx, to);
            changes.read_with(cx, |c, _| c.cursor_name())
        };
        // src, ui, list.rs, app.rs, top.rs
        assert_eq!(go("home"), "src");
        assert_eq!(go("right"), "src/ui");
        assert_eq!(go("right"), "src/ui/list.rs");
        assert_eq!(go("right"), "src/ui/list.rs");
        // Left goes to the folder around a file or a closed folder, and closes an open one.
        assert_eq!(go("left"), "src/ui");
        assert_eq!(go("left"), "src/ui");
        assert_eq!(go("down"), "src/app.rs", "the folder is closed");
        assert_eq!(go("up left"), "src");
        assert_eq!(go("left down"), "top.rs");
        assert_eq!(go("left"), "top.rs");
        assert_eq!(go("home right right"), "src/ui");
    }

    #[gpui::test]
    fn the_mouse_stages_and_unstages(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        for file in ["a.txt", "b.txt"] {
            std::fs::write(repo.join(file), "one\n").unwrap();
        }
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("2"));
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let staged = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.paths(Side::Staged).join(" "));
        // The + of the first row, below the list's title; then a double click on the row that takes its place.
        let row = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.top(Side::Unstaged)) + px(11.0);
        let y = row(cx);
        cx.simulate_click(point(px(16.0), y), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(staged(cx), "a.txt");
        for click_count in [1, 2] {
            let position = point(px(120.0), y);
            cx.simulate_event(gpui::MouseDownEvent { position, click_count, button: MouseButton::Left, ..Default::default() });
            cx.simulate_event(gpui::MouseUpEvent { position, click_count, button: MouseButton::Left, ..Default::default() });
        }
        cx.run_until_parked();
        assert_eq!(staged(cx), "a.txt b.txt");
        keys(cx, &cmd("shift-u"));
        assert_eq!(staged(cx), "");
    }

    #[gpui::test]
    fn keys_still_work_after_opening_another_repository(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (_other_tmp, other) = temp_repo();
        std::fs::write(other.join("new.txt"), "one\n").unwrap();
        let (view, cx) = &mut open(&repo, cx);
        for shortcut in ["f", "2"] {
            // From the search field, then from the first repository's files.
            keys(cx, &cmd(shortcut));
            for path in [&other, &repo] {
                view.update(cx, |view, cx| view.load(path.clone(), cx));
                cx.run_until_parked();
                keys(cx, &cmd("1"));
                assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
                keys(cx, &cmd(shortcut));
            }
        }
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
    }

    #[gpui::test]
    fn a_refused_commit_keeps_the_message(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "."]);
        // No identity and no guessing one: git refuses on every system, hooks or not.
        git(&repo, &["config", "user.useConfigOnly", "true"]);
        git(&repo, &["config", "user.email", ""]);
        git(&repo, &["config", "user.name", ""]);
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("2"));
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let message = changes.read_with(cx, |c, _| c.message().clone());
        cx.update(|window, cx| message.update(cx, |message, cx| message.take_focus(window, cx)));
        cx.simulate_input("Mine");
        keys(cx, &cmd("enter"));
        assert!(changes.read_with(cx, |c, _| c.error().is_some()));
        assert_eq!(message.read_with(cx, |m, _| m.text().to_string()), "Mine");
        assert_eq!(changes.read_with(cx, |c, _| c.paths(Side::Staged).join(" ")), "a.txt");
    }

    #[gpui::test]
    fn message_field_edits_text(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("f"));
        let field = view.read_with(cx, |view, _| view.search_field.clone());
        let text = |cx: &mut VisualTestContext| field.read_with(cx, |f, _| f.text().to_string());
        cx.simulate_input("fix the parser");
        let word = if cfg!(target_os = "macos") { "alt" } else { "ctrl" };
        keys(cx, &format!("{word}-backspace"));
        assert_eq!(text(cx), "fix the ");
        keys(cx, &format!("{} {}", cmd("z"), cmd("a")));
        assert_eq!(text(cx), "fix the parser");
        keys(cx, &format!("{} right {}", cmd("c"), cmd("v")));
        assert_eq!(text(cx), "fix the parserfix the parser");
        keys(cx, "home shift-right delete");
        assert_eq!(text(cx), "ix the parserfix the parser");
    }

    /// A repository with `a.txt` committed, changed as each of `stashes` in turn, oldest first.
    fn stashed(stashes: &[&str]) -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        for name in stashes {
            std::fs::write(repo.join("a.txt"), format!("one\n{name}\n")).unwrap();
            git(&repo, &["stash", "push", "-q", "-m", name]);
        }
        (tmp, repo)
    }

    /// The window on `repo`, in the Stashes mode.
    fn open_stashes(repo: &Path, cx: &mut TestAppContext) -> (Entity<DoGit>, Entity<Stashes>, VisualTestContext) {
        let (view, mut cx) = open(repo, cx);
        keys(&mut cx, &cmd("3"));
        let stashes = view.read_with(&cx, |view, _| view.stashes.clone().unwrap());
        (view, stashes, cx)
    }

    fn press(stashes: &Entity<Stashes>, op: StashOp, cx: &mut VisualTestContext) {
        cx.update(|window, cx| stashes.update(cx, |stashes, cx| stashes.press(op, window, cx)));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn stashes_the_working_copy_from_the_dialog(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&[]);
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();
        let (view, stashes, cx) = &mut open_stashes(&repo, cx);
        let is_open = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.dialog_open());
        let ask = |cx: &mut VisualTestContext| {
            cx.simulate_click(point(px(60.0), px(56.0)), Modifiers::none());
            cx.run_until_parked();
        };
        ask(cx);
        assert!(is_open(cx));
        // The rest of the window is out of reach, by key and by mouse.
        keys(cx, &cmd("1"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Stashes);
        assert!(is_open(cx));
        cx.simulate_click(point(px(1240.0), px(19.0)), Modifiers::none());
        cx.run_until_parked();
        assert!(!is_open(cx)); // beside the dialog: closes it
        ask(cx);
        keys(cx, "escape");
        assert!(!is_open(cx));
        assert_eq!(git(&repo, &["stash", "list"]), "");

        ask(cx);
        cx.simulate_input("half done");
        keys(cx, "down enter"); // also untracked files
        assert!(!is_open(cx));
        stashes.read_with(cx, |s, _| {
            assert_eq!(s.result(), Some(&Ok("Stashed".into())));
            assert_eq!(s.titles(), ["half done"]);
            assert_eq!(s.paths(), ["a.txt", "new.txt"]);
            assert_eq!(s.additions(), Some(1));
        });
        assert_eq!(git(&repo, &["status", "--porcelain"]), "");
        // Nothing left to stash: the button does nothing.
        ask(cx);
        assert!(!is_open(cx));
        // The keyboard is back with the list, and the window's shortcuts work.
        keys(cx, &cmd("2"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
    }

    #[gpui::test]
    fn stashes_from_the_changes_mode(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&[]);
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();
        let (view, cx) = &mut open(&repo, cx);
        let (changes, stashes) = view.read_with(cx, |view, _| (view.changes.clone().unwrap(), view.stashes.clone().unwrap()));
        let asks = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.asks_to_stash());
        let titles = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.titles().join(" "));
        // The key goes to Changes first.
        keys(cx, &cmd("shift-t"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
        assert!(asks(cx));
        keys(cx, "escape");
        assert!(!asks(cx));
        assert_eq!(git(&repo, &["stash", "list"]), "");

        // The button; the new file stays. What was typed before is gone.
        press_on("stash", MouseButton::Left, cx);
        cx.simulate_input("half done");
        keys(cx, "enter");
        assert!(!asks(cx));
        changes.read_with(cx, |c, _| {
            assert_eq!((c.info(), c.error()), (Some("Stashed"), None));
            assert_eq!(c.paths(Side::Unstaged), ["new.txt"]);
        });
        assert_eq!((view.read_with(cx, |view, _| view.mode), titles(cx).as_str()), (Mode::Changes, "half done"));
        // Only a new file is left: it is offered.
        press_on("stash", MouseButton::Left, cx);
        cx.simulate_input("rest");
        keys(cx, "enter");
        assert_eq!(titles(cx), "rest half done");
        assert_eq!(git(&repo, &["status", "--porcelain"]), "");
        // Nothing is left: the button does nothing, and the key says why.
        press_on("stash", MouseButton::Left, cx);
        assert!(!asks(cx));
        keys(cx, &cmd("shift-t"));
        assert!(!asks(cx));
        assert_eq!(changes.read_with(cx, |c, _| c.info().map(String::from)).as_deref(), Some("Nothing is changed"));

        // In Stashes it asks there. It closes by itself only here, when the changes go.
        std::fs::write(repo.join("a.txt"), "one\nthree\n").unwrap();
        keys(cx, &cmd("3"));
        keys(cx, &cmd("shift-t"));
        assert!(stashes.read_with(cx, |s, _| s.dialog_open()) && !asks(cx));
        keys(cx, "escape");
        keys(cx, &cmd("2"));
        keys(cx, &cmd("shift-t"));
        assert!(asks(cx));
        git(&repo, &["checkout", "-q", "--", "a.txt"]);
        changes.update(cx, |changes, cx| changes.refresh(cx));
        cx.run_until_parked();
        assert!(!asks(cx));
        keys(cx, &cmd("1"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History, "the keyboard is back");
    }

    /// Git would stash it, and forget that a merge was going on.
    #[gpui::test]
    fn a_merge_in_progress_is_not_stashed(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        git(&repo, &["add", "."]);
        let (view, stashes, cx) = &mut open_stashes(&repo, cx);
        keys(cx, &cmd("shift-t"));
        assert!(!stashes.read_with(cx, |s, _| s.dialog_open()));
        keys(cx, &cmd("2"));
        keys(cx, &cmd("shift-t"));
        view.read_with(cx, |view, cx| {
            let changes = view.changes.as_ref().unwrap().read(cx);
            assert!(!changes.asks_to_stash());
            assert_eq!(changes.info(), Some("Finish or abort the merge first"));
        });
        assert!(repo.join(".git/MERGE_HEAD").exists());
    }

    #[gpui::test]
    fn pops_and_drops_the_selected_stash(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["oldest", "middle", "newest"]);
        let (_view, stashes, cx) = &mut open_stashes(&repo, cx);
        let selected = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.selected_title().map(String::from));
        let titles = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.titles().join(" "));
        assert_eq!((titles(cx).as_str(), selected(cx).as_deref()), ("newest middle oldest", Some("newest")));
        keys(cx, "down");
        press(stashes, StashOp::Drop, cx);
        keys(cx, "escape");
        assert_eq!(titles(cx), "newest middle oldest");
        press(stashes, StashOp::Drop, cx);
        keys(cx, "enter");
        // The one that took its place is selected, and its files are read.
        assert_eq!((titles(cx).as_str(), selected(cx).as_deref()), ("newest oldest", Some("oldest")));
        assert_eq!(stashes.read_with(cx, |s, _| s.paths().join(" ")), "a.txt");
        press(stashes, StashOp::Pop, cx);
        assert_eq!(stashes.read_with(cx, |s, _| s.result().cloned()), Some(Ok("Popped stash@{1}".into())));
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\noldest\n");
        assert_eq!((titles(cx).as_str(), selected(cx).as_deref()), ("newest", Some("newest")));
        // One made elsewhere shows after a reload.
        git(&repo, &["stash", "push", "-q", "-m", "elsewhere"]);
        keys(cx, "f5");
        assert_eq!((titles(cx).as_str(), selected(cx).as_deref()), ("elsewhere newest", Some("newest")));
    }

    #[gpui::test]
    fn a_stash_that_conflicts_is_kept_and_shows_in_changes(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["mine"]);
        std::fs::write(repo.join("a.txt"), "one\ntheirs\n").unwrap();
        git(&repo, &["commit", "-q", "-a", "-m", "second"]);
        let (view, stashes, cx) = &mut open_stashes(&repo, cx);
        press(stashes, StashOp::Pop, cx);
        stashes.read_with(cx, |s, _| {
            assert!(s.result().is_some_and(|result| result.is_err()));
            assert_eq!(s.titles(), ["mine"]);
        });
        // The status was read again, and git commands can run again.
        view.read_with(cx, |view, cx| {
            let changes = view.changes.as_ref().unwrap().read(cx);
            assert_eq!(changes.paths(Side::Conflicts), ["a.txt"]);
            assert!(changes.needs_attention());
            assert!(!changes.is_busy());
        });
    }

    /// main merging `other`, stopped: a.txt changed on both sides, b.txt deleted
    /// by theirs, c.txt merged. d.txt is changed besides.
    fn conflicted() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        let write = |file: &str, text: &str| std::fs::write(repo.join(file), text).unwrap();
        let commit = |message: &str| {
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", message]);
        };
        for file in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            write(file, "base\n");
        }
        commit("base");
        git(&repo, &["switch", "-q", "-c", "other"]);
        write("a.txt", "theirs\n");
        write("c.txt", "theirs\n");
        std::fs::remove_file(repo.join("b.txt")).unwrap();
        commit("theirs");
        git(&repo, &["switch", "-q", "main"]);
        write("a.txt", "ours\n");
        write("b.txt", "ours\n");
        commit("ours");
        assert!(crate::worktree::run_git(&repo, &["merge", "other"], None).is_err());
        write("d.txt", "mine\n");
        (tmp, repo)
    }

    /// The window on `repo`, in the Changes mode.
    fn open_changes(repo: &Path, cx: &mut TestAppContext) -> (Entity<DoGit>, Entity<Changes>, VisualTestContext) {
        let (view, mut cx) = open(repo, cx);
        keys(&mut cx, &cmd("2"));
        let changes = view.read_with(&cx, |view, _| view.changes.clone().unwrap());
        (view, changes, cx)
    }

    #[gpui::test]
    fn files_that_are_not_tracked_are_ignored_from_their_menu(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        for path in ["logs/a.log", "logs/b.log", "notes.log", "keep.txt"] {
            let file = repo.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "x\n").unwrap();
        }
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        let info = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.info().map(String::from));
        // A folder of new files, ignored as a whole.
        press_on("Unstaged-0", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Copy path", "Ignore folder", "Discard changes…"]);
        keys(cx, "down enter");
        cx.run_until_parked();
        assert_eq!(lists(changes, cx)[1], ".gitignore keep.txt notes.log");
        assert_eq!(info(cx).as_deref(), Some("Added /logs/ to .gitignore"));
        // A file, by its extension.
        press_on("Unstaged-2", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Blame", "Copy path", "Copy diff as patch", "Ignore", "Ignore all *.log files", "Discard changes…"]);
        keys(cx, "down down down down enter");
        cx.run_until_parked();
        assert_eq!(lists(changes, cx)[1], ".gitignore keep.txt");
        assert_eq!(std::fs::read_to_string(repo.join(".gitignore")).unwrap(), "/logs/\n*.log\n");
        // A tracked file is not offered it: ignoring it would change nothing.
        git(&repo, &["add", "keep.txt"]);
        changed(view, HISTORY, cx);
        press_on("Staged-0", MouseButton::Right, cx);
        assert!(!menu.read_with(cx, |menu, _| menu.shown()).iter().any(|act| act.starts_with("Ignore")));
    }

    /// The conflicted, unstaged and staged paths.
    fn lists(changes: &Entity<Changes>, cx: &mut VisualTestContext) -> [String; 3] {
        changes.read_with(cx, |c, _| [Side::Conflicts, Side::Unstaged, Side::Staged].map(|side| c.paths(side).join(" ")))
    }

    fn menu(changes: &Entity<Changes>, cx: &mut VisualTestContext) -> Option<(String, usize)> {
        changes.read_with(cx, |c, _| c.menu().map(|(labels, at)| (labels.join(", "), at)))
    }

    #[gpui::test]
    fn the_line_between_unstaged_and_staged_moves(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        let drag = |from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(from + (to - from) * 0.5, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        };
        let staged = |cx: &mut VisualTestContext| cx.debug_bounds("staged-list").expect("the Staged list is shown");
        let height = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.staged_height());
        // At first the two lists share the room.
        assert_eq!(height(cx), None);
        let before = staged(cx);
        let x = before.left() + px(100.0);
        // Up: the Staged list grows by as much, and the Unstaged one gives it the room.
        drag(point(x, before.top() + px(2.0)), point(x, before.top() - px(100.0)), cx);
        let wanted = f32::from(before.size.height) + 100.0;
        let got = height(cx).expect("dragged");
        assert!((got - wanted).abs() < 0.5, "{got} not {wanted}");
        assert!((f32::from(staged(cx).size.height) - wanted).abs() < 0.5);
        // Down to its bottom: a little of it is left.
        let after = staged(cx);
        drag(point(x, after.top() + px(2.0)), point(x, after.bottom() - px(10.0)), cx);
        assert_eq!(height(cx), Some(60.0));
    }

    #[gpui::test]
    fn resolves_a_merge_with_the_keyboard_and_continues(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        assert_eq!(lists(changes, cx), ["a.txt b.txt", "d.txt", "c.txt"]);
        assert_eq!(changes.read_with(cx, |c, _| c.shown().map(String::from)).as_deref(), Some("a.txt"));
        keys(cx, "enter");
        let (labels, at) = menu(changes, cx).unwrap();
        assert!(labels.starts_with("Mark resolved, Use ours, Use theirs, Open in editor") && at == 0, "{labels} {at}");
        keys(cx, "down down enter");
        assert_eq!(menu(changes, cx), None);
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "theirs\n");
        assert_eq!(lists(changes, cx), ["b.txt", "d.txt", "a.txt c.txt"]);
        // Nothing to continue while b.txt is left.
        changes.update(cx, |changes, cx| changes.press_continue(cx));
        cx.run_until_parked();
        assert_eq!(lists(changes, cx)[0], "b.txt");
        // The cursor went to it.
        keys(cx, "space");
        assert_eq!(menu(changes, cx).unwrap().0, "Mark resolved, Use ours, Use theirs (delete the file)");
        keys(cx, "down enter");
        assert_eq!(lists(changes, cx), ["", "d.txt", "a.txt c.txt"]); // ours is what HEAD has
        // The commit box has git's message, without the "# Conflicts" lines; it is changed.
        let message = changes.read_with(cx, |c, _| c.message().clone());
        assert_eq!(message.read_with(cx, |field, _| field.text().to_string()), "Merge branch 'other'");
        message.update(cx, |field, cx| field.set_text("Merge other\n\nBy hand", cx));
        changes.update(cx, |changes, cx| changes.press_continue(cx));
        cx.run_until_parked();
        changes.read_with(cx, |c, _| assert_eq!((c.error(), c.info(), c.needs_attention()), (None, Some("Finished the merge"), false)));
        assert_eq!(git(&repo, &["log", "-1", "--format=%B"]).trim(), "Merge other\n\nBy hand");
        assert_eq!(message.read_with(cx, |field, _| field.text().to_string()), "");
        assert_eq!(git(&repo, &["rev-list", "--parents", "-1", "HEAD"]).split_whitespace().count(), 3);
        assert_eq!(rows(view, cx), 4);
    }

    #[gpui::test]
    fn stage_all_and_unstage_all_leave_a_merge_alone(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        keys(cx, &cmd("shift-s"));
        assert_eq!(lists(changes, cx), ["a.txt b.txt", "", "c.txt d.txt"]);
        keys(cx, &cmd("shift-u"));
        assert_eq!(lists(changes, cx), ["a.txt b.txt", "c.txt d.txt", ""]);
        assert!(repo.join(".git/MERGE_HEAD").exists());
    }

    #[gpui::test]
    fn abort_asks_first(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        let asks = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.asks_to_abort());
        assert!(cx.debug_bounds("skip").is_none(), "a merge has nothing to skip");
        for answer in ["escape", "enter"] {
            assert!(repo.join(".git/MERGE_HEAD").exists());
            cx.update(|window, cx| changes.update(cx, |changes, cx| changes.press_abort(window, cx)));
            cx.run_until_parked();
            assert!(asks(cx));
            keys(cx, answer);
            assert!(!asks(cx));
        }
        assert!(!repo.join(".git/MERGE_HEAD").exists());
        changes.read_with(cx, |c, _| assert_eq!((c.info(), c.needs_attention()), (Some("Aborted the merge"), false)));
        assert_eq!(std::fs::read_to_string(repo.join("d.txt")).unwrap(), "mine\n");
    }

    #[gpui::test]
    fn skip_leaves_out_a_picked_commit_after_a_question(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        git(&repo, &["merge", "--abort"]);
        git(&repo, &["switch", "-q", "other"]);
        std::fs::write(repo.join("e.txt"), "e\n").unwrap();
        git(&repo, &["add", "e.txt"]);
        git(&repo, &["commit", "-q", "-m", "add e"]);
        git(&repo, &["switch", "-q", "main"]);
        assert!(crate::worktree::run_git(&repo, &["cherry-pick", "other~1", "other"], None).is_err());
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        let asks = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.asks_to_skip());
        press_on("skip", MouseButton::Left, cx);
        assert!(asks(cx));
        keys(cx, "escape");
        assert!(!asks(cx) && repo.join(".git/CHERRY_PICK_HEAD").exists());
        press_on("skip", MouseButton::Left, cx);
        keys(cx, "enter");
        changes.read_with(cx, |c, _| assert_eq!((c.info(), c.needs_attention()), (Some("Skipped the commit being cherry-picked"), false)));
        assert_eq!(git(&repo, &["log", "-2", "--format=%s"]).trim(), "add e\nours");
    }

    #[gpui::test]
    fn the_mouse_opens_and_closes_the_resolve_menu(cx: &mut TestAppContext) {
        let (_tmp, repo) = conflicted();
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        let y = changes.read_with(cx, |c, _| c.top(Side::Conflicts)) + px(11.0);
        let press = |button: MouseButton, at: gpui::Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_mouse_down(at, button, Modifiers::none());
            cx.simulate_mouse_up(at, button, Modifiers::none());
            cx.run_until_parked();
        };
        press(MouseButton::Left, point(px(340.0), y), cx); // Resolve
        assert!(menu(changes, cx).is_some());
        press(MouseButton::Left, point(px(900.0), px(600.0)), cx);
        assert_eq!(menu(changes, cx), None);
        let at = point(px(60.0), y);
        press(MouseButton::Right, at, cx); // on the name
        assert_eq!(menu(changes, cx).unwrap().1, 0);
        // The keyboard is the menu's, not the list's under the mouse.
        keys(cx, "down");
        assert_eq!(menu(changes, cx).unwrap().1, 1);
        // "Use ours", the second choice, from the menu's corner.
        press(MouseButton::Left, at + point(px(30.0), px(65.0)), cx);
        assert_eq!(lists(changes, cx)[0], "b.txt");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "ours\n");

        // Resolved in a terminal: the menu about it goes, and the keys still work.
        press(MouseButton::Right, at, cx);
        assert!(menu(changes, cx).is_some());
        git(&repo, &["rm", "-q", "b.txt"]);
        changes.update(cx, |changes, cx| changes.refresh(cx));
        cx.run_until_parked();
        assert_eq!(menu(changes, cx), None);
        keys(cx, &cmd("1"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
    }

    /// main (checked out) and topic/a, topic/b at its first commit, the tag v1
    /// at the second of three, and origin/far, which has no local branch.
    /// topic/a also has a commit of its own that changes a.txt.
    fn branched() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        git(&repo, &["checkout", "-q", "-B", "main"]);
        let commit = |text: &str, message: &str| {
            std::fs::write(repo.join("a.txt"), text).unwrap();
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", message]);
        };
        commit("one\n", "first");
        git(&repo, &["branch", "topic/b"]);
        git(&repo, &["checkout", "-q", "-b", "topic/a"]);
        commit("topic\n", "on topic");
        git(&repo, &["checkout", "-q", "main"]);
        commit("two\n", "second");
        git(&repo, &["tag", "v1"]);
        commit("three\n", "third");
        git(&repo, &["remote", "add", "origin", "https://example.invalid/repo.git"]);
        git(&repo, &["update-ref", "refs/remotes/origin/far", "topic/b"]);
        (tmp, repo)
    }

    fn open_picker(repo: &Path, cx: &mut TestAppContext) -> (Entity<DoGit>, Entity<BranchPicker>, VisualTestContext) {
        let (view, mut cx) = open(repo, cx);
        let picker = view.read_with(&cx, |view, _| view.branch_picker.clone());
        keys(&mut cx, &cmd("b"));
        (view, picker, cx)
    }

    /// The row in brackets.
    fn picked(picker: &Entity<BranchPicker>, cx: &mut VisualTestContext) -> String {
        let shown = picker.read_with(cx, |picker, _| picker.shown());
        shown.into_iter().find(|row| row.starts_with('[')).unwrap_or_default()
    }

    fn head(repo: &Path) -> String {
        git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string()
    }

    /// The message of the selected commit.
    fn selected_message(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, _| {
            let State::Ready(loaded) = &view.state else { return String::new() };
            view.selected.as_ref().map_or(String::new(), |s| loaded.repo.commits[s.commit].summary.to_string())
        })
    }

    #[gpui::test]
    fn switches_branch_with_the_keyboard(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        assert_eq!(picked(picker, cx), "[main]");
        cx.simulate_input("topa");
        cx.run_until_parked();
        assert_eq!(picker.read_with(cx, |p, _| p.shown()), ["# Local", "[topic/a]"]);
        keys(cx, "enter");
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        assert_eq!(head(&repo), "topic/a");
        assert_eq!(selected_message(view, cx), "on topic");
        // The keyboard is the history's again.
        keys(cx, "home");
        assert_eq!(selected(view, cx), Some(0));

        // A remote branch gets a local one that tracks it.
        keys(cx, &cmd("b"));
        assert_eq!(picked(picker, cx), "[a]");
        cx.simulate_input("far");
        keys(cx, "enter");
        assert_eq!(head(&repo), "far");
        assert_eq!(selected_message(view, cx), "first");
    }

    #[gpui::test]
    fn arrows_fold_the_tree_until_something_is_typed(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (_view, picker, cx) = &mut open_picker(&repo, cx);
        keys(cx, "home");
        assert_eq!(picked(picker, cx), "[topic/]");
        keys(cx, "left");
        assert!(!picker.read_with(cx, |p, _| p.shown()).contains(&"a".to_string()));
        keys(cx, "right down");
        assert_eq!(picked(picker, cx), "[a]");
        keys(cx, "left");
        assert_eq!(picked(picker, cx), "[topic/]");
        keys(cx, "end");
        assert_eq!(picked(picker, cx), "[v1]");
        // With text they move the caret: "a", then "m" before it.
        keys(cx, "a home m");
        assert_eq!(picked(picker, cx), "[main]");
        // Esc clears the text, then closes.
        keys(cx, "escape");
        assert_eq!(picker.read_with(cx, |p, _| p.shown()[1].clone()), "topic/");
        keys(cx, "escape");
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
    }

    #[gpui::test]
    fn a_tag_asks_first_and_shows_in_the_history(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        keys(cx, "end enter");
        assert!(picker.read_with(cx, |p, _| p.asks_to_confirm()));
        keys(cx, "up down");
        assert!(!picker.read_with(cx, |p, _| p.asks_to_confirm()));
        assert_eq!(head(&repo), "main");

        // Show: from another mode, and out of a search that hides the commit.
        keys(cx, "escape");
        keys(cx, &cmd("f"));
        cx.simulate_input("third");
        cx.run_until_parked();
        assert_eq!(rows(view, cx), 1);
        keys(cx, &cmd("2"));
        keys(cx, &cmd("b"));
        keys(cx, "end");
        keys(cx, &cmd("enter"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
        assert_eq!((selected_message(view, cx), rows(view, cx)), ("second".into(), 4));
        assert_eq!(head(&repo), "main");

        keys(cx, &cmd("b"));
        keys(cx, "end enter enter");
        assert_eq!(head(&repo), "HEAD");
        assert_eq!(selected_message(view, cx), "second");
    }

    #[gpui::test]
    fn a_refused_checkout_says_why_and_stays_open(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        std::fs::write(repo.join("a.txt"), "not committed\n").unwrap();
        let (_view, picker, cx) = &mut open_picker(&repo, cx);
        cx.simulate_input("topic/a");
        keys(cx, "enter");
        let error = picker.read_with(cx, |p, _| p.error().map(String::from)).unwrap();
        assert!(error.contains("a.txt"), "{error}");
        assert_eq!(head(&repo), "main");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "not committed\n");
        // The window still works, and what is typed next clears the message.
        keys(cx, "escape");
        assert_eq!(picker.read_with(cx, |p, _| p.error().map(String::from)), None);
    }

    #[gpui::test]
    fn a_checkout_waits_for_another_git_command(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        assert!(changes.update(cx, |changes, cx| changes.hold(cx)));
        cx.simulate_input("topic/a");
        keys(cx, "enter");
        assert!(picker.read_with(cx, |p, _| p.error().is_some()));
        assert_eq!(head(&repo), "main");
        changes.update(cx, |changes, cx| changes.release(cx));
        keys(cx, "enter");
        assert_eq!(head(&repo), "topic/a");
    }

    fn over(picker: &Entity<BranchPicker>, cx: &mut VisualTestContext) -> Option<String> {
        picker.read_with(cx, |picker, _| picker.over_text())
    }

    #[gpui::test]
    fn deletes_a_branch_after_saying_what_goes_with_it(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        // Not the one that is checked out.
        keys(cx, "delete");
        assert!(picker.read_with(cx, |p, _| p.error().unwrap().contains("main is checked out")));
        keys(cx, "home down");
        assert_eq!(picked(picker, cx), "[a]");
        keys(cx, "delete");
        assert!(over(picker, cx).unwrap().contains("topic/a? 1 commit is on no other"));
        keys(cx, "escape");
        assert_eq!((over(picker, cx), picked(picker, cx)), (None, "[a]".into()));
        let branches = || git(&repo, &["for-each-ref", "--format=%(refname:short)", "refs/heads", "refs/tags"]).trim().replace('\n', " ");
        assert_eq!(branches(), "main topic/a topic/b v1");

        // While another command runs, yes waits.
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        keys(cx, "delete");
        assert!(changes.update(cx, |changes, cx| changes.hold(cx)));
        keys(cx, "enter");
        assert!(over(picker, cx).is_some());
        changes.update(cx, |changes, cx| changes.release(cx));
        cx.run_until_parked();
        assert_eq!(rows(view, cx), 4);
        keys(cx, "enter");
        assert_eq!(branches(), "main topic/b v1");
        assert!(picker.read_with(cx, |p, _| p.note().unwrap().starts_with("Deleted topic/a; it was at ")));
        // The next one is picked, its commit has left the history, and the keys still work here.
        assert_eq!((picked(picker, cx), rows(view, cx)), ("[b]".into(), 3));
        keys(cx, "end delete");
        assert!(over(picker, cx).unwrap().starts_with("Delete the tag v1?"));
        keys(cx, "enter");
        assert_eq!(branches(), "main topic/b");
        assert!(!changes.read_with(cx, |changes, _| changes.is_busy()));
        // One of a remote keeps its name.
        cx.simulate_input("far");
        keys(cx, "f2");
        assert!(picker.read_with(cx, |p, _| p.error().unwrap().contains("origin/far is on a remote")));
        keys(cx, "escape escape");
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
    }

    #[gpui::test]
    fn renames_a_branch_from_its_menu(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        // The order is by time, and these commits may be of the same second or not.
        let menu = |name: &str, cx: &mut VisualTestContext| {
            let position = picker.read_with(cx, |p, _| {
                let row = p.shown().iter().position(|row| row.trim_matches(['[', ']']) == name).unwrap();
                p.place(row)
            });
            cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
            cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
            cx.run_until_parked();
        };
        // A folder has no menu.
        menu("topic/", cx);
        assert_eq!(over(picker, cx), None);
        menu("main", cx);
        assert_eq!((picked(picker, cx), over(picker, cx)), ("[main]".into(), Some("Show in history".into())));
        keys(cx, "down down down down");
        assert_eq!(over(picker, cx).as_deref(), Some("Push…"));
        // Delete is not for the checked-out branch, so that is the last one.
        keys(cx, "down up");
        assert_eq!(over(picker, cx).as_deref(), Some("Rename…"));
        keys(cx, "enter");
        assert_eq!(over(picker, cx).as_deref(), Some("Rename main"));
        // Not to a name that is there, or to its own.
        keys(cx, "enter");
        cx.simulate_input("topic/b");
        keys(cx, "enter");
        assert_eq!(over(picker, cx).as_deref(), Some("Rename main"));
        keys(cx, &cmd("a"));
        cx.simulate_input("work/trunk");
        keys(cx, "enter");
        assert_eq!((over(picker, cx), head(&repo)), (None, "work/trunk".into()));
        assert_eq!(picked(picker, cx), "[trunk]");
        let branch = view.read_with(cx, |view, _| match &view.state {
            State::Ready(loaded) => loaded.repo.head_branch.clone(),
            _ => None,
        });
        assert_eq!(branch.as_deref(), Some("work/trunk"));

        // By mouse, from the menu to the dialog; a press outside closes only that.
        menu("a", cx);
        let delete = cx.debug_bounds("branch-Delete…").unwrap().center();
        cx.simulate_click(delete, Modifiers::none());
        cx.run_until_parked();
        assert!(over(picker, cx).unwrap().starts_with("Delete the branch"), "{:?}", over(picker, cx));
        cx.simulate_click(gpui::point(gpui::px(3.0), gpui::px(3.0)), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(over(picker, cx), None);
        assert!(picker.read_with(cx, |p, _| p.is_open()));
        cx.simulate_input("topb");
        cx.run_until_parked();
        assert_eq!(picked(picker, cx), "[topic/b]");
    }

    #[gpui::test]
    fn makes_a_branch_from_the_branch_window(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        let at = |name: &str| git(&repo, &["rev-parse", name]).trim().to_string();
        // From the selected one, and only made.
        keys(cx, "home down");
        assert_eq!(picked(picker, cx), "[a]");
        keys(cx, &cmd("n"));
        assert_eq!(over(picker, cx).as_deref(), Some("New from topic/a, checked out"));
        keys(cx, "enter");
        cx.simulate_input("topic/a");
        keys(cx, "enter");
        assert!(over(picker, cx).is_some(), "there is one with that name");
        keys(cx, &cmd("a"));
        cx.simulate_input("work/new");
        keys(cx, "down");
        assert_eq!(over(picker, cx).as_deref(), Some("New from topic/a"));
        keys(cx, "enter");
        assert_eq!((head(&repo), at("work/new")), ("main".into(), at("topic/a")));
        assert_eq!((picked(picker, cx), over(picker, cx)), ("[new]".into(), None));
        assert_eq!(picker.read_with(cx, |p, _| p.note().map(String::from)).as_deref(), Some("Created work/new"));

        // From a folder it is HEAD; Esc makes nothing.
        keys(cx, "left");
        assert_eq!(picked(picker, cx), "[work/]");
        press_on("new-branch", MouseButton::Left, cx);
        assert_eq!(over(picker, cx).as_deref(), Some("New from HEAD, checked out"));
        keys(cx, "escape");
        assert_eq!((over(picker, cx), picker.read_with(cx, |p, _| p.is_open())), (None, true));

        // A search that finds nothing is the name; that of a remote starts there, and follows nothing.
        cx.simulate_input("origin/far");
        cx.run_until_parked();
        keys(cx, &cmd("n"));
        assert_eq!(over(picker, cx).as_deref(), Some("New from origin/far, checked out"));
        keys(cx, "escape");
        keys(cx, &cmd("a"));
        cx.simulate_input("zzz");
        cx.run_until_parked();
        assert!(picker.read_with(cx, |p, _| p.shown().is_empty()));
        keys(cx, &cmd("n"));
        keys(cx, "enter");
        assert_eq!((head(&repo), picker.read_with(cx, |p, _| p.is_open())), ("zzz".into(), false));
        assert_eq!(selected_message(view, cx), "third");
        assert!(!view.read_with(cx, |view, cx| view.changes.as_ref().unwrap().read(cx).is_busy()));
    }

    #[gpui::test]
    fn shows_what_an_annotated_tag_says(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        commit_file(&repo, "file.txt", "one\n");
        git(&repo, &["tag", "light"]);
        git(&repo, &["tag", "-a", "v1", "-m", "First release\n\nWith notes."]);
        let (_view, picker, cx) = &mut open_picker(&repo, cx);
        cx.run_until_parked();
        assert!(cx.debug_bounds("tag-note").is_none(), "on a branch");
        cx.simulate_input("light");
        cx.run_until_parked();
        assert_eq!(picked(picker, cx), "[light]");
        assert!(cx.debug_bounds("tag-note").is_none(), "a lightweight tag has none");
        keys(cx, &cmd("a"));
        cx.simulate_input("v1");
        cx.run_until_parked();
        assert_eq!(picked(picker, cx), "[v1]");
        assert!(cx.debug_bounds("tag-note").is_some());
        let note = picker.read_with(cx, |p, _| p.tag_message());
        assert_eq!(note, Some(("v1".into(), "First release\n\nWith notes.".into())));
    }

    #[gpui::test]
    fn shows_a_branch_behind_and_fast_forwards_it(cx: &mut TestAppContext) {
        let (_tmp, a, _b) = cloned();
        git(&a, &["branch", "-q", "--track", "side", "origin/main"]);
        commit_file(&a, "file.txt", "two\n");
        commit_file(&a, "file.txt", "three\n");
        git(&a, &["push", "-q", "origin", "main"]);
        let (_view, picker, cx) = &mut open_picker(&a, cx);
        cx.run_until_parked();
        cx.simulate_input("side");
        cx.run_until_parked();
        assert_eq!(picked(picker, cx), "[side]");
        assert!(cx.debug_bounds("track-1").is_some(), "2 behind");
        let position = picker.read_with(cx, |p, _| p.place(1));
        cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        press_on("branch-Fast-forward to upstream", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(picker.read_with(cx, |p, _| p.note().map(String::from)).as_deref(), Some("Fast-forwarded side to origin/main"));
        assert_eq!(git(&a, &["rev-parse", "side"]), git(&a, &["rev-parse", "origin/main"]));
        assert_eq!(git(&a, &["branch", "--show-current"]).trim(), "main", "not checked out");
        assert!(cx.debug_bounds("track-1").is_none(), "even now");
        // main is even with origin/main, and checked out: no count, no fast-forward.
        keys(cx, &cmd("a"));
        cx.simulate_input("main");
        cx.run_until_parked();
        assert!(cx.debug_bounds("track-1").is_none());
    }

    /// main with one commit of its own; `topic` with two on other files, and
    /// `clash` with one that changes main's file.
    fn parted() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        commit_file(&repo, "main.txt", "base\n");
        git(&repo, &["switch", "-q", "-c", "topic"]);
        commit_file(&repo, "topic.txt", "one\n");
        commit_file(&repo, "topic.txt", "two\n");
        git(&repo, &["switch", "-q", "-c", "clash", "main"]);
        commit_file(&repo, "main.txt", "theirs\n");
        git(&repo, &["switch", "-q", "main"]);
        commit_file(&repo, "main.txt", "ours\n");
        (tmp, repo)
    }

    #[gpui::test]
    fn merges_and_rebases_from_the_branch_window(cx: &mut TestAppContext) {
        let (_tmp, repo) = parted();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        let menu = |cx: &mut VisualTestContext| {
            let position = picker.read_with(cx, |p, _| p.place(1));
            cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
            cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
            cx.run_until_parked();
        };
        cx.simulate_input("topic");
        cx.run_until_parked();
        assert_eq!(picked(picker, cx), "[topic]");
        menu(cx);
        press_on("branch-Merge into the current branch…", MouseButton::Left, cx);
        cx.run_until_parked();
        let question = over(picker, cx).unwrap();
        assert!(question.starts_with("Merge the 2 commits of topic into main?"), "{question}");
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(picker.read_with(cx, |p, _| p.note().map(String::from)).as_deref(), Some("Merged topic into main"));
        assert_eq!(git(&repo, &["log", "-1", "--format=%s"]).trim(), "Merge branch 'topic'");
        // The window stays; the history is at the new HEAD.
        assert!(picker.read_with(cx, |p, _| p.is_open()));
        assert_eq!(selected_message(view, cx), "Merge branch 'topic'");

        // Nothing more to merge from it.
        menu(cx);
        press_on("branch-Merge into the current branch…", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(picker.read_with(cx, |p, _| p.error().map(String::from)).unwrap().contains("nothing to merge"));

        // A rebase that stops: the window closes, and Changes has the conflict.
        keys(cx, &cmd("a"));
        cx.simulate_input("clash");
        cx.run_until_parked();
        menu(cx);
        press_on("branch-Rebase the current branch onto it…", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(over(picker, cx).unwrap().starts_with("Rebase main onto clash? Its 4 commits that clash has not"));
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        assert_eq!(lists(&changes, cx)[0], "main.txt");
    }

    #[gpui::test]
    fn a_merge_can_make_a_merge_commit_where_it_could_move_up(cx: &mut TestAppContext) {
        let (_tmp, repo) = parted();
        git(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
        let (_view, picker, cx) = &mut open_picker(&repo, cx);
        cx.simulate_input("topic");
        cx.run_until_parked();
        let position = picker.read_with(cx, |p, _| p.place(1));
        cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        press_on("branch-Merge into the current branch…", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(over(picker, cx).unwrap().ends_with("move up to the 2 commits of topic."));
        keys(cx, "down");
        assert!(over(picker, cx).unwrap().ends_with("[merge commit]"));
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(git(&repo, &["rev-list", "--count", "--merges", "HEAD"]).trim(), "1");
    }

    /// "base", then "one" to "four", each with its own file.
    fn four_after_base() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        for name in ["base", "one", "two", "three", "four"] {
            std::fs::write(repo.join(format!("{name}.txt")), name).unwrap();
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", name]);
        }
        (tmp, repo)
    }

    #[gpui::test]
    fn rebases_interactively(cx: &mut TestAppContext) {
        let (_tmp, repo) = four_after_base();
        let (view, cx) = &mut open(&repo, cx);
        let rebase = view.read_with(cx, |view, _| view.rebase.clone());
        let shown = |cx: &mut VisualTestContext| rebase.read_with(cx, |r, _| r.shown().join(", "));
        choose(view, "base", "Interactive rebase from here…", cx);
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(shown(cx), "[pick one], pick two, pick three, pick four");
        // Drop "two"; move "four" up under "one", and fix it up into it.
        keys(cx, "down d down down alt-up alt-up f");
        assert_eq!(shown(cx), "pick one, [fixup four], drop two, pick three");
        // A new message for "three", typed below the list; Escape goes back to the list.
        keys(cx, "down down");
        press_on("rebase-message", MouseButton::Left, cx);
        keys(cx, &cmd("a"));
        cx.simulate_input("Three, better");
        cx.run_until_parked();
        assert_eq!(shown(cx), "pick one, fixup four, drop two, [reword Three, better]");
        keys(cx, "escape enter");
        cx.run_until_parked();
        assert!(!rebase.read_with(cx, |r, _| r.is_open()));
        assert_eq!(git(&repo, &["log", "--format=%s", "--reverse"]).trim().replace('\n', " "), "base one Three, better");
        assert_eq!(git(&repo, &["show", "--name-only", "--format=", "HEAD~1"]).trim(), "four.txt\none.txt");
        assert_eq!(selected_message(view, cx), "Three, better");
        // From "one", only the commit after it.
        choose(view, "one", "Interactive rebase from here…", cx);
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(shown(cx), "[pick Three, better]");
        keys(cx, "escape");
        assert!(!rebase.read_with(cx, |r, _| r.is_open()));
    }

    /// The title of what is compared and the paths of its files.
    fn compared(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Option<(String, Vec<String>)> {
        view.read_with(cx, |view, _| {
            let selected = view.selected.as_ref()?;
            let paths = selected.files.as_ref()?.as_ref().ok()?.all().iter().map(|file| file.path.clone()).collect();
            Some((selected.compare.as_ref()?.title(), paths))
        })
    }

    #[gpui::test]
    fn compares_two_commits(cx: &mut TestAppContext) {
        let (_tmp, repo) = four_after_base();
        let (view, cx) = &mut open(&repo, cx);
        let short = |rev: &str| git(&repo, &["rev-parse", "--short=8", rev]).trim().to_string();
        choose(view, "one", "Compare with the current commit", cx);
        keys(cx, "enter");
        cx.run_until_parked();
        let files = |names: &[&str]| names.iter().map(|name| format!("{name}.txt")).collect::<Vec<_>>();
        assert_eq!(compared(view, cx), Some((format!("{} → main", short("HEAD~3")), files(&["four", "three", "two"]))));
        assert_eq!(selected_message(view, cx), "four");
        assert!(cx.debug_bounds("compare-swap").is_none());
        // Two others: chosen first, newer, then the older; shown older first.
        choose(view, "two", "Choose for comparing", cx);
        keys(cx, "enter");
        choose(view, "base", "Compare with the chosen commit", cx);
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(compared(view, cx), Some((format!("{} → {}", short("HEAD~4"), short("HEAD~2")), files(&["one", "two"]))));
        assert_eq!(selected_message(view, cx), "two");
        // Esc goes back to the commit's own files.
        keys(cx, "escape");
        cx.run_until_parked();
        assert_eq!(compared(view, cx), None);
        assert_eq!(selected_message(view, cx), "two");
    }

    #[gpui::test]
    fn compares_a_branch_with_the_current_one(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        cx.simulate_input("topic/a");
        cx.run_until_parked();
        let position = picker.read_with(cx, |p, _| p.place(1));
        cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        press_on("branch-Compare with the current branch", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        assert_eq!(compared(view, cx), Some(("What topic/a has that main has not".into(), vec!["a.txt".into()])));
        assert_eq!(selected_message(view, cx), "on topic");
        press_on("compare-swap", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(compared(view, cx), Some(("What main has that topic/a has not".into(), vec!["a.txt".into()])));
        assert_eq!(selected_message(view, cx), "third");
        press_on("compare-close", MouseButton::Left, cx);
        assert_eq!(compared(view, cx), None);
    }

    #[gpui::test]
    fn the_arrow_beside_fetch_runs_another_way_once_or_makes_it_the_default(cx: &mut TestAppContext) {
        use crate::fetching::FetchKind;
        let (_tmp, repo) = four_after_base();
        let (_one_tmp, one) = temp_repo();
        let (_two_tmp, two) = temp_repo();
        for (name, dir) in [("origin", &one), ("up", &two)] {
            git(dir, &["commit", "-q", "--allow-empty", "-m", name]);
            git(&repo, &["remote", "add", name, &dir.to_string_lossy().replace('\\', "/")]);
        }
        let (_view, cx) = &mut open(&repo, cx);
        let fetched = |name: &str| git(&repo, &["branch", "-r", "--list", name]).trim().to_string();
        let default = |cx: &mut VisualTestContext| cx.update(|_, cx| look::fetch(cx));
        let menu = |cx: &mut VisualTestContext| cx.debug_bounds("fetch-menu").is_some();

        // The ways, then each remote; a remote runs once and the default stays.
        press_on("fetch-ways", MouseButton::Left, cx);
        assert!(menu(cx));
        assert!(cx.debug_bounds("fetch-way-5").is_some() && cx.debug_bounds("fetch-way-6").is_none());
        press_on("fetch-way-5", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(!menu(cx));
        assert_eq!((fetched("up/main"), fetched("origin/main")), ("up/main".into(), String::new()));
        assert_eq!(default(cx), FetchKind::AllPrune);

        // Made the default with its button, or with Ctrl+Enter on its row.
        press_on("fetch-ways", MouseButton::Left, cx);
        press_on("fetch-pin-1", MouseButton::Left, cx);
        assert!(menu(cx), "it stays open");
        assert_eq!(default(cx), FetchKind::All);
        // The arrow keys are still on the old default, the third.
        keys(cx, "up up");
        keys(cx, &cmd("enter"));
        assert_eq!(default(cx), FetchKind::Current);
        keys(cx, "escape");
        assert!(!menu(cx));

        // Fetch runs the default: git fetch, from origin here.
        press_on("fetch", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(fetched("origin/main"), "origin/main");
    }

    #[gpui::test]
    fn remotes_are_added_fetched_changed_renamed_and_removed(cx: &mut TestAppContext) {
        let (_tmp, repo) = four_after_base();
        let (_other_tmp, other) = temp_repo();
        git(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        let url = other.to_string_lossy().replace('\\', "/");
        let (view, picker, cx) = &mut open_picker(&repo, cx);
        let remotes = view.read_with(cx, |view, _| view.remotes.clone());
        let shown = |cx: &mut VisualTestContext| remotes.read_with(cx, |r, _| r.shown());
        let status = |cx: &mut VisualTestContext| cx.debug_bounds("remotes-status").is_some();
        // From the branch window.
        press_on("remotes", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        assert_eq!(shown(cx), Vec::<String>::new());

        // Added, then fetched: its branch is there to see.
        keys(cx, "a");
        cx.simulate_input("origin");
        keys(cx, "tab");
        cx.simulate_input(&url);
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(shown(cx), [format!("[origin {url}]")]);
        assert_eq!(git(&repo, &["log", "-1", "--format=%s", "origin/main"]).trim(), "theirs");

        // A name that is taken is said, and Enter does nothing.
        keys(cx, "a");
        cx.simulate_input("origin");
        assert!(status(cx));
        keys(cx, "enter escape");
        assert_eq!(shown(cx).len(), 1);

        // A new URL: the field has the old one, selected, to type over.
        keys(cx, "e");
        cx.simulate_input("https://example.com/moved.git");
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(shown(cx), ["[origin https://example.com/moved.git]"]);

        keys(cx, "r");
        cx.simulate_input("upstream");
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(shown(cx), ["[upstream https://example.com/moved.git]"]);

        // Removed, after a question; Esc then closes it.
        keys(cx, "delete");
        assert!(status(cx));
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(shown(cx), Vec::<String>::new());
        assert_eq!(git(&repo, &["remote"]).trim(), "");
        keys(cx, "escape");
        assert!(!remotes.read_with(cx, |r, _| r.is_open()));
        keys(cx, &cmd("shift-r"));
        assert!(remotes.read_with(cx, |r, _| r.is_open()));
    }

    #[gpui::test]
    fn the_undo_history_keeps_and_brings_back_lost_commits(cx: &mut TestAppContext) {
        let (_tmp, repo) = four_after_base();
        let four = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        git(&repo, &["reset", "-q", "--hard", "HEAD~2"]);
        let (view, cx) = &mut open(&repo, cx);
        let reflog = view.read_with(cx, |view, _| view.reflog.clone());
        let shown = |cx: &mut VisualTestContext| reflog.read_with(cx, |r, _| r.shown());
        press_on("undo-history", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(shown(cx)[..3], ["[reset two]", "commit four", "commit three"]);
        // "four" is on no branch: it is not in the history to show.
        keys(cx, "down enter");
        assert!(reflog.read_with(cx, |r, _| r.is_open()));
        // Keep it on a new branch.
        keys(cx, "b");
        cx.simulate_input("saved");
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(!reflog.read_with(cx, |r, _| r.is_open()));
        assert_eq!(git(&repo, &["rev-parse", "saved"]).trim(), four);
        // Go back to it: Esc leaves the question, R asks again, Enter goes.
        keys(cx, &cmd("shift-h"));
        cx.run_until_parked();
        keys(cx, "down r");
        assert!(cx.debug_bounds("reflog-status").is_some());
        keys(cx, "escape");
        assert!(reflog.read_with(cx, |r, _| r.is_open()));
        keys(cx, "r enter");
        cx.run_until_parked();
        assert_eq!(git(&repo, &["rev-parse", "main"]).trim(), four);
        assert_eq!(selected_message(view, cx), "four");
        // Enter shows a commit that is in the history.
        keys(cx, &cmd("shift-h"));
        cx.run_until_parked();
        assert_eq!(shown(cx)[..2], ["[reset four]", "reset two"]);
        keys(cx, "down enter");
        assert!(!reflog.read_with(cx, |r, _| r.is_open()));
        assert_eq!(selected_message(view, cx), "two");
    }

    #[gpui::test]
    fn an_interactive_rebase_that_stops_opens_changes(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        for text in ["base", "a", "b"] {
            std::fs::write(repo.join("same.txt"), text).unwrap();
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", text]);
        }
        let (view, cx) = &mut open(&repo, cx);
        choose(view, "base", "Interactive rebase from here…", cx);
        keys(cx, "enter");
        cx.run_until_parked();
        keys(cx, "down alt-up enter");
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        assert_eq!(lists(&changes, cx)[0], "same.txt");
    }

    #[gpui::test]
    fn the_commit_menu_merges_and_rebases(cx: &mut TestAppContext) {
        let (_tmp, repo) = parted();
        let (view, cx) = &mut open(&repo, cx);
        // It asks first.
        choose(view, "topic.txt: two", "Rebase the current branch onto here…", cx);
        keys(cx, "enter");
        assert_eq!(view.read_with(cx, |view, cx| view.commit_menu.read(cx).status()), None);
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, cx| view.commit_menu.read(cx).status()).unwrap(), format!("✓ Rebased onto {}", &git(&repo, &["rev-parse", "topic"])[..8]));
        assert_eq!(git(&repo, &["rev-list", "--count", "main..topic"]).trim(), "0");
        assert_eq!(git(&repo, &["log", "-1", "--format=%s"]).trim(), "main.txt: ours");
        assert_eq!(selected_message(view, cx), "main.txt: ours");
        // A merge that stops: git says why, and Changes has the rest.
        choose(view, "main.txt: theirs", "Merge into the current branch…", cx);
        keys(cx, "enter enter");
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, cx| view.commit_menu.read(cx).error().is_some_and(|(name, _)| name == "Merge")));
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        assert_eq!(lists(&changes, cx)[0], "main.txt");
    }

    #[gpui::test]
    fn pushes_a_branch_that_is_not_checked_out_and_a_tag(cx: &mut TestAppContext) {
        let (tmp, a, _b) = cloned();
        git(&a, &["branch", "topic"]);
        git(&a, &["tag", "v1"]);
        let bare = tmp.0.join("remote.git");
        let (_view, picker, cx) = &mut open_picker(&a, cx);
        let push = |name: &str, cx: &mut VisualTestContext| {
            keys(cx, &cmd("a"));
            cx.simulate_input(name);
            cx.run_until_parked();
            assert_eq!(picked(picker, cx), format!("[{name}]"));
            let position = picker.read_with(cx, |p, _| p.place(1));
            cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
            cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
            cx.run_until_parked();
            press_on("branch-Push…", MouseButton::Left, cx);
            cx.run_until_parked();
            over(picker, cx).unwrap()
        };
        assert_eq!(push("topic", cx), "Push the branch topic to origin? It makes topic there, and topic follows it from then on.");
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(picker.read_with(cx, |p, _| p.note().map(String::from)).as_deref(), Some("Pushed topic to origin"));
        assert_eq!(git(&bare, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).trim().replace('\n', " "), "main topic");
        assert_eq!(git(&a, &["branch", "--show-current"]).trim(), "main", "not checked out");

        assert!(push("v1", cx).starts_with("Push the tag v1 to origin?"));
        keys(cx, "escape");
        assert_eq!((over(picker, cx), git(&bare, &["tag"])), (None, String::new()));
        push("v1", cx);
        keys(cx, "enter");
        cx.run_until_parked();
        assert_eq!(git(&bare, &["tag"]).trim(), "v1");
    }

    #[gpui::test]
    fn deletes_a_branch_on_the_remote_after_a_question(cx: &mut TestAppContext) {
        let (tmp, a, b) = cloned();
        git(&a, &["push", "-q", "origin", "main:old"]);
        let there = || git(&tmp.0.join("remote.git"), &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).trim().replace('\n', " ");
        assert_eq!(there(), "main old");
        let (_view, picker, cx) = &mut open_picker(&a, cx);
        cx.simulate_input("origin/old");
        cx.run_until_parked();
        assert_eq!(picked(picker, cx), "[origin/old]");
        let position = picker.read_with(cx, |p, _| p.place(1));
        cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        press_on("branch-Delete on the remote…", MouseButton::Left, cx);
        let asked = over(picker, cx).unwrap();
        assert!(asked.starts_with("Delete the branch old on origin? It is deleted there for everyone"), "{asked}");
        keys(cx, "escape");
        assert_eq!((over(picker, cx), there()), (None, "main old".into()));

        // Someone changes it while it is asked: it stays.
        keys(cx, "escape end");
        assert_eq!(picked(picker, cx), "[old]");
        keys(cx, "delete");
        assert!(over(picker, cx).is_some());
        let bare = tmp.0.join("remote.git");
        let first = git(&bare, &["rev-parse", "old"]).trim().to_string();
        // From their clone: pushed from this one, newer versions of git take note of it here.
        commit_file(&b, "file.txt", "theirs\n");
        git(&b, &["push", "-q", "origin", "HEAD:refs/heads/old"]);
        keys(cx, "enter");
        let error = picker.read_with(cx, |p, _| p.error().map(String::from)).unwrap();
        assert!(error.contains("old has changed on origin"), "{error}");
        assert_eq!((there(), picked(picker, cx)), ("main old".into(), "[old]".into()));

        git(&bare, &["update-ref", "refs/heads/old", &first]);
        keys(cx, "delete");
        keys(cx, "enter");
        assert!(picker.read_with(cx, |p, _| p.note().unwrap().starts_with("Deleted old on origin; it was at ")));
        assert_eq!((there(), picked(picker, cx)), ("main".into(), "[main]".into()));
        assert!(picker.read_with(cx, |p, _| !p.shown().contains(&"old".to_string())));
    }

    #[gpui::test]
    fn the_mouse_folds_selects_and_checks_out(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (_view, picker, cx) = &mut open_picker(&repo, cx);
        let click = |row: usize, count: usize, cx: &mut VisualTestContext| {
            let position = picker.read_with(cx, |p, _| p.place(row));
            for click_count in 1..=count {
                cx.simulate_event(gpui::MouseDownEvent { position, modifiers: Modifiers::none(), button: MouseButton::Left, click_count, first_mouse: false });
                cx.simulate_event(gpui::MouseUpEvent { position, modifiers: Modifiers::none(), button: MouseButton::Left, click_count });
                cx.run_until_parked();
            }
        };
        // "# Local", "topic/", "a", "b", "main".
        click(1, 1, cx);
        assert_eq!(picker.read_with(cx, |p, _| p.shown())[..3], ["# Local", "[topic/]", "main"]);
        click(1, 1, cx);
        click(3, 1, cx);
        assert_eq!(picked(picker, cx), "[b]");
        assert_eq!(head(&repo), "main");
        click(3, 2, cx);
        assert_eq!(head(&repo), "topic/b");
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        // A click outside closes it.
        keys(cx, &cmd("b"));
        assert!(picker.read_with(cx, |p, _| p.is_open()));
        cx.simulate_click(point(px(20.0), px(700.0)), Modifiers::none());
        cx.run_until_parked();
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
    }

    /// Repositories `one`, `two` and `three`, a folder `gone` that is not
    /// there, and a list with all four in Recent, in that order.
    fn known() -> (TempDir, PathBuf, PathBuf) {
        let tmp = temp_dir();
        // The path as the list gets it from an opened repository: on Windows without `\\?\`.
        let dir = tmp.0.canonicalize().unwrap();
        let dir = dir.to_str().and_then(|dir| dir.strip_prefix(r"\\?\")).map_or(dir.clone(), PathBuf::from);
        let file = dir.join("repos.txt");
        let mut text = String::new();
        for name in ["one", "two", "three", "gone"] {
            let repo = dir.join(name);
            text.push_str(&format!("recent\t{}\n", repo.display()));
            if name != "gone" {
                std::fs::create_dir(&repo).unwrap();
                git(&repo, &["init", "-q", "-b", &format!("on-{name}")]);
                git(&repo, &["config", "user.name", "Test"]);
                git(&repo, &["config", "user.email", "test@example.invalid"]);
                git(&repo, &["commit", "-q", "--allow-empty", "-m", name]);
            }
        }
        std::fs::write(&file, text).unwrap();
        (tmp, dir, file)
    }

    fn open_repos(repo: Option<&Path>, file: &Path, cx: &mut TestAppContext) -> (Entity<DoGit>, Entity<RepoPicker>, VisualTestContext) {
        let file = file.to_path_buf();
        let (view, mut cx) = open_window(repo, Box::new(move || RepoList::with_file(file.clone())), cx);
        let picker = view.read_with(&cx, |view, _| view.repo_picker.clone());
        if repo.is_some() {
            keys(&mut cx, &cmd("o"));
        }
        (view, picker, cx)
    }

    /// The repository in the window, by the message of its newest commit.
    fn opened(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, _| match &view.state {
            State::Ready(loaded) => loaded.repo.commits[0].summary.to_string(),
            State::Empty => "nothing".into(),
            State::Loading(_) => "loading".into(),
            State::Failed(error) => error.clone(),
        })
    }

    fn names(paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|path| crate::repos::display_name(path)).collect()
    }

    #[gpui::test]
    fn without_a_repository_the_window_to_choose_one_opens(cx: &mut TestAppContext) {
        let (_tmp, _dir, file) = known();
        let (view, picker, cx) = &mut open_repos(None, &file, cx);
        assert_eq!(opened(view, cx), "nothing");
        let shown = picker.read_with(cx, |p, _| p.shown());
        assert_eq!(shown, ["# Recent", "[one]", "two", "three", "gone (not found)"]);
        // The one that is not there cannot be selected.
        keys(cx, "end");
        assert_eq!(picker.read_with(cx, |p, _| p.shown())[3], "[three]");
        keys(cx, "enter");
        assert_eq!(opened(view, cx), "three");
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        // It is the first now, and the one to start with.
        let list = RepoList::with_file(file);
        assert_eq!(names(&list.recent), ["three", "one", "two", "gone"]);
        assert!(list.last.unwrap().ends_with("three"));
        // The keyboard is the history's.
        keys(cx, "home");
        assert_eq!(selected(view, cx), Some(0));
    }

    /// The folder of the repository in the window.
    fn opened_path(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Option<PathBuf> {
        view.read_with(cx, |view, _| match &view.state {
            State::Ready(loaded) => Some(loaded.repo.path.clone()),
            _ => None,
        })
    }

    #[gpui::test]
    fn clones_a_repository_and_opens_it(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        let (view, picker, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        let error = |cx: &mut VisualTestContext| picker.read_with(cx, |p, _| p.error().map(str::to_owned));
        press_on("repo-clone", MouseButton::Left, cx);
        // The folder follows the URL: beside the repository open, by the URL's name.
        cx.simulate_input(&dir.join("two").to_string_lossy());
        cx.run_until_parked();
        keys(cx, "enter");
        assert_eq!(error(cx), Some(format!("{} is not empty.", dir.join("two").display())));
        assert!(picker.read_with(cx, |p, _| p.is_open()));
        // Another name, typed in the folder field.
        keys(cx, "tab");
        keys(cx, "backspace backspace backspace");
        cx.simulate_input("copy");
        cx.run_until_parked();
        assert_eq!(error(cx), None);
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        assert_eq!(opened(view, cx), "two");
        assert!(opened_path(view, cx).is_some_and(|path| crate::repos::same_path(&path, &dir.join("copy"))));
        assert_eq!(git(&dir.join("copy"), &["remote", "get-url", "origin"]).trim(), dir.join("two").to_string_lossy());
    }

    #[gpui::test]
    fn makes_a_new_repository_and_goes_back_with_escape(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        let (view, picker, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        // Esc goes back to the list, and closes it after.
        press_on("repo-new", MouseButton::Left, cx);
        assert!(cx.debug_bounds("repo-form").is_some());
        keys(cx, "escape");
        assert!(cx.debug_bounds("repo-form").is_none());
        assert!(picker.read_with(cx, |p, _| p.is_open()));
        // The name is typed after the folder that is there.
        press_on("repo-new", MouseButton::Left, cx);
        cx.simulate_input("fresh");
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        assert!(dir.join("fresh").join(".git").is_dir());
        assert!(opened_path(view, cx).is_some_and(|path| crate::repos::same_path(&path, &dir.join("fresh"))));
        assert!(names(&RepoList::with_file(file).recent).contains(&"fresh".to_string()));
    }

    #[gpui::test]
    fn worktrees_are_added_opened_and_removed(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        let (view, picker, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        let shown = |cx: &mut VisualTestContext| picker.read_with(cx, |p, _| p.shown());
        let error = |cx: &mut VisualTestContext| picker.read_with(cx, |p, _| p.error().map(str::to_owned));
        let at = |cx: &mut VisualTestContext| opened_path(view, cx).unwrap();
        // Its own folder alone is not listed.
        cx.run_until_parked();
        assert_eq!(shown(cx)[0], "# Recent");
        // The folder follows the branch's name, beside the repository.
        press_on("repo-worktree", MouseButton::Left, cx);
        cx.simulate_input("topic/x");
        cx.run_until_parked();
        assert_eq!(error(cx), None);
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
        assert!(crate::repos::same_path(&at(cx), &dir.join("one-topic-x")));
        assert_eq!(git(&dir.join("one-topic-x"), &["branch", "--show-current"]).trim(), "topic/x");

        keys(cx, &cmd("o"));
        cx.run_until_parked();
        assert_eq!(shown(cx)[..3], ["# Worktrees", "one · on-one", "[one-topic-x · topic/x]"]);
        // Not the open one, nor the repository's own folder.
        keys(cx, "delete");
        assert_eq!(error(cx).as_deref(), Some("This worktree is open: open another one first."));
        keys(cx, "up delete");
        assert_eq!(error(cx).as_deref(), Some("The repository's own folder cannot be removed."));
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(crate::repos::same_path(&at(cx), &dir.join("one")));

        // Del asks, Esc keeps it, Del twice removes it; its branch stays.
        keys(cx, &cmd("o"));
        cx.run_until_parked();
        keys(cx, "down delete escape delete");
        cx.run_until_parked();
        assert!(dir.join("one-topic-x").exists());
        keys(cx, "delete");
        cx.run_until_parked();
        assert!(!dir.join("one-topic-x").exists());
        assert_eq!(shown(cx)[0], "# Recent");
        assert!(git(&dir.join("one"), &["branch", "--list", "topic/x"]).contains("topic/x"));
    }

    #[gpui::test]
    fn pins_and_removes_with_the_keyboard(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        let (_view, picker, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        let shown = |cx: &mut VisualTestContext| picker.read_with(cx, |p, _| p.shown());
        assert_eq!(shown(cx)[..2], ["# Recent", "[one]"]);
        keys(cx, "down");
        keys(cx, &cmd("p"));
        assert_eq!(shown(cx), ["# Pinned", "[two]", "# Recent", "one", "three", "gone (not found)"]);
        // Pinned ones are not removed; the next in Recent takes the place of one that is.
        keys(cx, "delete");
        assert_eq!(shown(cx)[1], "[two]");
        keys(cx, "down delete");
        assert_eq!(shown(cx), ["# Pinned", "two", "# Recent", "[three]", "gone (not found)"]);
        keys(cx, "delete");
        assert_eq!(shown(cx), ["# Pinned", "[two]", "# Recent", "gone (not found)"]);
        assert!(dir.join("three/.git").exists());
        // With text, Delete is the text's. (Others may be found below, by the
        // name of the folder for temporary files: the search is in the paths.)
        keys(cx, "x t w o home delete");
        assert_eq!(shown(cx)[..2], ["# Pinned", "[two]"]);
        keys(cx, "escape");
        keys(cx, &cmd("p"));
        assert_eq!(shown(cx), ["# Recent", "[two]", "gone (not found)"]);
        assert_eq!(names(&RepoList::with_file(file).recent), ["two", "gone"]);
    }

    #[gpui::test]
    fn a_typed_folder_opens_the_repository_it_is_in(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        std::fs::create_dir_all(dir.join("two/deep/down")).unwrap();
        std::fs::create_dir(dir.join("plain")).unwrap();
        let (view, picker, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        cx.simulate_input(dir.join("plain").to_str().unwrap());
        cx.run_until_parked();
        assert_eq!(picker.read_with(cx, |p, _| p.shown()), ["[Open]"]);
        keys(cx, "enter");
        let error = picker.read_with(cx, |p, _| p.error().map(String::from)).unwrap();
        assert!(error.contains("Not a Git repository"), "{error}");
        assert_eq!(opened(view, cx), "one");
        keys(cx, "escape");
        cx.simulate_input(dir.join("two/deep/down").to_str().unwrap());
        keys(cx, "enter");
        assert_eq!(opened(view, cx), "two");
        assert_eq!(names(&RepoList::with_file(file).recent)[0], "two");
    }

    #[gpui::test]
    fn adds_a_folder_from_the_systems_dialog(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        std::fs::create_dir(dir.join("plain")).unwrap();
        let (view, picker, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        let choose = |folder: Option<&str>, cx: &mut VisualTestContext| {
            picker.update(cx, |picker, cx| picker.add(cx));
            let folder = folder.map(|name| vec![dir.join(name)]);
            cx.simulate_path_prompt_response(|_| folder);
            cx.run_until_parked();
        };
        choose(None, cx);
        assert!(picker.read_with(cx, |p, _| p.is_open() && p.error().is_none()));
        choose(Some("plain"), cx);
        assert!(picker.read_with(cx, |p, _| p.error().is_some()));
        choose(Some("three"), cx);
        assert_eq!(opened(view, cx), "three");
        assert!(!picker.read_with(cx, |p, _| p.is_open()));
    }

    #[gpui::test]
    fn the_mouse_pins_removes_and_opens(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        let (view, picker, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        let shown = |cx: &mut VisualTestContext| picker.read_with(cx, |p, _| p.shown());
        let width = crate::picker::WIDTH - 34.0; // less the panel's padding and border
        let click = |row: usize, x: f32, count: usize, cx: &mut VisualTestContext| {
            let position = picker.read_with(cx, |p, _| p.place(row, x));
            // The star and × of a row are there once the mouse is over it.
            cx.simulate_mouse_move(position, None, Modifiers::none());
            cx.run_until_parked();
            for click_count in 1..=count {
                cx.simulate_event(gpui::MouseDownEvent { position, modifiers: Modifiers::none(), button: MouseButton::Left, click_count, first_mouse: false });
                cx.simulate_event(gpui::MouseUpEvent { position, modifiers: Modifiers::none(), button: MouseButton::Left, click_count });
                cx.run_until_parked();
            }
        };
        click(2, 17.0, 1, cx); // the star of "two"
        assert_eq!(shown(cx), ["# Pinned", "two", "# Recent", "[one]", "three", "gone (not found)"]);
        click(5, width - 25.0, 1, cx); // the × of "gone"
        assert_eq!(shown(cx), ["# Pinned", "two", "# Recent", "[one]", "three"]);
        click(4, 60.0, 1, cx);
        assert_eq!(shown(cx)[4], "[three]");
        assert_eq!(opened(view, cx), "one");
        click(1, 60.0, 2, cx);
        assert_eq!(opened(view, cx), "two");
    }

    /// The menu bar can open one window while the other is there.
    #[gpui::test]
    fn one_window_takes_the_place_of_the_other(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        let (view, repos, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        let branches = view.read_with(cx, |view, _| view.branch_picker.clone());
        cx.dispatch_action(SwitchBranch);
        cx.run_until_parked();
        assert!(!repos.read_with(cx, |p, _| p.is_open()));
        cx.simulate_input("on");
        cx.run_until_parked();
        assert_eq!(picked(&branches, cx), "[on-one]");
        cx.dispatch_action(Open);
        cx.run_until_parked();
        assert!(!branches.read_with(cx, |p, _| p.is_open()));
        cx.simulate_input("three");
        cx.run_until_parked();
        assert_eq!(repos.read_with(cx, |p, _| p.shown())[..2], ["# Recent", "[three]"]);
    }

    /// Newest first: "last" adds
    /// z.txt, "edit" changes line 2 of new.txt, and a-other.txt, "rename" moves
    /// old.txt to new.txt, "other" adds a-other.txt, "first" adds old.txt.
    fn renamed() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        let commit = |files: &[(&str, &str)], message: &str| {
            for (file, text) in files {
                std::fs::write(repo.join(file), text).unwrap();
            }
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", message]);
        };
        commit(&[("old.txt", "one\ntwo\nthree\nfour\nfive\n")], "first");
        commit(&[("a-other.txt", "x\n")], "other");
        git(&repo, &["mv", "old.txt", "new.txt"]);
        commit(&[], "rename");
        commit(&[("new.txt", "one\nTWO\nthree\nfour\nfive\n"), ("a-other.txt", "y\n")], "edit");
        commit(&[("z.txt", "z\n")], "last");
        (tmp, repo)
    }

    /// Press a mouse button on the element with this `debug_selector`.
    fn press_on(selector: &'static str, button: MouseButton, cx: &mut VisualTestContext) {
        let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} on the screen")).center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.simulate_mouse_down(at, button, Modifiers::none());
        cx.simulate_mouse_up(at, button, Modifiers::none());
        cx.run_until_parked();
    }

    /// Let the blame of a newly selected commit start, and finish.
    fn wait_for_blame(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(BLAME_DELAY * 2);
        cx.run_until_parked();
    }

    /// The path of the file in the diff panel.
    fn shown_file(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, _| view.selected.as_ref().and_then(|s| s.change()).map_or(String::new(), |file| file.path.clone()))
    }

    /// Each line of the blame: the message of its commit and the text.
    fn blamed(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Vec<String> {
        view.read_with(cx, |view, _| {
            let Some(Ok(blame)) = view.selected.as_ref().and_then(|s| s.blame.as_ref()) else { return Vec::new() };
            blame.lines.iter().map(|line| format!("{}: {}", blame.commits[line.commit].summary, line.text)).collect()
        })
    }

    /// A commit that adds files in folders, after a first one.
    fn with_folders() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        commit_file(&repo, "first.txt", "first\n");
        std::fs::create_dir_all(repo.join("src/ui")).unwrap();
        for file in ["README.md", "src/app.rs", "src/ui/list.rs", "src/ui/tree.rs"] {
            std::fs::write(repo.join(file), "x\n").unwrap();
        }
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "folders"]);
        (tmp, repo)
    }

    /// Where the cursor of the file tree is, and the file whose diff is shown.
    fn in_tree(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> (String, String) {
        let cursor = view.read_with(cx, |view, _| view.selected.as_ref().unwrap().files.as_ref().unwrap().as_ref().unwrap().cursor_name());
        (cursor, shown_file(view, cx))
    }

    #[gpui::test]
    fn tab_and_arrows_go_through_the_files_of_a_commit(cx: &mut TestAppContext) {
        let (_tmp, repo) = with_folders();
        let (view, cx) = &mut open(&repo, cx);
        let at = |cursor: &str, file: &str| (cursor.to_string(), file.to_string());
        keys(cx, "home");
        // Git's first file; the tree has the folders first: src, ui, list.rs, tree.rs, app.rs, README.md
        assert_eq!(in_tree(view, cx), at("README.md", "README.md"));
        keys(cx, "tab home");
        assert_eq!(in_tree(view, cx), at("src/", "README.md"));
        assert_eq!(selected_message(view, cx), "folders");
        keys(cx, "right right");
        assert_eq!(in_tree(view, cx), at("src/ui/list.rs", "src/ui/list.rs"));
        assert!(view.read_with(cx, |view, _| view.selected.as_ref().unwrap().diff.is_some()));
        keys(cx, "down");
        assert_eq!(in_tree(view, cx), at("src/ui/tree.rs", "src/ui/tree.rs"));
        // To the folder around, which closes; the next row is then the one below it.
        keys(cx, "left left down");
        assert_eq!(in_tree(view, cx), at("src/app.rs", "src/app.rs"));
        keys(cx, "pagedown");
        assert_eq!(in_tree(view, cx), at("README.md", "README.md"));

        // Tab again, and the keys are for the history. What was closed belongs to one commit.
        keys(cx, "tab down");
        assert_eq!(selected_message(view, cx), "first.txt: first");
        assert_eq!(in_tree(view, cx), at("first.txt", "first.txt"));
        keys(cx, "up");
        keys(cx, "shift-tab home down right");
        assert_eq!(in_tree(view, cx), at("src/ui/list.rs", "src/ui/list.rs"));

        // Another mode and back starts in the history.
        keys(cx, &format!("{} {} down", cmd("2"), cmd("1")));
        assert_eq!(selected_message(view, cx), "first.txt: first");
    }

    #[gpui::test]
    fn the_mouse_gives_the_keys_to_the_files_or_the_history(cx: &mut TestAppContext) {
        let (_tmp, repo) = with_folders();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, "home");
        press_on("file-1", MouseButton::Left, cx);
        keys(cx, "up");
        assert_eq!(in_tree(view, cx), ("src/ui/tree.rs".into(), "src/ui/tree.rs".into()));
        // A click on a folder closes it and leaves the file open.
        press_on("folder-src/ui", MouseButton::Left, cx);
        assert_eq!(in_tree(view, cx), ("src/ui/".into(), "src/ui/tree.rs".into()));
        keys(cx, "down");
        assert_eq!(in_tree(view, cx), ("src/app.rs".into(), "src/app.rs".into()));
        // After the menu of a file the keys are for the files again.
        press_on("file-0", MouseButton::Right, cx);
        keys(cx, "escape up");
        assert_eq!(in_tree(view, cx), ("src/app.rs".into(), "src/app.rs".into()));
        // After a window that was opened from there, too; a commit takes them back.
        keys(cx, &format!("{} escape up", cmd("b")));
        assert_eq!(in_tree(view, cx).0, "src/ui/");
        let row = view.read_with(cx, |view, _| view.history.0.borrow().base_handle.bounds().origin) + point(px(300.0), px(ROW * 1.5));
        cx.simulate_click(row, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(selected_message(view, cx), "first.txt: first");
        keys(cx, "up");
        assert_eq!(selected_message(view, cx), "folders");
    }

    #[gpui::test]
    fn a_files_history_follows_its_rename(cx: &mut TestAppContext) {
        let (_tmp, repo) = renamed();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, "home down");
        assert_eq!((selected_message(view, cx), shown_file(view, cx)), ("edit".into(), "a-other.txt".into()));
        press_on("file-1", MouseButton::Right, cx);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Show file history", "Blame", "Copy path", "Copy diff as patch"]);
        keys(cx, "enter");
        assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
        assert_eq!(rows(view, cx), 3);
        // The commit stays, with the file itself open, under its old name further back.
        let mut seen = Vec::new();
        for key in ["home", "down", "down", "down"] {
            keys(cx, key);
            seen.push(format!("{} {}", selected_message(view, cx), shown_file(view, cx)));
        }
        assert_eq!(seen, ["edit new.txt", "rename new.txt", "first old.txt", "first old.txt"]);

        // A search looks in these commits only. Esc closes it, then the file's history.
        keys(cx, &cmd("f"));
        cx.simulate_input("r");
        cx.run_until_parked();
        assert_eq!(rows(view, cx), 2); // "rename" and "first", not "other"
        keys(cx, "escape");
        assert_eq!(rows(view, cx), 3);
        let before = selected_message(view, cx);
        keys(cx, "escape");
        assert_eq!((rows(view, cx), selected_message(view, cx)), (5, before));
    }

    #[gpui::test]
    fn a_files_history_is_read_again_after_a_commit(cx: &mut TestAppContext) {
        let (_tmp, repo) = renamed();
        std::fs::write(repo.join("new.txt"), "one\nTWO\nTHREE\nfour\nfive\n").unwrap();
        std::fs::write(repo.join("untracked.txt"), "new\n").unwrap();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("2"));
        // A file that was never committed has no history to show, only a blame.
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        press_on("Unstaged-1", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Blame", "Copy path", "Copy diff as patch", "Ignore", "Ignore all *.txt files", "Discard changes…"]);
        keys(cx, "down enter");
        assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("untracked.txt"));
        press_on("Unstaged-0", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Show file history", "Blame", "Copy path", "Copy diff as patch", "Discard changes…"]);
        keys(cx, "enter");
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
        assert_eq!((rows(view, cx), selected_message(view, cx)), (3, "edit".into()));
        git(&repo, &["commit", "-q", "-am", "newer"]);
        keys(cx, &cmd("r"));
        assert_eq!((rows(view, cx), selected_message(view, cx)), (4, "edit".into()));

        // A commit that it leaves out brings the whole history back.
        let last = ObjectId::from_hex(git(&repo, &["rev-parse", "HEAD~1"]).trim().as_bytes()).unwrap();
        cx.update(|window, cx| view.update(cx, |view, cx| view.show_commit(last, None, window, cx)));
        cx.run_until_parked();
        assert_eq!((rows(view, cx), selected_message(view, cx)), (6, "last".into()));
    }

    #[gpui::test]
    fn shows_a_folders_history(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let commit = |file: &str, text: &str, message: &str| {
            let path = repo.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", message]);
        };
        commit("src/a.txt", "one\n", "add a");
        commit("doc/b.txt", "one\n", "add b");
        commit("src/c.txt", "one\n", "add c");
        std::fs::write(repo.join("src/a.txt"), "two\n").unwrap();
        let (view, cx) = &mut open(&repo, cx);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        // From a folder in a commit's files.
        keys(cx, "home");
        assert_eq!(selected_message(view, cx), "add c");
        press_on("folder-src", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Show folder history", "Copy path"]);
        keys(cx, "enter");
        assert_eq!(shown(view, cx), ["add c", "add a"]);
        // Selecting a commit opens a file of the folder that it changed.
        keys(cx, "down");
        assert_eq!((selected_message(view, cx), shown_file(view, cx)), ("add a".into(), "src/a.txt".into()));
        press_on("all-commits", MouseButton::Left, cx);
        // From a folder in Changes, back from HEAD.
        keys(cx, &cmd("2"));
        press_on("Unstaged-0", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Show folder history", "Copy path", "Discard changes…"]);
        keys(cx, "enter");
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
        assert_eq!(shown(view, cx), ["add c", "add a"]);
    }

    #[gpui::test]
    fn blame_names_the_commit_of_each_line_and_goes_to_it(cx: &mut TestAppContext) {
        let (_tmp, repo) = renamed();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, "home down");
        press_on("file-1", MouseButton::Left, cx);
        assert_eq!(shown_file(view, cx), "new.txt");
        press_on("show-blame", MouseButton::Left, cx);
        assert_eq!(blamed(view, cx), ["first: one", "edit: TWO", "first: three", "first: four", "first: five"]);
        // With the keys: the switch gave the blame the keyboard, and Down goes to line 1.
        let blame_at = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.blame_at);
        keys(cx, "down");
        assert_eq!(blame_at(cx), Some(0));
        // Tab goes to the history, then to the files, then back to the blame.
        keys(cx, "tab");
        assert_eq!(blame_at(cx), None);
        keys(cx, "tab tab");
        assert_eq!(blame_at(cx), Some(0));
        // Down to line 2, and Enter shows its commit.
        keys(cx, "down down up");
        assert_eq!(blame_at(cx), Some(1));
        keys(cx, "enter");
        assert_eq!(selected_message(view, cx), "edit");
        wait_for_blame(cx);
        // The commit column of line 1: the file has its old name there, and the blame stays on.
        press_on("blame-0", MouseButton::Left, cx);
        assert_eq!((selected_message(view, cx), shown_file(view, cx)), ("first".into(), "old.txt".into()));
        assert!(blamed(view, cx).is_empty());
        wait_for_blame(cx);
        assert_eq!(blamed(view, cx)[1], "first: two");
        press_on("show-diff", MouseButton::Left, cx);
        assert!(!view.read_with(cx, |view, _| view.blame));
        assert!(view.read_with(cx, |view, _| view.selected.as_ref().unwrap().diff.is_some()));
    }

    #[gpui::test]
    fn a_deleted_file_has_a_history_but_no_blame(cx: &mut TestAppContext) {
        let (_tmp, repo) = renamed();
        git(&repo, &["rm", "-q", "new.txt"]);
        git(&repo, &["commit", "-q", "-m", "gone"]);
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, "home");
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        press_on("file-0", MouseButton::Right, cx);
        assert_eq!(menu.read_with(cx, |menu, _| menu.shown()), ["Show file history", "Copy path", "Copy diff as patch"]);
        keys(cx, "enter");
        assert_eq!(rows(view, cx), 4);
        view.update(cx, |view, cx| view.show_blame(true, cx));
        wait_for_blame(cx);
        assert!(view.read_with(cx, |view, _| view.selected.as_ref().unwrap().blame.is_none()));
        keys(cx, "down");
        wait_for_blame(cx);
        assert_eq!(blamed(view, cx).len(), 5);
    }

    #[gpui::test]
    fn the_folded_badges_open_the_branch_window(cx: &mut TestAppContext) {
        let (_tmp, repo) = renamed();
        for name in ["b1", "b2", "b3", "b4", "b5"] {
            git(&repo, &["branch", name]);
        }
        let (view, cx) = &mut open(&repo, cx);
        press_on("folded", MouseButton::Left, cx);
        let picker = view.read_with(cx, |view, _| view.branch_picker.clone());
        assert!(picker.read_with(cx, |p, _| p.is_open()));
        assert!(picked(&picker, cx).starts_with("[b"));
    }

    /// A bare repository and two clones of it, `a` and `b`, on `main` with one
    /// commit that adds file.txt.
    fn cloned() -> (TempDir, PathBuf, PathBuf) {
        let tmp = temp_dir();
        git(&tmp.0, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        let clone = |name: &str| {
            git(&tmp.0, &["clone", "-q", "remote.git", name]);
            let dir = tmp.0.join(name);
            for (key, value) in [("user.name", "DoGit Test"), ("user.email", "test@example.invalid"), ("commit.gpgsign", "false"), ("pull.rebase", "false"), ("core.autocrlf", "false")] {
                git(&dir, &["config", key, value]);
            }
            dir
        };
        let a = clone("a");
        git(&a, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        commit_file(&a, "file.txt", "one\n");
        git(&a, &["push", "-q", "-u", "origin", "main"]);
        let b = clone("b");
        (tmp, a, b)
    }

    /// Commit `file` with `text`, with both as the message.
    fn commit_file(repo: &Path, file: &str, text: &str) {
        std::fs::write(repo.join(file), text).unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-q", "-m", &format!("{file}: {}", text.trim())]);
    }

    fn open_remote(repo: &Path, cx: &mut TestAppContext) -> (Entity<DoGit>, Entity<Remote>, VisualTestContext) {
        let (view, cx) = open(repo, cx);
        let remote = view.read_with(&cx, |view, _| view.remote.clone().unwrap());
        (view, remote, cx)
    }

    /// How the last fetch, pull or push ended: its name and "done", "cancelled" or git's error.
    fn ended(remote: &Entity<Remote>, cx: &mut VisualTestContext) -> String {
        remote.read_with(cx, |remote, _| match remote.last() {
            Some((name, Ended::Done(_))) => format!("{name} done"),
            Some((name, Ended::Cancelled)) => format!("{name} cancelled"),
            Some((name, Ended::Failed(error))) => format!("{name}: {error}"),
            None => String::new(),
        })
    }

    /// Commits ahead and behind, as the toolbar knows them.
    fn apart(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> (u32, u32) {
        view.read_with(cx, |view, cx| view.changes.as_ref().unwrap().read(cx).status().map_or((9, 9), |s| (s.ahead, s.behind)))
    }

    #[gpui::test]
    fn fetches_pulls_and_pushes_with_the_keyboard(cx: &mut TestAppContext) {
        let (tmp, a, b) = cloned();
        let (view, remote, cx) = &mut open_remote(&a, cx);
        commit_file(&b, "file.txt", "two\n");
        git(&b, &["push", "-q"]);
        assert_eq!((rows(view, cx), apart(view, cx)), (1, (0, 0)));

        // The fetched commit is in the history, the files are not changed.
        keys(cx, &cmd("shift-f"));
        assert_eq!(ended(remote, cx), "Fetch done");
        assert_eq!((rows(view, cx), apart(view, cx)), (2, (0, 1)));
        assert_eq!(std::fs::read_to_string(a.join("file.txt")).unwrap(), "one\n");

        keys(cx, &cmd("shift-l"));
        assert_eq!(ended(remote, cx), "Pull done");
        assert_eq!(apart(view, cx), (0, 0));
        assert_eq!(std::fs::read_to_string(a.join("file.txt")).unwrap(), "two\n");

        commit_file(&a, "mine.txt", "mine\n");
        keys(cx, "f5");
        assert_eq!(apart(view, cx), (1, 0));
        keys(cx, &cmd("shift-p"));
        assert_eq!(ended(remote, cx), "Push done");
        assert_eq!(apart(view, cx), (0, 0));
        assert_eq!(git(&tmp.0.join("remote.git"), &["log", "-1", "--format=%s", "main"]).trim(), "mine.txt: mine");
    }

    #[gpui::test]
    fn auto_fetch_runs_every_few_minutes_quietly(cx: &mut TestAppContext) {
        let (_tmp, a, b) = cloned();
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        std::fs::write(&file, "[general]\nauto_fetch = \"all\"\nauto_fetch_minutes = 2\n").unwrap();
        let (view, cx) = &mut open_with(Some(&a), Box::new(RepoList::default), Config::load_file(file), cx);
        let remote = view.read_with(cx, |view, _| view.remote.clone().unwrap());
        let wait = |seconds: u64, cx: &mut VisualTestContext| {
            cx.executor().advance_clock(Duration::from_secs(seconds));
            cx.run_until_parked();
        };
        commit_file(&b, "file.txt", "two\n");
        git(&b, &["push", "-q"]);
        // Not before its two minutes.
        wait(90, cx);
        assert_eq!((rows(view, cx), apart(view, cx)), (1, (0, 0)));
        // Then the commit is in the history, without a word in the toolbar.
        wait(31, cx);
        assert_eq!((rows(view, cx), apart(view, cx)), (2, (0, 1)));
        assert_eq!(ended(&remote, cx), "");
        // A fetch asked for starts the minutes again.
        keys(cx, &cmd("shift-f"));
        wait(90, cx);
        let fetches = || crate::gitlog::commands().iter().filter(|command| command.line.contains("fetch --progress --no-prune --all") && command.repo == "a").count();
        let before = fetches();
        wait(31, cx);
        assert_eq!(fetches(), before + 1);
        // A failure is shown once, not again every two minutes.
        git(&a, &["remote", "set-url", "origin", "nowhere.git"]);
        wait(121, cx);
        assert!(ended(&remote, cx).starts_with("Auto-fetch: "), "{}", ended(&remote, cx));
        remote.update(cx, |remote, cx| remote.dismiss(cx));
        wait(121, cx);
        assert_eq!(ended(&remote, cx), "");
    }

    #[gpui::test]
    fn auto_fetch_is_set_in_the_settings_menu(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (_view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        keys(cx, &cmd(","));
        // How often shows once it is on.
        assert!(cx.debug_bounds("auto-fetch-off").is_some() && cx.debug_bounds("auto-fetch-every-10").is_none());
        press_on("auto-fetch-all", MouseButton::Left, cx);
        press_on("auto-fetch-every-5", MouseButton::Left, cx);
        // Every choice fits in the menu.
        let menu = cx.debug_bounds("settings-menu").unwrap();
        assert!(cx.debug_bounds("auto-fetch-every-60").unwrap().right() < menu.right());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("auto_fetch = \"all\"") && text.contains("auto_fetch_minutes = 5"), "{text}");
        assert_eq!(cx.update(|_, cx| look::auto_fetch(cx)), (crate::fetching::AutoFetch::All, 5));
    }

    #[gpui::test]
    fn publishes_a_branch_without_an_upstream(cx: &mut TestAppContext) {
        let (tmp, a, _) = cloned();
        git(&a, &["checkout", "-q", "-b", "topic"]);
        let (_view, remote, cx) = &mut open_remote(&a, cx);
        let offered = |cx: &mut VisualTestContext| remote.update(cx, |remote, cx| remote.offered(cx));
        assert_eq!(offered(cx), [None, Some("Publish")]);
        press_on("pull", MouseButton::Left, cx);
        assert_eq!(ended(remote, cx), "");

        press_on("push", MouseButton::Left, cx);
        assert_eq!(ended(remote, cx), "Publish done");
        assert_eq!(offered(cx), [Some("Pull"), Some("Push")]);
        assert_eq!(git(&a, &["rev-parse", "--abbrev-ref", "topic@{upstream}"]).trim(), "origin/topic");
        git(&tmp.0.join("remote.git"), &["rev-parse", "--verify", "topic"]);

        git(&a, &["checkout", "-q", "--detach"]);
        keys(cx, "f5");
        assert_eq!(offered(cx), [None, None]);
    }

    #[gpui::test]
    fn pushes_to_a_chosen_remote_and_branch(cx: &mut TestAppContext) {
        let (tmp, a, _) = cloned();
        git(&tmp.0, &["init", "-q", "--bare", "-b", "main", "fork.git"]);
        git(&a, &["remote", "add", "fork", tmp.0.join("fork.git").to_str().unwrap()]);
        let there = |name: &str| git(&tmp.0.join(name), &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).trim().replace('\n', " ");
        let upstream = || git(&a, &["rev-parse", "--abbrev-ref", "main@{upstream}"]).trim().to_string();
        let (view, remote, cx) = &mut open_remote(&a, cx);
        let chosen = |cx: &mut VisualTestContext| remote.update(cx, |remote, cx| remote.chosen(cx));
        let choice = |remote: &str, there: &str, follow: bool| Some((remote.to_string(), there.to_string(), follow));

        // It starts at the upstream. Esc pushes nothing, and the keyboard is the history's again.
        press_on("push-to", MouseButton::Left, cx);
        assert_eq!(chosen(cx), choice("origin", "main", false));
        keys(cx, "escape");
        assert_eq!((chosen(cx), ended(remote, cx)), (None, String::new()));
        keys(cx, "home");
        assert_eq!(selected(view, cx), Some(0));

        // By keyboard: the other remote, another name.
        keys(cx, &cmd("alt-p"));
        keys(cx, "down down");
        cx.simulate_input("a b");
        keys(cx, "enter");
        assert_eq!(chosen(cx), choice("fork", "a b", false));
        keys(cx, &cmd("a"));
        cx.simulate_input("team/main");
        keys(cx, "enter");
        assert_eq!((chosen(cx), ended(remote, cx)), (None, "Push done".into()));
        assert_eq!((there("fork.git"), there("remote.git"), upstream()), ("team/main".into(), "main".into(), "origin/main".into()));

        // And follow it. That sets the upstream, which waits for another command.
        keys(cx, &cmd("alt-p"));
        keys(cx, "down tab");
        assert_eq!(chosen(cx), choice("fork", "main", true));
        press_on("follow", MouseButton::Left, cx);
        press_on("follow", MouseButton::Left, cx);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        assert!(changes.update(cx, |changes, cx| changes.hold(cx)));
        keys(cx, "enter");
        assert!(chosen(cx).is_some());
        changes.update(cx, |changes, cx| changes.release(cx));
        cx.run_until_parked();
        press_on("confirm-push", MouseButton::Left, cx);
        assert_eq!((ended(remote, cx), upstream()), ("Push done".into(), "fork/main".into()));
        assert_eq!(there("fork.git"), "main team/main");
        keys(cx, &cmd("alt-p"));
        assert_eq!(chosen(cx), choice("fork", "main", false));
        press_on("push-remote-origin", MouseButton::Left, cx);
        assert_eq!(chosen(cx), choice("origin", "main", false));
        // Another window takes its place, and it takes that of another.
        cx.update(|window, cx| view.update(cx, |view, cx| view.open_branches(None, window, cx)));
        cx.run_until_parked();
        assert_eq!(chosen(cx), None);
        cx.update(|window, cx| view.update(cx, |view, cx| view.choose_push(&PushTo, window, cx)));
        cx.run_until_parked();
        assert!(chosen(cx).is_some() && !view.read_with(cx, |view, cx| view.branch_picker.read(cx).is_open()));
        keys(cx, "escape");

        // Without a branch there is nothing to push.
        git(&a, &["checkout", "-q", "--detach"]);
        keys(cx, "f5");
        keys(cx, &cmd("alt-p"));
        assert_eq!(chosen(cx), None);
    }

    #[gpui::test]
    fn a_rejected_push_says_why_until_it_is_dismissed(cx: &mut TestAppContext) {
        let (_tmp, a, b) = cloned();
        commit_file(&b, "file.txt", "theirs\n");
        git(&b, &["push", "-q"]);
        commit_file(&a, "other.txt", "mine\n");
        let (_view, remote, cx) = &mut open_remote(&a, cx);
        assert!(cx.debug_bounds("dismiss").is_none());
        press_on("push", MouseButton::Left, cx);
        let error = ended(remote, cx);
        assert!(error.contains("rejected") && !error.contains("git push failed"), "{error}");
        press_on("dismiss", MouseButton::Left, cx);
        assert_eq!(ended(remote, cx), "");
        assert!(cx.debug_bounds("dismiss").is_none());
    }

    #[gpui::test]
    fn an_amended_commit_is_pushed_by_force_after_a_question(cx: &mut TestAppContext) {
        let (tmp, a, b) = cloned();
        let on_remote = || git(&tmp.0.join("remote.git"), &["log", "--format=%s", "main"]).trim().replace('\n', ", ");
        let (view, remote, cx) = &mut open_remote(&a, cx);
        let asked = |cx: &mut VisualTestContext| remote.read_with(cx, |remote, _| remote.asks_to_force()).unwrap_or_default();
        assert!(cx.debug_bounds("force-push").is_none());
        git(&a, &["commit", "-q", "--amend", "-m", "better"]);
        keys(cx, "f5");
        assert_eq!(apart(view, cx), (1, 1));
        assert!(cx.debug_bounds("force-push").is_none());
        let refused = |cx: &mut VisualTestContext| {
            press_on("push", MouseButton::Left, cx);
            assert!(ended(remote, cx).contains("non-fast-forward"));
            press_on("force-push", MouseButton::Left, cx);
        };

        // Escape pushes nothing, and the keyboard is back in the history.
        refused(cx);
        assert!(asked(cx).starts_with("This drops 1 commit from main on origin"), "{}", asked(cx));
        keys(cx, "escape");
        assert_eq!((asked(cx), on_remote()), (String::new(), "file.txt: one".into()));
        keys(cx, &cmd("2"));
        assert!(view.read_with(cx, |view, _| view.mode == Mode::Changes));

        // Someone pushes while it is asked: theirs stays.
        press_on("force-push", MouseButton::Left, cx);
        commit_file(&b, "file.txt", "theirs\n");
        git(&b, &["push", "-q"]);
        keys(cx, "enter");
        let error = ended(remote, cx);
        assert!(error.starts_with("Force push: ") && error.contains("Nothing was overwritten"), "{error}");
        assert_eq!(on_remote(), "file.txt: theirs, file.txt: one");
        // Their commit is not known here: that takes a fetch, not force.
        press_on("push", MouseButton::Left, cx);
        assert!(ended(remote, cx).contains("fetch first"));
        assert!(cx.debug_bounds("force-push").is_none());

        // With it the question counts theirs too. A fetch, from the tray, takes the question away.
        keys(cx, &cmd("shift-f"));
        refused(cx);
        assert!(!asked(cx).is_empty());
        remote.update(cx, Remote::fetch);
        cx.run_until_parked();
        assert_eq!((asked(cx), ended(remote, cx)), (String::new(), "Fetch done".into()));
        refused(cx);
        assert!(asked(cx).starts_with("This drops 2 commits"), "{}", asked(cx));
        press_on("confirm-force", MouseButton::Left, cx);
        assert_eq!((ended(remote, cx), on_remote()), ("Force push done".into(), "better".into()));
        assert_eq!(apart(view, cx), (0, 0));
        assert!(cx.debug_bounds("force-push").is_none());
    }

    #[gpui::test]
    fn force_is_offered_for_the_branch_that_was_refused(cx: &mut TestAppContext) {
        let (_tmp, a, _) = cloned();
        commit_file(&a, "file.txt", "two\n");
        git(&a, &["push", "-q"]);
        git(&a, &["branch", "-q", "--track", "other", "origin/main"]);
        for branch in ["other", "main"] {
            git(&a, &["checkout", "-q", branch]);
            git(&a, &["reset", "-q", "--hard", "HEAD~1"]);
        }
        let (view, remote, cx) = &mut open_remote(&a, cx);
        assert_eq!(apart(view, cx), (0, 1));
        assert!(cx.debug_bounds("force-push").is_none());
        press_on("push", MouseButton::Left, cx);
        assert!(ended(remote, cx).contains("non-fast-forward"));
        assert!(cx.debug_bounds("force-push").is_some());
        // Not for another branch, nor once that is dismissed.
        git(&a, &["checkout", "-q", "other"]);
        keys(cx, "f5");
        assert_eq!(apart(view, cx), (0, 1));
        assert!(cx.debug_bounds("force-push").is_none());
        git(&a, &["checkout", "-q", "main"]);
        keys(cx, "f5");
        assert!(cx.debug_bounds("force-push").is_some());
        press_on("dismiss", MouseButton::Left, cx);
        assert!(cx.debug_bounds("force-push").is_none());
        press_on("push", MouseButton::Left, cx);
        press_on("force-push", MouseButton::Left, cx);
        keys(cx, "enter");
        assert_eq!((ended(remote, cx), apart(view, cx)), ("Force push done".into(), (0, 0)));
    }

    #[gpui::test]
    fn a_pull_that_conflicts_shows_in_changes(cx: &mut TestAppContext) {
        let (_tmp, a, b) = cloned();
        commit_file(&b, "file.txt", "theirs\n");
        git(&b, &["push", "-q"]);
        commit_file(&a, "file.txt", "mine\n");
        let (view, remote, cx) = &mut open_remote(&a, cx);
        keys(cx, &cmd("shift-l"));
        let error = ended(remote, cx);
        assert!(error.starts_with("Pull: ") && error.contains("CONFLICT"), "{error}");
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        assert!(changes.read_with(cx, |changes, _| changes.needs_attention() && !changes.is_busy()));
        assert_eq!(lists(&changes, cx)[0], "file.txt");
        // The fetched commit is there too.
        assert_eq!(rows(view, cx), 3);
    }

    #[gpui::test]
    fn a_pull_holds_other_git_commands_until_cancelled(cx: &mut TestAppContext) {
        let (_tmp, a, b) = cloned();
        commit_file(&b, "file.txt", "theirs\n");
        git(&b, &["push", "-q"]);
        let (view, remote, cx) = &mut open_remote(&a, cx);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        // Nothing runs in the background of a test until it is parked.
        cx.update(|window, cx| {
            remote.update(cx, Remote::pull);
            assert!(remote.read(cx).is_running() && changes.read(cx).is_busy());
            view.update(cx, |view, cx| view.open(&Open, window, cx));
            assert!(!view.read(cx).repo_picker.read(cx).is_open());
            window.draw(cx).clear(cx);
        });
        let at = cx.debug_bounds("cancel-remote").expect("Cancel is shown").center();
        cx.update(|window, cx| {
            let press = |button, click_count| gpui::MouseDownEvent { button, position: at, click_count, ..Default::default() };
            window.dispatch_event(gpui::PlatformInput::MouseDown(press(MouseButton::Left, 1)), cx);
            let up = gpui::MouseUpEvent { button: MouseButton::Left, position: at, click_count: 1, ..Default::default() };
            window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
        });
        cx.run_until_parked();
        assert_eq!(ended(remote, cx), "Pull cancelled");
        assert!(!changes.read_with(cx, |changes, _| changes.is_busy()));
        keys(cx, &cmd("o"));
        assert!(view.read_with(cx, |view, cx| view.repo_picker.read(cx).is_open()));
    }

    #[gpui::test]
    fn a_fetch_leaves_the_files_free(cx: &mut TestAppContext) {
        let (_tmp, a, _) = cloned();
        let (view, remote, cx) = &mut open_remote(&a, cx);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        cx.update(|_, cx| {
            remote.update(cx, Remote::fetch);
            assert!(remote.read(cx).is_running() && !changes.read(cx).is_busy());
        });
        cx.run_until_parked();
        assert_eq!(ended(remote, cx), "Fetch done");
    }

    /// Right-click the commit with this message, and go down to this choice of its menu.
    fn choose(view: &Entity<DoGit>, message: &str, choice: &str, cx: &mut VisualTestContext) {
        let row = view.read_with(cx, |view, _| {
            let State::Ready(loaded) = &view.state else { panic!("no history") };
            let commit = loaded.repo.commits.iter().position(|commit| commit.summary == message).expect("the commit");
            loaded.row_of(commit).expect("the commit is shown")
        });
        press_on(format!("row-{row}").leak(), MouseButton::Right, cx);
        assert_eq!(selected_message(view, cx), message);
        for _ in 0..20 {
            if menu_at(view, cx) == Some(choice) {
                return;
            }
            keys(cx, "down");
        }
        panic!("no {choice} in the menu");
    }

    /// The choice the arrow keys are on in the menu of a commit, or the title of its dialog.
    fn menu_at(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Option<&'static str> {
        view.read_with(cx, |view, cx| view.commit_menu.read(cx).shown())
    }

    fn commit_status(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Option<String> {
        view.read_with(cx, |view, cx| view.commit_menu.read(cx).status())
    }

    fn clipboard(cx: &mut VisualTestContext) -> String {
        cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default()
    }

    #[gpui::test]
    fn bisects_from_the_history(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        // Eight commits; c5 breaks it.
        for n in 1..=8 {
            std::fs::write(repo.join("n.txt"), format!("{n}\n")).unwrap();
            git(&repo, &["add", "n.txt"]);
            git(&repo, &["commit", "-q", "-m", &format!("c{n}")]);
        }
        let (view, cx) = &mut open(&repo, cx);
        assert!(cx.debug_bounds("bisect-bar").is_none());
        let state = |view: &Entity<DoGit>, cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| match &view.state {
                State::Ready(loaded) => loaded.bisect.clone(),
                _ => None,
            })
        };
        choose(view, "c8", "Copy hash", cx);
        press_on("commit-Bisect: mark bad", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(state(view, cx), Some(bisecting::Progress::NeedsGood));
        assert!(cx.debug_bounds("bisect-bar").is_some());
        // The mark shows on the commit.
        let badges = view.read_with(cx, |view, _| match &view.state {
            State::Ready(loaded) => loaded.repo.head_id.and_then(|id| loaded.badges.get(&id)).map(|row| row.badges.iter().map(|b| b.full.clone()).collect::<Vec<_>>()),
            _ => None,
        });
        assert_eq!(badges.unwrap()[..2], ["main", "bisect: bad"], "after the current branch");
        choose(view, "c1", "Copy hash", cx);
        press_on("commit-Bisect: mark good", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(state(view, cx), Some(bisecting::Progress::Testing { left: 6, steps: 3 }));
        // Good or Bad in the bar, for what git checked out, until it is found.
        for _ in 0..4 {
            if matches!(state(view, cx), Some(bisecting::Progress::Found(_))) {
                break;
            }
            let n: u32 = std::fs::read_to_string(repo.join("n.txt")).unwrap().trim().parse().unwrap();
            press_on(if n >= 5 { "bisect-bad" } else { "bisect-good" }, MouseButton::Left, cx);
            cx.run_until_parked();
        }
        let found = state(view, cx);
        let first_bad = ObjectId::from_hex(git(&repo, &["rev-parse", "refs/bisect/bad"]).trim().as_bytes()).unwrap();
        assert_eq!(found, Some(bisecting::Progress::Found(first_bad)));
        assert_eq!(git(&repo, &["log", "-1", "--format=%s", "refs/bisect/bad"]).trim(), "c5");
        press_on("bisect-show", MouseButton::Left, cx);
        assert_eq!(selected_message(view, cx), "c5");
        press_on("bisect-stop", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(cx.debug_bounds("bisect-bar").is_none());
        assert_eq!(git(&repo, &["branch", "--show-current"]).trim(), "main");
    }

    #[gpui::test]
    fn the_menu_of_a_commit_copies_and_closes(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "fourth", "-m", "With details."]);
        let (view, cx) = &mut open(&repo, cx);
        choose(view, "second", "Copy hash", cx);
        keys(cx, "enter");
        assert_eq!(menu_at(view, cx), None);
        assert_eq!(clipboard(cx), git(&repo, &["rev-parse", "v1"]).trim());
        choose(view, "fourth", "Copy message", cx);
        press_on("commit-Copy message", MouseButton::Left, cx);
        assert_eq!(clipboard(cx), "fourth\n\nWith details.");

        // Nothing to check out at HEAD: neither the mouse nor the keys can.
        choose(view, "fourth", "Copy message", cx);
        press_on("commit-Check out…", MouseButton::Left, cx);
        assert_eq!(menu_at(view, cx), Some("Copy message"));
        keys(cx, "down down");
        assert_eq!(menu_at(view, cx), Some("Choose for comparing"));
        // The window's shortcuts wait, and the list has the keyboard again after Esc.
        keys(cx, &cmd("2"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
        keys(cx, "escape down");
        assert_eq!(menu_at(view, cx), None);
        assert_ne!(selected_message(view, cx), "fourth");
    }

    #[gpui::test]
    fn commits_are_copied_and_saved_as_patches_and_applied_again(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        for (message, text) in [("first", "1\n"), ("second", "1\n2\n"), ("third", "1\n2\n3\n")] {
            std::fs::write(repo.join("a.txt"), text).unwrap();
            git(&repo, &["add", "a.txt"]);
            git(&repo, &["commit", "-q", "-m", message]);
        }
        let out = crate::worktree::tests_support::temp_dir();
        let out = out.0.clone();
        let (view, cx) = &mut open(&repo, cx);
        let short = git(&repo, &["rev-parse", "--short=8", "HEAD~1"]).trim().to_string();

        choose(view, "second", "Copy as patch", cx);
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(clipboard(cx).contains("Subject: [PATCH] second"));
        assert_eq!(commit_status(view, cx), Some(format!("✓ Copied the patch of {short}")));

        // One file, named as the dialog says; cancelling it does nothing.
        choose(view, "second", "Save as patch…", cx);
        keys(cx, "enter");
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert_eq!(commit_status(view, cx), Some(format!("✓ Copied the patch of {short}")));
        let one = out.join("one.patch");
        choose(view, "second", "Save as patch…", cx);
        keys(cx, "enter");
        cx.simulate_new_path_selection(|_| Some(one.clone()));
        cx.run_until_parked();
        assert_eq!(patches::commits_in(&std::fs::read(&one).unwrap()), 1);
        // From it up to the current commit, into a folder; not offered at the current one.
        choose(view, "second", "Save as patches up to the current commit…", cx);
        keys(cx, "enter");
        cx.simulate_path_prompt_response(|_| Some(vec![out.join("all")]));
        cx.run_until_parked();
        assert_eq!(commit_status(view, cx), Some(format!("✓ Saved 2 patches in {}", out.join("all").display())));
        assert_eq!(std::fs::read_dir(out.join("all")).unwrap().count(), 2);
        choose(view, "third", "Save as patch…", cx);
        keys(cx, "down");
        assert_ne!(menu_at(view, cx), Some("Save as patches up to the current commit…"));
        keys(cx, "escape");

        // Applied again: it becomes the commit it was.
        git(&repo, &["reset", "-q", "--hard", "HEAD~2"]);
        changed(view, HISTORY, cx);
        keys(cx, &cmd("shift-i"));
        cx.simulate_path_prompt_response(|_| Some(vec![one.clone()]));
        cx.run_until_parked();
        changed(view, HISTORY, cx);
        assert_eq!(git(&repo, &["log", "-1", "--format=%s"]).trim(), "second");
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        assert_eq!(changes.read_with(cx, |c, _| c.info().map(String::from)).as_deref(), Some("Applied one.patch: 1 commit"));
    }

    #[gpui::test]
    fn creates_branches_and_tags_at_a_commit(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, cx) = &mut open(&repo, cx);
        let at = |name: &str| git(&repo, &["log", "-1", "--format=%s", name]).trim().to_string();

        choose(view, "second", "New branch here…", cx);
        keys(cx, "enter");
        assert_eq!(menu_at(view, cx), Some("New branch"));
        // No name, then a bad one: Enter waits.
        keys(cx, "enter");
        cx.simulate_input("a..b");
        keys(cx, "enter");
        assert_eq!(menu_at(view, cx), Some("New branch"));
        keys(cx, &cmd("a"));
        cx.simulate_input("fix/one");
        keys(cx, "down enter"); // only create it
        assert_eq!(menu_at(view, cx), None);
        assert_eq!(commit_status(view, cx).as_deref(), Some("✓ Created branch fix/one"));
        assert_eq!((at("fix/one").as_str(), head(&repo).as_str()), ("second", "main"));
        assert_eq!(selected_message(view, cx), "second");

        choose(view, "first", "New branch here…", cx);
        keys(cx, "enter");
        cx.simulate_input("fix/two");
        keys(cx, "enter");
        assert_eq!(head(&repo), "fix/two");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\n");

        choose(view, "third", "New tag here…", cx);
        keys(cx, "enter");
        cx.simulate_input("v2");
        keys(cx, "enter");
        assert_eq!(at("v2"), "third");
        // Git says no: the reason is shown until it is dismissed.
        choose(view, "third", "New tag here…", cx);
        keys(cx, "enter");
        cx.simulate_input("v2");
        keys(cx, "enter");
        let error = view.read_with(cx, |view, cx| view.commit_menu.read(cx).error().map(|(name, error)| format!("{name}: {error}")));
        assert!(error.as_ref().is_some_and(|error| error.starts_with("New tag: ") && error.contains("already exists")), "{error:?}");
        press_on("dismiss", MouseButton::Left, cx);
        assert!(view.read_with(cx, |view, cx| view.commit_menu.read(cx).error().is_none()));

        // With a message, an annotated tag; Tab goes to the message and back.
        choose(view, "second", "New tag here…", cx);
        keys(cx, "enter");
        cx.simulate_input("v1");
        keys(cx, "tab");
        cx.simulate_input("First release");
        keys(cx, "shift-tab");
        cx.simulate_input(".0");
        keys(cx, "enter");
        assert_eq!(at("v1.0"), "second");
        assert_eq!(git(&repo, &["cat-file", "-t", "v1.0"]).trim(), "tag");
        assert_eq!(git(&repo, &["tag", "-l", "--format=%(contents:subject)", "v1.0"]).trim(), "First release");
        assert_eq!(git(&repo, &["cat-file", "-t", "v2"]).trim(), "commit", "without one, lightweight");
        // The message is not kept for the next tag.
        choose(view, "third", "New tag here…", cx);
        keys(cx, "enter");
        cx.simulate_input("v3");
        keys(cx, "enter");
        assert_eq!(git(&repo, &["cat-file", "-t", "v3"]).trim(), "commit");
    }

    #[gpui::test]
    fn checkout_and_reset_ask_first(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, cx) = &mut open(&repo, cx);
        let message = || git(&repo, &["log", "-1", "--format=%s"]).trim().to_string();
        std::fs::write(repo.join("a.txt"), "not committed\n").unwrap();

        choose(view, "second", "Reset to here, hard…", cx);
        keys(cx, "enter");
        assert_eq!(menu_at(view, cx), Some("Reset (hard)"));
        keys(cx, "escape");
        assert_eq!((menu_at(view, cx), message().as_str()), (None, "third"));
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "not committed\n");

        choose(view, "second", "Reset to here, hard…", cx);
        keys(cx, "enter enter");
        assert_eq!((message().as_str(), head(&repo).as_str()), ("second", "main"));
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "two\n");
        assert_eq!(selected_message(view, cx), "second");

        choose(view, "first", "Check out…", cx);
        keys(cx, "enter enter");
        assert_eq!((message().as_str(), head(&repo).as_str()), ("first", "HEAD"));
        assert_eq!(selected_message(view, cx), "first");
    }

    #[gpui::test]
    fn the_last_commit_is_undone_unless_it_is_pushed(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        git(&repo, &["update-ref", "refs/remotes/origin/main", "main~1"]);
        let last = || git(&repo, &["log", "-1", "--format=%s"]).trim().to_string();
        let (view, cx) = &mut open(&repo, cx);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let message = |cx: &mut VisualTestContext| changes.read_with(cx, |changes, cx| changes.message().read(cx).text().to_string());

        choose(view, "third", "Undo commit", cx);
        keys(cx, "enter");
        assert_eq!((last().as_str(), head(&repo).as_str()), ("second", "main"));
        assert_eq!(selected_message(view, cx), "second");
        assert_eq!(git(&repo, &["status", "--porcelain"]).trim(), "M  a.txt");
        assert_eq!(message(cx), "third", "to commit it again");

        // This one is on the remote: a click on it does nothing.
        choose(view, "second", "Copy hash", cx);
        press_on("commit-Undo commit", MouseButton::Left, cx);
        assert_eq!(last(), "second");
    }

    #[gpui::test]
    fn cherry_picks_and_reverts(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        git(&repo, &["checkout", "-q", "topic/a"]);
        commit_file(&repo, "new.txt", "new\n");
        git(&repo, &["checkout", "-q", "main"]);
        let (view, cx) = &mut open(&repo, cx);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());

        // The new commit is selected.
        choose(view, "new.txt: new", "Cherry-pick", cx);
        keys(cx, "enter");
        assert!(repo.join("new.txt").exists());
        let is_head = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.head_commit() == view.selected.as_ref().map(|s| s.commit));
        assert!(is_head(cx));
        let new = selected_message(view, cx);
        assert_eq!(new, "new.txt: new");
        choose(view, "third", "Revert", cx);
        keys(cx, "enter");
        assert!(is_head(cx));
        assert_eq!(selected_message(view, cx), "Revert \"third\"");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "two\n");

        // While git runs, only copying and comparing are offered.
        assert!(changes.update(cx, |changes, cx| changes.hold(cx)));
        choose(view, "on topic", "Choose for comparing", cx);
        keys(cx, "down");
        assert_eq!(menu_at(view, cx), Some("Choose for comparing"));
        keys(cx, "escape");
        changes.update(cx, |changes, cx| changes.release(cx));
        cx.run_until_parked();

        // It stops on a conflict: git says why, and Changes has the rest.
        choose(view, "on topic", "Cherry-pick", cx);
        keys(cx, "enter");
        assert!(view.read_with(cx, |view, cx| view.commit_menu.read(cx).error().is_some()));
        assert_eq!(lists(&changes, cx)[0], "a.txt");
        assert!(!changes.read_with(cx, |changes, _| changes.is_busy()));
    }

    #[gpui::test]
    fn the_menu_of_a_stash_acts_on_it(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["oldest", "middle", "newest"]);
        let (view, stashes, cx) = &mut open_stashes(&repo, cx);
        let menu = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.menu());
        let titles = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.titles().join(" "));
        press_on("stash-1", MouseButton::Right, cx);
        assert_eq!(stashes.read_with(cx, |s, _| s.selected_title().map(String::from)).as_deref(), Some("middle"));
        assert_eq!(menu(cx), Some("Apply"));
        keys(cx, "escape");
        assert_eq!(menu(cx), None);

        press_on("stash-1", MouseButton::Right, cx);
        keys(cx, "down down down enter");
        assert!(stashes.read_with(cx, |s, _| s.dialog_open()));
        keys(cx, "enter");
        assert_eq!(titles(cx), "newest oldest");

        press_on("stash-1", MouseButton::Right, cx);
        press_on("stash-Pop", MouseButton::Left, cx);
        assert_eq!(titles(cx), "newest");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\noldest\n");

        // Dropped in a terminal: the menu about it goes, and the keys still work.
        press_on("stash-0", MouseButton::Right, cx);
        git(&repo, &["stash", "drop", "-q"]);
        stashes.update(cx, |stashes, cx| stashes.refresh(cx));
        cx.run_until_parked();
        assert_eq!(menu(cx), None);
        keys(cx, &cmd("1"));
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::History);
    }

    #[gpui::test]
    fn a_key_opens_the_menus_of_the_history(cx: &mut TestAppContext) {
        let (_tmp, repo) = with_folders();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, "home shift-f10");
        assert_eq!(menu_at(view, cx), Some("Copy hash"));
        keys(cx, "escape down");
        assert_eq!((menu_at(view, cx), selected(view, cx)), (None, Some(1)), "the history has the keyboard again");
        // The Menu key does the same; in the files it is the file's menu.
        keys(cx, "home menu");
        assert_eq!(menu_at(view, cx), Some("Copy hash"));
        keys(cx, "escape tab shift-f10");
        assert_eq!(menu_at(view, cx), None);
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        assert!(menu.read_with(cx, |menu, _| menu.shown()).contains(&"Show file history".to_string()));
        keys(cx, "escape");
        assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
        assert!(view.read_with(cx, |view, _| view.in_files));
        // The menu of a row that is scrolled away stays at the list.
        view.read_with(cx, |view, cx| {
            let bounds = view.history.0.borrow().base_handle.bounds();
            assert_eq!(parts::under_row(&view.history, 10_000, ROW, cx).y, bounds.bottom());
        });
    }

    #[gpui::test]
    fn a_key_shows_the_blame_and_the_diff_again(cx: &mut TestAppContext) {
        let (_tmp, repo) = with_folders();
        let (view, cx) = &mut open(&repo, cx);
        let blame = if cfg!(target_os = "macos") { "cmd-alt-l" } else { "ctrl-alt-l" };
        keys(cx, "home");
        keys(cx, blame);
        assert!(view.read_with(cx, |view, _| view.blame));
        keys(cx, blame);
        assert!(!view.read_with(cx, |view, _| view.blame));
    }

    #[gpui::test]
    fn keys_reach_the_commit_message_and_the_menu_of_a_change(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&[]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        let (view, cx) = &mut open(&repo, cx);
        // From the history too.
        keys(cx, "ctrl-m");
        assert_eq!(view.read_with(cx, |view, _| view.mode), Mode::Changes);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        cx.simulate_input("words");
        let text = |cx: &mut VisualTestContext| changes.read_with(cx, |c, cx| c.message().read(cx).text().to_string());
        assert_eq!(text(cx), "words");
        // While it is typed the menu key is not for the files.
        let menu = view.read_with(cx, |view, _| view.file_menu.clone());
        keys(cx, "shift-f10");
        assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
        // Escape goes to the files, and what was typed goes on where it was.
        keys(cx, "escape home shift-f10");
        assert!(menu.read_with(cx, |menu, _| menu.shown()).contains(&"Discard changes…".to_string()));
        keys(cx, "escape ctrl-m");
        cx.simulate_input(" more");
        assert_eq!(text(cx), "words more");
        keys(cx, "escape space");
        assert_eq!(changes.read_with(cx, |c, _| c.paths(Side::Staged).join(" ")), "a.txt");
    }

    #[gpui::test]
    fn the_keys_work_a_stash(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["oldest", "middle"]);
        std::fs::write(repo.join("a.txt"), "one\nnewest\n").unwrap();
        std::fs::write(repo.join("b.txt"), "new\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["stash", "push", "-q", "-m", "newest"]);
        let (_view, stashes, cx) = &mut open_stashes(&repo, cx);
        let menu = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.menu());
        let titles = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.titles().join(" "));
        let at = |cx: &mut VisualTestContext| {
            stashes.read_with(cx, |s, _| (s.selected_title().unwrap_or_default().to_string(), s.files().open().map(|f| f.path.clone()).unwrap_or_default()))
        };
        // Tab goes to the files and back to the stashes.
        assert_eq!(at(cx), ("newest".into(), "a.txt".into()));
        keys(cx, "tab down");
        assert_eq!(at(cx), ("newest".into(), "b.txt".into()));
        keys(cx, "tab down");
        assert_eq!(at(cx).0, "middle");
        // Enter and the menu key open the menu.
        for key in ["enter", "shift-f10"] {
            keys(cx, key);
            assert_eq!(menu(cx), Some("Apply"), "{key}");
            keys(cx, "escape");
            assert_eq!(menu(cx), None);
        }
        // Delete asks; Escape keeps it.
        keys(cx, "delete");
        assert!(stashes.read_with(cx, |s, _| s.dialog_open()));
        keys(cx, "escape");
        assert_eq!(titles(cx), "newest middle oldest");
        keys(cx, "delete enter");
        assert_eq!(titles(cx), "newest oldest");
        // Apply from the menu.
        keys(cx, "end enter enter");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\noldest\n");
    }

    #[gpui::test]
    fn a_key_opens_the_menu_of_a_branch(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (_view, picker, cx) = &mut open_picker(&repo, cx);
        keys(cx, "shift-f10");
        assert_eq!(over(picker, cx).as_deref(), Some("Show in history"));
        // Again while it is open: nothing.
        keys(cx, "down");
        let on = over(picker, cx);
        keys(cx, "shift-f10");
        assert_eq!(over(picker, cx), on);
        keys(cx, "escape");
        assert_eq!(over(picker, cx), None);
    }

    #[gpui::test]
    fn makes_a_branch_from_a_stash(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["wip"]);
        let first = git(&repo, &["rev-parse", "HEAD"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        git(&repo, &["commit", "-q", "-am", "second"]);
        let (_view, stashes, cx) = &mut open_stashes(&repo, cx);
        let is_open = |cx: &mut VisualTestContext| stashes.read_with(cx, |s, _| s.dialog_open());
        press_on("stash-branch", MouseButton::Left, cx);
        assert!(is_open(cx));
        // A name git would not take waits; Esc closes the dialog.
        cx.simulate_input("bad name");
        keys(cx, "enter");
        assert!(is_open(cx), "not with a space");
        keys(cx, "escape");
        assert!(!is_open(cx));
        press_on("stash-0", MouseButton::Right, cx);
        press_on("stash-New branch…", MouseButton::Left, cx);
        assert!(is_open(cx));
        cx.simulate_input("from-wip");
        keys(cx, "enter");
        cx.run_until_parked();
        assert!(!is_open(cx));
        assert_eq!(git(&repo, &["branch", "--show-current"]).trim(), "from-wip");
        assert_eq!(git(&repo, &["rev-parse", "HEAD"]), first);
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\nwip\n");
        assert_eq!(stashes.read_with(cx, |s, _| (s.titles().len(), s.result().cloned())), (0, Some(Ok("Created and checked out from-wip, with the stash's changes".into()))));
    }

    #[gpui::test]
    fn applies_a_stash_with_what_was_staged(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["unstaged only"]);
        std::fs::write(repo.join("a.txt"), "one\nstaged\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        std::fs::write(repo.join("b.txt"), "new\n").unwrap();
        git(&repo, &["add", "b.txt"]);
        std::fs::write(repo.join("b.txt"), "new\nnot staged\n").unwrap();
        git(&repo, &["stash", "push", "-q", "-m", "both"]);
        let (_view, _stashes, cx) = &mut open_stashes(&repo, cx);
        cx.run_until_parked();
        let staged = || git(&repo, &["diff", "--cached", "--name-only"]).trim().replace('\n', " ");
        assert!(cx.debug_bounds("stash-index").is_some(), "it has a staged part");
        press_on("apply", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(staged(), "a.txt b.txt");
        assert_eq!(git(&repo, &["diff", "--name-only"]).trim(), "b.txt");
        git(&repo, &["reset", "-q", "--hard"]);
        git(&repo, &["clean", "-qf"]);
        // Off, everything comes back unstaged, as git does.
        press_on("stash-index", MouseButton::Left, cx);
        press_on("apply", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(staged(), "b.txt", "a new file is staged either way");
        git(&repo, &["reset", "-q", "--hard"]);
        git(&repo, &["clean", "-qf"]);
        press_on("stash-1", MouseButton::Left, cx);
        cx.run_until_parked();
        assert!(cx.debug_bounds("stash-index").is_none(), "nothing staged in it");
    }

    const HISTORY: watch::Changes = watch::Changes { history: true, status: true, stash: false };

    /// As the watcher says it, once the folder is quiet.
    fn changed(view: &Entity<DoGit>, changes: watch::Changes, cx: &mut VisualTestContext) {
        view.update(cx, |view, cx| view.changed_elsewhere(changes, cx));
        cx.run_until_parked();
    }

    /// `branched`, with topic/a merged into main and topic/b one commit ahead.
    fn merged() -> (TempDir, PathBuf) {
        let (tmp, repo) = branched();
        git(&repo, &["merge", "-q", "-s", "ours", "-m", "merge", "topic/a"]);
        git(&repo, &["checkout", "-q", "topic/b"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "aside"]);
        git(&repo, &["checkout", "-q", "main"]);
        (tmp, repo)
    }

    /// The commits shown, from the top.
    fn shown(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Vec<String> {
        view.read_with(cx, |view, _| {
            let State::Ready(loaded) = &view.state else { panic!("no history") };
            (0..loaded.rows()).map(|row| loaded.repo.commits[loaded.commit_at(row).unwrap()].summary.to_string()).collect()
        })
    }

    const LINE: [&str; 4] = ["merge", "third", "second", "first"];

    fn click_row(message: &str, view: &Entity<DoGit>, cx: &mut VisualTestContext) {
        let row = shown(view, cx).iter().position(|summary| summary == message).expect("the commit is shown");
        press_on(format!("row-{row}").leak(), MouseButton::Left, cx);
        assert_eq!(selected_message(view, cx), message);
    }

    #[gpui::test]
    fn shows_the_current_branch_only(cx: &mut TestAppContext) {
        let (_tmp, repo) = merged();
        let (view, cx) = &mut open(&repo, cx);
        assert_eq!(rows(view, cx), 6);
        click_row("second", view, cx);
        press_on("head-only", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), LINE);
        assert_eq!(selected_message(view, cx), "second");
        view.read_with(cx, |view, _| {
            let State::Ready(loaded) = &view.state else { panic!() };
            assert_eq!(loaded.graph().max_width(), 1);
        });
        // The arrow keys go along the line.
        keys(cx, "up up");
        assert_eq!(selected_message(view, cx), "merge");

        // Back, and from a commit that is not on it: HEAD is selected.
        press_on("head-only", MouseButton::Left, cx);
        assert_eq!(rows(view, cx), 6);
        assert_eq!(selected_message(view, cx), "merge");
        click_row("aside", view, cx);
        press_on("head-only", MouseButton::Left, cx);
        assert_eq!(selected_message(view, cx), "merge");

        // By keyboard, also while typing in the search.
        let on = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.head_only);
        keys(cx, &cmd("shift-b"));
        assert_eq!((rows(view, cx), on(cx)), (6, false));
        keys(cx, &cmd("f"));
        keys(cx, &cmd("shift-b"));
        assert_eq!((rows(view, cx), on(cx)), (4, true));

        // It is of the history only: the button goes, and the key does nothing.
        keys(cx, &cmd("2"));
        assert!(cx.debug_bounds("head-only").is_none());
        keys(cx, &cmd("shift-b"));
        assert!(on(cx));
    }

    #[gpui::test]
    fn the_current_branch_is_searched_alone(cx: &mut TestAppContext) {
        let (_tmp, repo) = merged();
        let (view, cx) = &mut open(&repo, cx);
        press_on("head-only", MouseButton::Left, cx);
        keys(cx, &cmd("f"));
        cx.simulate_input("ir");
        cx.run_until_parked();
        assert_eq!(shown(view, cx), ["third", "first"]);
        // Of the other branch.
        view.read_with(cx, |view, _| view.search_field.clone()).update(cx, |field, cx| field.clear(cx));
        cx.simulate_input("aside");
        cx.run_until_parked();
        assert!(shown(view, cx).is_empty());
        // Switching searches again.
        press_on("head-only", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), ["aside"]);
        press_on("head-only", MouseButton::Left, cx);
        assert!(shown(view, cx).is_empty());
        press_on("close-search", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), LINE);
        assert_eq!(selected_message(view, cx), "merge", "the line does not have the commit that was found");

        // With the search open and empty.
        press_on("head-only", MouseButton::Left, cx);
        click_row("aside", view, cx);
        keys(cx, &cmd("f"));
        view.read_with(cx, |view, _| view.search_field.clone()).update(cx, |field, cx| field.clear(cx));
        cx.run_until_parked();
        press_on("head-only", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), LINE);
        assert_eq!(selected_message(view, cx), "merge");
    }

    #[gpui::test]
    fn the_current_branch_follows_head(cx: &mut TestAppContext) {
        let (_tmp, repo) = merged();
        let (view, cx) = &mut open(&repo, cx);
        press_on("head-only", MouseButton::Left, cx);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "fourth"]);
        changed(view, HISTORY, cx);
        assert_eq!(shown(view, cx), ["fourth", "merge", "third", "second", "first"]);
        git(&repo, &["checkout", "-q", "topic/a"]);
        changed(view, HISTORY, cx);
        assert_eq!(shown(view, cx), ["on topic", "first"]);

        // Switched while the history is read.
        for on in [false, true] {
            view.update(cx, |view, cx| {
                view.reload_history(cx);
                view.set_head_only(on, cx);
            });
            cx.run_until_parked();
            assert_eq!(rows(view, cx), if on { 2 } else { 7 });
        }
    }

    #[gpui::test]
    fn a_commit_of_another_branch_brings_the_whole_history_back(cx: &mut TestAppContext) {
        let (_tmp, repo) = merged();
        let (view, cx) = &mut open(&repo, cx);
        press_on("head-only", MouseButton::Left, cx);
        let show = |message: &str, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| {
                let State::Ready(loaded) = &view.state else { panic!() };
                let id = loaded.repo.commits.iter().find(|commit| commit.summary == message).unwrap().id;
                view.show_commit(id, None, window, cx);
            });
            cx.run_until_parked();
            assert_eq!(selected_message(view, cx), message);
        };
        show("second", cx);
        assert_eq!(shown(view, cx), LINE);
        show("aside", cx);
        assert_eq!(rows(view, cx), 6);
        assert!(view.read_with(cx, |view, _| !view.head_only));
    }

    #[gpui::test]
    fn a_files_history_is_not_limited_to_the_current_branch(cx: &mut TestAppContext) {
        let (_tmp, repo) = merged();
        let (view, cx) = &mut open(&repo, cx);
        press_on("head-only", MouseButton::Left, cx);
        let from = git_id(&repo, "topic/a");
        view.update_in(cx, |view, window, cx| view.show_history_of("a.txt".into(), false, Some(from), window, cx));
        cx.run_until_parked();
        assert_eq!(shown(view, cx), ["on topic", "first"]);
        assert!(cx.debug_bounds("head-only").is_none());
        keys(cx, &cmd("shift-b"));
        assert_eq!(shown(view, cx), ["on topic", "first"]);
        // It opened on a commit that the line does not have.
        press_on("all-commits", MouseButton::Left, cx);
        assert_eq!(shown(view, cx), LINE);
        assert_eq!(selected_message(view, cx), "merge");
    }

    #[gpui::test]
    fn a_files_history_goes_back_through_its_renames(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let commit = |message: &str| {
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", message]);
        };
        std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        commit("add a");
        git(&repo, &["mv", "a.txt", "b.txt"]);
        commit("to b");
        std::fs::write(repo.join("other.txt"), "x\n").unwrap();
        commit("unrelated");
        git(&repo, &["mv", "b.txt", "c.txt"]);
        commit("to c");
        let (view, cx) = &mut open(&repo, cx);
        view.update_in(cx, |view, window, cx| view.show_history_of("c.txt".into(), false, None, window, cx));
        cx.run_until_parked();
        assert_eq!(shown(view, cx), ["to c", "to b", "add a"]);
        // Nothing is still being read.
        assert_eq!(view.read_with(cx, |view, _| view.following.as_ref().map(|f| (f.more, f.error.clone()))), Some((false, None)));
        assert_eq!(selected_message(view, cx), "to c");
    }

    fn git_id(repo: &Path, name: &str) -> ObjectId {
        gix::open(repo).unwrap().rev_parse_single(name).unwrap().detach()
    }

    /// Rest the mouse on an element; whether the tooltip that says `text` came.
    fn says(element: &'static str, text: &str, cx: &mut VisualTestContext) -> bool {
        // Away from the element first, so that it is entered.
        cx.simulate_mouse_move(point(px(600.0), px(790.0)), None, Modifiers::none());
        cx.run_until_parked();
        let at = cx.debug_bounds(element).unwrap_or_else(|| panic!("no {element}")).center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.debug_bounds(format!("tip: {text}").leak()).is_some()
    }

    #[gpui::test]
    fn the_icons_of_the_toolbar_say_what_they_are(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        std::fs::write(repo.join("f1.rs"), "changed\n").unwrap();
        let config = with_keys(&[("reload", &["F7"]), ("stashes", &[]), ("changes", &["F8"]), ("search", &["F9"])]);
        let (_view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), config, cx);
        assert!(says("reload", "Reload (F7)", cx));
        assert!(says("search", "Search the history (F9)", cx));
        assert!(says("changes-mode", "Changes: 1 changed file (F8)", cx));
        assert!(says("stashes-mode", "Stashes: none", cx));
        assert!(says("pull", "Pull: the current branch has no upstream to pull from", cx), "a disabled button has one too");
        let path = git::load(&repo).unwrap().path;
        assert!(says("repository", &format!("{}\n{}", path.display(), cx.update(|_, cx| keys::tip("Switch repository", Action::OpenRepo, cx))), cx));
    }

    #[gpui::test]
    fn the_toolbar_fits_the_smallest_window_with_long_names(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        git(&repo, &["checkout", "-q", "-b", "feature/a-branch-with-a-name-that-goes-on-and-on-for-a-while"]);
        for zoom in [1.0, 1.5] {
            let mut config = Config::default();
            config.zoom = zoom;
            let (_view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), config, cx);
            let width = px(title_bar::min_window_width());
            cx.simulate_resize(size(width, px(400.0)));
            cx.run_until_parked();
            let mut right = px(0.0);
            for id in ["repository", "branch", "fetch", "fetch-ways", "pull", "push", "push-to", "head-only", "history-mode", "changes-mode", "stashes-mode", "search", "undo-history", "reload", "settings"] {
                let bounds = cx.debug_bounds(id).unwrap();
                assert!(bounds.left() >= right && bounds.size.width > px(16.0), "zoom {zoom}, {id}: {bounds:?} after {right:?}");
                right = bounds.right();
            }
            assert!(right <= width, "zoom {zoom}: {right:?}");
        }
    }

    #[gpui::test]
    fn only_text_that_is_cut_off_has_itself_as_tooltip(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let long = "a summary that goes on ".repeat(20).trim().to_string();
        for message in [&long, "short"] {
            git(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        }
        let (_view, cx) = &mut open(&repo, cx);
        assert!(!says("row-0", "short", cx));
        assert!(says("row-1", &long, cx));
    }

    /// `[keys]` of a config file.
    fn with_keys(keys: &[(&str, &[&str])]) -> Config {
        let keys = keys.iter().map(|(action, keys)| (action.to_string(), keys.iter().map(|key| key.to_string()).collect())).collect();
        let mut config = Config::default();
        config.keys = keys;
        config
    }

    #[gpui::test]
    fn keys_of_the_config_replace_the_usual_ones(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let config = with_keys(&[("search", &["F3", "Cmd+Plus"]), ("changes", &["j"]), ("history", &["Cmd+Shift+="])]);
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), config, cx);
        let searching = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.search_open);
        let mode = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.mode);
        keys(cx, &cmd("f"));
        assert!(!searching(cx), "the usual keys are still there");
        keys(cx, "f3");
        assert!(searching(cx));
        // A plain key is text while typing, and a function key is not.
        keys(cx, "j");
        assert_eq!(mode(cx), Mode::History);
        assert_eq!(view.read_with(cx, |view, cx| view.search_field.read(cx).text().to_owned()), "j");
        keys(cx, "escape");
        // Nothing to conflict with, though the two make the same character.
        keys(cx, "j");
        assert_eq!(mode(cx), Mode::Changes);
        // As macOS says it, and as others do.
        for key in [cmd("+"), cmd("shift-=")] {
            keys(cx, &key);
            assert!(searching(cx) || mode(cx) == Mode::History, "{key} does nothing");
            keys(cx, "escape j");
        }
    }

    #[gpui::test]
    fn staging_and_unstaging_can_have_keys_of_their_own(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        commit_file(&repo, "a.txt", "one\n");
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), with_keys(&[("stage", &["s"]), ("unstage", &["u"])]), cx);
        keys(cx, &cmd("2"));
        let staged = || git(&repo, &["diff", "--cached", "--name-only"]);
        keys(cx, "u");
        keys(cx, "space");
        assert_eq!(staged(), "", "a key of the other list, or the usual one, staged the file");
        keys(cx, "s");
        assert_eq!(staged().trim(), "a.txt");
        // The cursor goes with the file, as before, or is put on it.
        keys(cx, "home s");
        assert_eq!(staged().trim(), "a.txt");
        keys(cx, "u");
        assert_eq!(staged(), "");
        // In the message both are letters.
        let message = view.read_with(cx, |view, cx| view.changes.as_ref().unwrap().read(cx).message().clone());
        cx.update(|window, cx| message.update(cx, |message, cx| message.take_focus(window, cx)));
        keys(cx, "s u");
        assert_eq!(message.read_with(cx, |message, _| message.text().to_owned()), "su");
        assert_eq!(staged(), "");
    }

    #[gpui::test]
    fn the_shortcuts_window_opens_closes_and_names_the_problems(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let config = with_keys(&[("fetch", &["Cmd+Nope"]), ("bogus", &["F9"])]);
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), config, cx);
        let settings = view.read_with(cx, |view, _| view.settings.clone());
        let problems = settings.read_with(cx, |settings, _| settings.problems());
        assert!(problems.len() == 2 && problems.iter().any(|p| p.contains("bogus")), "{problems:?}");
        let open = |cx: &mut VisualTestContext| view.read_with(cx, |view, cx| view.shortcuts.read(cx).is_open());
        keys(cx, "f1");
        assert!(open(cx));
        // It keeps the keys of the window behind it to itself, and scrolls.
        keys(cx, &format!("{} home pagedown up end", cmd("2")));
        assert!(open(cx) && view.read_with(cx, |view, _| view.mode == Mode::History));
        assert_eq!(selected(view, cx), Some(0));
        keys(cx, "f1");
        assert!(!open(cx));
        keys(cx, "f1 escape");
        assert!(!open(cx));
        // The keyboard is back.
        keys(cx, "down");
        assert_eq!(selected(view, cx), Some(1));
        // From the settings menu, where it comes after the seven choices (auto-fetch off).
        keys(cx, &format!("{} down down down down down down down enter", cmd(",")));
        assert!(open(cx) && !settings.read_with(cx, |settings, _| settings.is_open()));
        keys(cx, "enter down");
        assert!(!open(cx));
        assert_eq!(selected(view, cx), Some(2));
    }

    #[gpui::test]
    fn the_keys_in_the_shortcuts_window_stay_in_their_rows(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (_view, cx) = &mut open(&repo, cx);
        keys(cx, "f1");
        cx.run_until_parked();
        let what = Action::ALL.iter().map(|action| action.description()).chain(crate::shortcut_list::fixed().into_iter().map(|(what, _)| what));
        for what in what {
            let mut bounds = |part: &str| cx.debug_bounds(format!("{part}: {what}").leak()).unwrap_or_else(|| panic!("no {part}: {what}"));
            let (row, text, keys) = (bounds("shortcut"), bounds("shortcut-what"), bounds("shortcut-keys"));
            assert!(keys.right() <= row.right() + px(0.5) && text.right() < keys.left(), "{what}: {text:?} {keys:?} in {row:?}");
        }
    }

    #[gpui::test]
    fn code_colours_can_be_turned_off(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (_view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let on = |cx: &mut VisualTestContext| cx.update(|_, cx| look::highlight(cx));
        assert!(on(cx));
        keys(cx, &cmd(","));
        press_on("highlight-Off", MouseButton::Left, cx);
        assert!(!on(cx));
        assert!(std::fs::read_to_string(&file).unwrap().contains("\nhighlight = false\n"));
        // With the keys, on its row after the four of the look.
        keys(cx, "down down down down right");
        assert!(on(cx));
    }

    #[gpui::test]
    fn whitespace_is_ignored_and_shown(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.rs"), "fn a() {\n    one();\n}\nb\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        std::fs::write(repo.join("a.rs"), "fn a() {\n\tone();\n}\nc\n").unwrap();
        git(&repo, &["commit", "-q", "-am", "second"]);
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let shown = |cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| match &view.selected.as_ref().unwrap().diff {
                Some(Ok(diff)) => diff.lines.iter().filter(|l| l.kind != crate::diff::LineKind::Context).map(|l| l.text.clone()).collect::<Vec<_>>(),
                _ => vec![],
            })
        };
        cx.run_until_parked();
        assert_eq!(shown(cx), ["@@ -1,4 +1,4 @@", "    one();", "\tone();", "b", "c"]);
        // The switch over the diff, and its key, which the config keeps.
        press_on("ignore-space", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(shown(cx), ["@@ -1,4 +1,4 @@", "b", "c"]);
        assert!(std::fs::read_to_string(&file).unwrap().contains("\nignore_whitespace = true\n"));
        keys(cx, &cmd("alt-w"));
        cx.run_until_parked();
        assert_eq!(shown(cx).len(), 5);
        // Shown whitespace: a setting of how lines are drawn.
        let on = |cx: &mut VisualTestContext| cx.update(|_, cx| look::show_whitespace(cx));
        assert!(!on(cx));
        keys(cx, &cmd(","));
        press_on("whitespace-On", MouseButton::Left, cx);
        assert!(on(cx) && std::fs::read_to_string(&file).unwrap().contains("\nshow_whitespace = true\n"));
    }

    #[gpui::test]
    fn the_whole_file_is_shown(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        let text: String = (1..=20).map(|n| format!("{n}\n")).collect();
        std::fs::write(repo.join("a.txt"), &text).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        std::fs::write(repo.join("a.txt"), text.replace("10\n", "ten\n")).unwrap();
        git(&repo, &["commit", "-q", "-am", "second"]);
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let lines = |cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| match &view.selected.as_ref().unwrap().diff {
                Some(Ok(diff)) => diff.lines.len(),
                _ => 0,
            })
        };
        cx.run_until_parked();
        assert_eq!(lines(cx), 1 + 3 + 2 + 3);
        // The switch beside -w, and its key, which the config keeps.
        press_on("whole-file", MouseButton::Left, cx);
        cx.run_until_parked();
        assert_eq!(lines(cx), 1 + 20 + 1);
        assert!(std::fs::read_to_string(&file).unwrap().contains("\nwhole_file = true\n"));
        keys(cx, &cmd("alt-u"));
        cx.run_until_parked();
        assert_eq!(lines(cx), 9);
    }

    #[gpui::test]
    fn diffs_are_shown_side_by_side(cx: &mut TestAppContext) {
        let (_tmp, repo) = two_hunks();
        let (_view, changes, cx) = &mut open_changes(&repo, cx);
        let picked = |cx: &mut VisualTestContext| changes.read_with(cx, |c, _| c.picked());
        assert!(cx.debug_bounds("side-by-side").is_none());
        // Header, -a -b +A +B, three lines; header, three lines, -y -z +Y +Z.
        press_on("side-by-side-switch", MouseButton::Left, cx);
        assert!(cx.debug_bounds("side-by-side").is_some());
        let bounds = |row: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(row).unwrap();
        // -a beside +A, -b beside +B, on one row each.
        for (left, right) in [("line-1", "line-3"), ("line-2", "line-4")] {
            let (left, right) = (bounds(left, cx), bounds(right, cx));
            assert_eq!(left.origin.y, right.origin.y);
            assert!(right.origin.x > left.origin.x + left.size.width / 2.0);
        }
        assert!(bounds("line-2", cx).origin.y > bounds("line-1", cx).origin.y);
        // Lines are picked on either side.
        press_on("line-3", MouseButton::Left, cx);
        assert_eq!(picked(cx), "+A");
        keys(cx, "down");
        assert_eq!(picked(cx), "+B");
        // And its key back to one column.
        keys(cx, &cmd("alt-b"));
        assert!(cx.debug_bounds("side-by-side").is_none());
        assert!(bounds("line-3", cx).origin.y > bounds("line-1", cx).origin.y);
    }

    /// "start", a long line of words changed at both its ends, "end", and
    /// `more` short lines after them, all new.
    fn long_lines(more: usize) -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        let long = |ends: &str| format!("{ends} {}{ends}\n", "word ".repeat(100));
        commit_file(&repo, "a.txt", &format!("start\n{}end\n", long("old")));
        let more: String = (0..more).map(|i| format!("more {i}\n")).collect();
        std::fs::write(repo.join("a.txt"), format!("start\n{}end\n{more}", long("new"))).unwrap();
        (tmp, repo)
    }

    fn drag_from_to(from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut VisualTestContext) {
        cx.simulate_mouse_move(from, None, Modifiers::none());
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(from + (to - from) * 0.5, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn the_line_between_the_sides_is_dragged(cx: &mut TestAppContext) {
        let (_tmp, repo) = long_lines(0);
        let (view, changes, cx) = &mut open_changes(&repo, cx);
        keys(cx, &cmd("alt-b"));
        // Header, "start", old beside new, "end".
        let sides = |cx: &mut VisualTestContext| [cx.debug_bounds("line-2").unwrap(), cx.debug_bounds("line-3").unwrap()];
        let whole = cx.debug_bounds("side-by-side").unwrap();
        let [old, new] = sides(cx);
        assert!((old.size.width - new.size.width).abs() <= px(1.0), "not halves, though the lines are longer: {old:?} {new:?}");
        assert!((new.right() - whole.right()).abs() <= px(1.0), "the new side ends outside the view");
        // Sideways the code of both goes, and the line numbers stay.
        let code = |cx: &mut VisualTestContext| [cx.debug_bounds("code-2").unwrap().left(), cx.debug_bounds("code-3").unwrap().left()];
        let before = code(cx);
        cx.simulate_event(ScrollEvent { position: old.center(), delta: ScrollDelta::Pixels(point(px(-100.0), px(0.0))), ..Default::default() });
        cx.run_until_parked();
        assert_eq!((code(cx), sides(cx)), (before.map(|x| x - px(100.0)), [old, new]));
        // The line is dragged, which selects no text and picks no lines.
        let edge = cx.debug_bounds("sides-edge").unwrap().center();
        drag_from_to(edge, point(whole.left() + whole.size.width * 0.75, edge.y), cx);
        let [old, new] = sides(cx);
        assert!((old.size.width - whole.size.width * 0.75).abs() < px(3.0), "{old:?} of {whole:?}");
        assert!((new.right() - whole.right()).abs() <= px(1.0));
        assert_eq!(changes.read_with(cx, |c, cx| (c.picked(), c.selected_text(cx))), Default::default());
        // Neither side can be closed.
        let edge = cx.debug_bounds("sides-edge").unwrap().center();
        drag_from_to(edge, point(whole.right() + px(50.0), edge.y), cx);
        assert!(sides(cx)[1].size.width > px(100.0), "{:?}", sides(cx));
        // It is the same in the history, and a double click makes halves again.
        let kept = sides(cx)[0].size.width / whole.size.width;
        git(&repo, &["commit", "-q", "-am", "long"]);
        keys(cx, &cmd("1"));
        keys(cx, "f5");
        cx.run_until_parked();
        keys(cx, "home");
        view.read_with(cx, |view, _| assert_eq!(view.mode, Mode::History));
        let (whole, edge) = (cx.debug_bounds("side-by-side").unwrap(), cx.debug_bounds("sides-edge").unwrap().center());
        assert!(((edge.x - whole.left()) / whole.size.width - kept).abs() < 0.1, "{edge:?} {whole:?} {kept}");
        click_times(edge, 2, cx);
        let edge = cx.debug_bounds("sides-edge").unwrap().center();
        assert!((edge.x - whole.center().x).abs() < px(3.0), "{edge:?} {whole:?}");
    }

    #[gpui::test]
    fn long_lines_of_a_diff_are_wrapped(cx: &mut TestAppContext) {
        let (_tmp, repo) = long_lines(200);
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        keys(cx, &cmd("2"));
        cx.run_until_parked();
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let scroll = changes.read_with(cx, |c, _| c.diff_scroll().clone());
        let list = |cx: &mut VisualTestContext| cx.update(|_, _| look::of_list(&scroll));
        // The rows of the list, by how high it is.
        let rows = |cx: &mut VisualTestContext| {
            let (list, height) = (list(cx), cx.update(|_, cx| diff_view::row_height(cx)));
            ((list.max_offset().y + list.bounds().size.height) / height).round() as usize
        };
        let top = |line: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(line).unwrap().top();
        // Header, "start", old, new, "end", and 200 more.
        assert_eq!(rows(cx), 205);
        assert!(list(cx).max_offset().x > px(0.0));
        press_on("word-wrap", MouseButton::Left, cx);
        assert!(std::fs::read_to_string(&file).unwrap().contains("\nword_wrap = true\n"));
        let wrapped = rows(cx);
        assert!(wrapped > 207, "{wrapped}");
        assert_eq!(list(cx).max_offset().x, px(0.0), "there is nothing to scroll sideways to");
        // Side by side there is less room for each: more rows, and "end" is below both.
        keys(cx, &cmd("alt-b"));
        let halves = rows(cx);
        assert!(halves > wrapped - 1, "{halves} {wrapped}");
        assert_eq!(top("code-2", cx), top("code-3", cx));
        assert!(top("code-4", cx) > top("code-2", cx) + px(60.0));
        // The more room it has, the fewer rows it takes.
        let (whole, edge) = (cx.debug_bounds("side-by-side").unwrap(), cx.debug_bounds("sides-edge").unwrap().center());
        drag_from_to(edge, point(whole.left() + whole.size.width * 0.8, edge.y), cx);
        assert!(rows(cx) > halves, "{} {halves}", rows(cx));
        // Text is selected over the rows of a line, without a break in it.
        let first = cx.debug_bounds("code-2").unwrap();
        let from = point(first.left() + px(1.0), first.center().y);
        drag_from_to(from, from + point(px(0.0), first.size.height), cx);
        let selected = changes.read_with(cx, |c, cx| c.selected_text(cx));
        assert!(selected.starts_with("old word word") && selected.ends_with("word ") && !selected.contains('\n'), "{selected:?}");
        // What is at the top stays there when lines are wrapped no more, and again.
        let first_line = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let row = (-look::of_list(&scroll).offset().y / diff_view::row_height(cx)).round() as usize;
                changes.read(cx).line_in_row(row, cx)
            })
        };
        cx.update(|window, cx| {
            let (list, height) = (look::of_list(&scroll), diff_view::row_height(cx));
            list.set_offset(point(px(0.0), -height * 60.0));
            window.refresh();
        });
        cx.run_until_parked();
        let at_top = first_line(cx);
        assert!(at_top.is_some_and(|line| line > 4), "{at_top:?}");
        for _ in 0..2 {
            keys(cx, &cmd("alt-z"));
            assert_eq!(first_line(cx), at_top);
        }
        // The keys show a line where it is now, also the last one.
        let last = "code-204";
        let (edge, middle) = (cx.debug_bounds("sides-edge").unwrap(), list(cx).bounds().center());
        click_times(point(edge.right() + px(10.0), middle.y), 1, cx);
        assert!(changes.read_with(cx, |c, _| c.picked()).starts_with("+more"));
        keys(cx, "end");
        let (line, view_now) = (cx.debug_bounds(last).unwrap(), list(cx).bounds());
        assert!(line.top() >= view_now.top() && line.bottom() <= view_now.bottom() + px(1.0), "{line:?} {view_now:?}");
    }

    #[gpui::test]
    fn finds_text_in_a_wrapped_line(cx: &mut TestAppContext) {
        let (_tmp, repo) = temp_repo();
        // Far more rows than the view has, and the word at the end of them.
        commit_file(&repo, "a.txt", &format!("{}needle\n", "word ".repeat(4000)));
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd("alt-z"));
        for sides in [false, true] {
            if sides {
                keys(cx, &cmd("alt-b"));
            }
            view.update(cx, |view, _| look::of_list(&view.diff_scroll).set_offset(Default::default()));
            keys(cx, &cmd("alt-f"));
            cx.simulate_input("needle");
            cx.run_until_parked();
            keys(cx, "enter");
            assert_eq!(finds(view, cx), (Some(1), 1));
            let list = view.read_with(cx, |view, _| look::of_list(&view.diff_scroll));
            assert!((list.max_offset().y + list.offset().y).abs() < px(20.0), "{:?} of {:?}", list.offset(), list.max_offset());
            keys(cx, "escape");
        }
    }

    #[gpui::test]
    fn the_git_commands_window_follows_what_ran(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        let log = view.read_with(cx, |view, _| view.git_log.clone());
        keys(cx, &cmd("shift-g"));
        cx.run_until_parked();
        assert!(cx.debug_bounds("git-commands-window").is_some());
        // A command run now shows while it is open (other tests' too: they run side by side).
        crate::worktree::run_git(&repo, &["tag", "made-for-the-log"], None).unwrap();
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        let lines = log.read_with(cx, |log, _| log.lines());
        assert!(lines.iter().any(|(line, _)| line == "tag made-for-the-log"), "{lines:?}");
        // Changes only leaves out the reads.
        crate::worktree::run_git(&repo, &["rev-parse", "HEAD"], None).unwrap();
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        assert!(log.read_with(cx, |log, _| log.lines()).iter().any(|(line, _)| line == "rev-parse HEAD"));
        press_on("changes-only", MouseButton::Left, cx);
        let lines = log.read_with(cx, |log, _| log.lines());
        assert!(!lines.iter().any(|(line, _)| line == "rev-parse HEAD") && lines.iter().any(|(line, _)| line == "tag made-for-the-log"));
        // A click shows git's answer.
        press_on("git-command-0", MouseButton::Left, cx);
        assert!(log.read_with(cx, |log, _| log.lines()[0].1));
        keys(cx, "escape");
        assert!(!log.read_with(cx, |log, cx| log.is_open(cx)));
    }

    #[gpui::test]
    fn the_git_commands_dock_at_the_bottom_and_float_again(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let log = view.read_with(cx, |view, _| view.git_log.clone());
        let docked = |cx: &mut VisualTestContext| (cx.debug_bounds("git-commands-panel").is_some(), cx.debug_bounds("git-commands-window").is_some());
        keys(cx, "home");
        keys(cx, &cmd("shift-g"));
        press_on("dock-commands", MouseButton::Left, cx);
        assert_eq!(docked(cx), (true, false));
        assert!(std::fs::read_to_string(&file).unwrap().contains("dock_git_commands = true"));
        // Under the history, which it leaves room for; the keys are its own until Escape.
        let panel = cx.debug_bounds("git-commands-panel").unwrap();
        assert!(cx.debug_bounds("row-0").unwrap().bottom() < panel.top());
        keys(cx, "down");
        assert_eq!(selected(view, cx), Some(0));
        keys(cx, "escape");
        keys(cx, "down");
        assert_eq!(selected(view, cx), Some(1));
        assert_eq!(docked(cx), (true, false));
        // Its top edge sizes it.
        let height = |cx: &mut VisualTestContext| log.read_with(cx, |log, _| log.height());
        let before = height(cx);
        let from = point(panel.center().x, panel.top() + px(2.0));
        let to = from - point(px(0.0), px(100.0));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(from - point(px(0.0), px(50.0)), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        // Taken 2 points under the edge.
        assert_eq!(height(cx), before + 98.0);
        // Other windows leave it; the shortcut gives it the keyboard, then hides it.
        keys(cx, &cmd(","));
        keys(cx, "escape");
        assert_eq!(docked(cx), (true, false));
        keys(cx, &cmd("shift-g"));
        assert!(cx.update(|window, cx| log.read(cx).has_focus(window, cx)));
        keys(cx, &cmd("shift-g"));
        assert_eq!(docked(cx), (false, false));
        keys(cx, &cmd("shift-g"));
        assert_eq!(docked(cx), (true, false));
        // Its buttons are icons that say what they do.
        assert!(says("float-commands", "Show as a window", cx));
        assert!(says("clear-commands", "Clear the list", cx));
        // Float makes it a window again.
        press_on("float-commands", MouseButton::Left, cx);
        assert_eq!(docked(cx), (false, true));
        assert!(std::fs::read_to_string(&file).unwrap().contains("dock_git_commands = false"));
    }

    #[gpui::test]
    fn the_docked_git_commands_show_as_dogit_starts(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        std::fs::write(&file, "[general]\ndock_git_commands = true\n").unwrap();
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file), cx);
        assert!(cx.debug_bounds("git-commands-panel").is_some());
        // The keyboard stays in the history.
        keys(cx, "home");
        assert_eq!(selected(view, cx), Some(0));
    }

    #[gpui::test]
    fn the_log_window_shows_the_entries_and_closes(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        let log = view.read_with(cx, |view, _| view.log.clone());
        let entry = |what: &str| crate::errlog::Entry { time: "2026-12-18 10:00:00 UTC".into(), what: what.into(), message: "fatal: no".into() };
        cx.update(|window, cx| log.update(cx, |log, cx| log.show(Some(vec![entry("git fetch"), entry("git push")]), window, cx)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("log-window").is_some() && cx.debug_bounds("log-1").is_some());
        // It keeps the keys of the window behind it, and Escape closes it.
        keys(cx, "down");
        assert_eq!(selected(view, cx), Some(0));
        keys(cx, "escape");
        assert!(!log.read_with(cx, |log, _| log.is_open()));
        keys(cx, "down");
        assert_eq!(selected(view, cx), Some(1));
        // With logging off, as in tests, there is nothing to read.
        view.update_in(cx, |view, window, cx| view.show_log(window, cx));
        cx.run_until_parked();
        assert!(log.read_with(cx, |log, _| log.is_open()) && cx.debug_bounds("log-0").is_none());
    }

    #[gpui::test]
    fn zoom_scales_rows_keeps_the_place_and_is_saved(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let zoom = |cx: &mut VisualTestContext| cx.update(|window, cx| (look::zoom(cx), window.rem_size()));
        assert_eq!(zoom(cx), (1.0, px(16.0)));
        scroll_history(ROW * 10.5, cx);
        let before = top(view, cx).unwrap().0;
        for _ in 0..5 {
            keys(cx, &cmd("="));
        }
        assert_eq!(zoom(cx), (1.5, px(24.0)));
        assert!(std::fs::read_to_string(&file).unwrap().contains("zoom = 1.50"));
        assert_eq!(top(view, cx).unwrap().0, before, "the list moved");
        // The rows are as high as they look: a click finds the second one.
        keys(cx, "home");
        let second = cx.debug_bounds("row-1").unwrap();
        assert_eq!(second.size.height, px(ROW * 1.5));
        cx.simulate_click(second.center(), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(selected(view, cx), Some(1));
        // It stops at the ends, works over a dialog, and goes back.
        keys(cx, "f1");
        for _ in 0..30 {
            keys(cx, &cmd("-"));
        }
        assert_eq!(zoom(cx).0, *crate::config::ZOOM_RANGE.start());
        keys(cx, &cmd("0"));
        assert_eq!(zoom(cx), (1.0, px(16.0)));
        keys(cx, "escape");

        // Sizes dragged at one zoom are the same at another.
        keys(cx, "home");
        let width = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.details_width);
        let before = width(cx);
        keys(cx, &cmd("="));
        assert_eq!(width(cx), before);
    }

    #[gpui::test]
    fn a_changed_config_file_changes_the_keys_the_zoom_and_the_code_size(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let dir = temp_dir();
        let file = dir.0.join("config.toml");
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let row = cx.update(|_, cx| look::for_code(18.0, cx));
        std::fs::write(&file, "[general]\nzoom = 2.0\ncode_size = 20\n[keys]\nsearch = \"F3\"\n").unwrap();
        cx.deactivate_window();
        cx.run_until_parked();
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| (look::zoom(cx), row, look::for_code(18.0, cx))), (2.0, 18.0, 29.0));
        let problems = view.read_with(cx, |view, cx| view.settings.read(cx).problems());
        assert!(problems.is_empty(), "{problems:?}");
        keys(cx, "f3");
        assert!(view.read_with(cx, |view, _| view.search_open));
    }

    /// The message of the commit at the top of the history, if it is scrolled, and how far into it.
    fn top(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Option<(String, i32)> {
        view.read_with(cx, |view, cx| {
            let (State::Ready(loaded), Some((id, _))) = (&view.state, view.place(cx)) else { return None };
            let down = -f32::from(view.history.0.borrow().base_handle.offset().y);
            Some((loaded.repo.commits[loaded.repo.index_of[&id]].summary.to_string(), (down % ROW) as i32))
        })
    }

    fn scroll_history(by: f32, cx: &mut VisualTestContext) {
        let (position, delta) = (point(px(300.0), px(300.0)), ScrollDelta::Pixels(point(px(0.0), px(-by))));
        cx.simulate_event(ScrollEvent { position, delta, ..Default::default() });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn waits_for_quiet_and_for_git_before_reading_again(cx: &mut TestAppContext) {
        let (_tmp, repo) = branched();
        let (view, cx) = &mut open(&repo, cx);
        let changes = view.read_with(cx, |view, _| view.changes.clone().unwrap());
        let before = rows(view, cx);
        // In place of the watcher, which works in a thread of its own.
        let pending = Rc::new(std::cell::Cell::new(None));
        let (wake, woken) = async_channel::bounded(1);
        let collected = Rc::clone(&pending);
        let poll = move |can_act: bool| match collected.get() {
            None => Poll::Idle,
            Some(_) if !can_act => Poll::Wait(watch::QUIET),
            Some(changes) => {
                collected.set(None);
                Poll::Ready(changes)
            }
        };
        let _watching = view.update(cx, |view, cx| view.follow(poll, woken, cx));
        cx.run_until_parked();
        let elsewhere = |cx: &mut VisualTestContext| {
            git(&repo, &["commit", "-q", "--allow-empty", "-m", "elsewhere"]);
            pending.set(Some(HISTORY));
            wake.try_send(()).unwrap();
            cx.run_until_parked();
        };
        let quiet = |cx: &mut VisualTestContext| {
            cx.executor().advance_clock(watch::QUIET);
            cx.run_until_parked();
        };

        elsewhere(cx);
        assert_eq!(rows(view, cx), before);
        quiet(cx);
        assert_eq!(rows(view, cx), before + 1);

        assert!(changes.update(cx, |changes, cx| changes.hold(cx)));
        elsewhere(cx);
        quiet(cx);
        quiet(cx);
        assert_eq!(rows(view, cx), before + 1);
        changes.update(cx, |changes, cx| changes.release(cx));
        quiet(cx);
        assert_eq!(rows(view, cx), before + 2);
    }

    /// There is no way to select nothing, so it does not start that way either.
    #[gpui::test]
    fn a_commit_is_always_selected(cx: &mut TestAppContext) {
        let (_tmp, dir, file) = known();
        let (view, _, cx) = &mut open_repos(Some(&dir.join("one")), &file, cx);
        assert_eq!(selected_message(view, cx), "one");
        keys(cx, "t w o enter");
        assert_eq!((opened(view, cx), selected_message(view, cx)), ("two".into(), "two".into()));

        // When the selected commit is gone, the newest takes its place, with its files.
        let repo = dir.join("two");
        commit_file(&repo, "file.txt", "kept\n");
        commit_file(&repo, "file.txt", "dropped\n");
        changed(view, HISTORY, cx);
        assert_eq!(selected_message(view, cx), "two");
        keys(cx, "home");
        assert_eq!(selected_message(view, cx), "file.txt: dropped");
        git(&repo, &["reset", "-q", "--hard", "HEAD~"]);
        git(&repo, &["reflog", "expire", "--expire=now", "--all"]);
        changed(view, HISTORY, cx);
        assert_eq!((selected_message(view, cx), shown_file(view, cx)), ("file.txt: kept".into(), "file.txt".into()));
    }

    #[gpui::test]
    fn the_history_stays_where_it_is_when_commits_arrive(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        let arrive = |message: &str| {
            git(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        };
        // At its start, the new commit shows; the selection stays on its commit.
        keys(cx, "down down");
        let commit = selected_message(view, cx);
        arrive("commit 60");
        changed(view, HISTORY, cx);
        assert_eq!((rows(view, cx), top(view, cx)), (61, None));
        assert_eq!(selected_message(view, cx), commit);

        // Further down, what is read stays in place, to the pixel.
        scroll_history(ROW * 10.0 + 7.0, cx);
        let before = top(view, cx);
        assert_eq!(before, Some(("commit 50".into(), 7)));
        arrive("commit 61");
        arrive("commit 62");
        changed(view, HISTORY, cx);
        assert_eq!((rows(view, cx), top(view, cx)), (63, before));

        // So do the matches of a search, with the new ones among them.
        keys(cx, &cmd("f"));
        cx.simulate_input("commit");
        cx.run_until_parked();
        scroll_history(ROW * 5.0, cx);
        let before = top(view, cx);
        assert!(before.is_some());
        arrive("commit 63");
        arrive("no match");
        changed(view, HISTORY, cx);
        assert_eq!((rows(view, cx), top(view, cx)), (64, before));
    }

    #[gpui::test]
    fn reads_what_changed_and_keeps_the_history_when_it_cannot(cx: &mut TestAppContext) {
        let (_tmp, repo) = stashed(&["old"]);
        let (view, cx) = &mut open(&repo, cx);
        let (changes, stashes) = view.read_with(cx, |view, _| (view.changes.clone().unwrap(), view.stashes.clone().unwrap()));
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();
        git(&repo, &["add", "new.txt"]);
        changed(view, watch::Changes { status: true, ..Default::default() }, cx);
        assert_eq!(lists(&changes, cx)[2], "new.txt");
        git(&repo, &["stash", "push", "-q", "-m", "elsewhere"]);
        changed(view, watch::Changes { status: true, stash: true, ..Default::default() }, cx);
        assert_eq!(stashes.read_with(cx, |s, _| s.titles().join(" ")), "elsewhere old");
        assert_eq!(lists(&changes, cx)[2], "");

        // The branch in the toolbar follows a checkout.
        git(&repo, &["checkout", "-q", "-b", "topic"]);
        changed(view, HISTORY, cx);
        let branch = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| if let State::Ready(loaded) = &view.state { loaded.repo.head_branch.clone() } else { None });
        assert_eq!(branch(cx).as_deref(), Some("topic"));

        // A repository that cannot be read: an error only for who asks.
        std::fs::rename(repo.join(".git/HEAD"), repo.join(".git/HEAD.away")).unwrap();
        changed(view, HISTORY, cx);
        assert_eq!((branch(cx).as_deref(), rows(view, cx)), (Some("topic"), 1));
        keys(cx, "f5");
        assert!(view.read_with(cx, |view, _| matches!(view.state, State::Failed(_))));
    }

    /// What is selected in: light or dark, and which colours.
    fn colours(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> (u32, u32) {
        view.update_in(cx, |_, window, cx| (Theme::of(window, cx).panel, Theme::of(window, cx).selection))
    }

    #[gpui::test]
    fn settings_change_the_colours_and_the_file(cx: &mut TestAppContext) {
        let (tmp, repo) = temp_repo();
        commit_file(&repo, "a.txt", "a\n");
        let file = tmp.0.join("config.toml");
        std::fs::write(&file, "# mine\n[general]\ntheme = \"system\"\nzoom = 1.25\n").unwrap();
        let read = || std::fs::read_to_string(&file).unwrap();
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let settings = view.read_with(cx, |view, _| view.settings.clone());
        let light = crate::theme::LIGHT.panel;
        assert_eq!(colours(view, cx).0, light);

        // By keys: dark, with the dim colours; the menu stays open.
        keys(cx, &cmd(","));
        assert!(settings.read_with(cx, |settings, _| settings.is_open()));
        keys(cx, "right right");
        assert_eq!(colours(view, cx).0, crate::theme::DARK.panel);
        keys(cx, "down down right right");
        assert_eq!(colours(view, cx).0, crate::theme::DIM.panel);
        assert!(read().contains("theme = \"dark\"\n") && read().contains("dark_theme = \"dim\""), "{}", read());
        // The rest of the file stays.
        assert!(read().starts_with("# mine\n") && read().contains("zoom = 1.25"), "{}", read());

        // By mouse: a light preset brings the light theme along.
        press_on("colours-paper", MouseButton::Left, cx);
        assert_eq!(colours(view, cx), (crate::theme::PAPER.panel, crate::theme::PAPER.selection));
        // The fourth accent offered, after the theme's own.
        press_on("accent-4", MouseButton::Left, cx);
        assert_eq!(ACCENTS[3].0, "Red");
        assert_ne!(colours(view, cx).1, crate::theme::PAPER.selection);
        assert!(read().contains("accent = \"#e01b24\""), "{}", read());
        press_on("accent-0", MouseButton::Left, cx);
        assert_eq!(colours(view, cx).1, crate::theme::PAPER.selection);

        press_on("theme-System", MouseButton::Left, cx);
        assert!(read().contains("\ntheme = \"system\""), "{}", read());
        keys(cx, "escape");
        assert!(!settings.read_with(cx, |settings, _| settings.is_open()));
        // The keyboard is back with the history.
        keys(cx, "down");
        assert_eq!(selected(view, cx), Some(0));
    }

    #[gpui::test]
    fn closing_asks_once_then_hides_or_quits(cx: &mut TestAppContext) {
        let (tmp, repo) = sixty();
        let file = tmp.0.join("config.toml");
        std::fs::write(&file, "").unwrap();
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let closing = view.read_with(cx, |view, _| view.closing.clone());
        let now = |cx: &mut VisualTestContext| closing.read_with(cx, |closing, _| (closing.is_asking(), closing.is_hidden()));
        let saved = || Config::load_file(file.clone()).close_to_tray;
        let come_back = |cx: &mut VisualTestContext| view.update_in(cx, |view, window, cx| view.come_forward(window, cx));
        // Without a tray, nothing could bring it back.
        assert!(cx.simulate_close());
        keys(cx, &cmd(","));
        assert!(cx.debug_bounds("closing-Quit").is_none());
        keys(cx, "escape");
        closing.update(cx, |closing, cx| closing.set_tray(true, cx));

        // Esc keeps the window, and the keyboard goes back to what had it: here the search field.
        keys(cx, &cmd("f"));
        assert!(!cx.simulate_close());
        cx.run_until_parked();
        assert_eq!(now(cx), (true, false));
        // Asked again while it asks, it still knows where the keyboard was.
        assert!(!cx.simulate_close());
        keys(cx, "escape");
        assert_eq!(now(cx), (false, false));
        assert_eq!(saved(), CloseToTray::Ask);
        keys(cx, "x");
        assert_eq!(view.read_with(cx, |view, cx| view.search_field.read(cx).text().to_string()), "x");

        assert!(!cx.simulate_close());
        cx.run_until_parked();
        press_on("keep-running", MouseButton::Left, cx);
        assert_eq!(now(cx), (false, true));
        assert_eq!(saved(), CloseToTray::Yes);
        come_back(cx);
        assert_eq!(now(cx), (false, false));
        // Not asked again.
        assert!(!cx.simulate_close());
        assert_eq!(now(cx), (false, true));
        come_back(cx);

        // From full screen, which it leaves first.
        cx.update(|window, _| window.toggle_fullscreen());
        assert!(!cx.simulate_close());
        assert_eq!(now(cx), (false, true));
        cx.executor().advance_clock(Duration::from_secs(1));
        assert!(!cx.update(|window, _| window.is_fullscreen()));
        come_back(cx);

        // The settings menu has it, by mouse and keys, and another app may change the file.
        keys(cx, &cmd(","));
        press_on("closing-Quit", MouseButton::Left, cx);
        assert_eq!(saved(), CloseToTray::No);
        keys(cx, "down down down down down down left left");
        assert_eq!(saved(), CloseToTray::Ask);
        keys(cx, "right right right escape");
        assert_eq!(saved(), CloseToTray::No);
        assert!(cx.simulate_close());
        std::fs::write(&file, "[general]\nclose_to_tray = true # changed elsewhere\n").unwrap();
        assert!(!cx.simulate_close());
        assert_eq!(now(cx), (false, true));
    }

    #[gpui::test]
    fn later_launches_show_the_window_and_open_their_repository(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (_other_tmp, other) = temp_repo();
        std::fs::create_dir(other.join("sub")).unwrap();
        let (view, cx) = &mut open(&repo, cx);
        let (ask, requests) = std::sync::mpsc::channel();
        let (wake, woken) = async_channel::bounded(1);
        view.update_in(cx, |view, window, cx| view.serve(None, None, Some(requests), woken, window, cx));
        let closing = view.read_with(cx, |view, _| view.closing.clone());
        let ask = |request: Request, cx: &mut VisualTestContext| {
            ask.send(request).unwrap();
            let _ = wake.try_send(());
            cx.run_until_parked();
        };
        let path = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.path().map(Path::to_path_buf));
        let hide = |cx: &mut VisualTestContext| {
            closing.update(cx, |closing, cx| closing.set_tray(true, cx));
            view.read_with(cx, |view, _| view.settings.clone()).update(cx, |settings, cx| settings.set_close_to_tray(CloseToTray::Yes, cx));
            assert!(!cx.simulate_close());
        };
        let hidden = |cx: &mut VisualTestContext| closing.read_with(cx, |closing, _| closing.is_hidden());

        hide(cx);
        assert!(hidden(cx));
        ask(Request::Show, cx);
        assert!(!hidden(cx));
        assert_eq!(path(cx).unwrap(), repo);
        // The one that is open stays as it is.
        keys(cx, "home down");
        hide(cx);
        ask(Request::Open(repo.clone()), cx);
        assert!(!hidden(cx));
        assert_eq!(selected(view, cx), Some(1));
        // From a folder inside, as in the repository window.
        ask(Request::Open(other.join("sub")), cx);
        assert_eq!(path(cx).unwrap(), other);
        // Not while a fetch runs.
        let remote = view.read_with(cx, |view, _| view.remote.clone().unwrap());
        remote.update(cx, |remote, cx| remote.pretend(Some("Fetching"), cx));
        let before = path(cx);
        ask(Request::Open(repo.clone()), cx);
        assert_eq!(path(cx), before);
        remote.update(cx, |remote, cx| remote.pretend(None, cx));
        // No repository: the window to choose one says so.
        let empty = temp_dir();
        ask(Request::Open(empty.0.clone()), cx);
        assert_eq!(path(cx), before);
        assert!(view.read_with(cx, |view, cx| view.repo_picker.read(cx).is_open()));
    }

    /// Pressing beside its buttons would move the window; pressing on one does not.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_toolbar_is_the_title_bar(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        let pressed = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.bar_pressed);
        let press = |at: Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            let on_bar = pressed(cx);
            cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
            assert!(!pressed(cx));
            on_bar
        };
        // By the window buttons, and on the number of commits.
        assert!(press(point(px(5.0), px(5.0)), cx));
        assert!(press(point(px(640.0), px(19.0)), cx));
        for id in ["repository", "branch", "fetch", "fetch-ways", "pull", "push", "push-to", "head-only", "history-mode", "changes-mode", "stashes-mode", "search", "undo-history", "reload", "settings"] {
            let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}")).center();
            assert!(!press(at, cx), "{id}");
            keys(cx, "escape");
        }
        assert!(!press(point(px(640.0), px(300.0)), cx));
        // Moving the mouse with the button down hands the window to the system.
        cx.simulate_mouse_down(point(px(640.0), px(19.0)), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(point(px(650.0), px(25.0)), MouseButton::Left, Modifiers::none());
        assert!(!pressed(cx));
        cx.simulate_mouse_up(point(px(650.0), px(25.0)), MouseButton::Left, Modifiers::none());

        // Room for the window buttons, which do not zoom; none in full screen, where there are none.
        let left = |cx: &mut VisualTestContext| cx.debug_bounds("repository").unwrap().left();
        assert_eq!(left(cx), px(title_bar::room()));
        for _ in 0..5 {
            keys(cx, &cmd("-"));
        }
        assert_eq!(left(cx), px(title_bar::room()));
        keys(cx, &cmd("0"));
        cx.update(|window, _| window.toggle_fullscreen());
        cx.run_until_parked();
        assert_eq!(left(cx), px(12.0));
    }

    /// Our own window buttons end the toolbar, as high as it, and do not zoom;
    /// none in full screen.
    #[cfg(windows)]
    #[gpui::test]
    fn the_toolbar_ends_in_the_window_buttons(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (_view, cx) = &mut open(&repo, cx);
        let ids = ["caption-minimise", "caption-maximise", "caption-close"];
        let check = |cx: &mut VisualTestContext| {
            let toolbar = cx.debug_bounds("toolbar").unwrap();
            let bounds = ids.map(|id| cx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}")));
            assert_eq!(bounds[2].right(), toolbar.right());
            for pair in bounds.windows(2) {
                assert_eq!(pair[0].right(), pair[1].left());
            }
            for button in bounds {
                assert_eq!(button.size.width, px(title_bar::CAPTION_BUTTON));
                // Above the toolbar's line.
                assert_eq!((button.top(), button.size.height), (toolbar.top(), toolbar.size.height - px(1.0)));
            }
            assert!(cx.debug_bounds("settings").unwrap().right() < bounds[0].left());
        };
        check(cx);
        keys(cx, &cmd("="));
        check(cx);
        keys(cx, &cmd("0"));
        cx.update(|window, _| window.toggle_fullscreen());
        cx.run_until_parked();
        assert!(ids.iter().all(|id| cx.debug_bounds(id).is_none()));
    }

    #[gpui::test]
    fn a_hidden_start_waits_to_be_shown(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        let closing = view.read_with(cx, |view, _| view.closing.clone());
        closing.update(cx, |closing, cx| closing.set_tray(true, cx));
        view.update(cx, |view, cx| view.started_hidden(cx));
        assert!(closing.read_with(cx, |closing, _| closing.is_hidden()));
        // Its repository is read meanwhile.
        assert_eq!(rows(view, cx), 60);
        view.update_in(cx, |view, window, cx| view.come_forward(window, cx));
        assert!(!closing.read_with(cx, |closing, _| closing.is_hidden()));
    }

    #[gpui::test]
    fn the_settings_menu_changes_the_start_at_sign_in(cx: &mut TestAppContext) {
        let (_tmp, repo) = sixty();
        let (view, cx) = &mut open(&repo, cx);
        keys(cx, &cmd(","));
        // Not before the system has told what it is now.
        assert!(cx.debug_bounds("sign-in-On").is_none());
        // The system's side, which the tests must not touch: what it has, and whether it refuses.
        let system = Rc::new(std::cell::Cell::new((false, false)));
        let set = {
            let system = system.clone();
            move |enabled| {
                if system.get().1 {
                    return Err("read-only".to_string());
                }
                system.set((enabled, false));
                Ok(())
            }
        };
        view.update(cx, |view, cx| view.offer_sign_in(Task::ready(false), set, cx));
        cx.run_until_parked();
        press_on("sign-in-On", MouseButton::Left, cx);
        assert!(system.get().0);
        // Below the four rows of the look, Code colours and Show whitespace; there is no tray here.
        keys(cx, "down down down down down down left");
        assert!(!system.get().0);
        keys(cx, "right right");
        assert!(system.get().0);
        // Refused: said in the menu, and the choice stays.
        let error = |cx: &mut VisualTestContext| view.read_with(cx, |view, cx| view.settings.read(cx).error().map(str::to_string));
        assert_eq!(error(cx), None);
        system.set((true, true));
        press_on("sign-in-Off", MouseButton::Left, cx);
        assert!(error(cx).unwrap().ends_with("read-only"));
        system.set((true, false));
        press_on("sign-in-Off", MouseButton::Left, cx);
        assert!(!system.get().0);
        assert_eq!(error(cx), None);
    }

    #[gpui::test]
    fn settings_follow_the_file(cx: &mut TestAppContext) {
        let (tmp, repo) = temp_repo();
        let file = tmp.0.join("config.toml");
        let edit = |text: &str, later: u64| {
            std::fs::write(&file, text).unwrap();
            let time = std::time::SystemTime::now() + Duration::from_secs(later);
            std::fs::File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();
        };
        edit("[general]\ntheme = \"dark\"\n", 0);
        let (view, cx) = &mut open_with(Some(&repo), Box::new(RepoList::default), Config::load_file(file.clone()), cx);
        let settings = view.read_with(cx, |view, _| view.settings.clone());
        assert_eq!(colours(view, cx).0, crate::theme::DARK.panel);

        // Edited elsewhere, with a mistake: read when the window comes to the front.
        edit("[general]\ntheme = \"light\"\nlight_theme = \"paper\"\naccent = \"blau\"\n", 5);
        cx.deactivate_window();
        cx.run_until_parked();
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert_eq!(colours(view, cx).0, crate::theme::PAPER.panel);
        assert_eq!(settings.read_with(cx, |settings, _| settings::label(settings.problems().len())), "1");

        // Edited elsewhere, then changed here before that was read: both stay.
        edit("[general]\ntheme = \"light\"\nlight_theme = \"paper\"\nzoom = 2.0\n", 10);
        settings.update(cx, |settings, cx| settings.look(Preset::Dim, Some([1, 2, 3]), cx));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("zoom = 2.0") && text.contains("accent = \"#010203\"") && text.contains("theme = \"dark\""), "{text}");
    }

    /// Draw the screens of the repository at `DOGIT_TEST_REPO` into PNG files in
    /// the folder `DOGIT_SHOTS`, with the system's own text and GPU drawing.
    /// It commits nothing and stages nothing, but fetches.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn draw_screens() {
        let repo = PathBuf::from(std::env::var_os("DOGIT_TEST_REPO").expect("DOGIT_TEST_REPO"));
        let shots = PathBuf::from(std::env::var_os("DOGIT_SHOTS").expect("DOGIT_SHOTS"));
        // As `repos.txt`, to draw; nothing is written.
        let known = std::env::var("DOGIT_REPOS").unwrap_or_default();
        let text = Arc::new(gpui_platform_apple::AppleTextSystem::new());
        let mut cx = gpui::HeadlessAppContext::with_platform(text, Arc::new(()), gpui_platform::current_headless_renderer);
                let window = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| cx.new(|cx| DoGit::new(Some(repo), Box::new(move || RepoList::parse(&known)), Config::default(), Instant::now(), window, cx)))
            .unwrap();
        let view = cx.update(|cx| window.entity(cx).unwrap());
        let window = window.into();
        cx.run_until_parked();
        let press = |cx: &mut gpui::HeadlessAppContext, keys: &str| {
            for key in keys.split(' ') {
                let key = gpui::Keystroke::parse(String::from(key).leak()).unwrap();
                cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
                cx.run_until_parked();
            }
        };
        let letters = |text: &str| text.chars().map(|c| if c == ' ' { "space".into() } else { c.to_string() }).collect::<Vec<_>>().join(" ");
        let settings = cx.update(|cx| view.read(cx).settings.clone());
        for dark in [false, true] {
            let preset = if dark { Preset::Dark } else { Preset::Light };
            cx.update(|cx| settings.update(cx, |settings, cx| settings.look(preset, None, cx)));
            let shoot = |cx: &mut gpui::HeadlessAppContext, name: &str| {
                cx.update_window(window, |_, window, _| window.refresh()).unwrap();
                cx.run_until_parked();
                let file = shots.join(format!("{name}-{}.png", if dark { "dark" } else { "light" }));
                cx.capture_screenshot(window).unwrap().save(file).unwrap();
            };
            let closing = cx.update(|cx| view.read(cx).closing.clone());
            cx.update(|cx| closing.update(cx, |closing, cx| closing.set_tray(true, cx)));
            cx.update_window(window, |_, window, cx| closing.update(cx, |closing, cx| closing.may_close(window, cx))).unwrap();
            shoot(&mut cx, "closing");
            press(&mut cx, "escape");
            cx.update(|cx| settings.update(cx, |settings, cx| settings.offer_sign_in(true, |_| Ok(()), cx)));
            press(&mut cx, &cmd(","));
            shoot(&mut cx, "settings");
            for (preset, accent) in [(Preset::Paper, None), (Preset::Dim, None), (Preset::Light, Some(ACCENTS[3].1)), (Preset::Dark, Some(ACCENTS[6].1)), (Preset::Dim, Some([0x12, 0xab, 0xcd]))] {
                if preset.is_dark() == dark {
                    cx.update(|cx| settings.update(cx, |settings, cx| settings.look(preset, accent, cx)));
                    shoot(&mut cx, &format!("settings-{}{}", preset.key(), if accent.is_some() { "-accent" } else { "" }));
                }
            }
            cx.update(|cx| settings.update(cx, |settings, cx| settings.look(if dark { Preset::Dark } else { Preset::Light }, None, cx)));
            press(&mut cx, "escape");
            press(&mut cx, "f1");
            shoot(&mut cx, "shortcuts");
            press(&mut cx, "end");
            shoot(&mut cx, "shortcuts-end");
            press(&mut cx, "escape");
            let remote = cx.update(|cx| view.read(cx).remote.clone().unwrap());
            cx.update(|cx| remote.update(cx, |remote, cx| remote.pretend(Some("Receiving objects:  45% (1230/2733), 1.20 MiB | 3.10 MiB/s"), cx)));
            shoot(&mut cx, "fetching");
            let error = "To github.com:someone/repo.git\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to 'github.com:someone/repo.git'\nhint: Updates were rejected because the remote contains work that you do not have locally.";
            cx.update(|cx| remote.update(cx, |remote, cx| (remote.pretend(None, cx), remote.pretend_failed(error, cx))));
            shoot(&mut cx, "push-failed");
            cx.update(|cx| remote.update(cx, Remote::dismiss));
            // A real fetch.
            press(&mut cx, &cmd("shift-f"));
            shoot(&mut cx, "fetched");
            cx.update(|cx| remote.update(cx, Remote::dismiss));
            press(&mut cx, &cmd("f"));
            press(&mut cx, &letters("step diff"));
            shoot(&mut cx, "search");
            press(&mut cx, &cmd("a"));
            press(&mut cx, &letters("tlbr"));
            shoot(&mut cx, "search-similar");
            let messages = |cx: &mut gpui::HeadlessAppContext, on: bool| {
                cx.update(|cx| view.update(cx, |view, cx| (view.search_messages = on, view.search(cx))));
                cx.run_until_parked();
            };
            press(&mut cx, &cmd("a"));
            press(&mut cx, &letters("scanner"));
            messages(&mut cx, true);
            shoot(&mut cx, "search-messages");
            messages(&mut cx, false);
            press(&mut cx, &cmd("a"));
            press(&mut cx, &letters("step diff"));
            press(&mut cx, &cmd("alt-f"));
            press(&mut cx, &letters("the"));
            press(&mut cx, "enter");
            shoot(&mut cx, "find");
            press(&mut cx, "escape escape");
            press(&mut cx, &cmd("alt-b"));
            shoot(&mut cx, "sides");
            press(&mut cx, &cmd("alt-z"));
            shoot(&mut cx, "sides-wrapped");
            press(&mut cx, &cmd("alt-b"));
            shoot(&mut cx, "wrapped");
            press(&mut cx, &cmd("alt-z"));
            // The history of the file whose diff is open, its blame, and the menu.
            let commit = cx.update(|cx| view.read(cx).selected.as_ref().unwrap().commit);
            let at = gpui::point(px(300.0), px(200.0));
            let open = |cx: &mut gpui::HeadlessAppContext| {
                cx.update_window(window, |_, window, cx| view.update(cx, |view, cx| view.open_commit_menu(commit, at, window, cx))).unwrap();
                cx.run_until_parked();
            };
            open(&mut cx);
            press(&mut cx, "down down");
            shoot(&mut cx, "commit-menu");
            press(&mut cx, "down enter a . . b");
            shoot(&mut cx, "new-branch");
            press(&mut cx, "escape");
            open(&mut cx);
            press(&mut cx, "down down down down down down down down down enter");
            shoot(&mut cx, "reset");
            press(&mut cx, "escape");
            let file = cx.update(|cx| view.read(cx).selected.as_ref().and_then(|s| s.change()).unwrap().path.clone());
            let target = Target { path: file.clone(), folder: false, history: Some(file.clone()), blame: true, discard: None, ignore: false, patch: true, difftool: None };
            cx.update_window(window, |_, window, cx| view.update(cx, |view, cx| view.show_history_of(file, false, None, window, cx))).unwrap();
            cx.run_until_parked();
            cx.update(|cx| view.update(cx, |view, cx| view.show_blame(true, cx)));
            cx.run_until_parked();
            shoot(&mut cx, "blame");
            press(&mut cx, &cmd("alt-f"));
            press(&mut cx, "enter enter");
            shoot(&mut cx, "blame-find");
            press(&mut cx, "escape");
            let menu = cx.update(|cx| view.read(cx).file_menu.clone());
            let at = gpui::point(px(930.0), px(560.0));
            cx.update_window(window, |_, window, cx| menu.update(cx, |menu, cx| menu.open(target, at, window, cx))).unwrap();
            shoot(&mut cx, "file-menu");
            press(&mut cx, "escape escape");
            cx.update(|cx| view.update(cx, |view, cx| view.show_blame(false, cx)));
            press(&mut cx, &cmd("b"));
            shoot(&mut cx, "branches");
            press(&mut cx, "home down delete");
            shoot(&mut cx, "branch-delete");
            press(&mut cx, "escape f2 x space");
            shoot(&mut cx, "branch-rename");
            press(&mut cx, "escape");
            let row = cx.update(|cx| view.read(cx).branch_picker.read(cx).place(2));
            cx.update_window(window, |_, window, cx| {
                let down = gpui::MouseDownEvent { position: row, modifiers: Modifiers::none(), button: MouseButton::Right, click_count: 1, first_mouse: false };
                window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
            })
            .unwrap();
            cx.run_until_parked();
            shoot(&mut cx, "branch-menu");
            press(&mut cx, "escape");
            press(&mut cx, &letters("main"));
            shoot(&mut cx, "branches-search");
            press(&mut cx, "escape");
            press(&mut cx, &letters("origin/old"));
            press(&mut cx, &cmd("n"));
            press(&mut cx, &letters("fix/prices"));
            shoot(&mut cx, "branch-new");
            press(&mut cx, "escape escape end");
            // The last branch of a remote, above the tags.
            let picked = |cx: &mut gpui::HeadlessAppContext| cx.update(|cx| view.read(cx).branch_picker.read(cx).picks_remote());
            for _ in 0..50 {
                if !picked(&mut cx) {
                    press(&mut cx, "up");
                }
            }
            press(&mut cx, "delete");
            shoot(&mut cx, "branch-delete-remote");
            press(&mut cx, "escape");
            press(&mut cx, &letters("fix-prices"));
            shoot(&mut cx, "branches-none");
            press(&mut cx, "escape escape");
            press(&mut cx, &cmd("alt-p"));
            shoot(&mut cx, "push-to");
            press(&mut cx, "escape");
            press(&mut cx, &cmd("o"));
            press(&mut cx, "down");
            shoot(&mut cx, "repositories");
            press(&mut cx, "escape");
            press(&mut cx, &cmd("2"));
            let message = cx.update(|cx| view.read(cx).changes.as_ref().unwrap().read(cx).message().clone());
            cx.update_window(window, |_, window, cx| message.update(cx, |message, cx| message.take_focus(window, cx))).unwrap();
            press(&mut cx, &letters("draw the screens"));
            press(&mut cx, "enter enter");
            press(&mut cx, &letters("a long line of details that has to wrap in the box to be seen whole and "));
            press(&mut cx, "shift-up shift-left");
            shoot(&mut cx, "changes");
            press(&mut cx, &cmd("alt-f"));
            press(&mut cx, &letters("e"));
            shoot(&mut cx, "changes-find");
            press(&mut cx, "escape");
            press(&mut cx, &cmd("shift-a"));
            shoot(&mut cx, "amend");
            press(&mut cx, &cmd("shift-a"));
            press(&mut cx, &cmd("shift-t"));
            press(&mut cx, "h a l f");
            shoot(&mut cx, "changes-stash");
            press(&mut cx, "escape");
            press(&mut cx, &cmd("1"));
            press(&mut cx, &cmd("2"));
            press(&mut cx, "home tab");
            shoot(&mut cx, "pick-hunk");
            press(&mut cx, "right shift-down shift-down");
            shoot(&mut cx, "pick-lines");
            press(&mut cx, "escape");
            let changes = cx.update(|cx| view.read(cx).changes.clone().unwrap());
            cx.update_window(window, |_, window, cx| changes.update(cx, |changes, cx| changes.discard_all(window, cx))).unwrap();
            cx.run_until_parked();
            shoot(&mut cx, "discard");
            press(&mut cx, "escape");
            if cx.update(|cx| view.read(cx).changes.as_ref().unwrap().read(cx).needs_attention()) {
                press(&mut cx, &cmd("1"));
                press(&mut cx, &cmd("2"));
                press(&mut cx, "home space down");
                shoot(&mut cx, "conflicts");
                press(&mut cx, "escape");
            }
            press(&mut cx, &cmd("3"));
            shoot(&mut cx, "stashes");
            let stashes = cx.update(|cx| view.read(cx).stashes.clone().unwrap());
            cx.update_window(window, |_, window, cx| stashes.update(cx, |stashes, cx| stashes.open_menu(0, at, window, cx))).unwrap();
            shoot(&mut cx, "stash-menu");
            press(&mut cx, "escape");
            cx.update_window(window, |_, window, cx| stashes.update(cx, |stashes, cx| stashes.ask_push(window, cx))).unwrap();
            press(&mut cx, "h a l f down");
            shoot(&mut cx, "stash-dialog");
            press(&mut cx, "escape");
            press(&mut cx, &cmd("1"));
        }
        // Other sizes and fonts, in the dark colours.
        for (look, zoom, code_size, ui, code) in [("plain", 1.0, 12.5, "", ""), ("zoomed", 1.5, 12.5, "", ""), ("small", 0.7, 12.5, "", ""), ("fonts", 1.0, 18.0, "Georgia", "Courier New")] {
            let configure = |config: &mut Config| {
                config.set_zoom(zoom);
                config.code_size = code_size;
                (config.ui_font, config.code_font) = (ui.into(), code.into());
                config.keys = vec![("fetch".into(), vec!["Cmd+G".into(), "F9".into()]), ("pull".into(), vec![]), ("bogus".into(), vec![])];
            };
            cx.update(|cx| settings.update(cx, |settings, cx| settings.configure(configure, cx)));
            cx.run_until_parked();
            let shoot = |cx: &mut gpui::HeadlessAppContext, name: &str| {
                cx.update_window(window, |_, window, _| window.refresh()).unwrap();
                cx.run_until_parked();
                cx.capture_screenshot(window).unwrap().save(shots.join(format!("look-{look}-{name}.png"))).unwrap();
            };
            shoot(&mut cx, "history");
            cx.update(|cx| view.update(cx, |view, cx| view.show_blame(true, cx)));
            cx.run_until_parked();
            shoot(&mut cx, "blame");
            cx.update(|cx| view.update(cx, |view, cx| view.show_blame(false, cx)));
            for (key, name) in [("f1", "shortcuts"), (&*cmd(","), "settings"), (&*cmd("b"), "branches"), (&*cmd("o"), "repositories")] {
                press(&mut cx, key);
                shoot(&mut cx, name);
                press(&mut cx, "escape");
            }
            for (key, name) in [("2", "changes"), ("3", "stashes"), ("1", "back")] {
                press(&mut cx, &cmd(key));
                shoot(&mut cx, name);
            }
        }
        // The checked-out branch alone.
        cx.update(|cx| {
            settings.update(cx, |settings, cx| settings.configure(|config| (config.zoom, config.code_size, config.ui_font) = (1.0, 12.5, String::new()), cx));
            view.update(cx, |view, cx| view.set_head_only(true, cx));
        });
        for name in ["line", "whole"] {
            press(&mut cx, &cmd("1"));
            cx.run_until_parked();
            cx.capture_screenshot(window).unwrap().save(shots.join(format!("{name}.png"))).unwrap();
            cx.update(|cx| view.update(cx, |view, cx| view.set_head_only(false, cx)));
        }
        // Tooltips, of a button and of a name that is cut off.
        cx.update(|cx| settings.update(cx, |settings, cx| settings.configure(|config| (config.code_size, config.ui_font) = (12.5, String::new()), cx)));
        cx.run_until_parked();
        for (name, zoom, at) in [("button", 1.0, gpui::point(px(278.0), px(19.0))), ("row", 1.5, gpui::point(px(100.0), px(155.0)))] {
            cx.update(|cx| settings.update(cx, |settings, cx| settings.configure(|config| config.zoom = zoom, cx)));
            cx.run_until_parked();
            let moved = gpui::MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::none() };
            cx.update_window(window, |_, window, cx| window.dispatch_event(gpui::PlatformInput::MouseMove(moved), cx)).unwrap();
            cx.advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            cx.capture_screenshot(window).unwrap().save(shots.join(format!("tooltip-{name}.png"))).unwrap();
        }
    }
}
