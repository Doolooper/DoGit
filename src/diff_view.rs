//! The diff of one file: a header and the lines, as long as they are.
//! Used for a commit's files and for local changes.

use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyElement, App, ClickEvent, Div, Hsla, ListHorizontalSizingBehavior, UniformListScrollHandle, div, prelude::*, uniform_list};

use crate::actions::Action;
use crate::diff::{FileDiff, LineKind};
use crate::find::Text;
use crate::find_bar::Marks;
use crate::icons::{self, Icon};
use crate::look::{self, pt};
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

pub fn body(diff: Option<&Read>, scroll: &UniformListScrollHandle, picking: Option<Picking>, marks: Option<Marks>, theme: &'static Theme) -> AnyElement {
    match diff {
        None => gpui::Empty.into_any_element(),
        Some(Err(error)) => note(error, color(theme.palette.deleted)),
        Some(Ok(diff)) => match &diff.note {
            Some(text) => note(text, color(theme.weak)),
            None => lines(diff, scroll, picking, marks, theme),
        },
    }
}

fn lines(diff: &Arc<FileDiff>, scroll: &UniformListScrollHandle, picking: Option<Picking>, marks: Option<Marks>, theme: &'static Theme) -> AnyElement {
    // The list is as wide as its longest line.
    let widest = (0..diff.lines.len()).max_by_key(|&i| diff.lines[i].text.len());
    let shown = Arc::clone(diff);
    let draw = move |i, cx: &App| {
        let found = marks.as_ref().map_or(Vec::new(), |marks| marks.in_line(i));
        match &picking {
            None => row(&shown, i, false, &found, theme, cx).into_any_element(),
            Some(Picking { picked, dress }) => dress(i, row(&shown, i, picked.contains(&i), &found, theme, cx), cx),
        }
    };
    let list = uniform_list("diff", diff.lines.len(), move |range, _, cx| range.map(|i| draw(i, cx)).collect())
        .with_width_from_item(widest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .size_full()
        .track_scroll(scroll);
    let handle = scroll.0.borrow().base_handle.clone();
    div().relative().size_full().child(list).child(parts::scrollbar("diff-bar", &handle, theme)).into_any_element()
}

fn row(diff: &FileDiff, i: usize, picked: bool, found: &[(Range<usize>, bool)], theme: &'static Theme, cx: &App) -> Div {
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
    let code = match line.kind {
        LineKind::Hunk => div().text_color(weak).child(line.text.clone()),
        kind => {
            let hue = if kind == LineKind::Added { theme.palette.diff_added_word } else { theme.palette.diff_removed_word };
            let changed = diff.words.get(&i).map_or(&[][..], Vec::as_slice);
            let lang = diff.lang.filter(|_| look::highlight(cx));
            div().child(parts::code_line(&line.text, lang, line.state, (changed, alpha(hue)), found, look::show_whitespace(cx), theme))
        }
    };
    let gutter = div()
        .flex()
        .flex_shrink_0()
        .h_full()
        .items_center()
        .when(picked, |el| el.bg(color(theme.selection)))
        .child(number(line.old_no))
        .child(number(line.new_no))
        .child(div().w(width(SIGN)).flex_shrink_0().text_center().child(sign));
    div()
        .flex()
        .items_center()
        .min_w_full()
        .h(width(ROW))
        .whitespace_nowrap()
        .font(look::code_font(cx))
        .text_size(look::code_size(cx))
        .when_some(bg, |el, bg| el.bg(alpha(bg)))
        .child(gutter)
        .child(code.pr_4())
}

/// The switches of the line above a diff: changes of whitespace left out
/// (-w), and the whole file.
pub fn switches(theme: &'static Theme, cx: &App) -> impl IntoElement + use<> {
    let options = look::diff_options(cx);
    let space = if options.ignore_space { "Show changes of whitespace again" } else { "Ignore changes of whitespace, as git diff -w" };
    let whole = if options.whole { "Show only the lines around the changes" } else { "Show the whole file" };
    div()
        .flex()
        .flex_shrink_0()
        .gap_1()
        .child(switch("ignore-space", icons::SPACE, options.ignore_space, keys::tip(space, Action::IgnoreWhitespace, cx), Box::new(keys::IgnoreWhitespace), theme))
        .child(switch("whole-file", icons::WHOLE, options.whole, keys::tip(whole, Action::WholeFile, cx), Box::new(keys::WholeFile), theme))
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
