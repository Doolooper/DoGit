//! Conflicts, above the file lists of the Changes mode: the merge,
//! cherry-pick, revert or rebase that stopped, Continue, Skip and Abort, and the
//! conflicted files, each with a menu to resolve it. Git work is in
//! `conflicts.rs`. Also the questions asked before aborting, discarding and stashing.

use std::path::Path;

use gpui::{AnyElement, App, ClickEvent, Context, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Window, div, point, prelude::*, uniform_list};

use super::{Changes, Moves, Outcome, Place, ROW, Side};
use crate::conflicts::{self, ConflictKind, OpKind};
use crate::discard::Discard;
use crate::keys::{Cancel, Confirm, Down, Up};
use crate::look::{self, pt};
use crate::partial::{Act as LinesAct, Partial};
use crate::parts;
use crate::theme::{Theme, color};
use crate::worktree::StatusEntry;

/// As many conflicted files are shown before the list scrolls.
const MAX_ROWS: usize = 6;

/// What is open over the window.
pub enum Popup {
    /// The ways to resolve a file, with the one the arrow keys are on.
    Resolve { path: String, choices: Vec<Choice>, at: usize, position: Point<Pixels> },
    /// Yes or no before aborting.
    Abort(OpKind),
    /// Yes or no before skipping the commit being applied.
    Skip(OpKind),
    /// Yes or no before discarding changes.
    Discard(Discard),
    /// The same for some lines of a file.
    Lines(Partial),
    /// What to stash, in `Changes::stash`.
    Stash,
    /// The people to name as co-authors, while read `None`, and the row the keys are on.
    CoAuthor { authors: Option<Vec<crate::commit_help::Author>>, at: usize, position: Point<Pixels> },
}

pub struct Choice {
    label: String,
    /// What it does, in a second line.
    hint: String,
    act: Act,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Resolved,
    /// Take the whole file from one side: theirs, or ours.
    TakeSide(ConflictKind, bool),
    Editor,
    MergeTool,
}

/// How `entry` can be resolved. `op` is the operation in progress (none for
/// a stash), for what "ours" and "theirs" mean.
fn choices(entry: &StatusEntry, op: Option<OpKind>, merge_tool: Option<&str>) -> Vec<Choice> {
    let Some(conflict) = entry.conflict else { return Vec::new() };
    let choice = |label: String, hint: String, act: Act| Choice { label, hint, act };
    let as_it_is = if entry.markers { "Stage the file as it is now. It still has conflict markers." } else { "Stage the file as it is now" };
    let mut out = vec![choice("Mark resolved".into(), as_it_is.into(), Act::Resolved)];
    let (ours, theirs) = op.map_or(("the current commit", "the stash"), OpKind::sides);
    for (from_theirs, label, whose) in [(false, "Use ours", ours), (true, "Use theirs", theirs)] {
        let deletes = conflicts::take_side_commands(&entry.path, conflict, from_theirs)[0][0] == "rm";
        let label = if deletes { format!("{label} (delete the file)") } else { label.into() };
        out.push(choice(label, format!("The whole file as in {whose}"), Act::TakeSide(conflict, from_theirs)));
    }
    if conflict.has_markers() {
        out.push(choice("Open in editor".into(), "Edit the conflict markers, then mark it resolved".into(), Act::Editor));
        if let Some(tool) = merge_tool {
            out.push(choice(format!("Open in {tool}"), "Git waits until it closes".into(), Act::MergeTool));
        }
    }
    out
}

/// Not the system's program for the file: for a script that may be a shell.
fn open_in_editor(file: &Path) -> std::io::Result<()> {
    let (program, args): (_, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &["-t"])
    } else if cfg!(windows) {
        ("notepad", &[])
    } else {
        ("xdg-open", &[])
    };
    std::process::Command::new(program).args(args).arg(file).spawn().map(drop)
}

impl Changes {
    fn operation(&self) -> Option<OpKind> {
        Some(self.status.as_ref()?.operation.as_ref()?.kind)
    }

    /// Something is to be resolved, continued or aborted.
    pub fn needs_attention(&self) -> bool {
        self.operation().is_some() || !self.list(Side::Conflicts).entries.is_empty()
    }

    fn conflicted(&self, path: &str) -> Option<&StatusEntry> {
        self.list(Side::Conflicts).entries.iter().find(|e| e.path == path)
    }

