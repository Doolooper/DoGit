//! The egui front end: toolbar, commit history with graph, and
//! commit details.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Panel, Pos2, Rect, ScrollArea, Sense, Stroke, Vec2,
};
use gix::ObjectId;

use crate::badge_view;
use crate::badges::{BadgeRules, RowBadges};
use crate::branch_picker::{BranchEvent, BranchPicker};
use crate::branches;
use crate::diff::{self, FileChange, FileDiff, LineKind};
use crate::file_tree::{self, TreeRow};
use crate::git::{self, RepoData};
use crate::graph::{self, Graph, GraphRow, Y};
use crate::palette::Palette;
use crate::icons;
use crate::remote_view::RemoteView;
use crate::repo_picker::{RepoEvent, RepoPicker};
use crate::repos::{self, RepoList};
use crate::settings::{Settings, Theme};
use crate::shortcuts::cmd;
use crate::worktree_view::{Event, WorktreeView};

const ROW_HEIGHT: f32 = 22.0;
const LANE_WIDTH: f32 = 14.0;
const MAX_GRAPH_LANES: usize = 24;
const DOT_RADIUS: f32 = 4.0;

struct Loaded {
    repo: Arc<RepoData>,
    /// Graph of the full history.
    graph: Graph,
    /// The first-parent line of HEAD, for "Current branch only"; built on demand.
    head_view: Option<HeadView>,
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
}

/// The history limited to the first-parent line of HEAD: a single lane.
struct HeadView {
    /// Indices into `repo.commits`, in history order.
    rows: Vec<usize>,
    graph: Graph,
    /// Row in this view of each commit in it.
    row_of: HashMap<ObjectId, usize>,
}

impl HeadView {
    fn build(repo: &RepoData) -> Option<Self> {
        let head = repo.head_id?;
        let rows = graph::first_parent_line(&repo.commits, &repo.index_of, head);
        let graph = graph::layout_subset(&repo.commits, &rows);
        let row_of = rows.iter().enumerate().map(|(row, &i)| (repo.commits[i].id, row)).collect();
        Some(Self { rows, graph, row_of })
    }
}

impl Loaded {
    /// The graph, HEAD view and badges for freshly read history.
    fn build(repo: RepoData, head_only: bool, start: Instant) -> Self {
        let graph = graph::layout(&repo.commits);
        let head_view = if head_only { HeadView::build(&repo) } else { None };
        let badges = BadgeRules::new(&repo).all(&repo.labels);
        Loaded { repo: Arc::new(repo), graph, head_view, badges, took: start.elapsed() }
    }

    /// Rows the history shows: the HEAD view when requested and ready, else everything.
    fn view(&self, head_only: bool) -> (Option<&HeadView>, &Graph, usize) {
        match (&self.head_view, head_only) {
            (Some(v), true) => (Some(v), &v.graph, v.rows.len()),
            _ => (None, &self.graph, self.repo.commits.len()),
        }
    }

    /// Row of a commit in the shown history.
    fn row_of(&self, head_only: bool, id: ObjectId) -> Option<usize> {
        match self.view(head_only).0 {
            Some(v) => v.row_of.get(&id).copied(),
            None => self.repo.index_of.get(&id).copied(),
        }
    }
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
    /// Saved user settings: the theme for now.
    settings: Settings,
}

impl DoGitApp {
    /// Opens `initial_path`, else the last repository used, else shows the repository window.
    pub fn new(ctx: &egui::Context, initial_path: Option<PathBuf>) -> Self {
        let settings = Settings::load();
        apply_theme(ctx, settings.theme);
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
            settings,
        };
        match initial_path {
            Some(path) => app.open(path),
            None => app.repo_picker.open(None),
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
            self.file_diff = None;
        }
        let changes = self.changes.as_mut().expect("set above");
        changes.poll(ctx);
        let Some(files) = changes.done() else {
            return;
        };

