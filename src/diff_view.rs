//! The diff of one file: a header and the lines, as long as they are, in one
//! column or side by side. Used for a commit's files, stashes and local
//! changes.

use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyElement, App, ClickEvent, Div, Hsla, ListHorizontalSizingBehavior, Pixels, TextLayout, UniformListScrollHandle, div, prelude::*, px, uniform_list};

use crate::actions::Action;
use crate::code_select::Selecting;
use crate::diff::{FileDiff, LineKind};
use crate::find::Text;
use crate::find_bar::Marks;
use crate::icons::{self, Icon};
use crate::look::{self, pt};
use crate::parts::WithScrollbar;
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
            None => lines(diff, scroll, picking, marks, select, theme),
        },
    }
}

/// The old file's lines on the left and the new file's on the right, each
/// side as wide as the longest line (or half the view), scrolled together.
/// A hunk's header goes across both.
fn sides(diff: &Arc<FileDiff>, scroll: &UniformListScrollHandle, picking: Option<Picking>, marks: Option<Marks>, select: Selecting, theme: &'static Theme, cx: &App) -> AnyElement {
    let width = side_width(diff, cx);
    let shown = Arc::clone(diff);
    let watch = select.watch();
    let draw = move |row: usize, cx: &App| {
        let pair = shown.pairs()[row];
        let found = |i: usize| marks.as_ref().map_or(Vec::new(), |marks| marks.in_line(i));
        let dressed = |i: usize, el: Div| match &picking {
            None => el.into_any_element(),
            Some(Picking { dress, .. }) => dress(i, el, cx),
        };
        let picked = |i: usize| picking.as_ref().is_some_and(|picking| picking.picked.contains(&i));
        if let Some(i) = pair.old.filter(|&i| shown.lines[i].kind == LineKind::Hunk) {
            return dressed(i, row_of(&shown, i, picked(i), &found(i), None, &select, theme, cx).0);
        }
        let mut lines = Vec::new();
        let mut side = |at: Option<usize>, new: bool| -> AnyElement {
            let half = div().flex_1().flex_basis(px(0.0)).min_w(width).overflow_hidden();
            match at {
                Some(i) => {
                    let (line, layout) = row_of(&shown, i, picked(i), &found(i), Some(new), &select, theme, cx);
                    lines.extend(layout.map(|layout| (i, Some(new), layout)));
                    dressed(i, half.child(line))
                }
                // Nothing on this side: the other has more lines here.
                None => half.h(pt(look::for_code(ROW, cx))).bg(color(theme.line).opacity(0.35)).into_any_element(),
            }
        };
        let row = div()
            .flex()
            .min_w_full()
            .child(side(pair.old, false))
            .child(div().w(px(1.0)).flex_shrink_0().h(pt(look::for_code(ROW, cx))).bg(color(theme.line)))
            .child(side(pair.new, true));
        select.on_row(row, lines).into_any_element()
    };
    let list = uniform_list("diff", diff.pairs().len(), move |range, _, cx| range.map(|row| draw(row, cx)).collect())
        .with_width_from_item(Some(0))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .size_full()
        .track_scroll(scroll);
    let handle = scroll.0.borrow().base_handle.clone();
    div().relative().size_full().debug_selector(|| "side-by-side".into()).child(list).child(watch).diff_scrollbar("diff-bar", &handle, diff, true, theme).into_any_element()
}

/// The row of the list that line `i` is in, as the diff is drawn.
pub fn row_for(diff: &FileDiff, i: usize, cx: &App) -> usize {
    if look::side_by_side(cx) { diff.pair_of(i) } else { i }
}

/// How many rows `text` has, as it is drawn.
pub fn rows(text: &Text, cx: &App) -> usize {
    match text {
        Text::Diff(diff) if look::side_by_side(cx) => diff.pairs().len(),
        text => text.len(),
    }
}

/// The line in `row` of `text` as it is drawn: that on `side`, side by side.
pub fn line_in_row(text: &Text, row: usize, side: Option<bool>, cx: &App) -> Option<usize> {
    match text {
        Text::Diff(diff) if look::side_by_side(cx) => {
            let pair = diff.pairs().get(row)?;
            if side == Some(false) { pair.old } else { pair.new }
        }
        text => (row < text.len()).then_some(row),
    }
}

/// Where the text of line `i` starts in its row, as the diff is drawn.
pub fn text_start(diff: &FileDiff, i: usize, cx: &App) -> Pixels {
    if !look::side_by_side(cx) {
        return look::scaled(look::for_code(GUTTER, cx), cx);
    }
    // A line that is only in the new file is on the right.
    let right = diff.pairs().get(diff.pair_of(i)).is_some_and(|pair| pair.old != Some(i));
    let left = if right { side_width(diff, cx) + px(1.0) } else { px(0.0) };
    left + look::scaled(look::for_code(NUMBER + SIGN, cx), cx)
}

/// How wide one side is: its line numbers, sign and longest line.
fn side_width(diff: &FileDiff, cx: &App) -> Pixels {
    let font = look::code_font(cx);
    let text = cx.text_system();
    let advance = text.advance(text.resolve_font(&font), look::code_pixels(cx), 'm').map_or(look::code_pixels(cx) * 0.6, |size| size.width);
    look::scaled(look::for_code(NUMBER + SIGN, cx) + 16.0, cx) + advance * diff.max_chars as f32
}

