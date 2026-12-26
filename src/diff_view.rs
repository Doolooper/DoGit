//! The diff of one file: a header and the lines, as long as they are, in one
//! column or side by side. Used for a commit's files, stashes and local
//! changes.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, PoisonError};

use gpui::{AnyElement, App, Bounds, ClickEvent, Div, DragMoveEvent, Global, Hsla, ListHorizontalSizingBehavior, Pixels, UniformListScrollHandle, Window, canvas, div, prelude::*, px, uniform_list};

use crate::actions::Action;
use crate::code_select::{Drawn, Selecting};
use crate::diff::{FileDiff, LineKind};
use crate::find::Text;
use crate::find_bar::Marks;
use crate::icons::{self, Icon};
use crate::look::{self, pt};
use crate::parts::{EdgeAt, WithScrollbar};
use crate::rows::{Layout, Part, Rows};
use crate::{keys, parts};
use crate::theme::{Theme, alpha, color};

pub const ROW: f32 = 18.0;
const NUMBER: f32 = 48.0;
const SIGN: f32 = 20.0;
/// What is before the text of a line.
pub const GUTTER: f32 = 2.0 * NUMBER + SIGN;

/// How high a line of a diff or a blame is on the screen.
pub fn row_height(cx: &App) -> gpui::Pixels {
    look::scaled(look::for_code(ROW, cx), cx)
}

/// A diff that was read, or why it could not be.
pub type Read = Result<Arc<FileDiff>, String>;

/// Adds to a row of the diff what the mouse does there.
pub type Dress = Rc<dyn Fn(usize, Div, &App) -> AnyElement>;

/// For lines that can be picked.
pub struct Picking {
    pub picked: BTreeSet<usize>,
    pub dress: Dress,
}

/// What can be searched of a diff.
pub fn text(diff: Option<&Read>) -> Option<Text> {
    let diff = diff?.as_ref().ok().filter(|diff| diff.note.is_none())?;
    Some(Text::Diff(Arc::clone(diff)))
}

/// The line above a diff: the file, and how many lines were added and deleted.
/// `file` is its change letter, the letter's colour and its path.
pub fn header(file: Option<(&str, Hsla, &str)>, diff: Option<&Read>, theme: &Theme) -> Div {
    let counts = diff.and_then(|diff| diff.as_ref().ok()).filter(|diff| diff.note.is_none()).map(|diff| (diff.additions, diff.deletions));
    div()
        .flex()
        .flex_shrink_0()
        .gap_2()
        .px_3()
        .py_1()
        .when_some(file, |el, (letter, color, path)| {
            el.child(div().text_color(color).child(letter.to_string())).child(parts::cut("path", path.to_string()))
        })
        .when_some(counts, |el, (added, deleted)| {
            el.child(div().text_color(color(theme.palette.added)).child(format!("+{added}")))
                .child(div().text_color(color(theme.palette.deleted)).child(format!("−{deleted}")))
        })
}

/// Words where the lines would be.
pub fn note(text: &str, color: Hsla) -> AnyElement {
    div().p_3().text_color(color).child(text.to_string()).into_any_element()
}

pub fn body(diff: Option<&Read>, scroll: &UniformListScrollHandle, picking: Option<Picking>, marks: Option<Marks>, select: Selecting, theme: &'static Theme, cx: &App) -> AnyElement {
    match diff {
        None => gpui::Empty.into_any_element(),
        Some(Err(error)) => note(error, color(theme.palette.deleted)),
        Some(Ok(diff)) => match &diff.note {
            Some(text) => note(text, color(theme.weak)),
            None if look::side_by_side(cx) => sides(diff, scroll, picking, marks, select, theme, cx),
            None => lines(diff, scroll, picking, marks, select, theme, cx),
        },
    }
}

/// How much of the width the old side takes, side by side; half at first.
/// One for all the diffs, as long as DoGit runs.
struct OldShare(f32);

impl Global for OldShare {}

/// What is dragged when the line between the sides is.
struct SidesEdge;

/// The least of a side that is left, in points: its line numbers and some code.
const LEAST_SIDE: f32 = NUMBER + SIGN + 60.0;
/// Room after the code.
const AFTER: f32 = 16.0;
const AFTER_WRAPPED: f32 = 6.0;

