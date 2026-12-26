//! Picking lines of the diff in the Changes mode, with the mouse or the keys,
//! to stage, unstage, discard or copy as a patch only those. What is picked
//! and the git work are in `partial.rs`, the patch in `patches.rs`.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Result, bail};
use gpui::{App, ClipboardItem, Context, Div, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, ScrollStrategy, Window, div, prelude::*};

use super::{Changes, Moves, Outcome, Place, Side, resolve};
use crate::diff::{self, ChangeKind, FileDiff, LineKind};
use crate::code_select::{self, CodeSelect, CopyCode, SelectCode};
use crate::diff_view::{self, Picking};
use crate::find_bar;
use crate::discard::Discard;
use crate::icons;
use crate::keys::{self, CloseSearch, Collapse, Confirm, DiscardChanges, Down, Expand, ExtendDown, ExtendUp, First, Last, PageDown, PageUp, Search, ToggleStaged, Up};
use crate::look::{self, pt};
use crate::partial::{self, Act, Partial, Pick};
use crate::parts;
use crate::patches::{self, Shape};
use crate::shortcuts::Action;
use crate::theme::{Theme, color};
use crate::worktree::{self, StatusEntry};

/// How the file is changed on that side, for the lines above its patch.
fn shape(entry: &StatusEntry, side: Side) -> Shape<'_> {
    let kind = if side == Side::Staged { entry.staged } else { entry.unstaged };
    match kind {
        _ if side == Side::Unstaged && entry.untracked => Shape::Added,
        Some(ChangeKind::Added) => Shape::Added,
        Some(ChangeKind::Deleted) => Shape::Deleted,
        Some(ChangeKind::Renamed) if side == Side::Staged => entry.orig_path.as_deref().map_or(Shape::Modified, Shape::Renamed),
        _ => Shape::Modified,
    }
}

/// Says what `act` does, for buttons: "Stage 2 lines".
fn verb(act: Act) -> &'static str {
    match act {
        Act::Stage => "Stage",
        Act::Unstage => "Unstage",
        Act::Discard => "Discard",
    }
}

impl Changes {
    /// The diff on the screen, when lines of it can be picked, with its file.
    fn split(&self) -> Option<(&Arc<FileDiff>, &StatusEntry, Side)> {
        let (side, _) = self.shown.as_ref().filter(|_| self.diff_of == self.shown)?;
        let (Some(Ok(diff)), Some(entry)) = (&self.diff, self.shown_entry()) else { return None };
        partial::can_split(entry, *side == Side::Staged, diff).then_some((diff, entry, *side))
    }

    /// What Space does to lines of the diff.
    fn toggles(side: Side) -> Act {
        if side == Side::Staged { Act::Unstage } else { Act::Stage }
    }

    /// Show a diff that was read. What is picked stays if it is the same still.
    pub(super) fn show_diff(&mut self, diff: diff_view::Read, cx: &App) {
        let same = matches!((&self.diff, &diff), (Some(Ok(old)), Ok(new)) if old.lines == new.lines && old.note == new.note && (old.options, old.hides_space) == (new.options, new.hides_space));
        if same && self.diff_of == self.shown {
            return;
        }
        (self.diff, self.diff_of, self.pick) = (Some(diff), self.shown.clone(), None);
        if matches!(self.popup, Some(resolve::Popup::Lines(_))) {
            // It asks about lines that are not there as such any more.
            self.popup = None;
        }
        if let Some((from, by_line, nth)) = self.resume.take()
            && let Some((diff, _, side)) = self.split()
            && from == side
        {
            self.pick = Pick::nth(diff, by_line, nth);
            self.reveal(cx);
        }
    }

    /// Scroll to what the keys are on.
    fn reveal(&self, cx: &App) {
        let (Some(pick), Some(Ok(diff))) = (&self.pick, &self.diff) else { return };
        let (first, last) = diff_view::rows(diff, &self.diff_scroll, cx).rows_of(diff, pick.at());
        if pick.by_line() {
            // All the rows of a line that is wrapped, or as many as there is room for.
            let list = look::of_list(&self.diff_scroll);
            let (height, above, room) = (diff_view::row_height(cx), -list.offset().y, list.bounds().size.height);
            let last = last.min(first + ((room / height) as usize).saturating_sub(1));
            let row = if height * (first as f32) < above { first } else { last };
            self.diff_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        } else {
            self.diff_scroll.scroll_to_item_strict(first, ScrollStrategy::Top);
        }
    }

