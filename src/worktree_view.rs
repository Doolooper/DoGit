//! egui view of the working copy: unstaged and staged files, the commit box,
//! and the diff of the selected local change.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, Key, ScrollArea, Sense, Vec2};

use crate::app::{Job, JobState, show_diff};
use crate::palette::Palette;
use crate::diff::{ChangeKind, FileDiff};
use crate::file_tree::{self, TreeRow};
use crate::worktree::{self, StatusEntry, WorkingStatus};

/// What a finished git action means for the rest of the app.
pub enum Event {
    /// A commit was made, so the history must be reloaded.
    Committed,
}

enum Outcome {
    Changed,
    Committed(String),
}

#[derive(Default)]
pub struct WorktreeView {
    /// Working tree this view shows; `None` until a repository is open.
    repo_path: Option<PathBuf>,
    /// Bumped on every refresh so diffs of a file are recomputed.
    generation: u64,
    status_job: Option<Job<u64, WorkingStatus>>,
    /// Last known status; kept on screen while a refresh runs.
    status: Option<WorkingStatus>,
    status_error: Option<String>,
    /// Selected file: (path, whether it is the staged side).
    selected: Option<(String, bool)>,
    diff: Option<Job<(String, bool, u64), FileDiff>>,
    message: String,
    action: Option<Job<(), Outcome>>,
    last_error: Option<String>,
    last_info: Option<String>,
    /// Closed folders, by (staged side, folder path).
    collapsed: HashSet<(bool, String)>,
}

impl WorktreeView {
    /// Start showing the working copy of `repo_path` (`None` for no repository
    /// or a bare one), forgetting the previous one.
    pub fn open(&mut self, repo_path: Option<PathBuf>) {
        *self = Self { repo_path, ..Self::default() };
        self.refresh();
    }

    pub fn status(&self) -> Option<&WorkingStatus> {
        self.status.as_ref()
    }

    pub fn repo_path(&self) -> Option<&Path> {
        self.repo_path.as_deref()
    }

    /// Re-read the status in the background.
    pub fn refresh(&mut self) {
        let Some(path) = self.repo_path.clone() else {
            return;
        };
        self.generation += 1;
        self.status_job = Some(Job::spawn(self.generation, move || worktree::status(&path)));
    }

    pub fn is_busy(&self) -> bool {
        self.action.as_ref().is_some_and(|job| matches!(job.state, JobState::Running(_)))
    }

    /// Advance background work. Returns an event when the history needs reloading.
    pub fn poll(&mut self, ctx: &egui::Context, handle: &gix::ThreadSafeRepository) -> Option<Event> {
        let mut event = None;

        if let Some(job) = self.status_job.as_mut() {
            job.poll(ctx);
            match &job.state {
                JobState::Done(_) => {
                    let job = self.status_job.take().expect("checked above");
                    if let JobState::Done(status) = job.state {
                        self.status = Some(status);
                        self.status_error = None;
                        self.fix_selection();
                    }
                }
                JobState::Failed(err) => {
                    self.status_error = Some(err.clone());
                    self.status_job = None;
                }
                JobState::Running(_) => {}
            }
        }

        if let Some(job) = self.action.as_mut() {
            job.poll(ctx);
            match &job.state {
                JobState::Running(_) => {}
                JobState::Failed(err) => {
                    // A failed git command may still have changed something; re-read.
                    self.last_error = Some(err.clone());
                    self.action = None;
                    self.refresh();
                }
                JobState::Done(outcome) => {
                    if let Outcome::Committed(summary) = outcome {
                        self.last_info = Some(format!("Committed {summary}"));
                        self.message.clear();
                        event = Some(Event::Committed);
                    }
                    self.action = None;
                    self.refresh();
                }
            }
        }

        self.sync_diff(ctx, handle);
        event
    }

    /// Keep the selection on a file that still exists; otherwise pick the first one.
    fn fix_selection(&mut self) {
        let Some(status) = &self.status else {
            return;
        };
        let still_there = self.selected.as_ref().is_some_and(|(path, staged)| {
            status.entries.iter().any(|e| &e.path == path && if *staged { e.is_staged() } else { e.is_unstaged() })
        });
        if !still_there {
            self.selected = status
                .unstaged()
                .next()
                .map(|e| (e.path.clone(), false))
                .or_else(|| status.staged().next().map(|e| (e.path.clone(), true)));
        }
    }

