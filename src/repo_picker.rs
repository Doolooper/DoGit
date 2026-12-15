//! The repository window (Ctrl+O): pinned and recent repositories, search,
//! the system folder picker, and opening a pasted path. The list itself is
//! kept by `repos.rs`; this file only draws and handles input.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, CornerRadius, FontId, Pos2, Rect, ScrollArea, Sense, Vec2};

use crate::app::Job;
use crate::fuzzy::fuzzy_match;
use crate::picker;
use crate::repos::{self, RepoList};
use crate::shortcuts::cmd;

pub enum RepoEvent {
    Open(PathBuf),
}

#[derive(Clone, PartialEq)]
enum Row {
    Header(&'static str),
    /// The search text is a folder: offer to open it.
    OpenPath(PathBuf),
    Repo { path: PathBuf, pinned: bool, exists: bool, highlight: Vec<usize> },
}

#[derive(Clone, PartialEq)]
enum Pick {
    OpenPath,
    Repo(PathBuf),
}

pub struct RepoPicker {
    pub list: RepoList,
    open: bool,
    query: String,
    pick: Option<Pick>,
    reveal: bool,
    scroll_offset: f32,
    /// Each repository's checked-out branch, read in the background when the window opens.
    branches: Option<Job<(), HashMap<PathBuf, Option<String>>>>,
    error: Option<String>,
}

impl RepoPicker {
    pub fn new(list: RepoList) -> Self {
        Self { list, open: false, query: String::new(), pick: None, reveal: false, scroll_offset: 0.0, branches: None, error: None }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, current: Option<&Path>) {
        self.open = true;
        self.query.clear();
        self.error = None;
        self.reveal = true;
        self.pick = current.map(|p| Pick::Repo(p.to_path_buf()));
        let paths: Vec<PathBuf> = self.list.pinned.iter().chain(&self.list.recent).cloned().collect();
        self.branches = Some(Job::spawn((), move || {
            Ok(paths.into_iter().map(|p| {
                let branch = repos::current_branch(&p);
                (p, branch)
            }).collect())
        }));
    }

    pub fn close(&mut self) {
        self.open = false;
        self.branches = None;
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let query = self.query.trim();
        if !query.is_empty() {
            let typed = PathBuf::from(query);
            if typed.is_absolute() && typed.is_dir() {
                rows.push(Row::OpenPath(typed));
            }
        }
        for (title, paths, pinned) in [("Pinned", &self.list.pinned, true), ("Recent", &self.list.recent, false)] {
            let mut hits: Vec<(i32, Row)> = paths
                .iter()
                .filter_map(|p| {
                    let m = fuzzy_match(query, &p.to_string_lossy())?;
                    Some((m.score, Row::Repo { path: p.clone(), pinned, exists: p.is_dir(), highlight: m.positions }))
                })
                .collect();
            if hits.is_empty() {
                continue;
            }
            if !query.is_empty() {
                // Stable sort: equal scores keep pinned / recency order.
                hits.sort_by_key(|a| std::cmp::Reverse(a.0));
            }
            rows.push(Row::Header(title));
            rows.extend(hits.into_iter().map(|(_, row)| row));
        }
        rows
    }

    fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let pick = self.pick.as_ref()?;
        rows.iter().position(|row| match (row, pick) {
            (Row::OpenPath(_), Pick::OpenPath) => true,
            (Row::Repo { path, .. }, Pick::Repo(p)) => repos::same_path(path, p),
            _ => false,
        })
    }

    fn select(&mut self, rows: &[Row], i: usize) {
        self.pick = match rows.get(i) {
            Some(Row::OpenPath(_)) => Some(Pick::OpenPath),
            Some(Row::Repo { path, .. }) => Some(Pick::Repo(path.clone())),
            _ => None,
        };
        self.reveal = true;
    }

