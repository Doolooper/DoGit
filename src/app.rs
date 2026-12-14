//! The egui front end: toolbar, commit history with graph, and
//! commit details.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Panel, Pos2, Rect, ScrollArea, Sense, Stroke, Vec2,
};
use gix::ObjectId;

use crate::branch_picker::{BranchEvent, BranchPicker};
use crate::diff::{self, ChangeKind, FileChange, FileDiff, LineKind};
use crate::git::{self, RefKind, RepoData};
use crate::graph::{self, GraphRow, Y};
use crate::remote_view::RemoteView;
use crate::repo_picker::{RepoEvent, RepoPicker};
use crate::repos::{self, RepoList};
use crate::worktree_view::{Event, WorktreeView};

const ROW_HEIGHT: f32 = 22.0;
const LANE_WIDTH: f32 = 14.0;
const MAX_GRAPH_LANES: usize = 24;
const DOT_RADIUS: f32 = 4.0;

const LANE_COLORS: [Color32; 8] = [
    Color32::from_rgb(0x4c, 0x9a, 0xff),
    Color32::from_rgb(0x3f, 0xb9, 0x50),
    Color32::from_rgb(0xf0, 0x88, 0x3e),
    Color32::from_rgb(0xbc, 0x8c, 0xff),
    Color32::from_rgb(0xff, 0x7b, 0x72),
    Color32::from_rgb(0x39, 0xc5, 0xcf),
    Color32::from_rgb(0xd2, 0x99, 0x22),
    Color32::from_rgb(0xf7, 0x78, 0xba),
];

fn lane_color(lane: usize) -> Color32 {
    LANE_COLORS[lane % LANE_COLORS.len()]
}

struct Loaded {
    repo: RepoData,
    graph: Vec<GraphRow>,
    took: Duration,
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
    /// Show the working copy instead of the selected commit.
    show_worktree: bool,
    /// Window focus in the last frame, to refresh the status when it comes back.
    was_focused: bool,
    /// Fetch, pull and push.
    remote: RemoteView,
    /// Commit to select once a reload finishes, instead of HEAD.
    reselect_after_load: Option<ObjectId>,
    /// The branch window (Ctrl+B).
    branch_picker: BranchPicker,
    /// The repository window (Ctrl+O) and the pinned/recent list.
    repo_picker: RepoPicker,
}

