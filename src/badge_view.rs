//! Painting the history badges decided in `badges.rs`: outline badges with
//! a dim prefix, names cut from the front, painted marks, and the `+N` chip.

use eframe::egui::{self, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};

use crate::badges::{Badge, RowBadges};
use crate::git::RefKind;

const MAX_WIDTH: f32 = 180.0;
const HEIGHT: f32 = 18.0;
const PAD: f32 = 6.0;
const GAP: f32 = 4.0;
const MARK: f32 = 12.0;

const ACCENT: Color32 = Color32::from_rgb(0x2f, 0x6f, 0xd6);
const LOCAL: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
const TAG: Color32 = Color32::from_rgb(0xd2, 0x99, 0x22);

/// Paint a row's badges from `x` and return where the summary text starts,
/// plus the first folded ref if its `+N` chip was clicked.
pub fn paint_row(ui: &egui::Ui, painter: &Painter, x: f32, cy: f32, row: &RowBadges, row_index: usize) -> (f32, Option<String>) {
    let font = FontId::proportional(12.5);
    let visuals = ui.visuals();
    let mut x = x;
    for (k, badge) in row.badges.iter().enumerate() {
        let rect = paint_badge(painter, x, cy, badge, &font, visuals);
        let tip = tooltip(badge);
        ui.interact(rect, ui.scope_id().with(("badge", row_index, k)), Sense::hover()).on_hover_text(tip);
        x = rect.right() + GAP;
    }
    let mut clicked = None;
    if !row.folded.is_empty() {
        let galley = painter.layout_no_wrap(format!("+{}", row.folded.len()), font.clone(), visuals.weak_text_color());
        let rect = Rect::from_min_size(Pos2::new(x, cy - HEIGHT / 2.0), Vec2::new(galley.size().x + PAD, HEIGHT));
        let response = ui.interact(rect, ui.scope_id().with(("folded", row_index)), Sense::click());
        let color = if response.hovered() { visuals.text_color() } else { visuals.weak_text_color() };
        painter.galley(Pos2::new(rect.left() + 2.0, cy - galley.size().y / 2.0), galley, color);
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(folded_list(&row.folded));
        if response.clicked() {
            clicked = row.folded.first().cloned();
        }
        x = rect.right() + GAP;
    }
    (x + if row.badges.is_empty() && row.folded.is_empty() { 0.0 } else { 4.0 }, clicked)
}

fn paint_badge(painter: &Painter, x: f32, cy: f32, badge: &Badge, font: &FontId, visuals: &egui::Visuals) -> Rect {
    let (stroke, fill, name_color, prefix_color) = if badge.current {
        (ACCENT, Some(ACCENT), Color32::WHITE, Color32::from_white_alpha(170))
    } else {
        match badge.kind {
            RefKind::Local | RefKind::Head => (LOCAL, None, visuals.text_color(), visuals.weak_text_color()),
            RefKind::Tag => (TAG, None, visuals.text_color(), visuals.weak_text_color()),
            RefKind::Remote => (visuals.weak_text_color(), None, visuals.weak_text_color(), visuals.weak_text_color().gamma_multiply(0.7)),
        }
    };
    let lead = if badge.current || badge.kind == RefKind::Tag { MARK } else { 0.0 };
    let trail = if badge.synced_with.is_some() { MARK + 2.0 } else { 0.0 };
    let room = MAX_WIDTH - PAD * 2.0 - lead - trail;
    let (prefix, name) = fit(painter, &badge.prefix, &badge.name, font, room);

    let prefix_galley = painter.layout_no_wrap(prefix, font.clone(), prefix_color);
    let name_galley = painter.layout_no_wrap(name, font.clone(), name_color);
    let text_w = prefix_galley.size().x + name_galley.size().x;
    let rect = Rect::from_min_size(Pos2::new(x, cy - HEIGHT / 2.0), Vec2::new(PAD * 2.0 + lead + text_w + trail, HEIGHT));

    match fill {
        Some(fill) => {
            painter.rect_filled(rect, CornerRadius::same(4), fill);
        }
        None => {
            painter.rect_stroke(rect.shrink(0.5), CornerRadius::same(4), Stroke::new(1.0, stroke), StrokeKind::Inside);
        }
    }
    let mut tx = rect.left() + PAD;
    if badge.current {
        painter.circle_filled(Pos2::new(tx + 3.5, cy), 3.0, name_color);
        tx += lead;
    } else if badge.kind == RefKind::Tag {
        paint_tag(painter, Pos2::new(tx, cy), TAG);
        tx += lead;
    }
    let text_y = cy - name_galley.size().y / 2.0;
    let prefix_w = prefix_galley.size().x;
    painter.galley(Pos2::new(tx, text_y), prefix_galley, prefix_color);
    painter.galley(Pos2::new(tx + prefix_w, text_y), name_galley, name_color);
    if badge.synced_with.is_some() {
        paint_cloud(painter, Pos2::new(rect.right() - PAD - MARK / 2.0, cy), if badge.current { name_color } else { visuals.weak_text_color() });
    }
    rect
}