/// How wide the two sides are in a view as wide as this.
fn widths(view: Pixels, cx: &App) -> [Pixels; 2] {
    let share = cx.try_global::<OldShare>().map_or(0.5, |share| share.0);
    crate::rows::split(view.into(), share, look::scaled(look::for_code(LEAST_SIDE, cx), cx).into()).map(px)
}

/// What is before the code of a line on one side.
fn side_gutter(cx: &App) -> Pixels {
    look::scaled(look::for_code(NUMBER + SIGN, cx), cx)
}

/// The list's width, when it was last drawn.
fn view_width(scroll: &UniformListScrollHandle) -> Pixels {
    look::of_list(scroll).bounds().size.width
}

/// The rows that `diff` is drawn in, in the list that `scroll` scrolls. When
/// they become others, what is at the top of the view stays there.
pub fn rows(diff: &FileDiff, scroll: &UniformListScrollHandle, cx: &App) -> Arc<Rows> {
    let (sides, view) = (look::side_by_side(cx), view_width(scroll));
    let (font, size) = (look::code_font(cx), look::code_pixels(cx));
    // Not before the list was drawn: then its width is known.
    let wrap = (look::word_wrap(cx) && view > px(0.0)).then(|| {
        let after = look::scaled(AFTER_WRAPPED, cx);
        let room = |width: Pixels| f32::from((width - after).max(size));
        if sides { widths(view, cx).map(|width| room(width - side_gutter(cx))) } else { [room(view - look::scaled(look::for_code(GUTTER, cx), cx)); 2] }
    });
    let layout = Layout { sides, wrap, font: (font.family.to_string(), size.into()) };
    let mut kept = diff.rows.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(rows) = kept.as_ref().filter(|rows| rows.layout == layout) {
        return Arc::clone(rows);
    }
    let text = cx.text_system();
    let id = text.resolve_font(&font);
    let mut measured: HashMap<char, f32> = HashMap::new();
    let mut ascii = [None; 128];
    let measure = |c: char| f32::from(text.layout_width(id, size, c));
    let rows = Arc::new(Rows::new(diff, layout, |c| match ascii.get_mut(c as usize) {
        Some(width) => *width.get_or_insert_with(|| measure(c)),
        None => *measured.entry(c).or_insert_with(|| measure(c)),
    }));
    if let Some(before) = kept.replace(Arc::clone(&rows)) {
        let (list, height) = (look::of_list(scroll), row_height(cx));
        let mut offset = list.offset();
        let top = -offset.y / height;
        if top > 0.0 {
            let row = before.moved(&rows, diff, top as usize);
            offset.y = -height * (row as f32 + top.fract());
            list.set_offset(offset);
        }
    }
    rows
}

/// `rows` of a diff; those of a blame are its lines.
pub fn rows_of(text: &Text, scroll: &UniformListScrollHandle, cx: &App) -> Option<Arc<Rows>> {
    match text {
        Text::Diff(diff) => Some(rows(diff, scroll, cx)),
        Text::Blame(_) => None,
    }
}

/// The line in `row` of `text`, with `rows_of` it, and the bytes shown there:
/// that on `side`, side by side.
pub fn line_in_row(text: &Text, rows: Option<&Rows>, row: usize, side: Option<bool>) -> Option<(usize, Range<usize>)> {
    match (text, rows) {
        (Text::Diff(diff), Some(rows)) => rows.line_in(diff, row, side).map(|(i, part)| (i, part.range)),
        _ => (row < text.len()).then(|| (row, 0..text.line(row).len())),
    }
}

/// Where the code of line `i` starts, not scrolled sideways, and how wide the
/// part of the view is that it is seen in. `None` when lines are wrapped.
pub fn code_place(diff: &FileDiff, i: usize, scroll: &UniformListScrollHandle, cx: &App) -> Option<(Pixels, Pixels)> {
    if look::word_wrap(cx) {
        return None;
    }
    let view = view_width(scroll);
    if !look::side_by_side(cx) {
        return Some((look::scaled(look::for_code(GUTTER, cx), cx), view));
    }
    // The line numbers stay where they are, and an unchanged line is on both sides.
    let new = diff.lines[i].kind == LineKind::Added;
    Some((px(0.0), widths(view, cx)[usize::from(new)] - side_gutter(cx)))
}