impl DoGitApp {
    /// Opens `initial_path`, else the last repository used, else shows the repository window.
    pub fn new(initial_path: Option<PathBuf>) -> Self {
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
            show_worktree: false,
            was_focused: true,
            remote: RemoteView::default(),
            reselect_after_load: None,
            branch_picker: BranchPicker::default(),
            repo_picker: RepoPicker::new(list),
        };
        match initial_path {
            Some(path) => app.open(path),
            None => app.repo_picker.open(None),
        }
        app
    }

    fn reload(&mut self) {
        if let Some(path) = self.current_path.clone() {
            self.open(path);
        }
    }

    fn can_switch(&self) -> bool {
        // Don't switch or reload repositories while git is talking to a remote.
        !self.remote.is_running()
    }

    /// Load a repository on a background thread so the window stays responsive.
    fn open(&mut self, path: PathBuf) {
        let (tx, rx) = channel();
        let thread_path = path.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let result = git::load(&thread_path).map(|repo| {
                let graph = graph::layout(&repo.commits);
                Loaded { repo, graph, took: start.elapsed() }
            });
            // The receiver is gone if another repository was opened meanwhile.
            let _ = tx.send(result);
        });
        self.current_path = Some(repos::normalize(&path));
        self.state = State::Loading { path, rx };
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

    fn poll_loading(&mut self, ctx: &egui::Context) {
        if let State::Loading { rx, .. } = &self.state {
            match rx.try_recv() {
                Ok(Ok(loaded)) => {
                    // Keep the working-copy view (and its messages) when reloading the same repository.
                    let workdir = loaded.repo.handle.to_thread_local().workdir().map(Path::to_path_buf);
                    if workdir.is_some() && self.worktree.repo_path() == workdir.as_deref() {
                        self.worktree.refresh();
                    } else {
                        self.worktree.open(workdir);
                        self.show_worktree = false;
                    }
                    let root = repos::normalize(&loaded.repo.path);
                    self.repo_picker.list.record_open(&root);
                    self.current_path = Some(root);
                    // After a fetch, keep the commit the user was looking at if it still exists.
                    let keep = self.reselect_after_load.take().filter(|id| loaded.repo.index_of.contains_key(id));
                    self.selected = keep.or(loaded.repo.head_id);
                    self.scroll_to_row = Some(keep.and_then(|id| loaded.repo.index_of.get(&id).copied()).unwrap_or(0));
                    self.state = State::Ready(Box::new(loaded));
                }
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
        self.show_worktree = false;
        if let State::Ready(loaded) = &self.state {
            self.scroll_to_row = loaded.repo.index_of.get(&id).copied();
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let idle = self.can_switch();

            // Repository button: folder name, full path on hover.
            let (repo_text, repo_tip) = match &self.current_path {
                Some(path) => (format!("📁 {}", repos::display_name(path)), format!("{}\nSwitch repository (Ctrl+O)", path.display())),
                None => ("📁 Open a repository".to_string(), "Ctrl+O".to_string()),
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
                if crate::picker::dropdown_button(ui, idle, &format!("🔀 {branch}")).on_hover_text("Switch branch (Ctrl+B)").clicked() {
                    self.open_branch_picker();
                }
            }

            let can_reload = idle && self.current_path.is_some() && !matches!(self.state, State::Loading { .. });
            if ui.add_enabled(can_reload, egui::Button::new("🔄")).on_hover_text("Reload (F5)").clicked() {
                self.reload();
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
                    ui.weak(format!("{} commits · loaded in {} ms", loaded.repo.commits.len(), loaded.took.as_millis()));
                }
                State::Failed(err) => {
                    ui.colored_label(ui.visuals().error_fg_color, err);
                }
            }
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
        let (repo, branch, reload) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::B),
                i.consume_key(egui::Modifiers::NONE, egui::Key::F5),
            )
        });
        if repo {
            self.open_repo_picker();
        } else if branch {
            self.open_branch_picker();
        } else if reload && self.can_switch() {
            self.reload();
        }
    }

    /// Show the branch and repository windows and act on what they return.
    fn pickers(&mut self, ctx: &egui::Context) {
        match self.branch_picker.show(ctx) {
            Some(BranchEvent::CheckedOut) => {
                self.show_worktree = false;
                self.reload();
            }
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
            if ui.button("Open a repository (Ctrl+O)").clicked() {
                self.open_repo_picker();
            }
        });
    }

    fn history(&mut self, ui: &mut egui::Ui) {
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let repo = &loaded.repo;
        let graph_lanes = loaded.graph.iter().map(|r| r.width).max().unwrap_or(1).min(MAX_GRAPH_LANES);
        let graph_width = graph_lanes as f32 * LANE_WIDTH + LANE_WIDTH / 2.0;

        let mut scroll = ScrollArea::vertical().auto_shrink(false);
        if let Some(row) = self.scroll_to_row.take() {
            // Keep the row a few lines below the top edge so its context is visible.
            let offset = (row.saturating_sub(3)) as f32 * ROW_HEIGHT;
            scroll = scroll.vertical_scroll_offset(offset);
        }

        ui.spacing_mut().item_spacing.y = 0.0;
        let mut clicked = None;
        let font = FontId::proportional(13.0);
        let mono = FontId::monospace(12.0);
        let text_color = ui.visuals().text_color();
        let weak_color = ui.visuals().weak_text_color();
        let selection = ui.visuals().selection.bg_fill;
        let hover = ui.visuals().widgets.hovered.weak_bg_fill;

        scroll.show_rows(ui, ROW_HEIGHT, repo.commits.len(), |ui, range| {
            for i in range {
                let commit = &repo.commits[i];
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

                paint_graph_row(&painter, rect, &loaded.graph[i]);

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
                if let Some(labels) = repo.labels.get(&commit.id) {
                    for label in labels {
                        x = paint_badge(&summary_painter, Pos2::new(x, cy), &label.name, label.kind, repo, &font) + 4.0;
                    }
                }
                summary_painter.text(Pos2::new(x, cy), Align2::LEFT_CENTER, &commit.summary, font.clone(), text_color);
            }
        });

        if let Some(id) = clicked {
            self.selected = Some(id);
            self.show_worktree = false;
        }
    }

    /// The "Uncommitted changes" row above the history. Clicking it shows the
    /// working copy in the details and diff panels.
    fn worktree_row(&mut self, ui: &mut egui::Ui) {
        if self.worktree.repo_path().is_none() {
            return;
        }
        let text = match self.worktree.summary() {
            Some((0, 0)) => "Working copy clean".to_string(),
            Some((staged, unstaged)) => format!("Uncommitted changes · {staged} staged · {unstaged} unstaged"),
            None if self.worktree.status_loading() => "Reading working copy…".to_string(),
            None => "Working copy status unavailable".to_string(),
        };
        let dirty = !matches!(self.worktree.summary(), Some((0, 0)));

        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals();
        if self.show_worktree {
            painter.rect_filled(rect, CornerRadius::ZERO, visuals.selection.bg_fill);
        } else if response.hovered() {
            painter.rect_filled(rect, CornerRadius::ZERO, visuals.widgets.hovered.weak_bg_fill);
        }
        let center = Pos2::new(rect.left() + LANE_WIDTH / 2.0, rect.center().y);
        let dot = if dirty { change_color(ChangeKind::Modified) } else { visuals.weak_text_color() };
        painter.circle_stroke(center, DOT_RADIUS, Stroke::new(1.5, dot));
        let color = if dirty { visuals.strong_text_color() } else { visuals.weak_text_color() };
        painter.text(
            Pos2::new(rect.left() + LANE_WIDTH * 1.5, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(13.0),
            color,
        );
        if response.clicked() {
            self.show_worktree = true;
            self.worktree.refresh();
        }
        ui.separator();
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
        let commit = &loaded.repo.commits[row];
        let mut clicked_parent = None;
        let mut clicked_file = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.heading(&commit.summary);
            ui.add_space(6.0);
            egui::Grid::new("commit_meta").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.weak("Commit");
                ui.monospace(commit.id.to_string());
                ui.end_row();
                ui.weak("Author");
                ui.label(format!("{} <{}>", commit.author_name, commit.author_email));
                ui.end_row();
                ui.weak("Date");
                ui.label(git::format_time(commit.time_seconds, commit.time_offset));
                ui.end_row();
                ui.weak("Parents");
                ui.vertical(|ui| {
                    for parent in &commit.parents {
                        if ui.link(parent.to_hex_with_len(8).to_string()).clicked() {
                            clicked_parent = Some(*parent);
                        }
                    }
                });
                ui.end_row();
            });
            ui.separator();
            ui.label(commit.message.trim_end());
            ui.add_space(8.0);
            ui.separator();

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
                    let mut title = format!("Changed files ({})", files.len());
                    if commit.parents.len() > 1 {
                        title.push_str(" · compared with first parent");
                    }
                    ui.strong(title);
                    if files.is_empty() {
                        ui.weak("No file changes.");
                    }
                    for (i, file) in files.iter().enumerate() {
                        let selected = self.selected_file == Some(i);
                        let response = ui
                            .horizontal(|ui| {
                                ui.colored_label(change_color(file.kind), egui::RichText::new(file.kind.letter()).monospace());
                                let name = match &file.old_path {
                                    Some(old) => format!("{old} → {}", file.path),
                                    None => file.path.clone(),
                                };
                                ui.selectable_label(selected, name)
                            })
                            .inner;
                        if response.clicked() {
                            clicked_file = Some(i);
                        }
                    }
                }
            }
        });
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
            change_color(file.kind),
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
        self.sync_changes(&ctx);

        if let State::Ready(loaded) = &self.state
            && let Some(Event::Committed) = self.worktree.poll(&ctx, &loaded.repo.handle)
        {
            // Show the new commit: reload the history, which selects HEAD.
            let path = loaded.repo.path.clone();
            self.show_worktree = false;
            self.open(path);
        }

        // After fetch, pull or push: branches and the working copy may have changed.
        if let Some(finished) = self.remote.poll(&ctx) {
            self.worktree.refresh();
            if finished.ok
                && let State::Ready(loaded) = &self.state
            {
                let path = loaded.repo.path.clone();
                let keep = self.selected;
                self.open(path);
                self.reselect_after_load = keep;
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
        Panel::right("details").resizable(true).default_size(360.0).show(ui, |ui| {
            fill_panel(ui);
            if self.show_worktree {
                self.worktree.panel(ui);
            } else {
                self.details(ui);
            }
        });
        if matches!(self.state, State::Ready(_)) {
            Panel::bottom("diff").resizable(true).default_size(340.0).show(ui, |ui| {
                fill_panel(ui);
                if self.show_worktree {
                    self.worktree.diff_view(ui);
                } else {
                    self.diff_view(ui);
                }
            });
        }
        egui::CentralPanel::default_margins().show(ui, |ui| {
            if matches!(self.state, State::Ready(_)) {
                self.worktree_row(ui);
            }
            self.history(ui);
        });
        self.pickers(&ctx);
    }
}