    /// Close what is open if it is about something that is gone. The keyboard
    /// goes back to the list by itself (see `on_focus_lost` in `view.rs`).
    pub(super) fn check_popup(&mut self) {
        if let Some(Popup::Discard(discard)) = &self.popup {
            self.popup = self.status.as_ref().and_then(|status| discard.still_in(status)).map(Popup::Discard);
        }
        let stale = match &self.popup {
            Some(Popup::Resolve { path, .. }) => self.conflicted(path).is_none(),
            Some(Popup::Abort(kind) | Popup::Skip(kind)) => self.operation() != Some(*kind),
            Some(Popup::Lines(partial)) => !self.list(Side::Unstaged).entries.iter().any(|e| e.path == partial.entry.path),
            Some(Popup::Stash) => self.status.as_ref().is_some_and(|status| status.cannot_stash().is_some()),
            Some(Popup::Discard(_) | Popup::CoAuthor { .. }) | None => false,
        };
        if stale {
            self.popup = None;
        }
    }

    /// Close what is open over the window: the mode is left, and it does not wait.
    pub fn close_open(&mut self) {
        self.popup = None;
    }

    /// Open the menu of the conflicted file in `row`, at `position` or under the row.
    pub(super) fn open_menu(&mut self, row: usize, position: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(place) = self.list(Side::Conflicts).place(row) else { return };
        self.put_cursor(Side::Conflicts, place, cx);
        let list = self.list(Side::Conflicts);
        let tool = self.status.as_ref().and_then(|status| status.merge_tool.as_deref());
        let entry = &list.entries[list.files(row)[0]];
        let position = position.unwrap_or_else(|| {
            let scroll = list.scroll.0.borrow();
            let origin = scroll.base_handle.bounds().origin + scroll.base_handle.offset();
            point(origin.x + look::scaled(24.0, cx), origin.y + look::scaled(ROW * (row + 1) as f32, cx))
        });
        self.popup = Some(Popup::Resolve { path: entry.path.clone(), choices: choices(entry, self.operation(), tool), at: 0, position });
        self.popup_focus.focus(window, cx);
        // Or the press that opens it gives the keyboard to the list below.
        window.prevent_default();
        cx.notify();
    }

