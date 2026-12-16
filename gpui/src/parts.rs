//! The pieces the window is made of: a row's graph, its badges, a
//! highlighted line of code, and a scrollbar (GPUI draws none).

use gpui::{
    AnyElement, App, Bounds, DragMoveEvent, Empty, Hsla, IntoElement, PathBuilder, Pixels, ScrollHandle, SharedString, StyledText,
    Window, canvas, div, fill, font, point, prelude::*, px, quad, size,
};

use crate::badges::{Badge, RowBadges};
use crate::git::RefKind;
use crate::graph::{GraphRow, Y};
use crate::highlight::{self, Language, State};
use crate::theme::{Theme, color};

pub const LANE_WIDTH: f32 = 14.0;
pub const MAX_GRAPH_LANES: usize = 24;
const DOT_RADIUS: f32 = 4.0;

/// One row's part of the graph, `width` wide and as high as the row.
pub fn graph_cell(row: GraphRow, width: f32, theme: &'static Theme) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| paint_graph(bounds, &row, theme, window)).w(px(width)).h_full().flex_shrink_0()
}

fn paint_graph(bounds: Bounds<Pixels>, row: &GraphRow, theme: &Theme, window: &mut Window) {
    let x = |lane: usize| bounds.left() + px(LANE_WIDTH / 2.0 + lane.min(MAX_GRAPH_LANES) as f32 * LANE_WIDTH);
    let y = |y: Y| match y {
        Y::Top => bounds.top(),
        Y::Center => bounds.center().y,
        Y::Bottom => bounds.bottom(),
    };
    for s in &row.segments {
        let (from, to) = (point(x(s.from_lane.into()), y(s.from_y)), point(x(s.to_lane.into()), y(s.to_y)));
        let color = theme.lane(s.color_lane.into());
        if from.x == to.x {
            // Most lines go straight down: a rectangle is cheaper than a path.
            let top = from.y.min(to.y);
            window.paint_quad(fill(Bounds::new(point(from.x - px(0.75), top), size(px(1.5), from.y.max(to.y) - top)), color));
            continue;
        }
        let mut path = PathBuilder::stroke(px(1.5));
        path.move_to(from);
        path.line_to(to);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
    let r = px(DOT_RADIUS);
    let dot = Bounds::new(point(x(row.lane) - r, bounds.center().y - r), size(r * 2.0, r * 2.0));
    window.paint_quad(quad(dot, r, theme.lane(row.lane), px(0.0), gpui::transparent_black(), Default::default()));
}

pub fn badges(row: &RowBadges, theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .children(row.badges.iter().map(|badge| one_badge(badge, theme)))
        .when(!row.folded.is_empty(), |el| el.child(div().px_1().text_color(color(theme.weak)).child(format!("+{}", row.folded.len()))))
}

fn one_badge(badge: &Badge, theme: &Theme) -> impl IntoElement {
    let (border, name, prefix) = match (badge.current, badge.kind) {
        (true, _) => (theme.badge_current, 0xffffff, 0xc8d8f2),
        (_, RefKind::Local | RefKind::Head) => (theme.badge_local, theme.text, theme.weak),
        (_, RefKind::Tag) => (theme.badge_tag, theme.text, theme.weak),
        (_, RefKind::Remote) => (theme.weak, theme.weak, theme.weak),
    };
    div()
        .flex()
        .items_center()
        .h(px(18.0))
        .max_w(px(180.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(color(border))
        .when(badge.current, |el| el.bg(color(border)))
        .text_size(px(12.0))
        .overflow_hidden()
        .when(badge.kind == RefKind::Tag, |el| el.child(div().mr_1().size(px(6.0)).rounded(px(1.0)).bg(color(theme.badge_tag))))
        .when(!badge.prefix.is_empty(), |el| el.child(div().truncate().text_color(color(prefix)).child(badge.prefix.clone())))
        .child(div().flex_shrink_0().text_color(color(name)).child(badge.name.clone()))
        .when(badge.synced_with.is_some(), |el| el.child(div().ml_1().text_color(color(prefix)).child("✓")))
}

/// `text` in its highlighting colours, as `code_view.rs` does in the egui app.
pub fn code_line(text: &str, lang: Option<&Language>, state: State, theme: &Theme) -> StyledText {
    let spans = lang.map(|lang| highlight::line(lang, text, state).0).unwrap_or_default();
    let styles = spans.into_iter().map(|(range, token)| (range, Hsla::into(theme.token(token))));
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(styles)
}

pub fn mono() -> gpui::Font {
    font(if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "monospace"
    })
}

/// What is dragged when a scrollbar is: where in the thumb it was taken.
struct ThumbDrag {
    id: &'static str,
}

/// A vertical scrollbar over the right edge of its (relative) parent.
pub fn scrollbar(id: &'static str, handle: &ScrollHandle, theme: &'static Theme) -> AnyElement {
    const THUMB: f32 = 28.0;
    let view = handle.bounds().size.height;
    let hidden = handle.max_offset().y;
    if hidden <= px(0.0) || view <= px(0.0) {
        return Empty.into_any_element();
    }
    let thumb = (view * (view / (view + hidden))).max(px(THUMB));
    let top = (view - thumb) * (-handle.offset().y / hidden).clamp(0.0, 1.0);
    let handle = handle.clone();
    div()
        .id(id)
        .absolute()
        .top_0()
        .right_0()
        .w(px(10.0))
        .h_full()
        .on_drag_move(move |event: &DragMoveEvent<ThumbDrag>, window: &mut Window, cx: &mut App| {
            if event.drag(cx).id != id {
                return;
            }
            let room = event.bounds.size.height - thumb;
            let at = (event.event.position.y - event.bounds.top() - thumb / 2.0).clamp(px(0.0), room);
            handle.set_offset(point(handle.offset().x, -hidden * (at / room)));
            window.refresh();
        })
        .child(
            div()
                .id("thumb")
                .absolute()
                .top(top)
                .right(px(2.0))
                .w(px(6.0))
                .h(thumb)
                .rounded(px(3.0))
                .bg(color(theme.weak).opacity(0.5))
                .hover(|el| el.bg(color(theme.weak)))
                .on_drag(ThumbDrag { id }, |_, _, _, cx| cx.new(|_| Empty)),
        )
        .into_any_element()
}
