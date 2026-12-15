//! Draws a file's blame: each line with the commit that last changed it.
//! The data comes from `file_history::blame`.

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, Vec2};
use gix::ObjectId;

use crate::code_view;
use crate::file_history::Blame;
use crate::palette::Palette;
use crate::{branches, git};

/// The blame of one file. Lines written by `current` (the commit shown) are
/// tinted. Returns the commit whose column was clicked.
pub fn show(ui: &mut egui::Ui, blame: &Blame, current: Option<ObjectId>, id_salt: impl std::hash::Hash + std::fmt::Debug) -> Option<ObjectId> {
    if blame.lines.is_empty() {
        ui.weak("The file is empty.");
        return None;
    }
    let mono = FontId::monospace(12.5);
    let small = FontId::proportional(12.0);
    let row_height = crate::fonts::row_height(ui.ctx(), crate::fonts::Row::Code);
    let char_width = ui.painter().layout_no_wrap("0".repeat(10), mono.clone(), Color32::WHITE).size().x / 10.0;
    let hash_w = char_width * 9.0;
    let author_w = 120.0;
    let age_w = 64.0;
    let gutter = hash_w + author_w + age_w + 8.0;
    let number_width = (blame.lines.len().to_string().len() as f32 + 1.0) * char_width;
    let text_x = gutter + number_width + char_width * 2.0;
    let content_width = text_x + (blame.max_chars as f32 + 2.0) * char_width;

    let visuals = ui.visuals();
    let text_color = visuals.text_color();
    let weak_color = visuals.weak_text_color();
    let rule = visuals.widgets.noninteractive.bg_stroke.color;
    let hover = visuals.widgets.hovered.weak_bg_fill;
    let palette = Palette::of(visuals);
    let tint = palette.diff_added_bg;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut clicked = None;

    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::both().auto_shrink(false).id_salt(id_salt).show_rows(ui, row_height, blame.lines.len(), |ui, range| {
        let width = content_width.max(ui.available_width());
        ui.set_min_width(width);
        for i in range {
            let line = &blame.lines[i];
            let commit = &blame.commits[line.commit];
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, row_height), Sense::hover());
            let painter = ui.painter_at(rect);
            let left = rect.left();
            let cy = rect.center().y;
            if Some(commit.id) == current {
                painter.rect_filled(rect, CornerRadius::ZERO, tint);
            }
            // The commit column, written once per run of lines from the same commit.
            let gutter_rect = Rect::from_min_size(rect.min, Vec2::new(gutter, row_height));
            let response = ui.interact(gutter_rect, ui.scope_id().with(("blame_gutter", i)), Sense::click());
            if response.hovered() {
                painter.rect_filled(gutter_rect, CornerRadius::ZERO, hover);
            }
            let first = i == 0 || blame.lines[i - 1].commit != line.commit;
            if first {
                if i > 0 {
                    painter.line_segment([rect.left_top(), Pos2::new(rect.right(), rect.top())], Stroke::new(1.0, rule));
                }
                painter.text(Pos2::new(left + 4.0, cy), Align2::LEFT_CENTER, commit.id.to_hex_with_len(8).to_string(), mono.clone(), weak_color);
                let author_rect = Rect::from_x_y_ranges(left + hash_w..=left + hash_w + author_w - 6.0, rect.y_range());
                painter.with_clip_rect(author_rect).text(Pos2::new(left + hash_w, cy), Align2::LEFT_CENTER, &commit.author, small.clone(), text_color);
                painter.text(
                    Pos2::new(left + hash_w + author_w, cy),
                    Align2::LEFT_CENTER,
                    branches::relative_age(now, commit.time),
                    small.clone(),
                    weak_color,
                );
            }
            let response = response.on_hover_text(format!(
                "{} {}\n{} · {}\nClick to show this commit",
                commit.id.to_hex_with_len(8),
                commit.summary,
                commit.author,
                git::format_time(commit.time, commit.offset)
            ));
            if response.clicked() {
                clicked = Some(commit.id);
            }
            painter.text(Pos2::new(left + gutter + number_width, cy), Align2::RIGHT_CENTER, (i + 1).to_string(), mono.clone(), weak_color);
            code_view::paint_line(&painter, Pos2::new(left + text_x, cy), &line.text, blame.lang, line.state, &mono, text_color, palette);
        }
    });
    clicked
}
