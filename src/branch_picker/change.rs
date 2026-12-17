//! The right-click menu of a branch or tag in the branch window, and the
//! dialogs to rename or delete it. What they do is in `branch_ops.rs`.

use gpui::{ClickEvent, ClipboardItem, Context, MouseDownEvent, MouseMoveEvent, Pixels, Point, Task, Window, div, prelude::*};

use super::{BranchPicker, Opened, Pick, PickerEvent, pick_of};
use crate::branch_ops::{self, Deletion};
use crate::branches::BranchRef;
use crate::keys::{Cancel, Confirm, Down, Up};
use crate::nav;
use crate::parts;
use crate::shortcuts;
use crate::theme::{Theme, color};

/// What is open over the branch window.
pub(super) enum Over {
    /// `at` is the place in `Act::MENU` the arrow keys are on.
    Menu { at: usize, position: Point<Pixels> },
    /// The new name is in `BranchPicker::name`.
    Rename { from: String },
    Delete(Deletion),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Checkout,
    Show,
    Copy,
    Rename,
    Delete,
}

impl Act {
    const MENU: [Act; 5] = [Act::Checkout, Act::Show, Act::Copy, Act::Rename, Act::Delete];

    #[cfg(test)]
    pub fn menu_label(at: usize) -> &'static str {
        Self::MENU[at].label()
    }

    fn label(self) -> &'static str {
        match self {
            Act::Checkout => "Check out",
            Act::Show => "Show in history",
            Act::Copy => "Copy name",
            Act::Rename => "Rename…",
            Act::Delete => "Delete…",
        }
    }

    fn hint(self) -> String {
        match self {
            Act::Checkout => "Enter".into(),
            Act::Show => shortcuts::cmd("Enter"),
            Act::Copy => String::new(),
            Act::Rename => "F2".into(),
            Act::Delete => "Delete".into(),
        }
    }

    fn can(self, branch: &BranchRef) -> bool {
        match self {
            Act::Checkout => !branch.is_head,
            Act::Show => branch.target.is_some(),
            Act::Copy => true,
            Act::Rename => branch_ops::can_rename(branch),
            Act::Delete => branch_ops::can_delete(branch),
        }
    }
}

/// Why `act` cannot be done with the branch, when its key was pressed.
fn refusal(act: Act, branch: &BranchRef) -> String {
    match act {
        Act::Delete if branch.is_head => format!("{} is checked out; check out another branch to delete it.", branch.full),
        Act::Rename if branch.kind == crate::git::RefKind::Tag => "Tags cannot be renamed.".into(),
        _ => format!("{} is on a remote; only local branches and tags can be changed here.", branch.full),
    }
}

impl Opened {
    fn branch(&self) -> Option<(usize, usize, &BranchRef)> {
        match self.pick {
            Some(Pick::Ref(section, index)) => Some((section, index, self.catalog.get(section, index))),
            _ => None,
        }
    }
}

impl BranchPicker {
    /// The right mouse button on a row.
    pub(super) fn open_menu(&mut self, row: usize, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.select(row, cx);
        let Some(open) = &mut self.open else { return };
        let Some((_, _, branch)) = open.branch() else { return };
        if open.busy.is_some() || pick_of(&open.rows, row) != open.pick {
            return;
        }
        let at = Act::MENU.iter().position(|act| act.can(branch)).unwrap_or(0);
        open.over = Some(Over::Menu { at, position });
        self.over_focus.focus(window, cx);
        // Or the press that opens it gives the keyboard to the search box.
        window.prevent_default();
        cx.notify();
    }

    /// Close the menu or dialog, back to the search box.
    fn close_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_mut().is_some_and(|open| open.over.take().is_some()) {
            let search = gpui::Focusable::focus_handle(self, cx);
            search.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.close_over(window, cx);
        let Some(open) = &mut self.open else { return };
        let Some((section, index, branch)) = open.branch() else { return };
        if open.busy.is_some() {
            return;
        }
        let branch = branch.clone();
        open.confirm = None;
        open.note = None;
        open.error = (!act.can(&branch)).then(|| refusal(act, &branch));
        cx.notify();
        if open.error.is_some() {
            return;
        }
        match act {
            Act::Checkout => self.checkout(section, index, cx),
            Act::Show => self.show_in_history(cx),
            Act::Copy => cx.write_to_clipboard(ClipboardItem::new_string(branch.full)),
            Act::Rename => {
                self.name.update(cx, |name, cx| {
                    name.set_text(&branch.full, cx);
                    name.take_focus(window, cx);
                });
                open.over = Some(Over::Rename { from: branch.full });
            }
            Act::Delete => self.ask_to_delete(branch, window, cx),
        }
    }

