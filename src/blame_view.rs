//! A file's blame: its lines, each run of them with the commit that last
//! changed it, or "Not committed yet" in the working copy. The data comes
//! from `file_history::blame`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gix::ObjectId;
use gpui::{AnyElement, App, ClickEvent, ListHorizontalSizingBehavior, MouseButton, MouseDownEvent, ScrollStrategy, UniformListScrollHandle, Window, div, prelude::*, uniform_list};

use crate::code_select::{Drawn, Selecting};
use crate::diff_view::{self, ROW};
use crate::file_history::Blame;
use crate::find_bar::Marks;
use crate::look::{self, pt};
use crate::theme::{Theme, alpha, color};
use crate::parts::WithScrollbar;
use crate::{branches, git, parts};

/// A blame that was read, or why it could not be.
pub type Read = Result<Arc<Blame>, String>;

const COMMIT: f32 = 248.0;
const NUMBER: f32 = 48.0;
/// What is before the text of a line, with the padding.
pub const GUTTER: f32 = COMMIT + NUMBER + 16.0;

/// Called with the commit whose column was clicked.
pub type OnPick = Rc<dyn Fn(ObjectId, &mut Window, &mut App)>;

/// Called with the line the mouse went down on.
pub type OnPress = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The line the keys go to from `at`, `by` lines on, and scroll to it.
pub fn step(blame: &Blame, at: Option<usize>, by: isize, scroll: &UniformListScrollHandle) -> Option<usize> {
    let to = crate::nav::step(at, blame.lines.len(), by)?;
    scroll.scroll_to_item(to, ScrollStrategy::Nearest);
    Some(to)
}

/// The commit that last changed line `at`, if it is committed.
pub fn commit_of(blame: &Blame, at: Option<usize>) -> Option<ObjectId> {
    let id = blame.commits[blame.lines.get(at?)?.commit].id;
    (!id.is_null()).then_some(id)
}

/// The lines; those that `current` (the commit shown, or `ObjectId::null()`
/// for the working copy) wrote are tinted, and line `at` is where the keys are.
#[allow(clippy::too_many_arguments)]
pub fn body(
    blame: &Arc<Blame>,
    current: ObjectId,
    scroll: &UniformListScrollHandle,
    marks: Option<Marks>,
    select: Selecting,
    at: Option<usize>,
    theme: &'static Theme,
    pick: OnPick,
    press: OnPress,
) -> AnyElement {
    if blame.lines.is_empty() {
        return diff_view::note("The file is empty.", color(theme.weak));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let shown = Arc::clone(blame);
    let watch = select.watch();
    let list = uniform_list("blame", blame.lines.len(), move |range, _, cx| {
        range.map(|i| row(&shown, i, current, now, marks.as_ref(), &select, theme, &pick, cx).when(at == Some(i), |el| el.bg(color(theme.selection))).on_mouse_down(MouseButton::Left, {
            let press = Rc::clone(&press);
            move |_: &MouseDownEvent, window, cx| press(i, window, cx)
        })).collect()
    })
        .with_width_from_item(Some(blame.widest))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .size_full()
        .track_scroll(scroll);
    let handle = scroll.0.borrow().base_handle.clone();
    div().relative().size_full().child(list).child(watch).scrollbar("blame-bar", &handle, theme).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn row(blame: &Blame, i: usize, current: ObjectId, now: i64, marks: Option<&Marks>, select: &Selecting, theme: &'static Theme, pick: &OnPick, cx: &App) -> gpui::Div {
    let found = marks.map_or(Vec::new(), |marks| marks.in_line(i));
    let width = |width: f32| pt(look::for_code(width, cx));
    let line = &blame.lines[i];
    let commit = &blame.commits[line.commit];
    let (weak, hover) = (color(theme.weak), color(theme.hover));
    // The commit is written once per run of its lines, below a rule.
    let first = i == 0 || blame.lines[i - 1].commit != line.commit;
    let gutter = div().id(i).debug_selector(|| format!("blame-{i}")).flex().flex_shrink_0().items_center().w(width(COMMIT)).h_full().pl_2();
    let gutter = if commit.id.is_null() {
        let label = div().text_color(color(theme.palette.modified)).child("Not committed yet");
        gutter.tooltip(parts::tip("Changed in the working copy, staged or not")).when(first, |el| el.child(label))
    } else {
        let hash = commit.id.to_hex_with_len(8).to_string();
        let when = git::format_time(commit.time, commit.offset);
        let tip = format!("{hash} {}\n{} · {when}\nClick to show this commit", commit.summary, commit.author);
        let (id, pick) = (commit.id, Rc::clone(pick));
        gutter
            .cursor_pointer()
            .hover(move |el| el.bg(hover))
            .tooltip(parts::tip(tip))
            .on_click(move |_: &ClickEvent, window, cx| pick(id, window, cx))
            .when(first, |el| {
                el.child(div().w(width(70.0)).flex_shrink_0().text_color(weak).child(hash))
                    .child(div().w(width(112.0)).flex_shrink_0().pr_2().truncate().child(commit.author.clone()))
                    .child(div().text_color(weak).child(branches::relative_age(now, commit.time)))
            })
    };
    let behind = parts::Behind { changed: (&[], gpui::transparent_black()), found: &found, selected: select.in_line(i) };
    let part = 0..line.text.len();
    let code = parts::code(&line.text, blame.lang.filter(|_| look::highlight(cx)), line.state, behind, look::show_whitespace(cx), theme).part(&part);
    let on = Drawn { line: i, side: None, part, layout: code.layout().clone() };
    let row = div()
        .flex()
        .items_center()
        .min_w_full()
        .h(width(ROW))
        .whitespace_nowrap()
        .font(look::code_font(cx))
        .text_size(look::code_size(cx))
        .when(commit.id == current, |el| el.bg(alpha(theme.palette.diff_added_bg)))
        .when(first && i > 0, |el| el.border_t_1().border_color(color(theme.line)))
        .child(gutter)
        .child(div().w(width(NUMBER)).flex_shrink_0().text_right().text_color(weak).child((i + 1).to_string()))
        .child(select.on_code(div().pl_4().pr_4().child(code), on.clone()));
    select.on_row(row, vec![on])
}