/// Draws again when the list came out as wide as it was not known to be.
fn check_width(scroll: &UniformListScrollHandle) -> impl IntoElement + use<> {
    let (list, view) = (scroll.clone(), view_width(scroll));
    let check = move |_: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        if view_width(&list) != view {
            window.defer(cx, |window, _| window.refresh());
        }
    };
    canvas(check, |_, (), _, _| ()).absolute().size_0()
}

/// The old file's lines on the left and the new file's on the right, with a
/// line between them that can be dragged. Lines longer than their side are
/// wrapped, or scrolled sideways, both sides together. A hunk's header goes
/// across both.
fn sides(diff: &Arc<FileDiff>, scroll: &UniformListScrollHandle, picking: Option<Picking>, marks: Option<Marks>, select: Selecting, theme: &'static Theme, cx: &App) -> AnyElement {
    let rows = rows(diff, scroll, cx);
    let (shown, laid, list) = (Arc::clone(diff), Arc::clone(&rows), look::of_list(scroll));
    let watch = select.watch();
    // How wide each side would be to show its longest line.
    let wanted = rows.longest.map(|columns| side_gutter(cx) + look::scaled(AFTER, cx) + advance(cx) * columns as f32);
    let wrapped = Wrapped::default();
    let draw = move |row: usize, cx: &App| {
        let view = list.bounds().size.width;
        let widths = widths(view, cx);
        // The list scrolls sideways by what the longest lines need more, but
        // only their code goes with it: the row is put back where it was.
        let hidden = if laid.layout.wrap.is_some() { px(0.0) } else { (wanted[0] - widths[0]).max(wanted[1] - widths[1]).max(px(0.0)) };
        let x = if hidden > px(0.0) { list.offset().x } else { px(0.0) };
        let (at, nth) = laid.at(row);
        let pair = shown.pairs()[at];
        let found = |i: usize| marks.as_ref().map_or(Vec::new(), |marks| marks.in_line(i));
        let dressed = |i: usize, el: Div| match &picking {
            None => el.into_any_element(),
            Some(Picking { dress, .. }) => dress(i, el, cx),
        };
        let picked = |i: usize| picking.as_ref().is_some_and(|picking| picking.picked.contains(&i));
        let line = |i: usize, new: Option<bool>| {
            let part = laid.part(i, new == Some(true), nth, shown.lines[i].text.len());
            row_of(&shown, i, part, picked(i), &found(i), new, Some(x), &wrapped, &select, theme, cx)
        };
        let whole = div().w(view + hidden);
        if let Some(i) = pair.old.filter(|&i| shown.lines[i].kind == LineKind::Hunk) {
            return whole.child(dressed(i, line(i, None).0.w(view).ml(-x))).into_any_element();
        }
        let mut code = Vec::new();
        let mut side = |at: Option<usize>, new: bool| -> AnyElement {
            let half = div().w(widths[usize::from(new)]).flex_shrink_0().overflow_hidden();
            match at {
                Some(i) => {
                    let (line, on) = line(i, Some(new));
                    code.extend(on);
                    dressed(i, half.child(line))
                }
                // Nothing on this side: the other has more lines here.
                None => half.h(pt(look::for_code(ROW, cx))).bg(color(theme.line).opacity(0.35)).into_any_element(),
            }
        };
        let row = div()
            .flex()
            .w(view)
            .ml(-x)
            .child(side(pair.old, false))
            .child(div().w(px(1.0)).flex_shrink_0().h(pt(look::for_code(ROW, cx))).bg(color(theme.line)))
            .child(side(pair.new, true));
        whole.child(select.on_row(row, code)).into_any_element()
    };
    let list = uniform_list("diff", rows.len(), move |range, _, cx| range.map(|row| draw(row, cx)).collect())
        .with_width_from_item(Some(0))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .size_full()
        .track_scroll(scroll);
    let handle = look::of_list(scroll);
    let dragged = handle.clone();
    let edge = parts::splitter("sides-edge", EdgeAt::At(widths(view_width(scroll), cx)[0]), || SidesEdge)
        .debug_selector(|| "sides-edge".into())
        // Or text would be selected below it.
        .block_mouse_except_scroll()
        .on_click(|event: &ClickEvent, window, cx| {
            if event.click_count() == 2 {
                cx.set_global(OldShare(0.5));
                window.refresh();
            }
        })
        .tooltip(parts::tip("Drag to resize, double-click for halves"));
    div()
        .relative()
        .size_full()
        .debug_selector(|| "side-by-side".into())
        .on_drag_move(move |event: &DragMoveEvent<SidesEdge>, window, cx| {
            let view = dragged.bounds();
            if view.size.width > px(0.0) {
                cx.set_global(OldShare(((event.event.position.x - view.left()) / view.size.width).clamp(0.0, 1.0)));
                window.refresh();
            }
        })
        .child(list)
        .child(check_width(scroll))
        .child(watch)
        .child(edge)
        .diff_scrollbar("diff-bar", &handle, diff, &rows, theme)
        .into_any_element()
}

