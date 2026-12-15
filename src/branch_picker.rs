//! The branch window (Ctrl+B): branches and tags as a tree by `/`, fuzzy
//! search, checkout and "show in history". The lists and checkout logic are
//! in `branches.rs`; this file only draws and handles input.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui::{self, Align2, CornerRadius, FontId, Pos2, Rect, ScrollArea, Sense, Vec2};
use gix::ObjectId;

use crate::app::{Job, JobState};
use crate::branches::{self, Catalog, Checkout, Row};
use crate::git::RepoData;
use crate::picker;
use crate::shortcuts::cmd;

pub enum BranchEvent {
    /// A checkout finished: reload history and status.
    CheckedOut,
    /// Select this commit in the history.
    Show(ObjectId),
}

/// Identifies a row across rebuilds of the row list.
#[derive(Clone, PartialEq)]
enum Pick {
    Folder(String),
    Ref(usize, usize),
}

#[derive(Default)]
pub struct BranchPicker {
    open: bool,
    repo_path: PathBuf,
    catalog: Option<Catalog>,
    query: String,
    /// Expanded folders, kept per repository while the app runs.
    expanded: HashMap<PathBuf, HashSet<String>>,
    /// Rows for the current query and expanded set; rebuilt when either changes.
    rows: Vec<Row>,
    rows_for: Option<(String, u64)>,
    expanded_version: u64,
    pick: Option<Pick>,
    /// Bring the selection into view on the next frame.
    reveal: bool,
    scroll_offset: f32,
    /// A tag checkout waiting for a second Enter.
    confirm: Option<(usize, usize)>,
    job: Option<Job<(), ()>>,
    error: Option<String>,
    now: i64,
}

impl BranchPicker {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the window for the loaded repository, with the current branch selected.
    pub fn open(&mut self, repo: &RepoData) {
        let catalog = Catalog::new(repo);
        let expanded = self.expanded.entry(repo.path.clone()).or_insert_with(|| catalog.default_expanded());
        self.pick = catalog.head().map(|(s, i)| {
            expanded.extend(catalog.ancestor_keys(s, i));
            Pick::Ref(s, i)
        });
        self.repo_path = repo.path.clone();
        self.catalog = Some(catalog);
        self.query.clear();
        self.rows_for = None;
        self.expanded_version += 1;
        self.reveal = true;
        self.confirm = None;
        self.job = None;
        self.error = None;
        self.now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        self.open = true;
    }