fn lines(diff: &Arc<FileDiff>, scroll: &UniformListScrollHandle, picking: Option<Picking>, marks: Option<Marks>, select: Selecting, theme: &'static Theme) -> AnyElement {
    // The list is as wide as its longest line.
    let widest = (0..diff.lines.len()).max_by_key(|&i| diff.lines[i].text.len());
    let shown = Arc::clone(diff);
    let watch = select.watch();
    let draw = move |i, cx: &App| {
        let found = marks.as_ref().map_or(Vec::new(), |marks| marks.in_line(i));
        let picked = picking.as_ref().is_some_and(|picking| picking.picked.contains(&i));
        let (row, layout) = row_of(&shown, i, picked, &found, None, &select, theme, cx);
        let row = select.on_row(row, layout.map(|layout| (i, None, layout)).into_iter().collect());
        match &picking {
            None => row.into_any_element(),
            Some(Picking { dress, .. }) => dress(i, row, cx),
        }
    };
    let list = uniform_list("diff", diff.lines.len(), move |range, _, cx| range.map(|i| draw(i, cx)).collect())
        .with_width_from_item(widest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .size_full()
        .track_scroll(scroll);
    let handle = scroll.0.borrow().base_handle.clone();
    div().relative().size_full().child(list).child(watch).diff_scrollbar("diff-bar", &handle, diff, false, theme).into_any_element()
}

/// Line `i`, with both line numbers, or on one side (`Some(true)` for the
/// new file) with that side's; and where its code is, unless it is a hunk's
/// header, which cannot be selected.
#[allow(clippy::too_many_arguments)]
fn row_of(diff: &FileDiff, i: usize, picked: bool, found: &[(Range<usize>, bool)], side: Option<bool>, select: &Selecting, theme: &'static Theme, cx: &App) -> (Div, Option<TextLayout>) {
    let line = &diff.lines[i];
    let (bg, sign) = match line.kind {
        LineKind::Hunk => (Some(theme.palette.diff_hunk_bg), ""),
        LineKind::Added => (Some(theme.palette.diff_added_bg), "+"),
        LineKind::Removed => (Some(theme.palette.diff_removed_bg), "−"),
        LineKind::Context => (None, ""),
    };
    let weak = color(theme.weak);
    let width = |width: f32| pt(look::for_code(width, cx));
    let number = |no: Option<u32>| div().w(width(NUMBER)).flex_shrink_0().text_right().text_color(weak).child(no.map(|n| n.to_string()).unwrap_or_default());
    let (code, layout) = match line.kind {
        LineKind::Hunk => (div().text_color(weak).pr_4().child(line.text.clone()), None),
        kind => {
            let hue = if kind == LineKind::Added { theme.palette.diff_added_word } else { theme.palette.diff_removed_word };
            let changed = diff.words.get(&i).map_or(&[][..], Vec::as_slice);
            let lang = diff.lang.filter(|_| look::highlight(cx));
            let behind = parts::Behind { changed: (changed, alpha(hue)), found, selected: select.in_line(i) };
            let code = parts::code_line(&line.text, lang, line.state, behind, look::show_whitespace(cx), theme);
            let layout = code.layout().clone();
            (select.on_code(div().pr_4().child(code), i, side, layout.clone()), Some(layout))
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
        .child(div().w(width(SIGN)).flex_shrink_0().text_center().child(sign));
    let row = div()
        .flex()
        .items_center()
        .min_w_full()
        .h(width(ROW))
        .whitespace_nowrap()
        .font(look::code_font(cx))
        .text_size(look::code_size(cx))
        .when_some(bg, |el, bg| el.bg(alpha(bg)))
        .child(gutter)
        .child(code);
    (row, layout)
}

/// The switches of the line above a diff: changes of whitespace left out
/// (-w), the whole file, and side by side.
pub fn switches(theme: &'static Theme, cx: &App) -> impl IntoElement + use<> {
    let options = look::diff_options(cx);
    let space = if options.ignore_space { "Show changes of whitespace again" } else { "Ignore changes of whitespace, as git diff -w" };
    let whole = if options.whole { "Show only the lines around the changes" } else { "Show the whole file" };
    let sides = look::side_by_side(cx);
    let sides_tip = if sides { "Show the diff in one column" } else { "Show the old file and the new one side by side" };
    div()
        .flex()
        .flex_shrink_0()
        .gap_1()
        .child(switch("ignore-space", icons::SPACE, options.ignore_space, keys::tip(space, Action::IgnoreWhitespace, cx), Box::new(keys::IgnoreWhitespace), theme))
        .child(switch("whole-file", icons::WHOLE, options.whole, keys::tip(whole, Action::WholeFile, cx), Box::new(keys::WholeFile), theme))
        .child(switch("side-by-side-switch", icons::SIDES, sides, keys::tip(sides_tip, Action::SideBySide, cx), Box::new(keys::SideBySide), theme))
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