/// How wide a letter of code is.
fn advance(cx: &App) -> Pixels {
    let text = cx.text_system();
    text.advance(text.resolve_font(&look::code_font(cx)), look::code_pixels(cx), 'm').map_or(look::code_pixels(cx) * 0.6, |size| size.width)
}

fn lines(diff: &Arc<FileDiff>, scroll: &UniformListScrollHandle, picking: Option<Picking>, marks: Option<Marks>, select: Selecting, theme: &'static Theme, cx: &App) -> AnyElement {
    let rows = rows(diff, scroll, cx);
    let wraps = look::word_wrap(cx);
    // The list is as wide as its longest line, unless lines are wrapped.
    let widest = (0..diff.lines.len()).max_by_key(|&i| diff.lines[i].text.len()).filter(|_| !wraps);
    let (shown, laid) = (Arc::clone(diff), Arc::clone(&rows));
    let watch = select.watch();
    let wrapped = Wrapped::default();
    let draw = move |row: usize, cx: &App| {
        let (i, nth) = laid.at(row);
        let found = marks.as_ref().map_or(Vec::new(), |marks| marks.in_line(i));
        let picked = picking.as_ref().is_some_and(|picking| picking.picked.contains(&i));
        let part = laid.part(i, false, nth, shown.lines[i].text.len());
        let (row, on) = row_of(&shown, i, part, picked, &found, None, wraps.then_some(px(0.0)), &wrapped, &select, theme, cx);
        let row = select.on_row(row, on.into_iter().collect());
        match &picking {
            None => row.into_any_element(),
            Some(Picking { dress, .. }) => dress(i, row, cx),
        }
    };
    let list = uniform_list("diff", rows.len(), move |range, _, cx| range.map(|row| draw(row, cx)).collect())
        .with_width_from_item(widest)
        .with_horizontal_sizing_behavior(if wraps { ListHorizontalSizingBehavior::FitList } else { ListHorizontalSizingBehavior::Unconstrained })
        .size_full()
        .track_scroll(scroll);
    let handle = look::of_list(scroll);
    div().relative().size_full().child(list).child(check_width(scroll)).child(watch).diff_scrollbar("diff-bar", &handle, diff, &rows, theme).into_any_element()
}

/// The wrapped lines of a frame, as they are drawn.
type Wrapped = RefCell<HashMap<usize, parts::Code>>;