    fn ask_abort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (false, Some(kind)) = (self.busy, self.operation()) {
            self.popup = Some(Popup::Abort(kind));
            self.popup_focus.focus(window, cx);
            cx.notify();
        }
    }

    fn ask_skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (false, Some(kind)) = (self.busy, self.operation().filter(|kind| kind.skip_args().is_some())) {
            self.popup = Some(Popup::Skip(kind));
            self.popup_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Ask whether to discard the changes of these files of the unstaged list.
    pub(super) fn ask_discard(&mut self, files: Vec<StatusEntry>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || files.is_empty() {
            return;
        }
        match Discard::new(files) {
            Some(discard) => {
                self.popup = Some(Popup::Discard(discard));
                self.popup_focus.focus(window, cx);
            }
            None => (self.error, self.info) = (None, Some("A repository inside this one is left alone: discard its changes there".into())),
        }
        cx.notify();
    }

    /// Ask what to stash, and under which message; or say why it cannot be done.
    pub fn ask_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.cannot_stash(), &self.status) {
            (None, Some(status)) => {
                self.stash.open(status, window, cx);
                self.popup = Some(Popup::Stash);
            }
            // The running command has its own say.
            _ if self.busy => {}
            (why, _) => (self.error, self.info) = (None, why),
        }
        cx.notify();
    }

    pub(super) fn confirm_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(window, cx);
    }

    pub(super) fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        let back = if std::mem::take(&mut self.back_to_lines) { &self.lines_focus } else { &self.focus };
        back.focus(window, cx);
        cx.notify();
    }

    /// Enter: the choice the arrow keys are on, or yes.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The co-author picked goes in the message: no git command.
        if let Some(Popup::CoAuthor { at, .. }) = self.popup {
            let author = self.found_authors(cx).into_iter().nth(at);
            if author.is_some() || !matches!(self.popup, Some(Popup::CoAuthor { authors: None, .. })) {
                self.close_popup(window, cx);
            }
            if let Some(author) = author {
                self.add_coauthor(author, window, cx);
            }
            return;
        }
        // Another git command may have started since it opened: then it waits.
        if self.busy {
            return;
        }
        let popup = self.popup.take();
        let from_lines = self.back_to_lines;
        self.close_popup(window, cx);
        match popup {
            Some(Popup::Resolve { path, choices, at, .. }) => self.resolve(path, choices[at].act, cx),
            Some(Popup::Abort(kind)) => {
                self.run(cx, Moves::Head, move |repo| conflicts::abort(repo, kind).map(|()| Outcome::Finished(format!("Aborted {}", kind.noun()))));
            }
            Some(Popup::Skip(kind)) => {
                self.run(cx, Moves::Head, move |repo| conflicts::skip(repo, kind).map(|()| Outcome::Finished(format!("Skipped {}", kind.skipped()))));
            }
            Some(Popup::Discard(discard)) => {
                // A single file, or a folder: the cursor goes to the next one.
                if let Some((Side::Unstaged, place)) = &self.cursor
                    && let Some(row) = self.list(Side::Unstaged).row_of(place)
                {
                    self.leave(Side::Unstaged, row);
                }
                if from_lines {
                    self.resume = Some((Side::Unstaged, false, 0));
                }
                self.run(cx, Moves::Nothing, move |repo| discard.run(repo).map(|()| Outcome::Finished(discard.done())));
            }
            Some(Popup::Lines(partial)) => self.run_lines(partial, LinesAct::Discard, from_lines, cx),
            Some(Popup::CoAuthor { .. }) => {}
            Some(Popup::Stash) => {
                let push = self.stash.push(cx);
                self.run(cx, Moves::Stashes, move |repo| push(repo).map(|()| Outcome::Finished("Stashed".into())));
            }
            None => {}
        }
    }

    fn step_choice(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(Popup::Resolve { choices, at, .. }) = &mut self.popup {
            *at = at.saturating_add_signed(by).min(choices.len() - 1);
            cx.notify();
        } else if let Some(Popup::Stash) = &self.popup {
            self.stash.step(by);
            cx.notify();
        } else if let Some(Popup::CoAuthor { .. }) = &self.popup {
            let count = self.found_authors(cx).len();
            if let Some(Popup::CoAuthor { at, .. }) = &mut self.popup {
                *at = at.saturating_add_signed(by).min(count.saturating_sub(1));
                cx.notify();
            }
        }
    }

    pub(super) fn resolve(&mut self, path: String, act: Act, cx: &mut Context<Self>) {
        if act == Act::Editor {
            // The status is read again when the window comes back to the front.
            if let Err(error) = open_in_editor(&self.path.join(&path)) {
                self.error = Some(format!("Could not open {path}: {error}"));
                cx.notify();
            }
            return;
        }
        // The merge tool may close with the file unresolved: the cursor stays on it then.
        if act != Act::MergeTool
            && let Some(row) = self.list(Side::Conflicts).row_of(&Place::File(path.clone()))
        {
            self.leave(Side::Conflicts, row);
        }
        let tool = self.status.as_ref().and_then(|status| status.merge_tool.clone()).unwrap_or_default();
        self.run(cx, Moves::Nothing, move |repo| {
            match act {
                Act::Resolved => conflicts::mark_resolved(repo, &path)?,
                Act::TakeSide(conflict, theirs) => conflicts::take_side(repo, &path, conflict, theirs)?,
                Act::MergeTool => conflicts::run_merge_tool(repo, &tool, &path)?,
                Act::Editor => {}
            }
            Ok(Outcome::Changed)
        });
    }

    pub(super) fn continue_op(&mut self, cx: &mut Context<Self>) {
        if let (Some(kind), true) = (self.operation(), self.list(Side::Conflicts).entries.is_empty()) {
            let message = self.continue_message(cx);
            self.run(cx, Moves::Head, move |repo| {
                conflicts::continue_op(repo, kind, message.as_deref()).map(|()| Outcome::Continued(format!("Finished {}", kind.noun())))
            });
        }
    }

    /// The box about the conflicts, when there is something to do.
    pub(super) fn conflicts_box(&self, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.needs_attention() {
            return None;
        }
        let op = self.status.as_ref()?.operation.as_ref();
        let list = self.list(Side::Conflicts);
        let n = list.entries.len();
        let warn = color(theme.palette.modified);
        let files = if n == 1 { "1 file".to_string() } else { format!("{n} files") };
        let text = match op {
            Some(op) if n == 0 && op.kind.takes_message() => {
                format!("All conflicts are resolved. Continue to finish {}, with the message in the commit box.", op.kind.noun())
            }
            Some(op) if n == 0 => format!("All conflicts are resolved. Continue to finish {}.", op.kind.noun()),
            Some(_) => format!("{files} in conflict. Resolve each, then Continue."),
            None => format!("{files} in conflict, from a stash that did not apply cleanly (it is kept in Stashes). Resolve each."),
        };
        let rows = uniform_list(
            "conflicts",
            list.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.filter_map(|row| this.conflict_row(row, theme, cx)).collect()),
        )
        .size_full()
        .track_scroll(&list.scroll);
        let handle = list.scroll.0.borrow().base_handle.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_2()
                .m_2()
                .py_2()
                .rounded(pt(4.0))
                .border_1()
                .border_color(warn)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .px_2()
                        .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(warn).child(op.map_or("Conflicts", |op| op.kind.doing())))
                        .when_some(op, |el, op| el.child(parts::cut("detail", op.detail.clone()))),
                )
                .child(div().px_2().child(text))
                .when(op.is_some(), |el| {
                    el.child(
                        div()
                            .flex()
                            .gap_2()
                            .px_2()
                            .child(
                                parts::button("continue", "Continue", !self.busy && n == 0, theme)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.continue_op(cx)))
                                    .tooltip(parts::tip(match (n, op.is_some_and(|op| op.kind.takes_message())) {
                                        (1.., _) => "Resolve every file first",
                                        (0, true) => "Finish it with the files as they are staged and the message in the commit box",
                                        (0, false) => "Finish it with the files as they are staged",
                                    })),
                            )
                            .when(op.is_some_and(|op| op.kind.skip_args().is_some()), |el| {
                                el.child(
                                    parts::button("skip", "Skip…", !self.busy, theme)
                                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_skip(window, cx)))
                                        .debug_selector(|| "skip".into())
                                        .tooltip(parts::tip("Leave this commit out and go on with the next")),
                                )
                            })
                            .child(
                                parts::button("abort", "Abort…", !self.busy, theme)
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_abort(window, cx)))
                                    .tooltip(parts::tip("Go back to before it started")),
                            ),
                    )
                })
                .when(n > 0, |el| {
                    let height = pt(ROW * n.min(MAX_ROWS) as f32);
                    el.child(div().relative().h(height).child(rows).child(parts::scrollbar("conflicts-bar", &handle, theme)))
                }),
        )
    }

    fn conflict_row(&self, row: usize, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let list = self.list(Side::Conflicts);
        let entry = list.entries.get(row)?;
        let place = list.place(row)?;
        let on_cursor = self.cursor.as_ref().is_some_and(|(at, here)| *at == Side::Conflicts && *here == place);
        let name = entry.path.rsplit('/').next().unwrap_or(&entry.path).to_string();
        let hover = color(theme.hover);
        Some(
            div()
                .id(row)
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .h(pt(ROW))
                .px_2()
                .map(|el| if on_cursor { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(div().w(pt(8.0)).flex_shrink_0().text_color(color(theme.palette.deleted)).child("!"))
                .child(div().id("name").min_w_0().truncate().child(name).tooltip(parts::tip(entry.path.clone())))
                .child(div().flex_shrink_0().text_color(color(theme.weak)).child(entry.conflict?.describe()))
                .when(entry.markers, |el| el.child(div().id("markers").flex_shrink_0().text_color(color(theme.palette.modified)).child("· markers").tooltip(parts::tip("The file still has <<<<<<< conflict markers"))))
                .child(div().flex_1())
                .child(
                    div()
                        .id("resolve")
                        .flex_shrink_0()
                        .px_1()
                        .rounded(pt(3.0))
                        .text_color(color(if self.busy { theme.weak } else { theme.text }))
                        .hover(move |el| el.bg(color(theme.line)))
                        .child("Resolve ▾")
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_menu(row, Some(event.position()), window, cx);
                        })),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| this.open_menu(row, Some(event.position), window, cx)),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.put_cursor(Side::Conflicts, place.clone(), cx);
                })),
        )
    }

    /// The menu or question that is open, to be drawn over the window.
    pub(super) fn popup(&self, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let with_keys = |panel: gpui::Div, cx: &mut Context<Self>| {
            panel
                .key_context("Dialog")
                .track_focus(&self.popup_focus)
                .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
                .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_popup(window, cx)))
                .on_action(cx.listener(|this, _: &Up, _, cx| this.step_choice(-1, cx)))
                .on_action(cx.listener(|this, _: &Down, _, cx| this.step_choice(1, cx)))
        };
        // Yes or no, in the middle of the window.
        let question = |title: String, body: AnyElement, yes: &'static str, cx: &mut Context<Self>| {
            let panel = with_keys(parts::dialog_panel(title, theme), cx).child(body).child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("cancel", "Cancel", true, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_popup(window, cx))))
                    .child(parts::button("confirm", yes, !self.busy, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.confirm(window, cx)))),
            );
            parts::over_window(panel, cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_popup(window, cx)), window)
        };
        Some(match self.popup.as_ref()? {
            Popup::Resolve { choices, at, position, .. } => {
                let rows: Vec<_> = choices
                    .iter()
                    .enumerate()
                    .map(|(i, choice)| {
                        parts::menu_row(i, &choice.label, &choice.hint, i == *at, theme)
                            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                                if let Some(Popup::Resolve { at, .. }) = &mut this.popup
                                    && *at != i
                                {
                                    *at = i;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if let Some(Popup::Resolve { at, .. }) = &mut this.popup {
                                    *at = i;
                                }
                                this.confirm(window, cx);
                            }))
                    })
                    .collect();
                let outside = cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_popup(window, cx));
                parts::menu_over_window(with_keys(parts::menu_panel(theme), cx).children(rows), *position, outside, window)
            }
            Popup::Abort(kind) => question(format!("Abort {}?", kind.noun()), "Its changes and the resolutions made so far are lost.".into_any_element(), "Abort", cx),
            Popup::Skip(kind) => {
                let text = format!("{} is left out, with the resolutions made for it. Git goes on with the next commit, if there is one.", capitalized(kind.skipped()));
                question(format!("Skip {}?", kind.skipped()), text.into_any_element(), "Skip", cx)
            }
            Popup::Discard(discard) => {
                let asked = discard.question();
                question(asked.title.into(), asked.text.into_any_element(), asked.confirm, cx)
            }
            Popup::Lines(partial) => question("Discard changes".into(), partial.question().into_any_element(), "Discard", cx),
            Popup::CoAuthor { at, position, .. } => self.coauthor_panel(with_keys(parts::menu_panel(theme), cx), *at, *position, theme, window, cx),
            Popup::Stash => {
                let this = cx.weak_entity();
                let pick = move |option, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        this.stash.choose(option);
                        cx.notify();
                    })
                    .ok();
                };
                question("Stash changes".into(), self.stash.draw(theme, pick).into_any_element(), "Stash", cx)
            }
        })
    }
}

