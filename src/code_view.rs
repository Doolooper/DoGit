//! Draws one line of code in its highlighting colours. The pieces come from
//! `highlight::line`; only lines on screen are drawn, so only they are split.

use eframe::egui::text::LayoutJob;
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, TextFormat};

use crate::highlight::{self, Language, State};
use crate::palette::Palette;

/// Paint `text` with its left edge at `left_center`, highlighted as `lang`
/// starting in `state`; plain `color` text without a language.
#[allow(clippy::too_many_arguments)]
pub fn paint_line(
    painter: &Painter,
    left_center: Pos2,
    text: &str,
    lang: Option<&Language>,
    state: State,
    font: &FontId,
    color: Color32,
    palette: &Palette,
) {
    let spans = lang.map(|lang| highlight::line(lang, text, state).0).unwrap_or_default();
    if spans.is_empty() {
        painter.text(left_center, Align2::LEFT_CENTER, text, font.clone(), color);
        return;
    }
    let plain = TextFormat::simple(font.clone(), color);
    let mut job = LayoutJob::default();
    let mut at = 0;
    for (range, token) in spans {
        if range.start > at {
            job.append(&text[at..range.start], 0.0, plain.clone());
        }
        job.append(&text[range.clone()], 0.0, TextFormat::simple(font.clone(), palette.token(token)));
        at = range.end;
    }
    if at < text.len() {
        job.append(&text[at..], 0.0, plain);
    }
    let galley = painter.layout_job(job);
    let pos = Pos2::new(left_center.x, left_center.y - galley.size().y / 2.0);
    painter.galley(pos, galley, color);
}
