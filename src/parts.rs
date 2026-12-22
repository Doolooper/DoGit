//! The pieces the views are made of: a row's graph, its badges, highlighted
//! text, buttons, dialogs, menus, the strips that resize panels, and a scrollbar (GPUI has
//! no widgets of its own).

use std::ops::Range;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Context, Deferred, Div, DragMoveEvent, ElementId, Empty, FillOptions, FillRule, FontWeight, HighlightStyle, Hsla, IntoElement,
    MouseDownEvent, PathBuilder, PathStyle, Pixels, Point, ScrollHandle, SharedString, Stateful, StyledText, UniformListScrollHandle, Window, anchored, canvas,
    deferred, div, fill, point, prelude::*, px, quad, relative, size,
};

use crate::badges::{Badge, RowBadges};
use crate::diff::Lines;
use crate::git::RefKind;
use crate::graph::{GraphRow, Y};
use crate::highlight::{self, Language, State};
use crate::icons::{self, Icon, Piece};
use crate::look::{self, pt};
use crate::nav;
use crate::theme::{Theme, color};
use crate::whitespace;

const LANE_WIDTH: f32 = 14.0;
const MAX_GRAPH_LANES: usize = 24;
/// Room between the edge of the window and the first lane.
const GRAPH_PAD: f32 = 3.0;
const DOT_RADIUS: f32 = 4.0;

/// How wide the graph of `lanes` lanes is drawn, with the room on both sides.
pub fn graph_width(lanes: usize) -> f32 {
    GRAPH_PAD + lanes.clamp(1, MAX_GRAPH_LANES) as f32 * LANE_WIDTH + LANE_WIDTH / 2.0
}

/// One row's part of the graph, `width` wide and as high as the row.
pub fn graph_cell(row: GraphRow, width: f32, theme: &'static Theme) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| paint_graph(bounds, &row, theme, window)).w(pt(width)).h_full().flex_shrink_0()
}