/// The text with its first letter in upper case.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Changes {
        /// The labels of the open menu and the one the keys are on, for the window's tests.
        pub fn menu(&self) -> Option<(Vec<&str>, usize)> {
            match &self.popup {
                Some(Popup::Resolve { choices, at, .. }) => Some((choices.iter().map(|c| c.label.as_str()).collect(), *at)),
                _ => None,
            }
        }

        /// As the Abort… button.
        pub fn press_abort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            self.ask_abort(window, cx);
        }

        pub fn asks_to_abort(&self) -> bool {
            matches!(self.popup, Some(Popup::Abort(_)))
        }

        pub fn asks_to_skip(&self) -> bool {
            matches!(self.popup, Some(Popup::Skip(_)))
        }

        /// What is asked before discarding.
        pub fn asks_to_discard(&self) -> Option<String> {
            match &self.popup {
                Some(Popup::Discard(discard)) => Some(discard.question().text),
                Some(Popup::Lines(partial)) => Some(partial.question()),
                _ => None,
            }
        }

        pub fn asks_to_stash(&self) -> bool {
            matches!(self.popup, Some(Popup::Stash))
        }

        /// As the Continue button.
        pub fn press_continue(&mut self, cx: &mut Context<Self>) {
            self.continue_op(cx);
        }
    }

    fn entry(conflict: ConflictKind, markers: bool) -> StatusEntry {
        let mut entry = crate::worktree::parse_status("? a.txt\0").entries.remove(0);
        entry.conflict = Some(conflict);
        entry.markers = markers;
        entry
    }

    #[test]
    fn choices_fit_the_conflict() {
        let labels = |choices: &[Choice]| choices.iter().map(|c| c.label.clone()).collect::<Vec<_>>().join(", ");
        let both = choices(&entry(ConflictKind::BothModified, true), Some(OpKind::Merge), Some("meld"));
        assert_eq!(labels(&both), "Mark resolved, Use ours, Use theirs, Open in editor, Open in meld");
        assert!(both[0].hint.contains("still has conflict markers"));
        let deleted = choices(&entry(ConflictKind::DeletedByThem, false), Some(OpKind::Merge), Some("meld"));
        assert_eq!(labels(&deleted), "Mark resolved, Use ours, Use theirs (delete the file)");
        // In a rebase the sides swap; a stash has no operation.
        let rebase = choices(&entry(ConflictKind::BothModified, true), Some(OpKind::Rebase), None);
        assert!(rebase[2].hint.ends_with("your commit being replayed"));
        let stash = choices(&entry(ConflictKind::BothModified, true), None, None);
        assert!(stash[2].hint.ends_with("the stash"));
    }
}