/// A row of line `i`, with both line numbers, or on one side (`Some(true)`
/// for the new file) with that side's; and its code, unless it is a hunk's
/// header, which cannot be selected. With `within` the row is as wide as what
/// it is in, and its code is that far to the left; or else as wide as the code.
#[allow(clippy::too_many_arguments)]
fn row_of(diff: &FileDiff, i: usize, part: Part, picked: bool, found: &[(Range<usize>, bool)], side: Option<bool>, within: Option<Pixels>, wrapped: &Wrapped, select: &Selecting, theme: &'static Theme, cx: &App) -> (Div, Option<Drawn>) {
    let line = &diff.lines[i];
    let (bg, sign) = match line.kind {
        LineKind::Hunk => (Some(theme.palette.diff_hunk_bg), ""),
        LineKind::Added => (Some(theme.palette.diff_added_bg), "+"),
        LineKind::Removed => (Some(theme.palette.diff_removed_bg), "−"),
        LineKind::Context => (None, ""),
    };
    let weak = color(theme.weak);
    let width = |width: f32| pt(look::for_code(width, cx));
    // Only the first row of a line has its number and sign.
    let first = part.nth == 0;
    let number = |no: Option<u32>| div().w(width(NUMBER)).flex_shrink_0().text_right().text_color(weak).child(no.filter(|_| first).map(|n| n.to_string()).unwrap_or_default());
    let (code, on) = match line.kind {
        LineKind::Hunk => (div().text_color(weak).pr_4().when(within.is_some(), |el| el.flex_1().min_w_0().truncate()).child(line.text.clone()), None),
        kind => {
            let hue = if kind == LineKind::Added { theme.palette.diff_added_word } else { theme.palette.diff_removed_word };
            let changed = diff.words.get(&i).map_or(&[][..], Vec::as_slice);
            let lang = diff.lang.filter(|_| look::highlight(cx));
            let make = || {
                let behind = parts::Behind { changed: (changed, alpha(hue)), found, selected: select.in_line(i) };
                parts::code(&line.text, lang, line.state, behind, look::show_whitespace(cx), theme)
            };
            // The rows of a wrapped line are cut from one: it may be very long.
            let code = if part.range == (0..line.text.len()) { make().part(&part.range) } else { wrapped.borrow_mut().entry(i).or_insert_with(make).part(&part.range) };
            let on = Drawn { line: i, side, part: part.range, layout: code.layout().clone() };
            let code = select.on_code(div().pr_4().pl(px(part.indent)).child(code), on.clone());
            let code = match within {
                Some(x) => div().flex().flex_1().min_w_0().h_full().overflow_hidden().child(code.ml(x)),
                None => code,
            };
            (code, Some(on))
        }
    };
    let gutter = div()
        .flex()
        .flex_shrink_0()
        .h_full()
        .items_center()
        .when(picked, |el| el.bg(color(theme.selection)))
        .when(side != Some(true), |el| el.child(number(line.old_no)))
        .when(side != Some(false), |el| el.child(number(line.new_no)))
        .child(div().w(width(SIGN)).flex_shrink_0().text_center().child(if first { sign } else { "" }));
    let row = div()
        .flex()
        .items_center()
        .map(|el| if within.is_some() { el.w_full() } else { el.min_w_full() })
        .h(width(ROW))
        .whitespace_nowrap()
        .font(look::code_font(cx))
        .text_size(look::code_size(cx))
        .when_some(bg, |el, bg| el.bg(alpha(bg)))
        .child(gutter)
        .child(code);
    (row, on)
}

/// The switches of the line above a diff: changes of whitespace left out
/// (-w), the whole file, side by side, and long lines wrapped.
pub fn switches(theme: &'static Theme, cx: &App) -> impl IntoElement + use<> {
    let options = look::diff_options(cx);
    let space = if options.ignore_space { "Show changes of whitespace again" } else { "Ignore changes of whitespace, as git diff -w" };
    let whole = if options.whole { "Show only the lines around the changes" } else { "Show the whole file" };
    let sides = look::side_by_side(cx);
    let sides_tip = if sides { "Show the diff in one column" } else { "Show the old file and the new one side by side" };
    let wrap = look::word_wrap(cx);
    let wrap_tip = if wrap { "Do not wrap long lines" } else { "Wrap long lines" };
    div()
        .flex()
        .flex_shrink_0()
        .gap_1()
        .child(switch("ignore-space", icons::SPACE, options.ignore_space, keys::tip(space, Action::IgnoreWhitespace, cx), Box::new(keys::IgnoreWhitespace), theme))
        .child(switch("whole-file", icons::WHOLE, options.whole, keys::tip(whole, Action::WholeFile, cx), Box::new(keys::WholeFile), theme))
        .child(switch("side-by-side-switch", icons::SIDES, sides, keys::tip(sides_tip, Action::SideBySide, cx), Box::new(keys::SideBySide), theme))
        .child(switch("word-wrap", icons::WRAP, wrap, keys::tip(wrap_tip, Action::WordWrap, cx), Box::new(keys::WordWrap), theme))
}

/// A switch drawn as `icon`, on while `on`, that dispatches `action`.
fn switch(id: &'static str, icon: Icon, on: bool, tip: String, action: Box<dyn gpui::Action>, theme: &'static Theme) -> impl IntoElement + use<> {
    let hover = color(theme.hover);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex()
        .flex_shrink_0()
        .items_center()
        .h(pt(21.0))
        .px(pt(4.0))
        .rounded(pt(4.0))
        .map(|el| if on { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
        .child(parts::bare_icon(icon, 14.0, if on { theme.text } else { theme.weak }))
        .tooltip(parts::tip(tip))
        .on_click(move |_: &ClickEvent, window, cx| window.dispatch_action(action.boxed_clone(), cx))
}