    /// Open the window with the ref named `full` (as git knows it) selected and its folders expanded.
    pub fn open_at(&mut self, repo: &RepoData, full: &str) {
        self.open(repo);
        let Some(catalog) = &self.catalog else {
            return;
        };
        let found = catalog
            .sections
            .iter()
            .enumerate()
            .find_map(|(s, section)| section.refs.iter().position(|r| r.full == full).map(|i| (s, i)));
        if let Some((s, i)) = found {
            let keys = catalog.ancestor_keys(s, i);
            self.expanded.entry(self.repo_path.clone()).or_default().extend(keys);
            self.expanded_version += 1;
            self.pick = Some(Pick::Ref(s, i));
            self.reveal = true;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.catalog = None;
        self.rows.clear();
        self.rows_for = None;
    }

    /// `shortcut` is the key that opens this window, shown in its corner.
    pub fn show(&mut self, ctx: &egui::Context, shortcut: Option<String>) -> Option<BranchEvent> {
        if !self.open {
            return None;
        }
        let row_height = picker::row_height(ctx);
        // A running checkout: wait for it, ignore input.
        if let Some(job) = &mut self.job {
            job.poll(ctx);
            match &job.state {
                JobState::Running(_) => {}
                JobState::Done(()) => {
                    self.close();
                    return Some(BranchEvent::CheckedOut);
                }
                JobState::Failed(err) => {
                    self.error = Some(err.clone());
                    self.job = None;
                }
            }
        }
        let busy = self.job.is_some();

        self.refresh_rows();
        let page = (picker::list_height(ctx) / row_height) as i32 - 1;
        let keys = if busy { picker::Keys::default() } else { picker::take_keys(ctx, self.query.is_empty(), page) };
        let mut event = None;
        let mut close = false;

        // Keyboard: move, fold, act.
        let selected = self.selected_index();
        let moved = picker::move_selection(selected.unwrap_or(0), self.rows.len(), &keys, |i| !matches!(self.rows[i], Row::Header { .. }));
        if keys.step != 0 || keys.home || keys.end || selected.is_none() {
            self.select_row(moved);
        }
        if keys.left || keys.right {
            self.fold_selected(keys.right);
        }
        if keys.enter {
            event = self.activate();
        }
        if keys.ctrl_enter {
            event = self.show_selected();
        }
        if keys.escape {
            if self.query.is_empty() {
                close = true;
            } else {
                self.query.clear();
            }
        }

        let modal = egui::Modal::new(egui::Id::unique("branch_picker")).show(ctx, |ui| {
            ui.set_width(picker::WIDTH);
            ui.horizontal(|ui| {
                ui.heading("Switch branch");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(key) = &shortcut {
                        ui.weak(key);
                    }
                });
            });
            ui.add_space(4.0);
            let search = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut self.query).hint_text(format!("{} Search branches and tags", crate::icons::SEARCH)).desired_width(f32::INFINITY),
            );
            if !busy {
                search.request_focus();
            }
            ui.add_space(6.0);
            self.refresh_rows();
            if let Some(e) = self.list(ui) {
                event = Some(e);
            }
            self.footer(ui, busy);
        });
        if modal.backdrop_response.clicked() && !busy {
            close = true;
        }
        if matches!(event, Some(BranchEvent::Show(_))) || close {
            self.close();
        }
        event
    }

    fn refresh_rows(&mut self) {
        let key = (self.query.clone(), self.expanded_version);
        if self.rows_for.as_ref() == Some(&key) {
            return;
        }
        let Some(catalog) = &self.catalog else {
            return;
        };
        let query_changed = self.rows_for.as_ref().is_none_or(|(q, _)| *q != self.query);
        self.rows = if self.query.trim().is_empty() {
            catalog.tree_rows(self.expanded.get(&self.repo_path).unwrap_or(&HashSet::new()))
        } else {
            catalog.search_rows(&self.query)
        };
        self.rows_for = Some(key);
        // A new search selects its best match.
        if query_changed && !self.query.trim().is_empty() {
            self.pick = None;
            self.reveal = true;
        }
        if self.selected_index().is_none() {
            let first = self.rows.iter().position(|r| !matches!(r, Row::Header { .. }));
            if let Some(i) = first {
                self.select_row(i);
            }
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let pick = self.pick.as_ref()?;
        self.rows.iter().position(|row| match (row, pick) {
            (Row::Folder { key, .. }, Pick::Folder(k)) => key == k,
            (Row::Ref { section, index, .. }, Pick::Ref(s, i)) => section == s && index == i,
            _ => false,
        })
    }

    fn select_row(&mut self, i: usize) {
        let pick = match self.rows.get(i) {
            Some(Row::Folder { key, .. }) => Some(Pick::Folder(key.clone())),
            Some(Row::Ref { section, index, .. }) => Some(Pick::Ref(*section, *index)),
            _ => None,
        };
        if pick != self.pick {
            self.confirm = None;
            self.error = None;
        }
        self.pick = pick;
        self.reveal = true;
    }

    fn set_expanded(&mut self, key: &str, open: bool) {
        let set = self.expanded.entry(self.repo_path.clone()).or_default();
        let changed = if open { set.insert(key.to_string()) } else { set.remove(key) };
        if changed {
            self.expanded_version += 1;
        }
    }

    /// Left/Right on a folder: collapse/expand. Left on a branch jumps to its folder.
    fn fold_selected(&mut self, open: bool) {
        let Some(i) = self.selected_index() else {
            return;
        };
        match self.rows[i].clone() {
            Row::Folder { key, expanded, .. } => {
                if expanded != open {
                    self.set_expanded(&key, open);
                } else if !open {
                    self.select_parent_folder(i);
                }
            }
            Row::Ref { .. } if !open => self.select_parent_folder(i),
            _ => {}
        }
    }

    fn select_parent_folder(&mut self, i: usize) {
        let depth = match &self.rows[i] {
            Row::Folder { depth, .. } | Row::Ref { depth, .. } => *depth,
            Row::Header { .. } => return,
        };
        if depth == 0 {
            return;
        }
        if let Some(parent) = (0..i).rev().find(|&j| matches!(&self.rows[j], Row::Folder { depth: d, .. } if *d + 1 == depth)) {
            self.select_row(parent);
        }
    }

    /// Enter / double-click: toggle a folder or check out a ref.
    fn activate(&mut self) -> Option<BranchEvent> {
        let i = self.selected_index()?;
        match self.rows[i].clone() {
            Row::Folder { key, expanded, .. } => {
                self.set_expanded(&key, !expanded);
                None
            }
            Row::Ref { section, index, .. } => {
                self.checkout(section, index);
                None
            }
            Row::Header { .. } => None,
        }
    }

    fn checkout(&mut self, section: usize, index: usize) {
        let Some(catalog) = &self.catalog else {
            return;
        };
        let plan = catalog.checkout_plan(section, index);
        if plan == Checkout::AlreadyThere {
            return;
        }
        if plan.needs_confirmation() && self.confirm != Some((section, index)) {
            self.confirm = Some((section, index));
            return;
        }
        self.confirm = None;
        self.error = None;
        let repo = self.repo_path.clone();
        self.job = Some(Job::spawn((), move || branches::checkout(&repo, &plan)));
    }

    fn show_selected(&mut self) -> Option<BranchEvent> {
        let i = self.selected_index()?;
        let Row::Ref { section, index, .. } = self.rows[i] else {
            return None;
        };
        self.catalog.as_ref()?.get(section, index).target.map(BranchEvent::Show)
    }

    fn list(&mut self, ui: &mut egui::Ui) -> Option<BranchEvent> {
        let row_height = picker::row_height(ui.ctx());
        let height = picker::list_height(ui.ctx());
        if self.rows.is_empty() {
            ui.allocate_ui(Vec2::new(ui.available_width(), height), |ui| {
                ui.set_min_height(height);
                ui.weak(if self.query.trim().is_empty() { "This repository has no branches." } else { "No branch matches." });
            });
            return None;
        }
        let selected = self.selected_index();
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]).min_scrolled_height(height).max_height(height);
        if self.reveal {
            self.reveal = false;
            if let Some(offset) = selected.and_then(|i| crate::nav::scroll_into_view(i, row_height, self.scroll_offset, height)) {
                scroll = scroll.vertical_scroll_offset(offset);
            }
        }

        let mut clicked = None;
        let mut double_clicked = None;
        let mut button = None;
        let catalog = self.catalog.as_ref()?;
        let font = FontId::proportional(14.0);
        let visuals = ui.visuals().clone();
        let now = self.now;

        let output = scroll.show_rows(ui, row_height, self.rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let row = &self.rows[i];
                let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_height), Sense::click());
                let painter = ui.painter_at(rect);
                let cy = rect.center().y;
                let is_selected = selected == Some(i);
                if !matches!(row, Row::Header { .. }) {
                    if is_selected {
                        painter.rect_filled(rect, CornerRadius::same(3), visuals.selection.bg_fill);
                    } else if response.hovered() {
                        painter.rect_filled(rect, CornerRadius::same(3), visuals.widgets.hovered.weak_bg_fill);
                    }
                    if response.clicked() {
                        clicked = Some(i);
                    }
                    if response.double_clicked() {
                        double_clicked = Some(i);
                    }
                }
                match row {
                    Row::Header { section } => {
                        painter.text(
                            Pos2::new(rect.left() + 4.0, rect.bottom() - 6.0),
                            Align2::LEFT_BOTTOM,
                            catalog.sections[*section].title.to_uppercase(),
                            FontId::proportional(11.5),
                            visuals.weak_text_color(),
                        );
                    }
                    Row::Folder { name, depth, count, expanded, .. } => {
                        let x = rect.left() + 8.0 + *depth as f32 * 16.0;
                        picker::paint_arrow(&painter, Pos2::new(x + 5.0, cy), 8.0, *expanded, visuals.weak_text_color());
                        painter.text(Pos2::new(x + 16.0, cy), Align2::LEFT_CENTER, format!("{name}/"), font.clone(), visuals.text_color());
                        painter.text(
                            Pos2::new(rect.right() - 10.0, cy),
                            Align2::RIGHT_CENTER,
                            count.to_string(),
                            FontId::proportional(12.0),
                            visuals.weak_text_color(),
                        );
                    }
                    Row::Ref { section, index, depth, label, highlight } => {
                        let r = catalog.get(*section, *index);
                        let x = rect.left() + 8.0 + *depth as f32 * 16.0 + 16.0;
                        let color = if r.is_head { visuals.strong_text_color() } else { visuals.text_color() };
                        let job = picker::highlighted(label, highlight, &font, color, visuals.strong_text_color());
                        let galley = painter.layout_job(job);
                        let right_space = if is_selected { 170.0 } else { 70.0 };
                        let text_clip = Rect::from_x_y_ranges(x..=rect.right() - right_space, rect.y_range());
                        if r.is_head {
                            painter.circle_filled(Pos2::new(x - 8.0, cy), 3.5, visuals.selection.stroke.color);
                        }
                        painter.with_clip_rect(text_clip).galley(Pos2::new(x, cy - galley.size().y / 2.0), galley, color);

                        if is_selected {
                            let show = Rect::from_min_size(Pos2::new(rect.right() - 58.0, rect.top() + 2.0), Vec2::new(52.0, row_height - 4.0));
                            let checkout = Rect::from_min_size(Pos2::new(show.left() - 82.0, show.top()), Vec2::new(76.0, show.height()));
                            if ui.put(checkout, egui::Button::new("Checkout").small()).on_hover_text("Enter").clicked() && !r.is_head {
                                button = Some((i, false));
                            }
                            if ui.put(show, egui::Button::new("Show").small()).on_hover_text(format!("Show in history ({})", cmd("Enter"))).clicked() {
                                button = Some((i, true));
                            }
                        } else {
                            let right = if r.is_head {
                                "current".to_string()
                            } else {
                                r.time.map(|t| branches::relative_age(now, t)).unwrap_or_default()
                            };
                            painter.text(Pos2::new(rect.right() - 10.0, cy), Align2::RIGHT_CENTER, right, FontId::proportional(12.0), visuals.weak_text_color());
                        }
                    }
                }
            }
        });
        self.scroll_offset = output.state.clamped_offset().y;

        let mut event = None;
        if let Some(i) = clicked {
            self.select_row(i);
            self.reveal = false;
            if let Row::Folder { key, expanded, .. } = self.rows[i].clone() {
                self.set_expanded(&key, !expanded);
            }
        }
        if let Some(i) = double_clicked
            && matches!(self.rows[i], Row::Ref { .. })
        {
            self.select_row(i);
            self.reveal = false;
            event = self.activate();
        }
        if let Some((i, show)) = button {
            self.select_row(i);
            self.reveal = false;
            event = if show { self.show_selected() } else { self.activate() };
        }
        event
    }

    fn footer(&self, ui: &mut egui::Ui, busy: bool) {
        ui.add_space(4.0);
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking out…");
            });
        } else if let Some(err) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, err).on_hover_text(err);
        } else if self.confirm.is_some() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "This checks out a detached HEAD (no branch). Press Enter again to confirm.",
            );
        } else {
            ui.weak(format!("Enter checkout · {} show in history · ←/→ fold · Esc close", cmd("Enter")));
        }
    }
}
