//! The Stashes mode: the stash list, the selected stash's files and diff,
//! and the dialogs to stash and to drop. Git work is in `stash.rs`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, CornerRadius, FontId, Pos2, Rect, ScrollArea, Sense, Vec2};
use gix::ObjectId;

use crate::app::{Job, JobState, focus_outline, show_diff};
use crate::diff::{FileChange, FileDiff};
use crate::file_tree::{self, TreeRow};
use crate::icons;
use crate::nav::{self, ListView, NavKeys};
use crate::palette::Palette;
use crate::stash::{self, Include, Stash, StashOp};
use crate::{branches, git};


/// A git command started here.
enum Running {
    Push,
    Op(StashOp, String),
}

enum Dialog {
    /// "Stash changes": an optional message and what to take.
    Push { message: String, include: Include, focused: bool },
    /// Yes or no before dropping.
    Drop(Stash),
}

#[derive(Default)]
pub struct StashView {
    /// The repository's working folder; `None` for none or a bare one.
    path: Option<PathBuf>,
    stashes: Vec<Stash>,
    /// Reading the list failed.
    error: Option<String>,
    selected: Option<ObjectId>,
    list_view: ListView,
    changes: Option<Job<ObjectId, Vec<FileChange>>>,
    selected_file: Option<usize>,
    file_diff: Option<Job<(ObjectId, usize), FileDiff>>,
    collapsed: HashSet<String>,
    dialog: Option<Dialog>,
    job: Option<Job<Running, ()>>,
    /// The last command's result, shown above the list until dismissed.
    result: Option<Result<String, String>>,
}

impl StashView {
    /// Re-read the stash list (another repository forgets everything else).
    pub fn refresh(&mut self, repo: &gix::Repository) {
        let path = repo.workdir().map(Path::to_path_buf);
        if path != self.path {
            *self = StashView { path, ..StashView::default() };
        }
        match stash::list(repo) {
            Ok(list) => {
                self.stashes = list;
                self.error = None;
            }
            Err(err) => {
                self.stashes.clear();
                self.error = Some(format!("{err:#}"));
            }
        }
        if self.selected.is_none_or(|id| !self.stashes.iter().any(|s| s.id == id)) {
            self.selected = self.stashes.first().map(|s| s.id);
        }
    }

    /// Forget the repository (another one is being opened).
    pub fn clear(&mut self) {
        *self = StashView::default();
    }