    /// `shortcut` is the key that opens this window, shown in its corner.
    pub fn show(&mut self, ctx: &egui::Context, current: Option<&Path>, shortcut: Option<String>) -> Option<RepoEvent> {
        if !self.open {
            return None;
        }
        let row_height = picker::row_height(ctx);
        if let Some(job) = &mut self.branches {
            job.poll(ctx);
        }
        let mut rows = self.rows();
        let page = (picker::list_height(ctx) / row_height) as i32 - 1;
        let keys = picker::take_keys(ctx, self.query.is_empty(), page);
        let mut event = None;
        let mut close = false;

        let selectable = |rows: &[Row], i: usize| match &rows[i] {
            Row::Header(_) => false,
            Row::OpenPath(_) => true,
            Row::Repo { exists, .. } => *exists,
        };
        let selected = self.selected_index(&rows);
        if keys.step != 0 || keys.home || keys.end || selected.is_none_or(|i| !selectable(&rows, i)) {
            let moved = picker::move_selection(selected.unwrap_or(0), rows.len(), &keys, |i| selectable(&rows, i));
            self.select(&rows, moved);
        }
        if keys.enter {
            event = self.activate(&rows);
        }
        if keys.ctrl_p {
            self.toggle_pin_selected(&rows);
        }
        if keys.delete {
            self.remove_selected(&rows);
        }
        if keys.escape {
            if self.query.is_empty() {
                close = true;
            } else {
                self.query.clear();
            }
        }
        if keys.ctrl_p || keys.delete {
            rows = self.rows();
        }

        let modal = egui::Modal::new(egui::Id::unique("repo_picker")).show(ctx, |ui| {
            ui.set_width(picker::WIDTH);
            ui.horizontal(|ui| {
                ui.heading("Repositories");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Add…").on_hover_text("Choose a folder with a Git repository").clicked() {
                        match pick_folder() {
                            Ok(Some(root)) => event = Some(RepoEvent::Open(root)),
                            Ok(None) => {}
                            Err(err) => self.error = Some(err),
                        }
                    }
                    if let Some(key) = &shortcut {
                        ui.weak(key);
                    }
                });
            });
            ui.add_space(4.0);
            let before = self.query.clone();
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(format!("{} Search, or paste a folder path", crate::icons::SEARCH))
                    .desired_width(f32::INFINITY),
            );
            search.request_focus();
            if self.query != before {
                rows = self.rows();
                self.pick = None;
                if let Some(i) = (0..rows.len()).find(|&i| selectable(&rows, i)) {
                    self.select(&rows, i);
                }
            }
            ui.add_space(6.0);
            if let Some(e) = self.list(ui, &rows, current) {
                event = Some(e);
            }
            ui.add_space(4.0);
            if let Some(err) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, err);
            } else {
                ui.weak(format!("Enter open · {} pin · Del remove from list · Esc close", cmd("P")));
            }
        });
        if modal.backdrop_response.clicked() {
            close = true;
        }
        if event.is_some() || close {
            self.close();
        }
        event
    }

    fn activate(&mut self, rows: &[Row]) -> Option<RepoEvent> {
        match rows.get(self.selected_index(rows)?)? {
            Row::OpenPath(path) => match repo_root(path) {
                Ok(root) => Some(RepoEvent::Open(root)),
                Err(err) => {
                    self.error = Some(err);
                    None
                }
            },
            Row::Repo { path, exists: true, .. } => Some(RepoEvent::Open(path.clone())),
            _ => None,
        }
    }

    fn toggle_pin_selected(&mut self, rows: &[Row]) {
        if let Some(Row::Repo { path, pinned, .. }) = self.selected_index(rows).and_then(|i| rows.get(i)) {
            if *pinned {
                self.list.unpin(path);
            } else {
                self.list.pin(path);
            }
        }
    }

    fn remove_selected(&mut self, rows: &[Row]) {
        if let Some(i) = self.selected_index(rows)
            && let Row::Repo { path, pinned: false, .. } = &rows[i]
        {
            self.list.remove(path);
            // Keep a selection on the row that moved into its place.
            let rows = self.rows();
            self.pick = None;
            let next = (i.min(rows.len().saturating_sub(1))..rows.len()).chain((0..i).rev()).find(|&j| matches!(rows[j], Row::Repo { exists: true, .. }));
            if let Some(j) = next {
                self.select(&rows, j);
            }
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, rows: &[Row], current: Option<&Path>) -> Option<RepoEvent> {
        let row_height = picker::row_height(ui.ctx());
        let height = picker::list_height(ui.ctx()).min(row_height * 16.0);
        if rows.is_empty() {
            ui.allocate_ui(Vec2::new(ui.available_width(), row_height * 3.0), |ui| {
                ui.set_min_height(row_height * 3.0);
                ui.weak(if self.query.trim().is_empty() {
                    "No repositories yet. Use Add… or paste a folder path above."
                } else {
                    "No repository matches."
                });
            });
            return None;
        }
        let selected = self.selected_index(rows);
        let mut scroll = ScrollArea::vertical().auto_shrink([false, true]).max_height(height);
        if self.reveal {
            self.reveal = false;
            if let Some(offset) = selected.and_then(|i| crate::nav::scroll_into_view(i, row_height, self.scroll_offset, height)) {
                scroll = scroll.vertical_scroll_offset(offset);
            }
        }
        let branches = self.branches.as_ref().and_then(Job::done);
        let visuals = ui.visuals().clone();
        let font = FontId::proportional(14.0);
        let small = FontId::proportional(12.5);
        let mut clicked = None;
        let mut open = None;
        let mut toggle_pin = None;
        let mut remove = None;

        let output = scroll.show_rows(ui, row_height, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let row = &rows[i];
                let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_height), Sense::click());
                let painter = ui.painter_at(rect);
                let cy = rect.center().y;
                if let Row::Header(title) = row {
                    painter.text(
                        Pos2::new(rect.left() + 4.0, rect.bottom() - 6.0),
                        Align2::LEFT_BOTTOM,
                        title.to_uppercase(),
                        FontId::proportional(11.5),
                        visuals.weak_text_color(),
                    );
                    continue;
                }
                let enabled = !matches!(row, Row::Repo { exists: false, .. });
                if selected == Some(i) {
                    painter.rect_filled(rect, CornerRadius::same(3), visuals.selection.bg_fill);
                } else if response.hovered() && enabled {
                    painter.rect_filled(rect, CornerRadius::same(3), visuals.widgets.hovered.weak_bg_fill);
                }
                if enabled && response.clicked() {
                    clicked = Some(i);
                }
                if enabled && response.double_clicked() {
                    open = Some(i);
                }
                let x = rect.left() + 28.0;
                match row {
                    Row::Header(_) => {}
                    Row::OpenPath(path) => {
                        painter.text(Pos2::new(x, cy), Align2::LEFT_CENTER, format!("Open {}", path.display()), font.clone(), visuals.strong_text_color());
                    }
                    Row::Repo { path, pinned, exists, highlight } => {
                        let hovered = response.hovered() || ui.rect_contains_pointer(rect);
                        let text = if *exists { visuals.text_color() } else { visuals.weak_text_color() };
                        let is_current = current.is_some_and(|c| repos::same_path(c, path));
                        if *pinned || hovered {
                            let pin = Rect::from_center_size(Pos2::new(rect.left() + 14.0, cy), Vec2::splat(20.0));
                            let tip = format!("{} ({})", if *pinned { "Unpin" } else { "Pin" }, cmd("P"));
                            let label = egui::Button::new(egui::RichText::new(crate::icons::PIN).size(12.0).color(if *pinned { visuals.strong_text_color() } else { visuals.weak_text_color() })).frame(false);
                            if ui.put(pin, label).on_hover_text(tip).clicked() {
                                toggle_pin = Some(path.clone());
                            }
                        }
                        let name = repos::display_name(path);
                        let name_galley = painter.layout_no_wrap(name, font.clone(), if *exists { visuals.strong_text_color() } else { text });
                        let name_w = name_galley.size().x;
                        painter.galley(Pos2::new(x, cy - name_galley.size().y / 2.0), name_galley, text);

                        // Right side: branch, current marker, remove button.
                        let mut right = rect.right() - 8.0;
                        if !*pinned && hovered {
                            let x_rect = Rect::from_center_size(Pos2::new(right - 8.0, cy), Vec2::splat(18.0));
                            if ui.put(x_rect, egui::Button::new("×").frame(false)).on_hover_text("Remove from the list (Del)").clicked() {
                                remove = Some(path.clone());
                            }
                            right -= 22.0;
                        }
                        if is_current {
                            painter.circle_filled(Pos2::new(right - 4.0, cy), 3.5, visuals.selection.stroke.color);
                            right -= 16.0;
                        }
                        let branch = if *exists {
                            branches.and_then(|b| b.get(path)).cloned().flatten().unwrap_or_default()
                        } else {
                            "not found".to_string()
                        };
                        let branch_galley = painter.layout_no_wrap(branch, small.clone(), visuals.weak_text_color());
                        let branch_w = branch_galley.size().x.min(160.0);
                        let branch_rect = Rect::from_x_y_ranges(right - branch_w..=right, rect.y_range());
                        painter
                            .with_clip_rect(branch_rect)
                            .galley(Pos2::new(right - branch_w, cy - branch_galley.size().y / 2.0), branch_galley, visuals.weak_text_color());

                        let path_x = x + name_w + 12.0;
                        let path_clip = Rect::from_x_y_ranges(path_x..=right - branch_w - 12.0, rect.y_range());
                        let job = picker::highlighted(&path.display().to_string(), highlight, &small, visuals.weak_text_color(), visuals.strong_text_color());
                        let galley = painter.layout_job(job);
                        painter.with_clip_rect(path_clip).galley(Pos2::new(path_x, cy - galley.size().y / 2.0), galley, visuals.weak_text_color());
                    }
                }
            }
        });
        self.scroll_offset = output.state.clamped_offset().y;

        if let Some(path) = toggle_pin {
            if self.list.is_pinned(&path) {
                self.list.unpin(&path);
            } else {
                self.list.pin(&path);
            }
            return None;
        }
        if let Some(path) = remove {
            self.list.remove(&path);
            return None;
        }
        if let Some(i) = clicked {
            self.select(rows, i);
            self.reveal = false;
        }
        if let Some(i) = open {
            self.select(rows, i);
            return self.activate(rows);
        }
        None
    }
}

/// Ask for a folder with the system dialog. `Ok(None)` when cancelled.
fn pick_folder() -> Result<Option<PathBuf>, String> {
    match rfd::FileDialog::new().set_title("Add repository").pick_folder() {
        Some(folder) => repo_root(&folder).map(Some),
        None => Ok(None),
    }
}

/// The top folder of the repository containing `path`.
fn repo_root(path: &Path) -> Result<PathBuf, String> {
    let repo = gix::discover(path).map_err(|_| format!("Not a Git repository: {}", path.display()))?;
    let root = repo.workdir().unwrap_or_else(|| repo.git_dir());
    Ok(repos::normalize(root))
}
