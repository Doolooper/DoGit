//! egui view of the working copy: unstaged and staged files, the commit box,
//! and the diff of the selected local change.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, ScrollArea, Sense, Vec2};

use crate::app::{Job, JobState, WorktreeKeys, focus_outline, show_diff};
use crate::palette::Palette;
use crate::diff::{ChangeKind, FileDiff};
use crate::file_tree::{self, TreeRow};
use crate::nav::{self, ListView, NavKeys, TreeCursor, TreeMove};
use crate::shortcuts::{Action, Keymap};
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
    /// Keyboard cursor on a folder, by (staged side, folder path); on a file it is `selected`.
    folder_cursor: Option<(bool, String)>,
    /// Scroll positions of the unstaged and staged lists.
    views: [ListView; 2],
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
    /// `focus` is the list with the arrow keys (`true` for staged); `keys` are
    /// this frame's list keys and actions. Returns the list clicked, if any.
    pub fn panel(&mut self, ui: &mut egui::Ui, keys: &WorktreeKeys, focus: Option<bool>, show_focus: bool, keymap: &Keymap) -> Option<bool> {
        if self.repo_path.is_none() {
            ui.weak("This repository has no working copy.");
            return None;
        }

        if let Some(err) = &self.status_error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
        let Some(status) = self.status.clone() else {
            ui.spinner();
            return None;
        };
        let pressed = |action: Action| keys.actions.contains(&action);
        let mut clicked_side = None;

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
                let button = ui.add_enabled(!busy && !unstaged.is_empty(), egui::Button::new("Stage all"));
                if button.on_hover_text(keymap.tip("Stage everything", Action::StageAll)).clicked() {
                    stage_everything = true;
                }
            });
        });
        let list_keys = ListKeys {
            nav: if focus == Some(false) { keys.nav } else { NavKeys::default() },
            toggle: pressed(Action::Stage),
            outline: show_focus && focus == Some(false),
        };
        let (toggled, clicked) = self.file_list(ui, "unstaged", &unstaged, false, busy, list_height, &list_keys, keymap);
        if let Some(entries) = toggled {
            stage_paths = Some(entries.iter().map(|e| e.path.clone()).collect());
        }
        if clicked {
            clicked_side = Some(false);
        }
        if pressed(Action::StageAll) && !busy && !unstaged.is_empty() {
            stage_everything = true;
        }

        ui.add_space(6.0);

        // Staged files.
        let staged: Vec<&StatusEntry> = status.staged().collect();
        ui.horizontal(|ui| {
            ui.strong(format!("Staged ({})", staged.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = ui.add_enabled(!busy && !staged.is_empty(), egui::Button::new("Unstage all"));
                if button.on_hover_text(keymap.tip("Unstage everything", Action::UnstageAll)).clicked() {
                    unstage_everything = true;
                }
            });
        });
        let list_keys = ListKeys {
            nav: if focus == Some(true) { keys.nav } else { NavKeys::default() },
            toggle: pressed(Action::Unstage),
            outline: show_focus && focus == Some(true),
        };
        let (toggled, clicked) = self.file_list(ui, "staged", &staged, true, busy, list_height, &list_keys, keymap);
        if let Some(entries) = toggled {
            // Unstaging a rename must also restore its source path.
            let paths = entries.iter().flat_map(|e| std::iter::once(e.path.clone()).chain(e.orig_path.clone())).collect();
            unstage_paths = Some(paths);
        }
        if clicked {
            clicked_side = Some(true);
        }
        if pressed(Action::UnstageAll) && !busy && !staged.is_empty() {
            unstage_everything = true;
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
        let _ = edit;
        let commit_key = pressed(Action::Commit);
        let can_commit = !busy && !staged.is_empty() && !self.message.trim().is_empty();
        let mut commit_now = false;
        ui.horizontal(|ui| {
            let button = egui::Button::new(format!("Commit {} file{}", staged.len(), if staged.len() == 1 { "" } else { "s" }));
            if ui.add_enabled(can_commit, button).clicked() || (can_commit && commit_key) {
                commit_now = true;
            }
            if let Some(key) = keymap.label(Action::Commit) {
                ui.weak(key);
            }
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
        clicked_side
    }

    /// A virtualized folder tree of files. Clicking a file selects it for the
    /// diff and clicking a folder opens or closes it. The +/− button (or a
    /// double click on a file, or the stage/unstage key) stages or unstages
    /// that file, or everything below a folder; those entries are returned,
    /// with whether the list was clicked.
    #[allow(clippy::too_many_arguments)]
    fn file_list<'a>(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        entries: &[&'a StatusEntry],
        staged_side: bool,
        busy: bool,
        max_height: f32,
        keys: &ListKeys,
        keymap: &Keymap,
    ) -> (Option<Vec<&'a StatusEntry>>, bool) {
        if entries.is_empty() {
            ui.weak("Nothing here.");
            return (None, false);
        }
        let collapsed: HashSet<String> =
            self.collapsed.iter().filter(|(side, _)| *side == staged_side).map(|(_, key)| key.clone()).collect();
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        let rows = file_tree::rows(&paths, &collapsed);

        let mut toggled = None;
        let mut flip_folder = None;
        let mut clicked = false;
        let row_height = ui.spacing().interact_size.y;
        let indent = 14.0;
        let symbol = if staged_side { "−" } else { "+" };
        let view = staged_side as usize;

        // Keyboard: move the cursor, open or close folders, stage or unstage.
        let mut cursor = self.cursor(entries, staged_side);
        match nav::tree_move(&rows, cursor.as_ref(), &keys.nav, self.views[view].page(row_height)) {
            TreeMove::Select(to) => {
                if let Some(row) = to.row_in(&rows) {
                    self.views[view].reveal(row, row_height);
                }
                self.set_cursor(entries, staged_side, &to);
                cursor = Some(to);
            }
            TreeMove::Toggle(key) => flip_folder = Some(key),
            TreeMove::None => {}
        }
        if keys.toggle && !busy
            && let Some(at) = cursor.as_ref().and_then(|c| c.row_in(&rows))
        {
            toggled = Some(match &rows[at] {
                TreeRow::Folder { files, .. } => files.iter().map(|&i| entries[i]).collect(),
                TreeRow::File { index, .. } => vec![entries[*index]],
            });
            // Keep the cursor in this list: on the next file after the ones that leave.
            let leaving: HashSet<usize> = match &rows[at] {
                TreeRow::Folder { files, .. } => files.iter().copied().collect(),
                TreeRow::File { index, .. } => HashSet::from([*index]),
            };
            let stays = |row: &&TreeRow| matches!(row, TreeRow::File { index, .. } if !leaving.contains(index));
            let next = rows[at..].iter().find(stays).or_else(|| rows[..at].iter().rev().find(stays));
            match next {
                Some(row) => self.set_cursor(entries, staged_side, &TreeCursor::of(row)),
                None => self.folder_cursor = None,
            }
        }

        let mut scroll = ScrollArea::vertical().id_salt(id).max_height(max_height).auto_shrink([false, true]);
        if let Some(offset) = self.views[view].pending.take() {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        let output = scroll.show_rows(ui, row_height, rows.len(), |ui, range| {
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
                        let on_cursor = cursor.as_ref() == Some(&TreeCursor::Folder(key.clone()));
                        let label = ui.selectable_label(on_cursor, format!("{} {name}", crate::icons::FOLDER));
                        ui.weak(files.len().to_string());
                        if arrow.clicked() || label.clicked() {
                            flip_folder = Some(key.clone());
                            self.folder_cursor = Some((staged_side, key.clone()));
                            clicked = true;
                        }
                    }
                    TreeRow::File { index, depth, name } => {
                        let entry = entries[*index];
                        let tip = if staged_side { keymap.tip("Unstage", Action::Unstage) } else { keymap.tip("Stage", Action::Stage) };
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
                        let on_cursor = cursor.as_ref() == Some(&TreeCursor::File(*index));
                        let response = ui.selectable_label(on_cursor, label).on_hover_text(&entry.path);
                        if response.clicked() {
                            self.selected = Some((entry.path.clone(), staged_side));
                            self.folder_cursor = None;
                            clicked = true;
                        }
                        if response.double_clicked() && !busy {
                            toggled = Some(vec![entry]);
                        }
                    }
                });
            }
        });
        self.views[view].offset = output.state.clamped_offset().y;
        self.views[view].height = output.inner_rect.height();
        if keys.outline {
            focus_outline(ui, output.inner_rect);
        }
        if let Some(key) = flip_folder {
            let key = (staged_side, key);
            if !self.collapsed.remove(&key) {
                self.collapsed.insert(key);
            }
        }
        (toggled, clicked)
    }

    /// The keyboard cursor in one list: a folder, or the selected file if it is on this side.
    fn cursor(&self, entries: &[&StatusEntry], staged_side: bool) -> Option<TreeCursor> {
        if let Some((side, key)) = &self.folder_cursor
            && *side == staged_side
        {
            return Some(TreeCursor::Folder(key.clone()));
        }
        let (path, side) = self.selected.as_ref()?;
        if *side != staged_side {
            return None;
        }
        entries.iter().position(|e| &e.path == path).map(TreeCursor::File)
    }

    fn set_cursor(&mut self, entries: &[&StatusEntry], staged_side: bool, to: &TreeCursor) {
        match to {
            TreeCursor::Folder(key) => self.folder_cursor = Some((staged_side, key.clone())),
            TreeCursor::File(i) => {
                self.folder_cursor = None;
                self.selected = Some((entries[*i].path.clone(), staged_side));
            }
        }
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

/// Keys for one file list this frame.
struct ListKeys {
    nav: NavKeys,
    /// The stage (or unstage) key was pressed.
    toggle: bool,
    /// Draw the focus outline.
    outline: bool,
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