    fn sync_diff(&mut self, ctx: &egui::Context, handle: &gix::ThreadSafeRepository) {
        let (Some(status), Some((path, staged))) = (&self.status, &self.selected) else {
            self.diff = None;
            return;
        };
        let key = (path.clone(), *staged, self.generation);
        if self.diff.as_ref().is_none_or(|job| job.key != key) {
            let Some(entry) = status.entries.iter().find(|e| &e.path == path).cloned() else {
                return;
            };
            let handle = handle.clone();
            let staged = *staged;
            self.diff = Some(Job::spawn(key, move || worktree::entry_diff(&handle.to_thread_local(), &entry, staged)));
        }
        if let Some(job) = self.diff.as_mut() {
            job.poll(ctx);
        }
    }

    /// Run a git action in the background; the status is re-read when it ends.
    fn run(&mut self, work: impl FnOnce(&Path) -> anyhow::Result<Outcome> + Send + 'static) {
        let Some(path) = self.repo_path.clone() else {
            return;
        };
        if self.is_busy() {
            return;
        }
        self.last_error = None;
        self.last_info = None;
        self.action = Some(Job::spawn((), move || work(&path)));
    }

    /// The working-copy panel: file lists, stage buttons and the commit box.
    pub fn panel(&mut self, ui: &mut egui::Ui) {
        if self.repo_path.is_none() {
            ui.weak("This repository has no working copy.");
            return;
        }

        if let Some(err) = &self.status_error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
        let Some(status) = self.status.clone() else {
            ui.spinner();
            return;
        };

        let busy = self.is_busy();
        let list_height = ((ui.available_height() - 230.0) / 2.0).max(80.0);
        let mut stage_paths: Option<Vec<String>> = None;
        let mut unstage_paths: Option<Vec<String>> = None;
        let mut stage_everything = false;
        let mut unstage_everything = false;

        // Unstaged files.
        let unstaged: Vec<&StatusEntry> = status.unstaged().collect();
        ui.horizontal(|ui| {
            ui.strong(format!("Unstaged ({})", unstaged.len()));
            if self.status_job.is_some() {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!busy && !unstaged.is_empty(), egui::Button::new("Stage all")).clicked() {
                    stage_everything = true;
                }
            });
        });
        if let Some(clicked) = self.file_list(ui, "unstaged", &unstaged, false, busy, list_height) {
            stage_paths = Some(clicked.iter().map(|e| e.path.clone()).collect());
        }

        ui.add_space(6.0);

        // Staged files.
        let staged: Vec<&StatusEntry> = status.staged().collect();
        ui.horizontal(|ui| {
            ui.strong(format!("Staged ({})", staged.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!busy && !staged.is_empty(), egui::Button::new("Unstage all")).clicked() {
                    unstage_everything = true;
                }
            });
        });
        if let Some(clicked) = self.file_list(ui, "staged", &staged, true, busy, list_height) {
            // Unstaging a rename must also restore its source path.
            let paths = clicked.iter().flat_map(|e| std::iter::once(e.path.clone()).chain(e.orig_path.clone())).collect();
            unstage_paths = Some(paths);
        }

        ui.separator();

        // Commit box.
        ui.strong("Commit message");
        let edit = ui.add(
            egui::TextEdit::multiline(&mut self.message)
                .desired_rows(4)
                .desired_width(f32::INFINITY)
                .hint_text("Summary line\n\nOptional details"),
        );
        let ctrl_enter = edit.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
        let can_commit = !busy && !staged.is_empty() && !self.message.trim().is_empty();
        let mut commit_now = false;
        ui.horizontal(|ui| {
            let button = egui::Button::new(format!("Commit {} file{}", staged.len(), if staged.len() == 1 { "" } else { "s" }));
            if ui.add_enabled(can_commit, button).clicked() || (can_commit && ctrl_enter) {
                commit_now = true;
            }
            ui.weak(crate::shortcuts::cmd("Enter"));
            if busy {
                ui.spinner();
                ui.weak("Running git…");
            }
        });
        if let Some(err) = &self.last_error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
        if let Some(info) = &self.last_info {
            ui.weak(info);
        }

        if stage_everything {
            self.run(|p| worktree::stage_all(p).map(|_| Outcome::Changed));
        } else if unstage_everything {
            self.run(|p| worktree::unstage_all(p).map(|_| Outcome::Changed));
        } else if let Some(paths) = stage_paths {
            self.run(move |p| worktree::stage(p, &paths).map(|_| Outcome::Changed));
        } else if let Some(paths) = unstage_paths {
            self.run(move |p| worktree::unstage(p, &paths).map(|_| Outcome::Changed));
        } else if commit_now {
            let message = self.message.clone();
            self.run(move |p| worktree::commit(p, &message).map(Outcome::Committed));
        }
    }

    /// A virtualized folder tree of files. Clicking a file selects it for the
    /// diff and clicking a folder opens or closes it. The +/− button (or a
    /// double click on a file) stages or unstages that file, or everything
    /// below a folder; those entries are returned.
    fn file_list<'a>(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        entries: &[&'a StatusEntry],
        staged_side: bool,
        busy: bool,
        max_height: f32,
    ) -> Option<Vec<&'a StatusEntry>> {
        if entries.is_empty() {
            ui.weak("Nothing here.");
            return None;
        }
        let collapsed: HashSet<String> =
            self.collapsed.iter().filter(|(side, _)| *side == staged_side).map(|(_, key)| key.clone()).collect();
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        let rows = file_tree::rows(&paths, &collapsed);

        let mut toggled = None;
        let mut flip_folder = None;
        let row_height = ui.spacing().interact_size.y;
        let indent = 14.0;
        let symbol = if staged_side { "−" } else { "+" };
        ScrollArea::vertical()
            .id_salt(id)
            .max_height(max_height)
            .auto_shrink([false, true])
            .show_rows(ui, row_height, rows.len(), |ui, range| {
                for row in &rows[range] {
                    ui.horizontal(|ui| match row {
                        TreeRow::Folder { key, name, depth, files, expanded } => {
                            let tip = if staged_side { "Unstage folder" } else { "Stage folder" };
                            if ui.add_enabled(!busy, egui::Button::new(symbol).small()).on_hover_text(tip).clicked() {
                                toggled = Some(files.iter().map(|&i| entries[i]).collect());
                            }
                            ui.add_space(*depth as f32 * indent);
                            let (rect, arrow) = ui.allocate_exact_size(Vec2::new(12.0, row_height), Sense::click());
                            let color = ui.visuals().weak_text_color();
                            crate::picker::paint_arrow(ui.painter(), rect.center(), 8.0, *expanded, color);
                            let label = ui.add(egui::Label::new(format!("{} {name}", crate::icons::FOLDER)).sense(Sense::click()));
                            ui.weak(files.len().to_string());
                            if arrow.clicked() || label.clicked() {
                                flip_folder = Some(key.clone());
                            }
                        }
                        TreeRow::File { index, depth, name } => {
                            let entry = entries[*index];
                            let tip = if staged_side { "Unstage" } else { "Stage" };
                            if ui.add_enabled(!busy, egui::Button::new(symbol).small()).on_hover_text(tip).clicked() {
                                toggled = Some(vec![entry]);
                            }
                            ui.add_space(*depth as f32 * indent + 12.0);
                            let (letter, color) = entry_letter(entry, staged_side, Palette::of(ui.visuals()));
                            ui.colored_label(color, egui::RichText::new(letter).monospace());
                            let label = match &entry.orig_path {
                                Some(old) if staged_side => format!("{name} ← {old}"),
                                _ => name.clone(),
                            };
                            let selected = self.selected.as_ref().is_some_and(|(p, s)| p == &entry.path && *s == staged_side);
                            let response = ui.selectable_label(selected, label).on_hover_text(&entry.path);
                            if response.clicked() {
                                self.selected = Some((entry.path.clone(), staged_side));
                            }
                            if response.double_clicked() && !busy {
                                toggled = Some(vec![entry]);
                            }
                        }
                    });
                }
            });
        if let Some(key) = flip_folder {
            let key = (staged_side, key);
            if !self.collapsed.remove(&key) {
                self.collapsed.insert(key);
            }
        }
        toggled
    }


    /// The diff panel for the selected local change.
    pub fn diff_view(&self, ui: &mut egui::Ui) {
        let (Some(status), Some((path, staged))) = (&self.status, &self.selected) else {
            ui.weak("No local changes selected.");
            return;
        };
        let Some(entry) = status.entries.iter().find(|e| &e.path == path) else {
            return;
        };
        let (letter, color) = entry_letter(entry, *staged, Palette::of(ui.visuals()));
        let side = if *staged { "staged" } else { "unstaged" };
        let label = match &entry.orig_path {
            Some(old) if *staged => format!("{old} → {path}  ({side})"),
            _ => format!("{path}  ({side})"),
        };
        show_diff(ui, letter, color, &label, self.diff.as_ref().map(|job| &job.state), ("worktree-diff", path, *staged));
    }
}

/// Letter and colour for an entry on the staged or unstaged side.
fn entry_letter(entry: &StatusEntry, staged_side: bool, palette: &Palette) -> (&'static str, Color32) {
    if !staged_side {
        if entry.conflicted {
            return ("!", palette.deleted);
        }
        if entry.untracked {
            return ("?", palette.added);
        }
    }
    let kind = if staged_side { entry.staged } else { entry.unstaged };
    let kind = kind.unwrap_or(ChangeKind::Modified);
    (kind.letter(), palette.change(kind))
}
