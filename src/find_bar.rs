//! The bar that finds text in the diff or blame below it, and the marks it
//! puts there. Each of the modes has one. What matches is in `find.rs`.

use std::ops::Range;
use std::rc::Rc;

use gpui::{App, ClickEvent, Context, Entity, FocusHandle, Focusable, ScrollStrategy, TextRun, UniformListScrollHandle, Window, div, prelude::*};

use crate::actions::Action;
use crate::field::{Changed, Field};
use crate::find::{Found, Options, Text};
use crate::keys::{self, Down, NextMatch, PageDown, PageUp, PreviousMatch, Up};
use crate::look::{self, pt};
use crate::theme::{Theme, color};
use crate::{diff_view, icons, parts, search, whitespace};

pub struct FindBar {
    field: Entity<Field>,
    /// Gets the keyboard when the bar closes: the diff below.
    below: FocusHandle,
    open: bool,
    /// What is shown below, and the list that scrolls it.
    text: Option<(Text, UniformListScrollHandle)>,
    found: Rc<Found>,
    /// The match that was gone to.
    at: Option<usize>,
    /// Match case, whole words.
    options: Options,
    /// Scroll sideways to the match when the bar is drawn next, where the
    /// line can be measured.
    sideways: bool,
}

/// The matches to mark in a text.
#[derive(Clone)]
pub struct Marks {
    found: Rc<Found>,
    at: Option<usize>,
}

impl Marks {
    /// The places in a line, and whether it is the one that was gone to.
    pub fn in_line(&self, line: usize) -> Vec<(Range<usize>, bool)> {
        let (first, hits) = self.found.in_line(line);
        hits.iter().enumerate().map(|(i, hit)| (hit.range.clone(), self.at == Some(first + i))).collect()
    }
}

