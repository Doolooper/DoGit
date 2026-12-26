//! Selecting the text of a diff or a blame with the mouse, and copying it,
//! also from its right-click menu.
//! Each of the modes has one. What is selected is in `selection.rs`.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    App, ClickEvent, ClipboardItem, Context, Div, EventEmitter, FocusHandle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Task, TextLayout, UniformListScrollHandle,
    WeakEntity, Window, actions, canvas, div, prelude::*, px,
};

use crate::find::Text;
use crate::selection::{Selection, Unit};
use crate::keys::{Cancel, Confirm, Down, Up};
use crate::theme::Theme;
use crate::{diff_view, keys, look, parts, shortcuts, whitespace};

actions!(code, [CopyCode, SelectCode]);

/// How often a drag above or below the text scrolls it, and by how many rows.
const TICK: Duration = Duration::from_millis(50);
const ROWS: f32 = 2.0;

pub fn bindings(cx: &App) -> Vec<gpui::KeyBinding> {
    vec![keys::bind("secondary-c", CopyCode, "Code", cx), keys::bind("secondary-a", SelectCode, "Code", cx)]
}

/// Some text is selected now, with the mouse or the keys.
pub struct Selected;

/// The code that a row shows: this part of a line, on this side of a diff
/// side by side, and where it is on the screen.
#[derive(Clone)]
pub struct Drawn {
    pub line: usize,
    pub side: Option<bool>,
    pub part: Range<usize>,
    pub layout: TextLayout,
}

/// The right-click menu.
struct Menu {
    /// The line it was opened on, which is copied when nothing is selected.
    line: usize,
    /// The choice the arrow keys are on.
    at: usize,
    position: Point<Pixels>,
}

pub struct CodeSelect {
    /// Gets the keyboard when the text is pressed on.
    focus: FocusHandle,
    /// A click also picks the line, and with Shift more of them (Changes).
    picks: bool,
    /// What is shown, and the list that scrolls it.
    text: Option<(Text, UniformListScrollHandle)>,
    now: Option<Selection>,
    dragging: bool,
    /// The mouse is held above (-1) or below (1) the text, which scrolls.
    past: Option<(f32, Task<()>)>,
    menu: Option<Menu>,
    menu_focus: FocusHandle,
}

impl EventEmitter<Selected> for CodeSelect {}

impl CodeSelect {
    pub fn new(focus: FocusHandle, picks: bool, cx: &mut Context<Self>) -> Self {
        Self { focus, picks, text: None, now: None, dragging: false, past: None, menu: None, menu_focus: cx.focus_handle() }
    }

    /// What is shown now. To be called before that is drawn, with the answer.
    pub fn look_in(&mut self, text: Option<Text>, scroll: &UniformListScrollHandle, cx: &Context<Self>) -> Selecting {
        let same = matches!((&self.text, &text), (Some((old, _)), Some(new)) if old.is(new));
        if !same {
            self.text = text.map(|text| (text, scroll.clone()));
            (self.now, self.dragging, self.past, self.menu) = (None, false, None, None);
        }
        let now = self.now.clone().filter(|now| !now.is_empty()).zip(self.text.as_ref().map(|(text, _)| text.clone()));
        Selecting { this: cx.weak_entity(), now }
    }

