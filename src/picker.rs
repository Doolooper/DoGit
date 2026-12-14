//! Pieces shared by the branch and repository windows: keyboard handling,
//! highlighted text, and keeping the selected row in view.

use eframe::egui::{self, Color32, FontId, Key, Modifiers, Pos2, Shape, Stroke, Vec2, text::LayoutJob};

pub const ROW_HEIGHT: f32 = 24.0;
pub const WIDTH: f32 = 620.0;

/// Keys the window handles itself, taken before the search box sees them.
#[derive(Default)]
pub struct Keys {
    /// Rows to move: ±1 for arrows, ±page for Page Up/Down.
    pub step: i32,
    pub home: bool,
    pub end: bool,
    pub left: bool,
    pub right: bool,
    pub enter: bool,
    pub ctrl_enter: bool,
    pub escape: bool,
    pub ctrl_p: bool,
    pub delete: bool,
}

/// Consume the window's keys. Left/Right, Home/End and Delete are only taken
/// when the search box is empty, so they still edit the text otherwise.
pub fn take_keys(ctx: &egui::Context, query_empty: bool, page: i32) -> Keys {
    ctx.input_mut(|i| {
        let mut keys = Keys::default();
        if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
            keys.step -= 1;
        }
        if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
            keys.step += 1;
        }
        if i.consume_key(Modifiers::NONE, Key::PageUp) {
            keys.step -= page;
        }
        if i.consume_key(Modifiers::NONE, Key::PageDown) {
            keys.step += page;
        }
        keys.ctrl_enter = i.consume_key(Modifiers::COMMAND, Key::Enter);
        keys.enter = i.consume_key(Modifiers::NONE, Key::Enter);
        keys.escape = i.consume_key(Modifiers::NONE, Key::Escape);
        keys.ctrl_p = i.consume_key(Modifiers::COMMAND, Key::P);
        if query_empty {
            keys.home = i.consume_key(Modifiers::NONE, Key::Home);
            keys.end = i.consume_key(Modifiers::NONE, Key::End);
            keys.left = i.consume_key(Modifiers::NONE, Key::ArrowLeft);
            keys.right = i.consume_key(Modifiers::NONE, Key::ArrowRight);
            keys.delete = i.consume_key(Modifiers::NONE, Key::Delete);
        }
        keys
    })
}

/// Move a selection by `keys`, skipping rows `selectable` rejects.
pub fn move_selection(selected: usize, len: usize, keys: &Keys, selectable: impl Fn(usize) -> bool) -> usize {
    if len == 0 {
        return 0;
    }
    let first = (0..len).find(|&i| selectable(i));
    let last = (0..len).rev().find(|&i| selectable(i));
    let (Some(first), Some(last)) = (first, last) else {
        return 0;
    };
    if keys.home {
        return first;
    }
    if keys.end {
        return last;
    }
    let mut at = selected.min(len - 1);
    if !selectable(at) {
        at = (at..len).find(|&i| selectable(i)).unwrap_or(last);
    }
    if keys.step == 0 {
        return at;
    }
    let target = (at as i64 + i64::from(keys.step)).clamp(0, len as i64 - 1) as usize;
    if keys.step > 0 {
        (target..len).find(|&i| selectable(i)).or_else(|| (0..target).rev().find(|&i| selectable(i))).unwrap_or(at)
    } else {
        (0..=target).rev().find(|&i| selectable(i)).or_else(|| (target..len).find(|&i| selectable(i))).unwrap_or(at)
    }
}

/// `text` with the characters at the byte offsets in `highlight` drawn in `strong`.
pub fn highlighted(text: &str, highlight: &[usize], font: &FontId, color: Color32, strong: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal = egui::TextFormat::simple(font.clone(), color);
    let marked = egui::TextFormat { underline: egui::Stroke::new(1.0, strong), ..egui::TextFormat::simple(font.clone(), strong) };
    let mut start = 0;
    let mut in_mark = false;
    for (offset, _) in text.char_indices() {
        let mark = highlight.binary_search(&offset).is_ok();
        if mark != in_mark && offset > start {
            job.append(&text[start..offset], 0.0, if in_mark { marked.clone() } else { normal.clone() });
            start = offset;
        }
        in_mark = mark;
    }
    if start < text.len() {
        job.append(&text[start..], 0.0, if in_mark { marked } else { normal });
    }
    job
}

/// Scroll offset that brings `row` into a view of `view_height` currently at `offset`, if it is outside.
pub fn scroll_into_view(row: usize, offset: f32, view_height: f32) -> Option<f32> {
    let top = row as f32 * ROW_HEIGHT;
    let bottom = top + ROW_HEIGHT;
    if top < offset {
        Some(top)
    } else if bottom > offset + view_height {
        Some(bottom - view_height)
    } else {
        None
    }
}

/// A small filled triangle pointing down (`down`) or right. Drawn instead of a
/// font character, because not every system font has the arrow glyphs.
pub fn paint_arrow(painter: &egui::Painter, center: Pos2, size: f32, down: bool, color: Color32) {
    let h = size / 2.0;
    let points = if down {
        vec![center + Vec2::new(-h, -h * 0.5), center + Vec2::new(h, -h * 0.5), center + Vec2::new(0.0, h * 0.6)]
    } else {
        vec![center + Vec2::new(-h * 0.5, -h), center + Vec2::new(h * 0.6, 0.0), center + Vec2::new(-h * 0.5, h)]
    };
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

/// A toolbar button that opens a list: its text followed by a painted down-arrow.
pub fn dropdown_button(ui: &mut egui::Ui, enabled: bool, text: &str) -> egui::Response {
    // Reserve room for the arrow with trailing spaces, then draw it there.
    let response = ui.add_enabled(enabled, egui::Button::new(format!("{text}    ")));
    let color = if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let center = Pos2::new(response.rect.right() - 11.0, response.rect.center().y);
    paint_arrow(ui.painter(), center, 8.0, true, color);
    response
}

/// Height for the list so the whole window is about 70 % of the main window.
pub fn list_height(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().height() * 0.7 - 110.0).max(ROW_HEIGHT * 5.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_skips_headers_and_clamps() {
        // Rows 0 and 3 are headers.
        let selectable = |i: usize| i != 0 && i != 3;
        let down = Keys { step: 1, ..Default::default() };
        let up = Keys { step: -1, ..Default::default() };
        assert_eq!(move_selection(2, 6, &down, selectable), 4);
        assert_eq!(move_selection(4, 6, &up, selectable), 2);
        assert_eq!(move_selection(1, 6, &up, selectable), 1);
        assert_eq!(move_selection(5, 6, &down, selectable), 5);
        assert_eq!(move_selection(0, 6, &Keys::default(), selectable), 1);
        let page_down = Keys { step: 10, ..Default::default() };
        assert_eq!(move_selection(1, 6, &page_down, selectable), 5);
        assert_eq!(move_selection(9, 0, &down, selectable), 0);
    }

    #[test]
    fn scrolls_only_when_needed() {
        assert_eq!(scroll_into_view(0, 48.0, 240.0), Some(0.0));
        assert_eq!(scroll_into_view(3, 0.0, 240.0), None);
        assert_eq!(scroll_into_view(20, 0.0, 240.0), Some(21.0 * ROW_HEIGHT - 240.0));
    }
}