impl FindBar {
    pub fn new(below: FocusHandle, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| Field::new("Find in this file", false, cx));
        cx.subscribe(&field, |this, _, _: &Changed, cx| this.typed(cx)).detach();
        Self { field, below, open: false, text: None, found: Rc::default(), at: None, options: Options::default(), sideways: false }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.open = true;
            self.look(cx);
        }
        self.field.update(cx, |field, cx| field.take_focus(window, cx));
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.found = Rc::default();
        self.at = None;
        if self.field.focus_handle(cx).is_focused(window) {
            self.below.focus(window, cx);
        }
        cx.notify();
    }

    /// What is shown below now. To be called before that is drawn, with the
    /// marks for it as the answer.
    pub fn look_in(&mut self, text: Option<Text>, scroll: &UniformListScrollHandle, cx: &App) -> Option<Marks> {
        let same = match (&self.text, &text) {
            (Some((old, _)), Some(new)) => old.is(new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.text = text.map(|text| (text, scroll.clone()));
            self.look(cx);
        }
        self.open.then(|| Marks { found: Rc::clone(&self.found), at: self.at })
    }

    fn look(&mut self, cx: &App) {
        let found = match &self.text {
            Some((text, _)) if self.open => Found::new(self.field.read(cx).text(), self.options, text),
            _ => Found::default(),
        };
        // Read again without a change: stay at the match.
        if found != *self.found {
            self.found = Rc::new(found);
            self.at = None;
        }
    }

    /// Go to the first match from the last one on, or from the top of what is in view.
    fn typed(&mut self, cx: &mut Context<Self>) {
        let last = self.at.and_then(|at| self.found.get(at)).map(|hit| (hit.line, hit.range.start));
        let (line, byte) = last.unwrap_or_else(|| (self.top(cx), 0));
        self.look(cx);
        self.go(self.found.from(line, byte), cx);
    }

    /// Look again with other options, from the same place; the keyboard stays in the field.
    fn set_options(&mut self, options: Options, window: &mut Window, cx: &mut Context<Self>) {
        self.options = options;
        self.typed(cx);
        self.field.focus_handle(cx).focus(window, cx);
    }

    fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        let to = match self.at {
            None if !back => self.found.from(self.top(cx), 0),
            at => search::step(at, self.found.len(), back),
        };
        self.go(to, cx);
    }

    fn go(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        self.at = to;
        self.reveal(cx);
        self.sideways = true;
        cx.notify();
    }

    fn top(&self, cx: &App) -> usize {
        let Some((text, scroll)) = &self.text else { return 0 };
        let rows = diff_view::rows_of(text, scroll, cx);
        let row = (-look::of_list(scroll).offset().y / diff_view::row_height(cx)).ceil().max(0.0) as usize;
        diff_view::line_in_row(text, rows.as_deref(), row, None).map_or(0, |(line, _)| line)
    }

    /// Scroll down or up to the match, if it is not in view already.
    fn reveal(&self, cx: &App) {
        let (Some((text, scroll)), Some(hit)) = (&self.text, self.at.and_then(|at| self.found.get(at))) else { return };
        let at = match text {
            Text::Diff(diff) => diff_view::rows(diff, scroll, cx).row_of(diff, hit.line, hit.range.start),
            Text::Blame(_) => hit.line,
        };
        let list = look::of_list(scroll);
        let (view, offset) = (list.bounds().size, list.offset());
        let row = diff_view::row_height(cx);
        let top = row * at as f32 + offset.y;
        if top < gpui::px(0.0) || top + row > view.height {
            scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
    }

    /// Scroll sideways to the match in a long line, measured as it is laid
    /// out: tabs and wide characters are not one letter wide.
    fn reveal_sideways(&self, window: &Window, cx: &App) {
        let (Some((text, scroll)), Some(hit)) = (&self.text, self.at.and_then(|at| self.found.get(at))) else { return };
        let list = look::of_list(scroll);
        let mut offset = list.offset();
        let (start, width) = match text {
            Text::Diff(diff) => match diff_view::code_place(diff, hit.line, scroll, cx) {
                Some(place) => place,
                // All of it is in view.
                None => return,
            },
            Text::Blame(_) => (look::scaled(look::for_code(crate::blame_view::GUTTER, cx), cx), list.bounds().size.width),
        };
        // As drawn: tabs are spaces, or marks (`whitespace.rs`).
        let line = text.line(hit.line);
        let shown = whitespace::shown(line, look::show_whitespace(cx));
        let (line, range) = shown.as_ref().map_or((line, hit.range.clone()), |shown| (shown.text.as_str(), shown.range(&hit.range)));
        let run = TextRun { len: line.len(), font: look::code_font(cx), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        let layout = window.text_system().layout_line(line, look::code_pixels(cx), &[run], None);
        let (left, right) = (start + layout.x_for_index(range.start), start + layout.x_for_index(range.end));
        if left + offset.x < gpui::px(0.0) || right + offset.x > width {
            offset.x = if right < width { gpui::px(0.0) } else { width / 3.0 - left };
            list.set_offset(offset);
        }
    }

    fn scroll_page(&self, pages: f32, cx: &mut Context<Self>) {
        let Some((_, scroll)) = &self.text else { return };
        let list = look::of_list(scroll);
        let mut offset = list.offset();
        offset.y = (offset.y - list.bounds().size.height * pages).clamp(-list.max_offset().y, gpui::px(0.0));
        list.set_offset(offset);
        cx.notify();
    }
}

/// The icon that opens and closes the bar, for the line above a diff.
pub fn switch(bar: &Entity<FindBar>, theme: &'static Theme, cx: &App) -> impl IntoElement + use<> {
    let (hover, bar) = (color(theme.hover), bar.clone());
    div()
        .id("find")
        .debug_selector(|| "find".into())
        .flex()
        .flex_shrink_0()
        .items_center()
        .h(pt(21.0))
        .px(pt(6.0))
        .rounded(pt(4.0))
        .map(|el| if bar.read(cx).open { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
        .child(parts::bare_icon(icons::SEARCH, 14.0, theme.text))
        .tooltip(parts::tip(keys::tip("Find in this file", Action::Find, cx)))
        .on_click(move |_: &ClickEvent, window, cx| bar.update(cx, |bar, cx| if bar.open { bar.close(window, cx) } else { bar.open(window, cx) }))
}

impl Render for FindBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        if std::mem::take(&mut self.sideways) {
            self.reveal_sideways(window, cx);
        }
        let theme = Theme::of(window, cx);
        let nothing_typed = self.field.read(cx).text().is_empty();
        let count = match (self.found.len(), self.at) {
            _ if nothing_typed || self.text.is_none() => String::new(),
            (0, _) => "No matches".into(),
            (n, Some(at)) => format!("{} of {n}", at + 1),
            (1, None) => "1 match".into(),
            (n, None) => format!("{n} matches"),
        };
        let any = self.found.len() > 0;
        let options = self.options;
        let check = |id: &'static str, label, on: bool, tip, flip: fn(&mut Options), cx: &mut Context<Self>| {
            parts::check(id, label, on, true, theme).debug_selector(|| id.into()).tooltip(parts::tip(tip)).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let mut options = this.options;
                flip(&mut options);
                this.set_options(options, window, cx);
            }))
        };
        let step = |id, icon, back: bool, tip: &'static str, cx: &mut Context<Self>| {
            parts::button(id, "", any, theme)
                .icon(icon)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.step(back, cx)))
                .debug_selector(|| id.into())
                .tooltip(parts::tip(tip))
        };
        div()
            .key_context("Search")
            .on_action(cx.listener(|this, _: &NextMatch, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &PreviousMatch, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll_page(1.0, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll_page(-1.0, cx)))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .pb_1()
            .child(div().flex_1().max_w(pt(320.0)).child(self.field.clone()))
            .child(step("find-previous", icons::UP, true, "Previous match (Shift+Enter)", cx))
            .child(step("find-next", icons::DOWN, false, "Next match (Enter)", cx))
            .child(div().flex_1().min_w_0().truncate().text_color(color(theme.weak)).child(count))
            .child(check("find-case", "Match case", options.case, "Find what is typed only in the same case", |o| o.case = !o.case, cx))
            .child(check("find-words", "Whole words", options.words, "Not where it is a part of a longer word", |o| o.words = !o.words, cx))
            .child(
                parts::button("close-find", "", true, theme)
                    .icon(icons::CLOSE)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx)))
                    .debug_selector(|| "close-find".into())
                    .tooltip(parts::tip("Close (Esc)")),
            )
            .into_any_element()
    }
}

#[cfg(test)]
impl FindBar {
    /// The line of the match that was gone to, and how many there are.
    pub fn shown(&self) -> (Option<usize>, usize) {
        (self.at.and_then(|at| self.found.get(at)).map(|hit| hit.line), self.found.len())
    }
}