    /// Whether the mouse went down on the text and is still held.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        (self.dragging, self.past) = (false, None);
        if self.now.take().is_some() {
            cx.notify();
        }
    }

    /// Put what is selected on the clipboard. Returns whether something was.
    pub fn copy(&self, cx: &mut Context<Self>) -> bool {
        let copied = self.now.as_ref().zip(self.text.as_ref()).and_then(|(now, (text, _))| now.copied(text));
        copied.map(|text| cx.write_to_clipboard(ClipboardItem::new_string(text))).is_some()
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.now = self.text.as_ref().and_then(|(text, _)| Selection::all(text));
        self.changed(cx);
    }

    fn has_selection(&self) -> bool {
        self.now.as_ref().is_some_and(|now| !now.is_empty())
    }

    /// The choices of the menu, with their keys.
    fn choices(&self) -> [(&'static str, String); 2] {
        let copy = if self.has_selection() { ("Copy", shortcuts::cmd("C")) } else { ("Copy line", String::new()) };
        [copy, ("Select all", shortcuts::cmd("A"))]
    }

    fn open_menu(&mut self, line: usize, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = Some(Menu { line, at: 0, position });
        self.menu_focus.focus(window, cx);
        // Or the press that opens it gives the keyboard to the text below.
        window.prevent_default();
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Menu> {
        let menu = self.menu.take()?;
        self.focus.focus(window, cx);
        cx.notify();
        Some(menu)
    }

    fn step_menu(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.as_mut().filter(|menu| menu.at != at) {
            menu.at = at;
            cx.notify();
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.close_menu(window, cx) else { return };
        if menu.at == 1 {
            self.select_all(cx);
        } else if !self.copy(cx)
            && let Some((text, _)) = &self.text
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text.line(menu.line).to_string()));
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.has_selection() {
            cx.emit(Selected);
        }
        cx.notify();
    }

    /// The mouse went down on this code.
    fn press(&mut self, on: &Drawn, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, _)) = &self.text else { return };
        let i = on.line;
        // Adds a line to those picked in Changes, or takes it out.
        if event.modifiers.secondary(cx) {
            return;
        }
        if event.modifiers.shift {
            // Where lines are picked it is for them, unless text is selected.
            let picks = self.picks;
            if let Some(now) = self.now.as_mut().filter(|now| !(picks && now.is_empty()) && now.takes(text, i)) {
                now.extend(text, (i, byte_at(on, text.line(i), event.position.x, now.unit(), cx)));
                self.dragging = true;
                self.focus.focus(window, cx);
                cx.stop_propagation();
                self.changed(cx);
            }
            return;
        }
        let unit = Unit::of_clicks(event.click_count);
        self.now = Some(Selection::new(text, on.side, (i, byte_at(on, text.line(i), event.position.x, unit, cx)), unit));
        self.dragging = true;
        self.focus.focus(window, cx);
        if unit != Unit::Char {
            // The first click did what a click on the line does.
            cx.stop_propagation();
        }
        self.changed(cx);
    }

    /// The mouse is over a row with this code.
    fn drag(&mut self, row: &[Drawn], event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (Some((text, _)), Some(now)) = (&self.text, &mut self.now) else { return };
        if !self.dragging || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(on) = row.iter().find(|on| on.side == now.side()) else { return };
        let before = now.clone();
        now.extend(text, (on.line, byte_at(on, text.line(on.line), event.position.x, now.unit(), cx)));
        if *now != before {
            self.changed(cx);
        }
    }

    /// The mouse moved anywhere: past the top or bottom of the text, a drag scrolls it.
    fn moved(&mut self, past: f32, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.dragging &= event.pressed_button == Some(MouseButton::Left);
        if !self.dragging || past == 0.0 {
            self.past = None;
        } else if self.past.as_ref().is_none_or(|(to, _)| *to != past) {
            let task = cx.spawn(async move |this, cx| {
                while this.update(cx, |this, cx| this.scroll(past, cx)).is_ok() {
                    cx.background_executor().timer(TICK).await;
                }
            });
            self.past = Some((past, task));
        }
    }

    fn scroll(&mut self, past: f32, cx: &mut Context<Self>) {
        let (Some((text, scroll)), Some(now)) = (&self.text, &mut self.now) else { return };
        let rows = diff_view::rows_of(text, scroll, cx);
        let (list, height) = (look::of_list(scroll), diff_view::row_height(cx));
        let mut offset = list.offset();
        offset.y = (offset.y - height * ROWS * past).clamp(-list.max_offset().y, px(0.0));
        list.set_offset(offset);
        // Up to the last row in view there, or the nearest one with a line to select.
        let view = list.bounds().size.height;
        let edge = if past < 0.0 { -offset.y } else { view - offset.y - height * 0.5 };
        let edge = (edge / height).max(0.0) as usize;
        let line = |row: usize| diff_view::line_in_row(text, rows.as_deref(), row, now.side()).filter(|(i, _)| now.takes(text, *i));
        let last = rows.as_ref().map_or(text.len(), |rows| rows.len()).saturating_sub(1);
        let rows_in_view = (view / height).ceil() as usize;
        let found = if past < 0.0 { (edge..=last.min(edge + rows_in_view)).find_map(line) } else { (edge.min(last).saturating_sub(rows_in_view)..=edge.min(last)).rev().find_map(line) };
        if let Some((i, part)) = found {
            now.extend(text, (i, if past < 0.0 { part.start } else { part.end }));
        }
        self.changed(cx);
    }
}

/// Draws the menu while it is open.
impl Render for CodeSelect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The keyboard went elsewhere, like to another mode.
        if !self.menu_focus.is_focused(window) {
            self.menu = None;
        }
        let Some(menu) = &self.menu else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let rows = self.choices().into_iter().enumerate().map(|(i, (label, key))| {
            parts::menu_item(i, label, &key, i == menu.at, true, theme)
                .debug_selector(move || format!("code-menu-{i}"))
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| this.step_menu(i, cx)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.step_menu(i, cx);
                    this.confirm(window, cx);
                }))
        });
        let panel = parts::menu_panel(theme)
            .children(rows.collect::<Vec<_>>())
            .key_context("Dialog")
            .track_focus(&self.menu_focus)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                this.close_menu(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step_menu(0, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step_menu(1, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, window, cx| {
            this.close_menu(window, cx);
        });
        parts::menu_over_window(panel, menu.position, outside, window).into_any_element()
    }
}