    /// Tab: from the files to the lines of the diff or blame, and back.
    pub fn next_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lines_focus.is_focused(window) {
            self.leave_lines(window, cx);
        } else if self.blame_on {
            if self.shown_blame().is_some() {
                self.lines_focus.focus(window, cx);
                self.step_blame(0, cx);
            }
        } else if self.split().is_some() {
            self.lines_focus.focus(window, cx);
            if self.pick.is_none() {
                self.step_lines(0, false, cx);
            }
        }
    }

    fn leave_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick = None;
        self.blame_at = None;
        self.select.update(cx, CodeSelect::clear);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn step_lines(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        if self.split().is_none() {
            // Nothing to pick here: the keys go through the files as before.
            return self.step(by, cx);
        }
        self.select.update(cx, CodeSelect::clear);
        let Some((diff, ..)) = self.split() else { return };
        let pick = match self.pick.clone() {
            Some(mut pick) => {
                pick.step(diff, by, extend);
                Some(pick)
            }
            None => Pick::nth(diff, false, if by == isize::MAX { usize::MAX } else { 0 }),
        };
        self.pick = pick;
        self.reveal(cx);
        cx.notify();
    }

    fn narrow(&mut self, by_line: bool, cx: &mut Context<Self>) {
        let Some((diff, ..)) = self.split() else { return };
        let diff = Arc::clone(diff);
        if let Some(pick) = &mut self.pick {
            pick.narrow(&diff, by_line);
            self.reveal(cx);
            cx.notify();
        }
    }

    /// The mouse went down on line `i`. Moving on from its numbers picks more
    /// lines, and from its code selects text.
    fn press_line(&mut self, i: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let on_code = self.select.read(cx).is_dragging();
        if !on_code {
            self.select.update(cx, CodeSelect::clear);
        }
        let Some((diff, ..)) = self.split() else { return };
        let pick = match self.pick.clone() {
            Some(mut pick) if event.modifiers.shift => {
                pick.extend(diff, i);
                Some(pick)
            }
            Some(pick) if event.modifiers.secondary(cx) => pick.toggle(diff, i),
            _ => Pick::press(diff, i),
        };
        self.pick = pick;
        self.dragging = self.pick.is_some() && !on_code;
        cx.notify();
    }

    fn drag_line(&mut self, i: usize, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.dragging &= event.pressed_button == Some(MouseButton::Left);
        let Some((diff, ..)) = self.split().filter(|_| self.dragging) else { return };
        let diff = Arc::clone(diff);
        if let Some(pick) = self.pick.as_mut().filter(|pick| pick.at() != i) {
            pick.extend(&diff, i);
            cx.notify();
        }
    }

    /// Copy the changes of the shown file as a patch.
    pub fn copy_patch(&mut self, cx: &mut Context<Self>) {
        let (Some(entry), Some((side, _))) = (self.shown_entry().cloned(), self.shown.clone()) else { return };
        let repo = self.handle.to_thread_local();
        let made = worktree::sides(&repo, &entry, side == Side::Staged).map(|sides| {
            let diff = diff::diff_bytes_with(&sides.old, &sides.new, diff::Options::default());
            patches::whole(&entry.path, shape(&entry, side), &sides.old, &sides.new, &diff)
        });
        self.copied(made, entry.path.clone(), cx);
    }

    /// Ctrl+C: the text that is selected, or else the picked lines as a patch.
    fn copy_code(&mut self, cx: &mut Context<Self>) {
        if !self.select.update(cx, |select, cx| select.copy(cx)) {
            self.copy_picked(cx);
        }
    }

    /// Copy the picked lines as a patch: one that makes only their changes.
    fn copy_picked(&mut self, cx: &mut Context<Self>) {
        let Some(lines) = self.pick.as_ref().map(|pick| pick.lines().clone()) else { return };
        let Some((diff, entry, side)) = self.split().map(|(diff, entry, side)| (Arc::clone(diff), entry.clone(), side)) else { return };
        let repo = self.handle.to_thread_local();
        let made = worktree::sides(&repo, &entry, side == Side::Staged).and_then(|sides| -> Result<Option<String>> {
            let now = diff::diff_bytes_with(&sides.old, &sides.new, diff.options);
            let same = |a: &diff::DiffLine, b: &diff::DiffLine| (a.kind, a.old_no, a.new_no, &a.text) == (b.kind, b.old_no, b.new_no, &b.text);
            if now.lines.len() != diff.lines.len() || !now.lines.iter().zip(&diff.lines).all(|(a, b)| same(a, b)) {
                bail!("{} has changed since this was shown", entry.path);
            }
            Ok(patches::picked(&entry.path, shape(&entry, side), &sides.old, &sides.new, &diff, &lines))
        });
        self.copied(made, partial::count(&lines), cx);
    }

    /// Put a patch made of `what` on the clipboard, and say so.
    fn copied(&mut self, made: Result<Option<String>>, what: String, cx: &mut Context<Self>) {
        (self.info, self.error) = match made {
            Ok(Some(patch)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(patch));
                (Some(format!("Copied {what} as a patch")), None)
            }
            Ok(None) => (Some(format!("{what}: no lines of text to copy as a patch")), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        cx.notify();
    }

    /// Do `act` to these lines, after a question if it cannot be undone.
    /// `picked`: they are those picked, and the next ones are picked after it.
    fn take_lines(&mut self, act: Act, lines: BTreeSet<usize>, picked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((diff, entry, _)) = self.split().filter(|_| !self.busy && !lines.is_empty()) else { return };
        let partial = Partial { entry: entry.clone(), diff: Arc::clone(diff), lines };
        if act != Act::Discard {
            return self.run_lines(partial, act, picked, cx);
        }
        self.popup = if partial.is_whole(act) { Discard::new([partial.entry]).map(resolve::Popup::Discard) } else { Some(resolve::Popup::Lines(partial)) };
        self.back_to_lines = picked;
        self.popup_focus.focus(window, cx);
        cx.notify();
    }

    fn take_picked(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pick) = &self.pick {
            self.take_lines(act, pick.lines().clone(), true, window, cx);
        }
    }

    pub(super) fn run_lines(&mut self, partial: Partial, act: Act, picked: bool, cx: &mut Context<Self>) {
        let side = if act == Act::Unstage { Side::Staged } else { Side::Unstaged };
        let whole = partial.is_whole(act);
        let resume = self.pick.as_ref().filter(|_| picked).map(|pick| if whole { (side, false, 0) } else { (side, pick.by_line(), pick.ordinal(&partial.diff)) });
        if whole && let Some(row) = self.list(side).row_of(&Place::File(partial.entry.path.clone())) {
            self.leave(side, row);
        }
        self.resume = resume;
        let handle = self.handle.clone();
        self.run(cx, Moves::Nothing, move |_| partial.run(&handle.to_thread_local(), act).map(|()| Outcome::Changed));
    }

    /// The diff, where lines can be picked. `file` is as for `diff_view::header`.
    pub(super) fn diff_panel(&self, file: Option<(&str, Hsla, &str)>, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let split = self.split().map(|(_, _, side)| side);
        // The lists' context says which keys stage, unstage or discard.
        let side = split.filter(|_| self.pick.is_some()).or(self.cursor.as_ref().map(|(side, _)| *side));
        let context = side.map_or("Lines Code".into(), |side| format!("Lines Code {side:?}"));
        let (text, scroll) = if self.blame_on { (self.blame_text(), &self.blame_scroll) } else { (diff_view::text(self.diff.as_ref()), &self.diff_scroll) };
        let select = self.select.update(cx, |select, cx| select.look_in(text.clone(), scroll, cx));
        let marks = self.find.update(cx, |find, cx| find.look_in(text, scroll, cx));
        // In the blame no lines are picked: the keys go through them, and Enter shows a line's commit.
        let blame = self.blame_on.then(|| {
            code_select::on_keys(div(), &self.select)
                .key_context("Blame Code")
                .track_focus(&self.lines_focus)
                .on_action(cx.listener(|this, _: &Up, _, cx| this.step_blame(-1, cx)))
                .on_action(cx.listener(|this, _: &Down, _, cx| this.step_blame(1, cx)))
                .on_action(cx.listener(|this, _: &PageUp, _, cx| this.step_blame(-parts::page(&this.blame_scroll, diff_view::ROW, cx), cx)))
                .on_action(cx.listener(|this, _: &PageDown, _, cx| this.step_blame(parts::page(&this.blame_scroll, diff_view::ROW, cx), cx)))
                .on_action(cx.listener(|this, _: &First, _, cx| this.step_blame(isize::MIN, cx)))
                .on_action(cx.listener(|this, _: &Last, _, cx| this.step_blame(isize::MAX, cx)))
                .on_action(cx.listener(|this, _: &Confirm, _, cx| this.open_blame_line(cx)))
                .on_action(cx.listener(|this, _: &CloseSearch, window, cx| this.leave_lines(window, cx)))
                .flex_1()
                .min_h_0()
                .child(self.blame_body(marks.clone(), select.clone(), theme, cx))
        });
        let body = div()
            .key_context(context.as_str())
            .track_focus(&self.lines_focus)
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step_lines(-1, false, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step_lines(1, false, cx)))
            .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.step_lines(-1, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.step_lines(1, true, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.step_lines(-parts::page(&this.diff_scroll, diff_view::ROW, cx), false, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.step_lines(parts::page(&this.diff_scroll, diff_view::ROW, cx), false, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.step_lines(isize::MIN, false, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.step_lines(isize::MAX, false, cx)))
            .on_action(cx.listener(|this, _: &Expand, _, cx| this.narrow(true, cx)))
            .on_action(cx.listener(|this, _: &Collapse, _, cx| this.narrow(false, cx)))
            .on_action(cx.listener(|this, _: &CloseSearch, window, cx| this.leave_lines(window, cx)))
            .on_action(cx.listener(|this, _: &CopyCode, _, cx| this.copy_code(cx)))
            .on_action(cx.listener(|this, _: &SelectCode, _, cx| this.select.update(cx, CodeSelect::select_all)))
            .on_action(cx.listener(|this, action: &ToggleStaged, window, cx| match this.split().map(|(_, _, side)| side) {
                Some(side) if this.pick.is_some() => this.take_picked(Self::toggles(side), window, cx),
                _ => this.toggle_staged(action, window, cx),
            }))
            .on_action(cx.listener(|this, _: &DiscardChanges, window, cx| match this.split().map(|(_, _, side)| side) {
                Some(Side::Unstaged) if this.pick.is_some() => this.take_picked(Act::Discard, window, cx),
                _ => this.discard(window, cx),
            }))
            .flex_1()
            .min_h_0()
            .child(diff_view::body(self.diff.as_ref(), &self.diff_scroll, split.map(|side| self.picking(side, theme, cx)), marks, select, theme, cx));
        let body = blame.unwrap_or(body);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .on_action(cx.listener(|this, _: &Search, window, cx| this.find.update(cx, |find, cx| find.open(window, cx))))
            .child(
                diff_view::header(file, self.diff.as_ref(), theme)
                    .items_center()
                    .child(div().flex_1())
                    .when_some(split.filter(|_| !self.blame_on), |el, side| el.children(self.picked_buttons(side, theme, cx)))
                    .when(file.is_some(), |el| {
                        el.child(self.blame_switch(theme, cx)).when(!self.blame_on, |el| el.child(diff_view::switches(theme, cx))).child(find_bar::switch(&self.find, theme, cx))
                    }),
            )
            .child(self.find.clone())
            .child(self.select.clone())
            .child(body)
    }

    /// For the lines that are picked, in the line above the diff. They are
    /// always there, so that the diff does not move when something is picked.
    fn picked_buttons(&self, side: Side, theme: &'static Theme, cx: &mut Context<Self>) -> Vec<impl IntoElement + use<>> {
        let count = self.pick.as_ref().map_or("lines".into(), |pick| partial::count(pick.lines()));
        let enabled = self.pick.is_some() && !self.busy;
        let button = |act: Act, id: &'static str, dots: &str, action: Action, cx: &mut Context<Self>| {
            let about = if self.pick.is_some() { "Only the lines that are picked" } else { "Click a changed line, or drag over the line numbers, to pick lines" };
            parts::button(id, format!("{} {count}{dots}", verb(act)), enabled, theme)
                .on_click(cx.listener(move |this, _, window, cx| this.take_picked(act, window, cx)))
                .debug_selector(move || id.into())
                .tooltip(parts::tip(keys::tip(about, action, cx)))
        };
        let toggle = if side == Side::Staged { (Act::Unstage, Action::Unstage) } else { (Act::Stage, Action::Stage) };
        let mut buttons = Vec::new();
        let copy = if cfg!(target_os = "macos") { "Cmd+C" } else { "Ctrl+C" };
        let about = if self.pick.is_some() { format!("Copy the picked lines as a patch ({copy})") } else { "Click a changed line, or drag over the line numbers, to pick lines, then copy them as a patch".into() };
        buttons.push(
            parts::button("copy-lines", "", self.pick.is_some(), theme)
                .icon(icons::COPY)
                .on_click(cx.listener(|this, _, _, cx| this.copy_picked(cx)))
                .debug_selector(|| "copy-lines".into())
                .tooltip(parts::tip(about)),
        );
        if side == Side::Unstaged {
            buttons.push(button(Act::Discard, "discard-lines", "…", Action::Discard, cx));
        }
        buttons.push(button(toggle.0, "stage-lines", "", toggle.1, cx));
        buttons
    }

    /// What the mouse does on the rows of the diff, and the buttons of each hunk.
    fn picking(&self, side: Side, theme: &'static Theme, cx: &mut Context<Self>) -> Picking {
        let (this, busy) = (cx.weak_entity(), self.busy);
        let diff = self.split().map(|(diff, ..)| Arc::clone(diff));
        let is_header = move |i: usize| diff.as_ref().and_then(|diff| diff.lines.get(i)).is_some_and(|line| line.kind == LineKind::Hunk);
        let hunk_button = move |act: Act, i: usize, this: &gpui::WeakEntity<Self>, cx: &App| {
            let this = this.clone();
            let (name, icon, about) = match act {
                Act::Stage => ("stage-hunk", icons::PLUS, "Stage this hunk"),
                Act::Unstage => ("stage-hunk", icons::MINUS, "Unstage this hunk"),
                Act::Discard => ("discard-hunk", icons::REVERT, "Discard this hunk…"),
            };
            let (hover, size) = (color(theme.line), |size: f32| look::for_code(size, cx));
            div()
                .id((name, i))
                .debug_selector(|| format!("{name}-{i}"))
                // Or the row below it would be pressed too.
                .block_mouse_except_scroll()
                .flex()
                .items_center()
                .justify_center()
                .w(pt(size(22.0)))
                .h_full()
                .rounded(pt(3.0))
                .hover(move |el| el.bg(hover))
                .child(parts::bare_icon(icon, size(12.0), if busy { theme.weak } else { theme.text }))
                .tooltip(parts::tip(about))
                .on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        if let Some((diff, ..)) = this.split() {
                            let lines = partial::hunk_lines(diff, i);
                            this.take_lines(act, lines, false, window, cx);
                        }
                    })
                    .ok();
                })
        };
        let dress = move |i: usize, row: Div, cx: &App| {
            let (pressed, dragged) = (this.clone(), this.clone());
            row.debug_selector(|| format!("line-{i}"))
                .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                    pressed.update(cx, |this, cx| this.press_line(i, event, cx)).ok();
                })
                .on_mouse_move(move |event, _, cx| {
                    dragged.update(cx, |this, cx| this.drag_line(i, event, cx)).ok();
                })
                .when(is_header(i), |el| {
                    // Where the other rows have the line numbers.
                    let mut buttons = div().absolute().left(pt(8.0)).top_0().h_full().flex().gap_1().child(hunk_button(Self::toggles(side), i, &this, cx));
                    if side == Side::Unstaged {
                        buttons = buttons.child(hunk_button(Act::Discard, i, &this, cx));
                    }
                    el.relative().child(buttons)
                })
                .into_any_element()
        };
        Picking { picked: self.pick.as_ref().map(|pick| pick.lines().clone()).unwrap_or_default(), dress: Rc::new(dress) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Changes {
        /// The lines picked in the diff, as "-old +new", for the window's tests.
        pub fn picked(&self) -> String {
            let Some((Some(pick), (diff, ..))) = self.split().map(|split| (self.pick.as_ref(), split)) else { return String::new() };
            let text = |&i: &usize| format!("{}{}", if diff.lines[i].kind == LineKind::Added { '+' } else { '-' }, diff.lines[i].text);
            pick.lines().iter().map(text).collect::<Vec<_>>().join(" ")
        }

        /// The text selected in the diff.
        pub fn selected_text(&self, cx: &App) -> String {
            self.select.read(cx).selected()
        }

        pub fn diff_scroll(&self) -> &gpui::UniformListScrollHandle {
            &self.diff_scroll
        }

        /// The line of the diff in a row of its list.
        pub fn line_in_row(&self, row: usize, cx: &App) -> Option<usize> {
            let diff = self.diff.as_ref()?.as_ref().ok()?;
            diff_view::rows(diff, &self.diff_scroll, cx).line_in(diff, row, None).map(|(line, _)| line)
        }

        /// The rows of the diff.
        pub fn diff_rows(&self) -> usize {
            self.diff.as_ref().and_then(|diff| diff.as_ref().ok()).map_or(0, |diff| diff.lines.len())
        }
    }
}