fn paint_graph(bounds: Bounds<Pixels>, row: &GraphRow, theme: &Theme, window: &mut Window) {
    let rem = window.rem_size();
    let px = |points: f32| pt(points).to_pixels(rem);
    let x = |lane: usize| bounds.left() + px(GRAPH_PAD + LANE_WIDTH / 2.0 + lane.min(MAX_GRAPH_LANES) as f32 * LANE_WIDTH);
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
/// `marks` says where in a name (as `marked` takes them) a search found what was typed.
pub fn badges(row: &RowBadges, marks: &dyn Fn(&str) -> Vec<usize>, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .children(row.badges.iter().enumerate().map(|(i, badge)| one_badge(badge, marks, theme).id(("badge", i)).tooltip(tip(badge.about()))))
}

fn one_badge(badge: &Badge, marks: &dyn Fn(&str) -> Vec<usize>, theme: &Theme) -> Div {
    let (in_prefix, in_name) = badge.split_marks(&marks(&badge.full));
    let (border, name, prefix) = match (badge.current, badge.kind) {
        (true, _) => (color(theme.palette.badge_current), gpui::white(), gpui::white().opacity(0.75)),
        (_, RefKind::Local | RefKind::Head) => (color(theme.palette.badge_local), color(theme.text), color(theme.weak)),
        (_, RefKind::Tag) => (color(theme.palette.badge_tag), color(theme.text), color(theme.weak)),
        (_, RefKind::Remote) => (color(theme.weak), color(theme.weak), color(theme.weak)),
        (_, RefKind::Bisect) => {
            let mark = match badge.full.as_str() {
                "bisect: bad" => color(theme.palette.deleted),
                "bisect: good" => color(theme.palette.added),
                _ => color(theme.weak),
            };
            (mark, mark, mark)
        }
    };
    div()
        .flex()
        .items_center()
        .h(pt(18.0))
        .max_w(pt(180.0))
        .px(pt(6.0))
        .rounded(pt(4.0))
        .border_1()
        .border_color(border)
        .when(badge.current, |el| el.bg(border))
        .text_size(pt(12.0))
        .overflow_hidden()
        .when(badge.kind == RefKind::Tag, |el| el.child(div().mr_1().size(pt(6.0)).rounded(pt(1.0)).bg(color(theme.palette.badge_tag))))
        .when(!badge.prefix.is_empty(), |el| el.child(div().truncate().text_color(prefix).child(marked(&badge.prefix, &in_prefix, theme))))
        .child(div().flex_shrink_0().text_color(name).child(marked(&badge.name, &in_name, theme)))
        .when(badge.synced_with.is_some(), |el| el.child(div().ml_1().text_color(prefix).child("✓")))
}

/// Places in a line of code that have a colour behind them.
pub struct Behind<'a> {
    /// The words that were changed, and their colour.
    pub changed: (&'a [Range<usize>], Hsla),
    /// What was found, one of them (`true`) standing out more than the others.
    pub found: &'a [(Range<usize>, bool)],
    /// What is selected.
    pub selected: Option<Range<usize>>,
}

/// `text` in its highlighting colours, with the places in `behind` on theirs.
/// A line of code: tabs are four columns, and spaces and tabs are marks
/// when `spaces` (`whitespace.rs`); the ranges are of `text` as it is.
pub fn code_line(text: &str, lang: Option<&Language>, state: State, behind: Behind, spaces: bool, theme: &Theme) -> StyledText {
    let spans = lang.map(|lang| highlight::line(lang, text, state).0).unwrap_or_default();
    let shown = whitespace::shown(text, spaces);
    let place = |range: &Range<usize>| shown.as_ref().map_or_else(|| range.clone(), |shown| shown.range(range));
    let styles: Vec<_> = spans.iter().map(|(range, token)| (place(range), HighlightStyle::from(theme.token(*token)))).collect();
    let marks = shown.iter().flat_map(|shown| shown.marks.iter()).map(|range| (range.clone(), HighlightStyle::from(color(theme.weak).opacity(0.6))));
    let on = |range: &Range<usize>, background: Hsla| (place(range), HighlightStyle { background_color: Some(background), ..Default::default() });
    let Behind { changed: (changed, hue), found, selected } = behind;
    let changed: Vec<_> = changed.iter().map(|range| on(range, hue)).collect();
    let found: Vec<_> = found.iter().map(|(range, at)| on(range, color(theme.palette.modified).opacity(if *at { 0.6 } else { 0.25 }))).collect();
    let selected = selected.filter(|range| !range.is_empty()).map(|range| on(&range, color(theme.selection)));
    let colours: Vec<_> = gpui::combine_highlights(styles, marks.collect::<Vec<_>>()).collect();
    let text = StyledText::new(SharedString::from(shown.map_or_else(|| text.to_owned(), |shown| shown.text)));
    let marked: Vec<_> = gpui::combine_highlights(gpui::combine_highlights(colours, changed), found).collect();
    text.with_highlights(gpui::combine_highlights(marked, selected))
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
    let style = HighlightStyle { font_weight: Some(FontWeight::BOLD), background_color: Some(color(theme.palette.modified).opacity(0.35)), ..Default::default() };
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(ranges.into_iter().map(|range| (range, style)))
}

/// An icon as high as the text beside it.
pub fn icon(icon: Icon, hue: u32) -> Div {
    // As high as a line, so that a button with only an icon is as high as the others.
    div().flex().flex_shrink_0().items_center().h(pt(21.0)).child(bare_icon(icon, 16.0, hue))
}

/// An icon with no room around it, `side` points wide and high.
pub fn bare_icon(icon: Icon, side: f32, hue: u32) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| paint_icon(icon, bounds, color(hue), window)).flex_shrink_0().size(pt(side))
}

fn paint_icon(icon: Icon, bounds: Bounds<Pixels>, hue: Hsla, window: &mut Window) {
    let scale = bounds.size.width / icons::SIDE;
    let at = |[x, y]: [f32; 2]| bounds.origin + point(scale * x, scale * y);
    let rule = FillOptions { fill_rule: FillRule::NonZero };
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(rule));
    for piece in icons::outline(icon) {
        match piece {
            Piece::Move(to) => path.move_to(at(to)),
            Piece::Line(to) => path.line_to(at(to)),
            Piece::Curve(bend, to) => path.curve_to(at(to), at(bend)),
            Piece::Close => path.close(),
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, hue);
    }
}

/// One line of text; what does not fit is cut off, and then the whole is its tooltip.
pub fn cut(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    cut_styled(id, text.clone(), StyledText::new(text))
}

/// The same for text with styles: `styled` says `text`.
pub fn cut_styled(id: impl Into<ElementId>, text: impl Into<SharedString>, styled: StyledText) -> Stateful<Div> {
    let (text, layout) = (text.into(), styled.layout().clone());
    div().id(id).min_w_0().truncate().child(styled).tooltip(move |_, cx| {
        // The layout has the text as it was drawn.
        if layout.text() == *text { cx.new(|_| Empty).into() } else { cx.new(|_| Tip(text.clone())).into() }
    })
}

/// A button; give it its `on_click`, which a disabled one ignores.
pub fn button(id: &'static str, label: impl Into<SharedString>, enabled: bool, theme: &Theme) -> Button {
    Button { id, icon: None, label: label.into(), enabled, text: theme.text, weak: theme.weak, line: theme.line, hover: theme.hover }
}

