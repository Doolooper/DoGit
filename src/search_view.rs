//! The search bar above the history (Ctrl+F) and its highlighted matches.
//! What matches is decided in `search.rs`; this file only draws and handles
//! input.

use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Color32, FontId, Key, Modifiers, Painter, Pos2};

use crate::icons;
use crate::nav::NavKeys;
use crate::picker;
use crate::search::Query;

#[derive(Default)]
pub struct SearchBar {
    open: bool,
    /// Kept when the bar closes, and selected when it opens again.
    text: String,
    /// Put the cursor in the box on the next frame.
    take_focus: bool,
}

pub enum SearchEvent {
    /// Select the next match, or the previous with `back`.
    Step { back: bool },
    /// List keys pressed in the box, for the history.
    Move(NavKeys),
}

/// What the bar says about the matches.
pub enum Found {
    /// Nothing typed.
    Nothing,
    Searching,
    /// The selected commit's place among the matches, and how many there are.
    Matches { at: Option<usize>, count: usize },
}

impl SearchBar {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Show the bar with the cursor in it and the last text selected.
    pub fn open(&mut self) {
        self.open = true;
        self.take_focus = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// What to look for now: nothing when closed or empty.
    pub fn query(&self) -> Option<Query> {
        if self.open { Query::parse(&self.text) } else { None }
    }

    /// Draw the bar. `blocked`: a window is open and has the keyboard.
    pub fn show(&mut self, ui: &mut egui::Ui, found: &Found, blocked: bool) -> Option<SearchEvent> {
        if !self.open {
            return None;
        }
        let ctx = ui.ctx().clone();
        let id = egui::Id::unique("history_search");
        let mut event = None;
        // Taken before the box sees them. Enter would leave the box.
        if !blocked && ctx.memory(|m| m.has_focus(id)) {
            event = ctx.input_mut(take_keys);
        }
        // egui takes the focus away on Esc before this runs, so it is not asked for here.
        if !blocked && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.close();
        }
        let take_focus = std::mem::take(&mut self.take_focus);
        ui.horizontal(|ui| {
            let hint = format!("{} Summary, author, hash, branch or tag", icons::SEARCH);
            let width = (ui.available_width() - 160.0).clamp(120.0, 420.0);
            let edit = ui.add(egui::TextEdit::singleline(&mut self.text).id(id).hint_text(hint).desired_width(width));
            // After the box is drawn: it gives up the focus when the click that
            // opened the bar was outside it, and its selection without the focus.
            if take_focus {
                edit.request_focus();
                let mut state = TextEditState::load(&ctx, id).unwrap_or_default();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&self.text)));
                state.store(&ctx, id);
            }
            let tip = "Enter: next match, Shift+Enter: previous";
            match found {
                Found::Nothing => {}
                Found::Searching => {
                    ui.spinner();
                }
                Found::Matches { count: 0, .. } => {
                    ui.weak("No matches");
                }
                Found::Matches { at: Some(at), count } => {
                    ui.weak(format!("{} of {count}", at + 1)).on_hover_text(tip);
                }
                Found::Matches { at: None, count } => {
                    ui.weak(if *count == 1 { "1 match".to_string() } else { format!("{count} matches") }).on_hover_text(tip);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(icons::CLOSE).on_hover_text("Show the whole history again (Esc)").clicked() {
                    self.close();
                }
            });
        });
        ui.separator();
        event
    }
}

fn take_keys(i: &mut egui::InputState) -> Option<SearchEvent> {
    // Shift first: `consume_key` ignores an extra Shift.
    if i.consume_key(Modifiers::SHIFT, Key::Enter) {
        return Some(SearchEvent::Step { back: true });
    }
    if i.consume_key(Modifiers::NONE, Key::Enter) {
        return Some(SearchEvent::Step { back: false });
    }
    let mut pressed = |key| i32::from(i.consume_key(Modifiers::NONE, key));
    let rows = pressed(Key::ArrowDown) - pressed(Key::ArrowUp);
    let pages = pressed(Key::PageDown) - pressed(Key::PageUp);
    let nav = NavKeys { rows, pages, ..Default::default() };
    (!nav.is_empty()).then_some(SearchEvent::Move(nav))
}

/// `text` from `left` (its middle height), with the characters at the byte
/// offsets in `marks` highlighted as in the branch window.
pub fn paint_marked(painter: &Painter, left: Pos2, text: &str, marks: &[usize], font: &FontId, color: Color32, strong: Color32) {
    if marks.is_empty() {
        painter.text(left, egui::Align2::LEFT_CENTER, text, font.clone(), color);
        return;
    }
    let galley = painter.layout_job(picker::highlighted(text, marks, font, color, strong));
    painter.galley(Pos2::new(left.x, left.y - galley.size().y / 2.0), galley, color);
}
