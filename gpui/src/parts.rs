//! The pieces the views are made of: a row's graph, its badges, highlighted
//! text, buttons, dialogs, menus, the strips that resize panels, and a scrollbar (GPUI has
//! no widgets of its own).

use std::ops::Range;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Context, Deferred, Div, DragMoveEvent, Empty, FontWeight, HighlightStyle, Hsla, IntoElement,
    MouseDownEvent, PathBuilder, Pixels, Point, ScrollHandle, SharedString, Stateful, StyledText, UniformListScrollHandle, Window, anchored, canvas,
    deferred, div, fill, font, point, prelude::*, px, quad, size,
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

/// A row's badges, without the count of those folded away.
pub fn badges(row: &RowBadges, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .children(row.badges.iter().map(|badge| one_badge(badge, theme)))
}

fn one_badge(badge: &Badge, theme: &Theme) -> impl IntoElement {
    let (border, name, prefix) = match (badge.current, badge.kind) {
        (true, _) => (color(theme.badge_current), gpui::white(), gpui::white().opacity(0.75)),
        (_, RefKind::Local | RefKind::Head) => (color(theme.badge_local), color(theme.text), color(theme.weak)),
        (_, RefKind::Tag) => (color(theme.badge_tag), color(theme.text), color(theme.weak)),
        (_, RefKind::Remote) => (color(theme.weak), color(theme.weak), color(theme.weak)),
    };
    div()
        .flex()
        .items_center()
        .h(px(18.0))
        .max_w(px(180.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(border)
        .when(badge.current, |el| el.bg(border))
        .text_size(px(12.0))
        .overflow_hidden()
        .when(badge.kind == RefKind::Tag, |el| el.child(div().mr_1().size(px(6.0)).rounded(px(1.0)).bg(color(theme.badge_tag))))
        .when(!badge.prefix.is_empty(), |el| el.child(div().truncate().text_color(prefix).child(badge.prefix.clone())))
        .child(div().flex_shrink_0().text_color(name).child(badge.name.clone()))
        .when(badge.synced_with.is_some(), |el| el.child(div().ml_1().text_color(prefix).child("✓")))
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

/// `text` with the characters at the byte offsets in `marks` standing out.
pub fn marked(text: &str, marks: &[usize], theme: &Theme) -> StyledText {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for &at in marks {
        let end = at + text[at..].chars().next().map_or(0, char::len_utf8);
        match ranges.last_mut() {
            Some(last) if last.end == at => last.end = end,
            _ => ranges.push(at..end),
        }
    }
    let style = HighlightStyle { font_weight: Some(FontWeight::BOLD), background_color: Some(color(theme.modified).opacity(0.35)), ..Default::default() };
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(ranges.into_iter().map(|range| (range, style)))
}

/// A button; give it its `on_click`, which a disabled one ignores.
pub fn button(id: &'static str, label: impl Into<SharedString>, enabled: bool, theme: &Theme) -> Button {
    Button { id, label: label.into(), enabled, text: theme.text, weak: theme.weak, line: theme.line, hover: theme.hover }
}

pub struct Button {
    id: &'static str,
    label: SharedString,
    enabled: bool,
    text: u32,
    weak: u32,
    line: u32,
    hover: u32,
}

impl Button {
    pub fn on_click(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
        let hover = color(self.hover);
        let button = div().id(self.id).flex_shrink_0().px_2().py(px(2.0)).rounded(px(4.0)).border_1().border_color(color(self.line)).child(self.label);
        if self.enabled {
            button.text_color(color(self.text)).hover(move |el| el.bg(hover)).on_click(act)
        } else {
            button.text_color(color(self.weak))
        }
    }
}

/// What a row of a file tree says: a mark (a file's change letter), then the name.
pub fn tree_label(depth: usize, mark: &'static str, mark_color: Hsla, name: String) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap_1()
        .child(div().ml(px(depth as f32 * 14.0)).w(px(14.0)).flex_shrink_0().text_center().text_color(mark_color).child(mark))
        .child(div().flex_1().min_w_0().truncate().child(name))
}

pub fn folder_label(depth: usize, open: bool, name: &str, files: usize, theme: &Theme) -> Div {
    tree_label(depth, if open { "▾" } else { "▸" }, color(theme.weak), format!("{name}  ({files})"))
}

/// Rows of height `row` that fit in a list, less one to keep the place.
pub fn page(list: &UniformListScrollHandle, row: f32) -> isize {
    let height = list.0.borrow().base_handle.bounds().size.height;
    ((height / px(row)) as isize - 1).max(1)
}

/// The circle of one choice among several.
fn radio(on: bool, theme: &Theme) -> Div {
    let dot = color(if on { theme.badge_current } else { theme.weak });
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(14.0))
        .rounded_full()
        .border_1()
        .border_color(dot)
        .when(on, |el| el.child(div().size(px(8.0)).rounded_full().bg(dot)))
}

/// The box of a dialog, with its title; show it with `over_window`.
pub fn dialog_panel(title: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .w(px(420.0))
        .p_4()
        .rounded(px(8.0))
        .border_1()
        .border_color(color(theme.line))
        .bg(color(theme.panel))
        .shadow_lg()
        .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
}

/// Show `panel` in the middle of the window, over everything else, which the
/// mouse then cannot reach; pressing beside the panel calls `outside`.
pub fn over_window(panel: Div, outside: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static, window: &Window) -> Deferred {
    let backdrop = backdrop(outside, window).flex().items_center().justify_center().bg(gpui::black().opacity(0.4));
    deferred(anchored().position(Point::default()).child(backdrop.child(panel.occlude())))
}

/// As `over_window`, with the panel's corner at `at`, moved to fit the window.
pub fn menu_over_window(
    panel: Div,
    at: Point<Pixels>,
    outside: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    window: &Window,
) -> Deferred {
    let menu = anchored().position(at).snap_to_window_with_margin(px(8.0)).child(panel.occlude());
    deferred(anchored().position(Point::default()).child(backdrop(outside, window).child(menu)))
}

fn backdrop(outside: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static, window: &Window) -> Div {
    let size = window.viewport_size();
    div().occlude().w(size.width).h(size.height).on_any_mouse_down(outside)
}

/// The box of a menu, for `menu_row`s; show it with `menu_over_window`.
pub fn menu_panel(theme: &Theme) -> Div {
    div().flex().flex_col().min_w(px(240.0)).p_1().rounded(px(6.0)).border_1().border_color(color(theme.line)).bg(color(theme.panel)).shadow_lg()
}

/// One choice of a menu, with a line about it; `on` is where the arrow keys are.
pub fn menu_row(id: usize, label: &str, hint: &str, on: bool, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .px_2()
        .py_1()
        .rounded(px(4.0))
        .when(on, |el| el.bg(color(theme.selection)))
        .child(label.to_string())
        .child(div().text_size(px(12.0)).text_color(color(theme.weak)).child(hint.to_string()))
}

/// One choice of a longer menu, on one line. Give it its `on_click` if it is `enabled`.
pub fn menu_item(id: usize, label: &str, hint: &str, on: bool, enabled: bool, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .gap_4()
        .justify_between()
        .px_2()
        .py(px(2.0))
        .rounded(px(4.0))
        .when(on, |el| el.bg(color(theme.selection)))
        .child(div().when(!enabled, |el| el.text_color(color(theme.weak)).opacity(0.6)).child(label.to_string()))
        .child(div().text_size(px(12.0)).text_color(color(theme.weak)).when(!enabled, |el| el.opacity(0.6)).child(hint.to_string()))
}

/// The line between groups of choices.
pub fn menu_line(theme: &Theme) -> Div {
    div().h(px(1.0)).my_1().bg(color(theme.line))
}

/// One of the options of a dialog, with its circle; give it its `on_click`.
pub fn choice(id: usize, label: &'static str, on: bool, theme: &Theme) -> Stateful<Div> {
    let hover = color(theme.hover);
    div()
        .id(("choice", id))
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .py(px(2.0))
        .rounded(px(4.0))
        .hover(move |el| el.bg(hover))
        .child(radio(on, theme))
        .child(label)
}

/// What git said, without our "git push failed: " before it: a title says that.
pub fn git_said(error: &str) -> String {
    let said = error.strip_prefix("git ").and_then(|rest| rest.split_once(" failed: ")).map(|(_, said)| said);
    said.filter(|said| !said.trim().is_empty()).unwrap_or(error).to_string()
}

/// What an element says when the mouse rests on it, for its `tooltip`.
pub fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window, cx);
        div()
            .max_w(px(480.0))
            .px_2()
            .py_1()
            .rounded(px(4.0))
            .border_1()
            .border_color(color(theme.line))
            .bg(color(theme.panel))
            .shadow_md()
            .text_color(color(theme.text))
            .text_size(px(12.0))
            .child(self.0.clone())
    }
}