    pub fn count(&self) -> usize {
        self.stashes.len()
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// A finished git command: returns true when the working copy may have
    /// changed, so the caller re-reads the status and this list.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let Some(job) = self.job.as_mut() else {
            return false;
        };
        job.poll(ctx);
        self.result = match &job.state {
            JobState::Running(_) => return false,
            JobState::Done(()) => Some(Ok(match &job.key {
                Running::Push => "Stashed".to_string(),
                Running::Op(op, name) => format!("{} {name}", op.done()),
            })),
            JobState::Failed(err) => Some(Err(err.clone())),
        };
        self.job = None;
        true
    }

    /// Load the selected stash's files and the selected file's diff.
    pub fn sync(&mut self, ctx: &egui::Context, handle: &gix::ThreadSafeRepository) {
        let Some(id) = self.selected else {
            self.changes = None;
            self.file_diff = None;
            return;
        };
        if self.changes.as_ref().is_none_or(|job| job.key != id) {
            let handle = handle.clone();
            self.changes = Some(Job::spawn(id, move || stash::changes(&handle.to_thread_local(), id)));
            self.selected_file = None;
            self.file_diff = None;
            self.collapsed.clear();
        }
        let changes = self.changes.as_mut().expect("set above");
        changes.poll(ctx);
        let Some(files) = changes.done() else {
            return;
        };
        if self.selected_file.is_none() && !files.is_empty() {
            self.selected_file = Some(0);
        }
        let Some(i) = self.selected_file else {
            return;
        };
        if self.file_diff.as_ref().is_none_or(|job| job.key != (id, i)) {
            let handle = handle.clone();
            let file = files[i].clone();
            self.file_diff = Some(Job::spawn((id, i), move || crate::diff::file_diff(&handle.to_thread_local(), &file)));
        }
        if let Some(job) = self.file_diff.as_mut() {
            job.poll(ctx);
        }
    }

    fn start(&mut self, running: Running, work: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.result = None;
        self.job = Some(Job::spawn(running, move || work(&path)));
    }

    fn start_op(&mut self, op: StashOp, stash: &Stash) {
        let (index, id) = (stash.index, stash.id);
        self.start(Running::Op(op, format!("stash@{{{index}}}")), move |path| stash::run(path, op, index, id));
    }

    /// The list, with "Stash changes…" and the last result above it.
    /// `can_write`: no other git command runs; `has_changes`: there is something to stash.
    pub fn list(&mut self, ui: &mut egui::Ui, nav: &NavKeys, can_write: bool, has_changes: bool, show_focus: bool) {
        let can_write = can_write && self.job.is_none();
        ui.horizontal(|ui| {
            let tip = if has_changes { "Put the working copy's changes aside" } else { "No changes to stash" };
            if ui.add_enabled(can_write && has_changes, egui::Button::new("Stash changes…")).on_hover_text(tip).clicked() {
                self.dialog = Some(Dialog::Push { message: String::new(), include: Include::Tracked, focused: false });
            }
            if let Some(job) = &self.job {
                ui.spinner();
                ui.label(match &job.key {
                    Running::Push => "Stashing…".to_string(),
                    Running::Op(op, name) => format!("{} {name}…", op.running()),
                });
            } else if let Some(result) = &self.result {
                let shown = match result {
                    Ok(done) => ui.label(format!("{} {done}", icons::CHECK)),
                    Err(err) => ui.colored_label(ui.visuals().error_fg_color, err.lines().next().unwrap_or_default()).on_hover_text(err),
                };
                if shown.interact(Sense::click()).on_hover_text("Click to dismiss").clicked() {
                    self.result = None;
                }
            }
        });
        ui.add_space(4.0);
        if let Some(err) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, err);
            return;
        }
        if self.stashes.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.weak("No stashes.");
                ui.weak("Stashing puts uncommitted changes aside, to bring back later.");
            });
            return;
        }

        // Arrow keys move the selection.
        let row_height = crate::fonts::row_height(ui.ctx(), crate::fonts::Row::History);
        let at = self.selected.and_then(|id| self.stashes.iter().position(|s| s.id == id));
        if let Some(row) = nav::list_target(at, self.stashes.len(), nav, self.list_view.page(row_height))
            && Some(row) != at
        {
            self.selected = Some(self.stashes[row].id);
            self.list_view.reveal(row, row_height);
        }

        let font = FontId::proportional(13.0);
        let mono = FontId::monospace(12.0);
        let text_color = ui.visuals().text_color();
        let weak_color = ui.visuals().weak_text_color();
        let selection = ui.visuals().selection.bg_fill;
        let hover = ui.visuals().widgets.hovered.weak_bg_fill;
        let now = now();
        let mut clicked = None;
        let mut menu = None;
        let mut scroll = ScrollArea::vertical().id_salt("stash_list").auto_shrink(false);
        if let Some(offset) = self.list_view.pending.take() {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        let output = scroll.show_rows(ui, row_height, self.stashes.len(), |ui, range| {
            for stash in &self.stashes[range] {
                let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_height), Sense::click());
                if response.clicked() || response.secondary_clicked() {
                    clicked = Some(stash.id);
                }
                response.context_menu(|ui| {
                    ui.add_enabled_ui(can_write, |ui| {
                        if let Some(op) = op_buttons(ui) {
                            menu = Some((op, stash.clone()));
                            ui.close();
                        }
                    });
                });
                let painter = ui.painter_at(rect);
                if self.selected == Some(stash.id) {
                    painter.rect_filled(rect, CornerRadius::ZERO, selection);
                } else if response.hovered() {
                    painter.rect_filled(rect, CornerRadius::ZERO, hover);
                }
                let cy = rect.center().y;
                let right = rect.right() - 8.0;
                let hash_x = right - 64.0;
                let age_x = hash_x - 110.0;
                let branch_x = age_x - 150.0;
                painter.text(Pos2::new(hash_x, cy), Align2::LEFT_CENTER, stash.id.to_hex_with_len(8).to_string(), mono.clone(), weak_color);
                painter.text(Pos2::new(age_x, cy), Align2::LEFT_CENTER, format!("{} ago", branches::relative_age(now, stash.time_seconds)), font.clone(), weak_color);
                let branch = stash.branch.as_deref().unwrap_or("detached");
                let branch_rect = Rect::from_x_y_ranges(branch_x..=age_x - 8.0, rect.y_range());
                painter.with_clip_rect(branch_rect).text(Pos2::new(branch_x, cy), Align2::LEFT_CENTER, format!("{} {branch}", icons::BRANCH), font.clone(), weak_color);
                let title_rect = Rect::from_x_y_ranges(rect.left() + 8.0..=branch_x - 12.0, rect.y_range());
                let index = format!("{} ", stash.index);
                let index_end = painter.text(Pos2::new(title_rect.left(), cy), Align2::LEFT_CENTER, &index, mono.clone(), weak_color).right();
                painter.with_clip_rect(title_rect).text(Pos2::new(index_end + 4.0, cy), Align2::LEFT_CENTER, &stash.title, font.clone(), text_color);
            }
        });
        self.list_view.offset = output.state.clamped_offset().y;
        self.list_view.height = output.inner_rect.height();
        if show_focus {
            focus_outline(ui, output.inner_rect);
        }
        if let Some(id) = clicked {
            self.selected = Some(id);
        }
        if let Some((op, stash)) = menu {
            self.ask_or_run(op, stash);
        }
    }

    fn ask_or_run(&mut self, op: StashOp, stash: Stash) {
        match op {
            StashOp::Drop => self.dialog = Some(Dialog::Drop(stash)),
            _ => self.start_op(op, &stash),
        }
    }

    /// The selected stash: what it is, Apply / Pop / Drop, and its files.
    pub fn details(&mut self, ui: &mut egui::Ui, can_write: bool) {
        let Some(stash) = self.selected.and_then(|id| self.stashes.iter().find(|s| s.id == id)).cloned() else {
            ui.weak(if self.stashes.is_empty() { "" } else { "Select a stash." });
            return;
        };
        ui.add(egui::Label::new(egui::RichText::new(&stash.title).strong().size(15.0)).wrap());
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(format!("stash@{{{}}}", stash.index));
            ui.weak("·");
            ui.weak(match &stash.branch {
                Some(branch) => format!("on {branch}"),
                None => "on a detached HEAD".to_string(),
            });
            ui.weak("·");
            ui.weak(format!("{} ago", branches::relative_age(now(), stash.time_seconds)))
                .on_hover_text(git::format_time(stash.time_seconds, stash.time_offset));
        });
        let hash = egui::RichText::new(stash.id.to_hex_with_len(8).to_string()).monospace().weak();
        if ui.add(egui::Label::new(hash).sense(Sense::click())).on_hover_text(format!("{}\nClick to copy", stash.id)).clicked() {
            ui.ctx().copy_text(stash.id.to_string());
        }
        ui.add_space(6.0);
        let picked = ui
            .add_enabled_ui(can_write && self.job.is_none(), |ui| ui.horizontal(op_buttons).inner)
            .inner;
        if let Some(op) = picked {
            self.ask_or_run(op, stash.clone());
        }
        ui.add_space(4.0);
        ui.separator();

        let mut clicked_file = None;
        let mut flip = None;
        match self.changes.as_ref().map(|job| &job.state) {
            None | Some(JobState::Running(_)) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Reading the stash…");
                });
            }
            Some(JobState::Failed(err)) => {
                ui.colored_label(ui.visuals().error_fg_color, err);
            }
            Some(JobState::Done(files)) => {
                ui.horizontal(|ui| {
                    ui.strong("Files");
                    ui.weak(files.len().to_string());
                });
                let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
                let rows = file_tree::rows(&paths, &self.collapsed);
                let row_height = crate::fonts::row_height(ui.ctx(), crate::fonts::Row::File { base: ui.spacing().interact_size.y });
                let indent = 14.0;
                ScrollArea::vertical().id_salt("stash_files").auto_shrink(false).show_rows(ui, row_height, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        ui.horizontal(|ui| match row {
                            TreeRow::Folder { key, name, depth, files: below, expanded } => {
                                ui.add_space(*depth as f32 * indent);
                                let (rect, arrow) = ui.allocate_exact_size(Vec2::new(12.0, row_height), Sense::click());
                                crate::picker::paint_arrow(ui.painter(), rect.center(), 8.0, *expanded, ui.visuals().weak_text_color());
                                let label = ui.selectable_label(false, format!("{} {name}", icons::FOLDER));
                                ui.weak(below.len().to_string());
                                if arrow.clicked() || label.clicked() {
                                    flip = Some(key.clone());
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
                                if ui.selectable_label(self.selected_file == Some(*index), label).on_hover_text(&file.path).clicked() {
                                    clicked_file = Some(*index);
                                }
                            }
                        });
                    }
                });
            }
        }
        if let Some(key) = flip
            && !self.collapsed.remove(&key)
        {
            self.collapsed.insert(key);
        }
        if clicked_file.is_some() {
            self.selected_file = clicked_file;
        }
    }

    pub fn diff_view(&self, ui: &mut egui::Ui) {
        let files = self.changes.as_ref().and_then(Job::done);
        let (Some(files), Some(i)) = (files, self.selected_file) else {
            ui.weak(if self.stashes.is_empty() { "" } else { "Select a stash and a file to see its diff." });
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
            ("stash_diff", self.selected, i),
        );
    }

    /// The "Stash changes" and "Drop" dialogs.
    pub fn dialogs(&mut self, ctx: &egui::Context, can_write: bool) {
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        let mut confirmed = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("stash_dialog")).show(ctx, |ui| {
            ui.set_width(420.0);
            match dialog {
                Dialog::Push { message, include, focused } => {
                    ui.heading("Stash changes");
                    ui.add_space(8.0);
                    let edit = ui.add(egui::TextEdit::singleline(message).hint_text("Message (optional)").desired_width(f32::INFINITY));
                    if !*focused {
                        edit.request_focus();
                        *focused = true;
                    }
                    ui.add_space(6.0);
                    for option in Include::ALL {
                        ui.radio_value(include, option, option.label());
                    }
                    ui.add_space(10.0);
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        confirmed = ui.button("Stash").clicked() || enter;
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                }
                Dialog::Drop(stash) => {
                    ui.heading("Drop stash");
                    ui.add_space(6.0);
                    ui.label(format!("Delete stash@{{{}}} \"{}\"? Its changes are lost.", stash.index, stash.title));
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        confirmed = ui.button("Drop").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                }
            }
        });
        if modal.should_close() || cancel {
            self.dialog = None;
            return;
        }
        if confirmed && can_write && self.job.is_none() {
            match self.dialog.take().expect("checked above") {
                Dialog::Push { message, include, .. } => self.start(Running::Push, move |path| stash::push(path, &message, include)),
                Dialog::Drop(stash) => self.start_op(StashOp::Drop, &stash),
            }
        }
    }
}

/// Apply, Pop and Drop…, in a row or a menu.
fn op_buttons(ui: &mut egui::Ui) -> Option<StashOp> {
    let mut picked = None;
    if ui.button("Apply").on_hover_text("Put the changes back and keep the stash").clicked() {
        picked = Some(StashOp::Apply);
    }
    if ui.button("Pop").on_hover_text("Put the changes back and drop the stash").clicked() {
        picked = Some(StashOp::Pop);
    }
    if ui.button("Drop…").on_hover_text("Delete the stash").clicked() {
        picked = Some(StashOp::Drop);
    }
    picked
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