        if self.selected_file.is_none() && !files.is_empty() {
            self.selected_file = Some(0);
        }
        let Some(file_index) = self.selected_file else {
            return;
        };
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
    fn finish_load(&mut self, loaded: Loaded) {
        // Keep the working-copy view (and its messages) when reloading the same repository.
        let workdir = loaded.repo.handle.to_thread_local().workdir().map(Path::to_path_buf);
        if workdir.is_some() && self.worktree.repo_path() == workdir.as_deref() {
            self.worktree.refresh();
        } else {
            self.worktree.open(workdir);
        }
        let root = repos::normalize(&loaded.repo.path);
        self.repo_picker.list.record_open(&root);
        self.current_path = Some(root);
        // After a fetch, keep the commit the user was looking at if it still exists.
        let keep = self.reselect_after_load.take().filter(|id| loaded.repo.index_of.contains_key(id));
        self.selected = keep.or(loaded.repo.head_id);
        self.scroll_to_row = Some(keep.and_then(|id| loaded.row_of(self.head_only, id)).unwrap_or(0));
        // The HEAD view job belongs to the old history.
        self.head_view_job = None;
        self.state = State::Ready(Box::new(loaded));
    }

    fn poll_reloading(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.reloading else {
            return;
        };
        match rx.try_recv() {
            Ok(result) => {
                self.reloading = None;
                match result {
                    Ok(loaded) => self.finish_load(loaded),
                    Err(err) => self.state = State::Failed(format!("{err:#}")),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.reloading = None;
                self.state = State::Failed("reloading stopped unexpectedly".into());
            }
        }
    }

    fn poll_loading(&mut self, ctx: &egui::Context) {
        if let State::Loading { rx, .. } = &self.state {
            match rx.try_recv() {
                Ok(Ok(loaded)) => self.finish_load(loaded),
                Ok(Err(err)) => self.state = State::Failed(format!("{err:#}")),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.state = State::Failed("loading stopped unexpectedly".into());
                }
            }
        }
    }