/// A line of weak text where a list would be.
pub fn hint(text: &'static str, theme: &Theme) -> Div {
    div().flex_1().px_3().text_color(color(theme.weak)).child(text)
}

/// The edge of its (relative) parent a splitter is on.
pub enum EdgeAt {
    Left,
    Right,
    Top,
}

/// The strip on a panel's edge that resizes it; the view handles the moves of
/// the `drag` value. Each needs its own id: GPUI keeps the state of a drag by
/// id, and two strips with one id would share it.
pub fn splitter<T: 'static>(id: &'static str, at: EdgeAt, drag: impl Fn() -> T) -> impl IntoElement {
    let strip = div().id(id).absolute().top_0();
    let strip = match at {
        EdgeAt::Left => strip.left_0().w(px(5.0)).h_full().cursor_col_resize(),
        EdgeAt::Right => strip.right_0().w(px(5.0)).h_full().cursor_col_resize(),
        EdgeAt::Top => strip.left_0().h(px(5.0)).w_full().cursor_row_resize(),
    };
    strip.on_drag(drag(), |_, _, _, cx| cx.new(|_| Empty))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_git_said() {
        assert_eq!(git_said("git push failed: To x\n ! [rejected] git failed: no"), "To x\n ! [rejected] git failed: no");
        assert_eq!(git_said("git pull failed: "), "git pull failed: ");
        assert_eq!(git_said("this repository has no remote to push to"), "this repository has no remote to push to");
    }
}