/// Mark the whole panel as used, so its size is kept whatever the content.
fn fill_panel(ui: &mut egui::Ui) {
    let full = ui.max_rect();
    ui.expand_to_include_rect(full);
}

pub(crate) fn change_color(kind: ChangeKind) -> Color32 {
    match kind {
        ChangeKind::Added => Color32::from_rgb(0x3f, 0xb9, 0x50),
        ChangeKind::Deleted => Color32::from_rgb(0xf8, 0x51, 0x49),
        ChangeKind::Modified => Color32::from_rgb(0xd2, 0x99, 0x22),
        ChangeKind::Renamed | ChangeKind::Copied => Color32::from_rgb(0x4c, 0x9a, 0xff),
    }
}

fn paint_graph_row(painter: &egui::Painter, rect: Rect, row: &GraphRow) {
    let x = |lane: usize| rect.left() + LANE_WIDTH / 2.0 + lane.min(MAX_GRAPH_LANES) as f32 * LANE_WIDTH;
    let y = |y: Y| match y {
        Y::Top => rect.top(),
        Y::Center => rect.center().y,
        Y::Bottom => rect.bottom(),
    };
    for s in &row.segments {
        painter.line_segment(
            [Pos2::new(x(s.from_lane), y(s.from_y)), Pos2::new(x(s.to_lane), y(s.to_y))],
            Stroke::new(1.5, lane_color(s.color_lane)),
        );
    }
    let center = Pos2::new(x(row.lane), rect.center().y);
    painter.circle_filled(center, DOT_RADIUS, lane_color(row.lane));
}