pub struct Button {
    id: &'static str,
    icon: Option<Icon>,
    label: SharedString,
    enabled: bool,
    text: u32,
    weak: u32,
    line: u32,
    hover: u32,
}

impl Button {
    /// An icon before the label, which can be empty.
    pub fn icon(self, icon: Icon) -> Self {
        Self { icon: Some(icon), ..self }
    }

    /// In this colour instead of the text's.
    pub fn hue(self, hue: u32) -> Self {
        Self { text: hue, ..self }
    }

    pub fn on_click(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
        let hover = color(self.hover);
        let hue = if self.enabled { self.text } else { self.weak };
        let button = div()
            .id(self.id)
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_2()
            .py(pt(2.0))
            .rounded(pt(4.0))
            .border_1()
            .border_color(color(self.line))
            .text_color(color(hue))
            .children(self.icon.map(|shape| icon(shape, hue)))
            .when(!self.label.is_empty(), |el| el.child(div().min_w_0().truncate().child(self.label)));
        if self.enabled {
            button.hover(move |el| el.bg(hover)).on_click(act)
        } else {
            button
        }
    }
}

/// What a row of a file tree says: a mark (a file's change letter), then the name.
/// The mark (open or not, or how the file changed), the folder or file
/// icon, and the name.
pub fn tree_label(depth: usize, mark: &'static str, mark_color: Hsla, icon: Icon, hue: u32, name: String) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap_1()
        .child(div().ml(pt(depth as f32 * 14.0)).w(pt(14.0)).flex_shrink_0().text_center().text_color(mark_color).child(mark))
        .child(bare_icon(icon, 14.0, hue))
        .child(cut("name", name).flex_1())
}

/// How many lines a file's change adds and removes, at the end of its row.
pub fn line_counts(lines: Option<Lines>, theme: &Theme) -> Div {
    let count = |sign: char, n: u32, hue: u32| (n > 0).then(|| div().text_color(color(hue)).child(format!("{sign}{n}")));
    let lines = lines.unwrap_or(Lines { added: 0, removed: 0 });
    div()
        .flex()
        .flex_shrink_0()
        .gap_1()
        .text_size(pt(12.0))
        .children(count('+', lines.added, theme.palette.added))
        .children(count('−', lines.removed, theme.palette.deleted))
}

pub fn folder_label(depth: usize, open: bool, name: &str, files: usize, theme: &Theme) -> Div {
    tree_label(depth, if open { "▾" } else { "▸" }, color(theme.weak), icons::FOLDER, theme.weak, format!("{name}  ({files})"))
}

/// Rows of height `row` that fit in a list, less one to keep the place.
pub fn page(list: &UniformListScrollHandle, row: f32, cx: &App) -> isize {
    let height = list.0.borrow().base_handle.bounds().size.height;
    nav::page_rows(height.into(), look::scaled(row, cx).into()) as isize
}

/// Where the menu of a list's row goes when a key opens it: under the row, or
/// at the list's edge when that is scrolled away. `height` is that of a row.
pub fn under_row(list: &UniformListScrollHandle, row: usize, height: f32, cx: &App) -> Point<Pixels> {
    let handle = list.0.borrow().base_handle.clone();
    let bounds = handle.bounds();
    let y = bounds.top() + handle.offset().y + look::scaled(height * (row + 1) as f32, cx);
    point(bounds.left() + look::scaled(24.0, cx), y.clamp(bounds.top(), bounds.bottom().max(bounds.top())))
}

/// The circle of one choice among several.
fn radio(on: bool, theme: &Theme) -> Div {
    let dot = color(if on { theme.palette.badge_current } else { theme.weak });
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(pt(14.0))
        .rounded_full()
        .border_1()
        .border_color(dot)
        .when(on, |el| el.child(div().size(pt(8.0)).rounded_full().bg(dot)))
}

/// An option that is on or off, with its box; give it its `on_click` if it is `enabled`.
pub fn check(id: &'static str, label: &'static str, on: bool, enabled: bool, theme: &Theme) -> Stateful<Div> {
    let hover = color(theme.hover);
    let edge = color(if on { theme.palette.badge_current } else { theme.weak });
    let square = div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(pt(14.0))
        .rounded(pt(3.0))
        .border_1()
        .border_color(edge)
        .when(on, |el| el.bg(edge).text_color(gpui::white()).text_size(pt(11.0)).child("✓"));
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .px_1()
        .py(pt(2.0))
        .rounded(pt(4.0))
        .when(enabled, |el| el.hover(move |el| el.bg(hover)))
        .when(!enabled, |el| el.text_color(color(theme.weak)))
        .child(square)
        .child(label)
}