/// The byte of `line` at `x` on the screen, in the part of it that is drawn
/// `on` there: the nearest place between two characters, or for words and
/// lines the character that is there.
fn byte_at(on: &Drawn, line: &str, x: Pixels, unit: Unit, cx: &App) -> usize {
    let x = x - on.layout.bounds().left();
    let Some(drawn) = on.layout.line_layouts().first().map(|line| line.unwrapped_layout.clone()) else { return on.part.start };
    let shown = whitespace::shown(line, look::show_whitespace(cx));
    let part = shown.as_ref().map_or(on.part.clone(), |shown| shown.range(&on.part));
    let text = &shown.as_ref().map_or(line, |shown| shown.text.as_str())[part.clone()];
    let at = match drawn.index_for_x(x) {
        _ if x <= px(0.0) => 0,
        // Where the line goes on in the next row, what is there is not meant.
        None if unit != Unit::Char && on.part.end < line.len() => text.char_indices().next_back().map_or(0, |(at, _)| at),
        None => text.len(),
        Some(at) => {
            let next = at + text[at..].chars().next().map_or(0, char::len_utf8);
            let nearer = drawn.x_for_index(next) - x < x - drawn.x_for_index(at);
            if unit == Unit::Char && nearer { next } else { at }
        }
    };
    let at = part.start + at;
    shown.as_ref().map_or(at, |shown| shown.back(at))
}

/// What is selected of the text that is drawn, and what the mouse does there.
#[derive(Clone)]
pub struct Selecting {
    this: WeakEntity<CodeSelect>,
    now: Option<(Selection, Text)>,
}

impl Selecting {
    /// The bytes of line `i` that are selected.
    pub fn in_line(&self, i: usize) -> Option<Range<usize>> {
        let (now, text) = self.now.as_ref()?;
        now.in_line(text, i)
    }

    /// The code that is drawn `on` a row, up to the end of that.
    pub fn on_code(&self, code: impl IntoElement, on: Drawn) -> Div {
        let (this, asked) = (self.this.clone(), self.this.clone());
        let (i, from) = (on.line, on.part.start);
        div()
            .debug_selector(|| if from == 0 { format!("code-{i}") } else { format!("code-{i}-from-{from}") })
            .flex()
            .flex_grow(1.0)
            .flex_shrink_0()
            .items_center()
            .h_full()
            .cursor_text()
            .child(code)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                this.update(cx, |this, cx| this.press(&on, event, window, cx)).ok();
            })
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                asked.update(cx, |this, cx| this.open_menu(i, event.position, window, cx)).ok();
            })
    }

    /// A row, with its code.
    pub fn on_row(&self, row: Div, code: Vec<Drawn>) -> Div {
        let this = self.this.clone();
        row.on_mouse_move(move |event, _, cx| {
            this.update(cx, |this, cx| this.drag(&code, event, cx)).ok();
        })
    }

    /// Goes over the list, to see where the mouse is when it is not on it.
    pub fn watch(&self) -> impl IntoElement + use<> {
        let (moved, up) = (self.this.clone(), self.this.clone());
        let paint = move |bounds: gpui::Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase.bubble() {
                    let y = event.position.y;
                    let past = if y < bounds.top() { -1.0 } else if y > bounds.bottom() { 1.0 } else { 0.0 };
                    moved.update(cx, |this, cx| this.moved(past, event, cx)).ok();
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase.bubble() && event.button == MouseButton::Left {
                    up.update(cx, |this, _| (this.dragging, this.past) = (false, None)).ok();
                }
            });
        };
        canvas(|_, _, _| (), paint).absolute().top_0().left_0().size_full()
    }
}

/// The keys that copy and select all, for what has the "Code" key context.
pub fn on_keys(el: Div, select: &gpui::Entity<CodeSelect>) -> Div {
    let (copy, all) = (select.clone(), select.clone());
    el.on_action(move |_: &CopyCode, _, cx| {
        copy.update(cx, |select, cx| select.copy(cx));
    })
    .on_action(move |_: &SelectCode, _, cx| all.update(cx, CodeSelect::select_all))
}

#[cfg(test)]
impl CodeSelect {
    /// The choices of the open menu, for the window's tests.
    pub fn menu(&self) -> Vec<&'static str> {
        self.menu.iter().flat_map(|_| self.choices().map(|(label, _)| label)).collect()
    }

    /// The text that is selected, for the window's tests.
    pub fn selected(&self) -> String {
        self.now.as_ref().zip(self.text.as_ref()).and_then(|(now, (text, _))| now.copied(text)).unwrap_or_default()
    }
}