/// Shorten from the front until prefix and name fit in `room`: first the
/// prefix (`…/KAT1-58123` keeps the name whole), then the name itself.
fn fit(painter: &Painter, prefix: &str, name: &str, font: &FontId, room: f32) -> (String, String) {
    let width = |s: &str| painter.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    let name_w = width(name);
    if width(prefix) + name_w <= room {
        return (prefix.to_string(), name.to_string());
    }
    if !prefix.is_empty() && width("…/") + name_w <= room {
        let mut rest = prefix;
        while !rest.is_empty() {
            let candidate = format!("…{rest}");
            if width(&candidate) + name_w <= room {
                return (candidate, name.to_string());
            }
            rest = &rest[rest.char_indices().nth(1).map_or(rest.len(), |(i, _)| i)..];
        }
        return ("…/".to_string(), name.to_string());
    }
    let mut rest = name;
    while !rest.is_empty() {
        let candidate = format!("…{rest}");
        if width(&candidate) <= room {
            return (String::new(), candidate);
        }
        rest = &rest[rest.char_indices().nth(1).map_or(rest.len(), |(i, _)| i)..];
    }
    (String::new(), "…".to_string())
}

/// A small luggage-tag shape pointing left, `left` at its tip.
fn paint_tag(painter: &Painter, left: Pos2, color: Color32) {
    let (x, y) = (left.x, left.y);
    let points = vec![
        Pos2::new(x, y),
        Pos2::new(x + 3.5, y - 3.5),
        Pos2::new(x + 9.0, y - 3.5),
        Pos2::new(x + 9.0, y + 3.5),
        Pos2::new(x + 3.5, y + 3.5),
    ];
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    painter.circle_filled(Pos2::new(x + 3.8, y), 1.1, Color32::from_black_alpha(160));
}

/// A small cloud: "also on the remote, in sync".
fn paint_cloud(painter: &Painter, center: Pos2, color: Color32) {
    let (x, y) = (center.x, center.y + 1.0);
    painter.circle_filled(Pos2::new(x - 3.0, y + 0.5), 2.4, color);
    painter.circle_filled(Pos2::new(x + 0.2, y - 1.6), 3.1, color);
    painter.circle_filled(Pos2::new(x + 3.4, y + 0.5), 2.4, color);
    painter.rect_filled(Rect::from_min_max(Pos2::new(x - 3.0, y + 0.5), Pos2::new(x + 3.4, y + 2.9)), CornerRadius::ZERO, color);
}

fn tooltip(badge: &Badge) -> String {
    let mut tip = match badge.kind {
        RefKind::Head => "HEAD (detached)".to_string(),
        RefKind::Local => format!("Branch {}", badge.full),
        RefKind::Remote => format!("Remote branch {}", badge.full),
        RefKind::Tag => format!("Tag {}", badge.full),
    };
    if badge.current && badge.kind == RefKind::Local {
        tip.push_str(" (checked out)");
    }
    if let Some(upstream) = &badge.synced_with {
        tip.push_str(&format!("\nIn sync with {upstream}"));
    }
    tip
}

fn folded_list(folded: &[String]) -> String {
    const SHOWN: usize = 15;
    let mut text = folded.iter().take(SHOWN).cloned().collect::<Vec<_>>().join("\n");
    if folded.len() > SHOWN {
        text.push_str(&format!("\n… and {} more", folded.len() - SHOWN));
    }
    text.push_str("\n\nClick to open in the branch window");
    text
}