    fn select(&mut self, id: ObjectId) {
        self.selected = Some(id);
        self.mode = Mode::History;
        if let State::Ready(loaded) = &self.state {
            self.scroll_to_row = loaded.row_of(self.head_only, id);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let idle = self.can_switch();

            // Repository button: folder name, full path on hover.
            let (repo_text, repo_tip) = match &self.current_path {
                Some(path) => (format!("{} {}", icons::FOLDER, repos::display_name(path)), format!("{}\nSwitch repository ({})", path.display(), cmd("O"))),
                None => (format!("{} Open a repository", icons::FOLDER), cmd("O")),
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
                if crate::picker::dropdown_button(ui, idle, &format!("{} {branch}", icons::BRANCH)).on_hover_text(format!("Switch branch ({})", cmd("B"))).clicked() {
                    self.open_branch_picker();
                }
            }

            let can_reload =
                idle && self.current_path.is_some() && !matches!(self.state, State::Loading { .. }) && self.reloading.is_none();
            if ui.add_enabled(can_reload, egui::Button::new(icons::RELOAD)).on_hover_text("Reload (F5)").clicked() {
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
                self.remote.controls(ui, &path, self.worktree.status());
            }

            ui.separator();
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
                if self.mode == Mode::History && matches!(self.state, State::Ready(_)) {
                    self.head_only_toggle(ui);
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

    /// Ctrl+O, Ctrl+B and F5, when no window is open.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.repo_picker.is_open() || self.branch_picker.is_open() {
            return;
        }
        let (repo, branch, reload, history, changes) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::B),
                i.consume_key(egui::Modifiers::NONE, egui::Key::F5),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num1),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num2),
            )
        });
        if repo {
            self.open_repo_picker();
        } else if branch {
            self.open_branch_picker();
        } else if reload && self.can_switch() {
            self.reload();
        } else if history {
            self.set_mode(Mode::History);
        } else if changes && self.worktree.repo_path().is_some() {
            self.set_mode(Mode::Changes);
        }
    }

    /// Show the branch and repository windows and act on what they return.
    fn pickers(&mut self, ctx: &egui::Context) {
        match self.branch_picker.show(ctx) {
            Some(BranchEvent::CheckedOut) => self.refresh_history(false),
            Some(BranchEvent::Show(id)) => self.select(id),
            None => {}
        }
        let current = self.current_path.clone();
        if let Some(RepoEvent::Open(path)) = self.repo_picker.show(ctx, current.as_deref()) {
            self.open(path);
        }
    }

    /// The main area when no repository is loaded.
    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            ui.heading("No repository open");
            ui.add_space(8.0);
            if ui.button(format!("Open a repository ({})", cmd("O"))).clicked() {
                self.open_repo_picker();
            }
        });
    }

    fn history(&mut self, ui: &mut egui::Ui) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let repo = &loaded.repo;
        let (head_view, graph, row_count) = loaded.view(self.head_only);
        let graph_lanes = graph.max_width().clamp(1, MAX_GRAPH_LANES);
        let graph_width = graph_lanes as f32 * LANE_WIDTH + LANE_WIDTH / 2.0;

        let mut scroll = ScrollArea::vertical().auto_shrink(false);
        if let Some(row) = self.scroll_to_row.take() {
            // Keep the row a few lines below the top edge so its context is visible.
            let offset = (row.saturating_sub(3)) as f32 * ROW_HEIGHT;
            scroll = scroll.vertical_scroll_offset(offset);
        }

        ui.spacing_mut().item_spacing.y = 0.0;
        let mut open_folded = None;
        let mut clicked = None;
        let font = FontId::proportional(13.0);
        let mono = FontId::monospace(12.0);
        let text_color = ui.visuals().text_color();
        let weak_color = ui.visuals().weak_text_color();
        let selection = ui.visuals().selection.bg_fill;
        let hover = ui.visuals().widgets.hovered.weak_bg_fill;
        let palette = Palette::of(ui.visuals());

        scroll.show_rows(ui, ROW_HEIGHT, row_count, |ui, range| {
            for i in range {
                let commit = &repo.commits[head_view.map_or(i, |v| v.rows[i])];
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
                if response.clicked() {
                    clicked = Some(commit.id);
                }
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

                painter.text(
                    Pos2::new(hash_x, cy),
                    Align2::LEFT_CENTER,
                    commit.id.to_hex_with_len(8).to_string(),
                    mono.clone(),
                    weak_color,
                );
                painter.text(
                    Pos2::new(date_x, cy),
                    Align2::LEFT_CENTER,
                    git::format_time(commit.time_seconds, commit.time_offset),
                    font.clone(),
                    weak_color,
                );
                let author_rect = Rect::from_x_y_ranges(author_x..=date_x - 8.0, rect.y_range());
                painter.with_clip_rect(author_rect).text(
                    Pos2::new(author_x, cy),
                    Align2::LEFT_CENTER,
                    &commit.author_name,
                    font.clone(),
                    text_color,
                );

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
                summary_painter.text(Pos2::new(x, cy), Align2::LEFT_CENTER, &commit.summary, font.clone(), text_color);
            }
        });

        if let Some(id) = clicked {
            self.selected = Some(id);
        }
        if let Some(name) = open_folded
            && self.can_switch()
        {
            self.branch_picker.open_at(&loaded.repo, &name);
        }
    }

    /// Switch between the whole history and the first-parent line of HEAD.
    fn set_head_only(&mut self, on: bool) {
        self.head_only = on;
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
            self.scroll_to_selected();
        }
    }

    /// The "Uncommitted changes" row above the history. Clicking it shows the
    /// working copy in the details and diff panels.
    fn set_mode(&mut self, mode: Mode) {
        if mode == Mode::Changes && self.mode != Mode::Changes {
            self.worktree.refresh();
        }
        self.mode = mode;
    }

    /// "History | Changes N" switch in the toolbar.
    fn mode_switch(&mut self, ui: &mut egui::Ui) {
        let changed = self.worktree.status().map(|s| s.entries.len()).unwrap_or(0);
        let changes = if changed == 0 { "Changes".to_string() } else { format!("Changes {changed}") };
        let mut picked = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if ui.add(egui::Button::selectable(self.mode == Mode::History, "History")).on_hover_text(cmd("1")).clicked() {
                picked = Some(Mode::History);
            }
            let tip = if changed == 0 {
                format!("Working copy clean ({})", cmd("2"))
            } else {
                format!("{changed} changed file{} ({})", if changed == 1 { "" } else { "s" }, cmd("2"))
            };
            if ui.add(egui::Button::selectable(self.mode == Mode::Changes, changes)).on_hover_text(tip).clicked() {
                picked = Some(Mode::Changes);
            }
        });
        if let Some(mode) = picked {
            self.set_mode(mode);
        }
    }

    /// Settings menu at the right end of the toolbar: the theme for now.
    fn settings_menu(&mut self, ui: &mut egui::Ui) {
        let mut theme = self.settings.theme;
        ui.menu_button(icons::SETTINGS, |ui| {
            ui.weak("Theme");
            for choice in Theme::ALL {
                ui.radio_value(&mut theme, choice, choice.name());
            }
        })
        .response
        .on_hover_text("Settings");
        if theme != self.settings.theme {
            self.settings.set_theme(theme);
            apply_theme(ui.ctx(), theme);
        }
    }

    /// "Current branch only" toggle, at the right end of the toolbar in History mode.
    fn head_only_toggle(&mut self, ui: &mut egui::Ui) {
        let building = self.head_only && self.head_view_job.is_some();
        let label = if building { "Current branch only…" } else { "Current branch only" };
        let toggle = ui
            .add(egui::Button::selectable(self.head_only, label))
            .on_hover_text("Show only the checked-out branch as a single line: its own commits, each merge as one row (git log --first-parent)");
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
                let row_height = ui.spacing().interact_size.y;
                let indent = 14.0;
                ScrollArea::vertical().id_salt("commit_files").auto_shrink(false).show_rows(ui, row_height, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        ui.horizontal(|ui| match row {
                            TreeRow::Folder { key, name, depth, files: below, expanded } => {
                                ui.add_space(*depth as f32 * indent);
                                let (rect, arrow) = ui.allocate_exact_size(Vec2::new(12.0, row_height), Sense::click());
                                crate::picker::paint_arrow(ui.painter(), rect.center(), 8.0, *expanded, ui.visuals().weak_text_color());
                                let label = ui.add(egui::Label::new(format!("{} {name}", icons::FOLDER)).sense(Sense::click()));
                                ui.weak(below.len().to_string());
                                if arrow.clicked() || label.clicked() {
                                    flip_folder = Some(key.clone());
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
                                let response = ui.selectable_label(self.selected_file == Some(*index), label).on_hover_text(&file.path);
                                if response.clicked() {
                                    clicked_file = Some(*index);
                                }
                            }
                        });
                    }
                });
            }
        }
        if let Some(key) = flip_folder
            && !self.details_collapsed.remove(&key)
        {
            self.details_collapsed.insert(key);
        }
        if let Some(parent) = clicked_parent {
            self.select(parent);
        }
        if let Some(i) = clicked_file {
            self.selected_file = Some(i);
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
        show_diff(
            ui,
            file.kind.letter(),
            Palette::of(ui.visuals()).change(file.kind),
            &label,
            self.file_diff.as_ref().map(|job| &job.state),
            ("diff", self.selected, i),
        );
    }
}