    /// Count what would be lost, then ask.
    fn ask_to_delete(&mut self, branch: BranchRef, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.busy = Some("Looking for commits that only it has…");
        let repo = open.repo.clone();
        let job = cx.background_spawn(async move { Deletion::read(&repo, &branch) });
        open.reading = cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            this.update_in(cx, |this, window, cx| {
                let Some(open) = &mut this.open else { return };
                open.busy = None;
                match result {
                    Ok(deletion) => {
                        open.over = Some(Over::Delete(deletion));
                        this.over_focus.focus(window, cx);
                    }
                    Err(error) => open.error = Some(parts::git_said(&format!("{error:#}"))),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// No other git command runs, which this one would have to wait for.
    fn is_free(open: &Opened, cx: &Context<Self>) -> bool {
        open.busy.is_none() && !open.changes.as_ref().is_some_and(|changes| changes.read(cx).is_busy())
    }

    fn rename_problem(&self, open: &Opened, from: &str, cx: &Context<Self>) -> Option<String> {
        branch_ops::check_rename(&open.catalog, from, self.name.read(cx).text().trim()).err()
    }

    fn confirm_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        match &open.over {
            Some(Over::Menu { at, .. }) => {
                let act = Act::MENU[*at];
                if open.branch().is_some_and(|(_, _, branch)| act.can(branch)) {
                    self.act(act, window, cx);
                }
            }
            // It waits until the other command is done.
            Some(_) if !Self::is_free(open, cx) => {}
            Some(Over::Rename { from }) => {
                if self.rename_problem(open, from, cx).is_none() {
                    let (from, to) = (from.clone(), self.name.read(cx).text().trim().to_string());
                    let job = {
                        let (repo, from, to) = (open.repo.clone(), from.clone(), to.clone());
                        cx.background_spawn(async move { branch_ops::rename(&repo, &from, &to) })
                    };
                    let done = format!("Renamed {from} to {to}");
                    self.change("Renaming…", ("local", from), Some(to), done, job, window, cx);
                }
            }
            Some(Over::Delete(deletion)) => {
                let (deletion, repo) = (deletion.clone(), open.repo.clone());
                let section = if deletion.kind == crate::git::RefKind::Tag { "tags" } else { "local" };
                let (name, done) = (deletion.name.clone(), deletion.done());
                let job = cx.background_spawn(async move { deletion.run(&repo) });
                self.change("Deleting…", (section, name), None, done, job, window, cx);
            }
            None => {}
        }
    }

    /// Wait for `job`, which gives the ref another name or, with `None`,
    /// deletes it; then show that in the list, which stays open.
    #[allow(clippy::too_many_arguments)]
    fn change(
        &mut self,
        doing: &'static str,
        (section, name): (&'static str, String),
        to: Option<String>,
        done: String,
        job: Task<anyhow::Result<()>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_over(window, cx);
        let Some(open) = &mut self.open else { return };
        let changes = open.changes.clone();
        if let Some(changes) = &changes {
            changes.update(cx, |changes, cx| changes.hold(cx));
        }
        open.busy = Some(doing);
        let repo = open.repo.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            if let Some(changes) = changes {
                changes.update(cx, |changes, cx| changes.release(cx));
            }
            this.update(cx, |this, cx| {
                if result.is_ok() {
                    cx.emit(PickerEvent::Changed);
                }
                // It may have been closed, and opened again, meanwhile.
                if this.open.as_ref().is_some_and(|open| open.repo == repo && open.busy == Some(doing)) {
                    this.changed(section, &name, to, done, result, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn changed(&mut self, section: &str, name: &str, to: Option<String>, done: String, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.busy = None;
        cx.notify();
        if let Err(error) = result {
            open.error = Some(parts::git_said(&format!("{error:#}")));
            return;
        }
        open.note = Some(done);
        let Some((at, index)) = open.catalog.find(section, name) else { return };
        let row = open.selected().unwrap_or(0);
        open.catalog.change(at, index, to.as_deref());
        if to.is_some() {
            open.pick = Some(Pick::Ref(at, index));
            // Its new name may be in another folder, or not match the search.
            self.expanded.entry(open.repo.clone()).or_default().extend(open.catalog.ancestor_keys(at, index));
            self.arrange(cx);
        } else {
            open.pick = None;
            self.arrange(cx);
            if let Some(open) = &mut self.open {
                // The row that is in its place now, or the last one above.
                let near = (0..=row).rev().find_map(|i| pick_of(&open.rows, i));
                open.pick = pick_of(&open.rows, row).or(near).or(open.pick.take());
            }
        }
        self.reveal(gpui::ScrollStrategy::Nearest);
    }

    fn step_menu(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some((_, _, branch)) = open.branch() else { return };
        let branch = branch.clone();
        if let Some(Over::Menu { at, .. }) = &mut open.over
            && let Some(next) = nav::step_over(Some(*at), Act::MENU.len(), by, |i| Act::MENU[i].can(&branch))
        {
            *at = next;
            cx.notify();
        }
    }

    fn menu(&self, branch: &BranchRef, at: usize, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let rows = Act::MENU.iter().enumerate().map(|(i, act)| {
            let can = act.can(branch);
            parts::menu_item(i, act.label(), &act.hint(), i == at, can, theme).debug_selector(|| format!("branch-{}", act.label())).when(can, |row| {
                row.on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                    if let Some(Over::Menu { at, .. }) = this.open.as_mut().and_then(|open| open.over.as_mut())
                        && *at != i
                    {
                        *at = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.act(Act::MENU[i], window, cx)))
            })
        });
        parts::menu_panel(theme).children(rows.collect::<Vec<_>>())
    }

    /// The menu or dialog over the branch window.
    pub(super) fn over(&self, open: &Opened, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let over = open.over.as_ref()?;
        let warning = |text: String| div().text_color(color(theme.palette.modified)).child(text);
        let dialog = |title: String, body: gpui::Div, yes: &'static str, ready: bool, cx: &mut Context<Self>| {
            let ready = ready && Self::is_free(open, cx);
            parts::dialog_panel(title, theme).child(body.flex().flex_col().gap_2()).child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("cancel", "Cancel", true, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_over(window, cx))))
                    .child(parts::button("confirm", yes, ready, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.confirm_over(window, cx)))),
            )
        };
        let (panel, position) = match over {
            Over::Menu { at, position } => (self.menu(open.branch()?.2, *at, theme, cx), Some(*position)),
            Over::Rename { from } => {
                let problem = self.rename_problem(open, from, cx);
                // Nothing to say yet about a name that was not touched.
                let shown = problem.clone().filter(|_| !["", from].contains(&self.name.read(cx).text().trim()));
                let upstream = open.branch().and_then(|(_, _, branch)| branch.upstream.as_ref());
                let body = div()
                    .child(self.name.clone())
                    .children(upstream.map(|upstream| div().text_color(color(theme.weak)).child(format!("It still follows {upstream}, which keeps its name."))))
                    .child(warning(shown.unwrap_or_else(|| " ".into())));
                (dialog(format!("Rename {from}"), body, "Rename", problem.is_none(), cx), None)
            }
            Over::Delete(deletion) => {
                let body = div().child(deletion.question()).when(deletion.loses_commits(), |el| {
                    el.child(warning("They can be found again only by their hash, until git cleans up.".into()))
                });
                (dialog(deletion.title(), body, "Delete", true, cx), None)
            }
        };
        let panel = panel
            .key_context("Dialog")
            .track_focus(&self.over_focus)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm_over(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_over(window, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step_menu(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step_menu(1, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_over(window, cx));
        Some(match position {
            Some(position) => parts::menu_over_window(panel, position, outside, window),
            None => parts::over_window(panel, outside, window),
        })
    }
}
