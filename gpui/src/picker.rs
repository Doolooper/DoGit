//! What the branch and repository windows share: the look of their rows, and
//! the panel with the search box, list and footer.

use gpui::{App, Div, ElementId, Hsla, Pixels, SharedString, Stateful, Window, div, prelude::*};

use crate::look::{self, pt};
use crate::theme::{Theme, color};

pub const ROW: f32 = 24.0;
pub const WIDTH: f32 = 620.0;

/// The height for the list that makes the whole window about 70 % of the main one.
pub fn list_height(window: &Window, cx: &App) -> Pixels {
    (window.viewport_size().height * 0.7 - look::scaled(130.0, cx)).max(look::scaled(ROW * 5.0, cx))
}

pub fn row(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).flex().items_center().gap_1().w_full().h(pt(ROW)).pr_4()
}

/// The look of a row that can be selected.
pub fn selectable(row: Stateful<Div>, selected: bool, theme: &Theme) -> Stateful<Div> {
    let hover = color(theme.hover);
    row.rounded(pt(3.0)).map(|el| if selected { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
}

pub fn header(row: Stateful<Div>, title: &str, theme: &Theme) -> Stateful<Div> {
    row.items_end().pl_2().pb_1().child(small(title.to_uppercase(), theme).text_size(pt(11.0)))
}

/// Weak text at the end of a row.
pub fn small(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div().flex_shrink_0().text_size(pt(12.0)).text_color(color(theme.weak)).child(text.into())
}

/// The space before a row's name, for a mark of one character.
pub fn mark() -> Div {
    div().w(pt(14.0)).flex_shrink_0().text_center()
}

/// The line below the list; a long message from git scrolls.
pub fn footer(text: impl Into<SharedString>, text_color: Hsla) -> Stateful<Div> {
    div().id("footer").max_h(pt(110.0)).overflow_y_scroll().text_size(pt(12.0)).text_color(text_color).child(text.into())
}