impl eframe::App for DoGitApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_loading(&ctx);
        self.poll_reloading(&ctx);
        self.sync_changes(&ctx);
        self.poll_head_view(&ctx);

        if let State::Ready(loaded) = &self.state
            && let Some(Event::Committed) = self.worktree.poll(&ctx, &loaded.repo.handle)
        {
            // Add the new commit to the history and select it; stay in Changes.
            self.refresh_history(false);
        }

        // After fetch, pull or push: branches and the working copy may have changed.
        if let Some(finished) = self.remote.poll(&ctx) {
            self.worktree.refresh();
            if finished.ok && matches!(self.state, State::Ready(_)) {
                self.refresh_history(true);
            }
        }

        // Files may have changed in an editor while the window was in the background.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused && !self.was_focused {
            self.worktree.refresh();
        }
        self.was_focused = focused;
        self.shortcuts(&ctx);

        Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            self.toolbar(ui);
            ui.add_space(4.0);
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
                self.worktree.panel(ui);
            });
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

/// Mark the whole panel as used, so its size is kept whatever the content.
fn fill_panel(ui: &mut egui::Ui) {
    let full = ui.max_rect();
    ui.expand_to_include_rect(full);
}

/// Light, dark, or whatever the system uses.
fn apply_theme(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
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
    ui.horizontal(|ui| {
        ui.colored_label(letter_color, egui::RichText::new(letter).monospace().strong());
        ui.strong(label);
        if let Some(JobState::Done(diff)) = state
            && diff.note.is_none()
        {
            let palette = Palette::of(ui.visuals());
            ui.colored_label(palette.added, format!("+{}", diff.additions));
            ui.colored_label(palette.deleted, format!("−{}", diff.deletions));
        }
    });
    ui.separator();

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
    let row_height = ROW_HEIGHT - 4.0;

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
                let color = if line.kind == LineKind::Hunk { weak_color } else { text_color };
                painter.text(Pos2::new(left + text_x, cy), Align2::LEFT_CENTER, &line.text, font.clone(), color);
            }
        });
}