/// The box of a dialog, with its title; show it with `over_window`.
pub fn dialog_panel(title: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .w(pt(420.0))
        .max_w(relative(0.95))
        .p_4()
        .rounded(pt(8.0))
        .border_1()
        .border_color(color(theme.line))
        .bg(color(theme.panel))
        .shadow_lg()
        .child(div().text_size(pt(15.0)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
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
    div().flex().flex_col().min_w(pt(240.0)).p_1().rounded(pt(6.0)).border_1().border_color(color(theme.line)).bg(color(theme.panel)).shadow_lg()
}

/// One choice of a menu, with a line about it; `on` is where the arrow keys are.
pub fn menu_row(id: usize, label: &str, hint: &str, on: bool, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .px_2()
        .py_1()
        .rounded(pt(4.0))
        .when(on, |el| el.bg(color(theme.selection)))
        .child(label.to_string())
        .child(div().text_size(pt(12.0)).text_color(color(theme.weak)).child(hint.to_string()))
}

/// One choice of a longer menu, on one line. Give it its `on_click` if it is `enabled`.
pub fn menu_item(id: usize, label: &str, hint: &str, on: bool, enabled: bool, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .gap_4()
        .justify_between()
        .px_2()
        .py(pt(2.0))
        .rounded(pt(4.0))
        .when(on, |el| el.bg(color(theme.selection)))
        .child(div().when(!enabled, |el| el.text_color(color(theme.weak)).opacity(0.6)).child(label.to_string()))
        .child(div().text_size(pt(12.0)).text_color(color(theme.weak)).when(!enabled, |el| el.opacity(0.6)).child(hint.to_string()))
}

/// The line between groups of choices.
pub fn menu_line(theme: &Theme) -> Div {
    div().h(pt(1.0)).my_1().bg(color(theme.line))
}

/// One of the options of a dialog, with its circle; give it its `on_click`.
pub fn choice(id: usize, label: impl Into<SharedString>, on: bool, theme: &Theme) -> Stateful<Div> {
    let hover = color(theme.hover);
    div()
        .id(("choice", id))
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .py(pt(2.0))
        .rounded(pt(4.0))
        .hover(move |el| el.bg(hover))
        .child(radio(on, theme))
        .child(label.into())
}

/// What git said, without our "git push failed: " before it: a title says that.
pub fn git_said(error: &str) -> String {
    let said = error.strip_prefix("git ").and_then(|rest| rest.split_once(" failed: ")).map(|(_, said)| said);
    said.filter(|said| !said.trim().is_empty()).unwrap_or(error).to_string()
}

/// What an element says when the mouse rests on it, for its `tooltip`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window, cx);
        div()
            .debug_selector(|| format!("tip: {}", self.0))
            .max_w(pt(480.0))
            .px_2()
            .py_1()
            .rounded(pt(4.0))
            .border_1()
            .border_color(color(theme.line))
            .bg(color(theme.panel))
            .shadow_md()
            .text_color(color(theme.text))
            .text_size(pt(12.0))
            .child(self.0.clone())
    }
}

/// A line of weak text where a list would be.
pub fn hint(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div().flex_1().px_3().text_color(color(theme.weak)).child(text.into())
}

/// The most of a mode that its side panel and its lower panel take.
pub const MOST_WIDTH: f32 = 0.6;
pub const MOST_HEIGHT: f32 = 0.75;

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
        EdgeAt::Left => strip.left_0().w(pt(5.0)).h_full().cursor_col_resize(),
        EdgeAt::Right => strip.right_0().w(pt(5.0)).h_full().cursor_col_resize(),
        EdgeAt::Top => strip.left_0().h(pt(5.0)).w_full().cursor_row_resize(),
    };
    strip.on_drag(drag(), |_, _, _, cx| cx.new(|_| Empty))
}

/// What is dragged when a scrollbar is: where in the thumb it was taken.
struct ThumbDrag {
    id: &'static str,
}

/// A vertical scrollbar over the right edge of its (relative) parent. What is
/// under it gets the wheel, but no presses, and does not set the cursor.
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
        .debug_selector(move || id.into())
        .block_mouse_except_scroll()
        .absolute()
        .top_0()
        .right_0()
        .w(pt(10.0))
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
                .right(pt(2.0))
                .w(pt(6.0))
                .h(thumb)
                .rounded(pt(3.0))
                .bg(color(theme.weak).opacity(0.5))
                .hover(|el| el.bg(color(theme.weak)))
                // Kept while it is dragged, also over text.
                .cursor_default()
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