/// Draw a ref badge starting at `pos` and return its right edge.
fn paint_badge(painter: &egui::Painter, pos: Pos2, name: &str, kind: RefKind, repo: &RepoData, font: &FontId) -> f32 {
    let is_head = kind == RefKind::Head || (kind == RefKind::Local && repo.head_branch.as_deref() == Some(name));
    let (fill, text) = match kind {
        RefKind::Head | RefKind::Local => (Color32::from_rgb(0x23, 0x6c, 0x3a), Color32::WHITE),
        RefKind::Remote => (Color32::from_rgb(0x2a, 0x4d, 0x8a), Color32::WHITE),
        RefKind::Tag => (Color32::from_rgb(0x8a, 0x6a, 0x1c), Color32::WHITE),
    };
    let label = if is_head && kind == RefKind::Local { format!("● {name}") } else { name.to_string() };
    let galley = painter.layout_no_wrap(label, font.clone(), text);
    let padding = Vec2::new(5.0, 2.0);
    let size = galley.size() + padding * 2.0;
    let rect = Rect::from_min_size(Pos2::new(pos.x, pos.y - size.y / 2.0), size);
    painter.rect_filled(rect, CornerRadius::same(4), fill);
    painter.galley(rect.min + padding, galley, text);
    rect.right()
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
            ui.colored_label(change_color(ChangeKind::Added), format!("+{}", diff.additions));
            ui.colored_label(change_color(ChangeKind::Deleted), format!("−{}", diff.deletions));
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
                    LineKind::Added => (Some(Color32::from_rgba_unmultiplied(46, 160, 67, 45)), "+"),
                    LineKind::Removed => (Some(Color32::from_rgba_unmultiplied(248, 81, 73, 45)), "-"),
                    LineKind::Hunk => (Some(Color32::from_rgba_unmultiplied(56, 139, 253, 30)), ""),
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
