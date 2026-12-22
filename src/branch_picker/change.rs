//! The right-click menu of a branch or tag in the branch window, and the
//! dialogs to make one from it, rename, push or delete it, merge it into the
//! current branch or rebase that onto it, and its fast-forward. What they do
//! is in `branch_ops.rs` and `joining.rs`.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gix::ObjectId;
use gpui::{ClickEvent, ClipboardItem, Context, MouseDownEvent, MouseMoveEvent, Pixels, Point, Task, Window, div, prelude::*};

use super::{ROW, BranchPicker, Opened, Pick, PickerEvent, pick_of};
use crate::branch_ops::{self, Deletion, Pushing};
use crate::branches::BranchRef;
use crate::git::RefKind;
use crate::joining::{Joined, Joining, Way};
use crate::keys::{Cancel, Confirm, Down, Up};
use crate::nav;
use crate::parts;
use crate::shortcuts;
use crate::theme::{Theme, color};

/// What is open over the branch window.
pub(super) enum Over {
    /// `at` is the place in `Act::MENU` the arrow keys are on.
    Menu { at: usize, position: Point<Pixels> },
    /// A new branch where `from` is, or at HEAD. Its name is in `BranchPicker::name`.
    New { from: Option<BranchRef>, checkout: bool },
    /// The new name is in `BranchPicker::name`.
    Rename { from: String },
    Push(Pushing),
    Delete(Deletion),
    Join(Joining),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Checkout,
    Show,
    FastForward,
    Merge,
    Rebase,
    Compare,
    Copy,
    New,
    Rename,
    Push,
    Delete,
}

/// What git did, to show in the list, which stays open except after a checkout.
enum Outcome {
    /// A new branch, which is checked out.
    CheckedOut,
    New { name: String, at: ObjectId, time: i64 },
    Renamed { from: String, to: String },
    Deleted { section: String, name: String },
    Pushed,
    FastForwarded,
    /// Merged or rebased: HEAD moved.
    Joined,
    /// Stopped on conflicts, for Changes to finish.
    Stopped,
}

impl Act {
    const MENU: [Act; 11] = [Act::Checkout, Act::Show, Act::FastForward, Act::Merge, Act::Rebase, Act::Compare, Act::Copy, Act::New, Act::Rename, Act::Push, Act::Delete];

    #[cfg(test)]
    pub fn menu_label(at: usize, branch: &BranchRef) -> &'static str {
        Self::MENU[at].label(branch)
    }

    fn label(self, branch: &BranchRef) -> &'static str {
        match self {
            Act::Checkout => "Check out",
            Act::Show => "Show in history",
            Act::FastForward => "Fast-forward to upstream",
            Act::Merge => "Merge into the current branch…",
            Act::Rebase => "Rebase the current branch onto it…",
            Act::Compare => "Compare with the current branch",
            Act::Copy => "Copy name",
            Act::New => "New branch from here…",
            Act::Rename => "Rename…",
            Act::Push => "Push…",
            Act::Delete if branch.kind == RefKind::Remote => "Delete on the remote…",
            Act::Delete => "Delete…",
        }
    }

    fn hint(self) -> String {
        match self {
            Act::Checkout => "Enter".into(),
            Act::Show => shortcuts::cmd("Enter"),
            Act::Copy | Act::Push | Act::FastForward | Act::Merge | Act::Rebase | Act::Compare => String::new(),
            Act::New => shortcuts::cmd("N"),
            Act::Rename => "F2".into(),
            Act::Delete => "Delete".into(),
        }
    }

    fn can(self, branch: &BranchRef) -> bool {
        match self {
            Act::Checkout => !branch.is_head,
            Act::Show => branch.target.is_some(),
            Act::FastForward => branch_ops::can_fast_forward(branch),
            Act::Merge | Act::Rebase | Act::Compare => !branch.is_head && branch.kind != RefKind::Head && branch.target.is_some(),
            Act::Copy | Act::New => true,
            Act::Rename => branch_ops::can_rename(branch),
            Act::Push => branch_ops::can_push(branch),
            Act::Delete => branch_ops::can_delete(branch),
        }
    }
}

/// Why `act` cannot be done with the branch, when its key was pressed.
fn refusal(act: Act, branch: &BranchRef) -> String {
    match act {
        Act::Delete if branch.is_head => format!("{} is checked out; check out another branch to delete it.", branch.full),
        Act::Rename if branch.kind == RefKind::Tag => "Tags cannot be renamed.".into(),
        Act::Push => format!("{} is on a remote already.", branch.full),
        Act::FastForward if branch.is_head => format!("{} is checked out; Pull brings it up to date.", branch.full),
        Act::FastForward if branch.ahead > 0 => format!("{} has commits that its upstream does not; check it out to merge or rebase.", branch.full),
        Act::FastForward => format!("{} is not behind a branch it follows.", branch.full),
        Act::Merge | Act::Rebase => format!("{} is checked out: pick another branch to merge or rebase onto.", branch.full),
        Act::Compare => format!("{} is checked out: pick another branch to compare with it.", branch.full),
        _ => format!("{} is on a remote; only local branches can be renamed here.", branch.full),
    }
}

impl Opened {
    pub(super) fn branch(&self) -> Option<(usize, usize, &BranchRef)> {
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

    /// The menu of the selected branch or tag, from the keyboard.
    pub(super) fn show_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref().filter(|open| open.over.is_none()) else { return };
        if let Some(row) = open.selected() {
            let position = parts::under_row(&self.scroll, row, ROW, cx);
            self.open_menu(row, position, window, cx);
        }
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
            Act::Compare => {
                if let Some(id) = branch.target {
                    self.close(cx);
                    cx.emit(PickerEvent::Compare { id, name: branch.full });
                }
            }
            Act::FastForward => {
                let (repo, upstream) = (open.repo.clone(), branch.upstream.clone().unwrap_or_default());
                let done = format!("Fast-forwarded {} to {upstream}", branch.full);
                let job = cx.background_spawn(async move { branch_ops::fast_forward(&repo, &branch).map(|()| Outcome::FastForwarded) });
                self.change("Fast-forwarding…", done, job, window, cx);
            }
            Act::Copy => cx.write_to_clipboard(ClipboardItem::new_string(branch.full)),
            Act::Rename => {
                self.name.update(cx, |name, cx| {
                    name.set_text(&branch.full, cx);
                    name.take_focus(window, cx);
                });
                open.over = Some(Over::Rename { from: branch.full });
            }
            Act::New => self.ask_for_new(window, cx),
            Act::Push => self.ask_to_push(branch, window, cx),
            Act::Delete => self.ask_to_delete(branch, window, cx),
            Act::Merge | Act::Rebase if open.changes.is_none() => open.error = Some("A bare repository has no branch checked out to merge into.".into()),
            Act::Merge => self.ask_to_join(branch, Way::Merge, window, cx),
            Act::Rebase => self.ask_to_join(branch, Way::Rebase, window, cx),
        }
    }

    /// Count the commits on each side, then ask.
    fn ask_to_join(&mut self, branch: BranchRef, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.busy = Some("Counting the commits…");
        let repo = open.repo.clone();
        let job = cx.background_spawn(async move { Joining::read(&repo, way, &branch.full) });
        open.reading = cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            this.update_in(cx, |this, window, cx| {
                let Some(open) = &mut this.open else { return };
                open.busy = None;
                match result {
                    Ok(joining) => {
                        open.over = Some(Over::Join(joining));
                        this.over_focus.focus(window, cx);
                    }
                    Err(error) => open.error = Some(parts::git_said(&format!("{error:#}"))),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Find where it goes, then ask.
    fn ask_to_push(&mut self, branch: BranchRef, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.busy = Some("Looking for where to push it…");
        let repo = open.repo.clone();
        let job = cx.background_spawn(async move { Pushing::read(&repo, &branch) });
        open.reading = cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            this.update_in(cx, |this, window, cx| {
                let Some(open) = &mut this.open else { return };
                open.busy = None;
                match result {
                    Ok(pushing) => {
                        open.over = Some(Over::Push(pushing));
                        this.over_focus.focus(window, cx);
                    }
                    Err(error) => open.error = Some(parts::git_said(&format!("{error:#}"))),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Ask for the name of a branch that starts at the selected branch or tag,
    /// or at HEAD when a folder or nothing is selected. A search that found
    /// nothing is the name to begin with.
    pub(super) fn ask_for_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_over(window, cx);
        let searched = self.search.read(cx).text().trim().to_string();
        let Some(open) = &mut self.open else { return };
        if open.busy.is_some() {
            return;
        }
        (open.confirm, open.note, open.error) = (None, None, None);
        let from = open.branch().map(|(_, _, branch)| branch.clone());
        let name = if open.rows.is_empty() { searched } else { String::new() };
        self.name.update(cx, |field, cx| {
            field.set_text(&name, cx);
            field.take_focus(window, cx);
        });
        // A bare repository has no files to check it out to.
        open.over = Some(Over::New { from, checkout: open.changes.is_some() });
        cx.notify();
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

    fn new_problem(&self, open: &Opened, cx: &Context<Self>) -> Option<String> {
        branch_ops::check_new(&open.catalog, self.name.read(cx).text().trim()).err()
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
            Some(Over::New { from, checkout }) => {
                if self.new_problem(open, cx).is_none() {
                    let (from, checkout) = (from.clone(), *checkout);
                    let (repo, name) = (open.repo.clone(), self.name.read(cx).text().trim().to_string());
                    let done = format!("Created {name}");
                    let job = cx.background_spawn(async move {
                        let at = branch_ops::create(&repo, &name, from.as_ref(), checkout)?;
                        Ok(at.map_or(Outcome::CheckedOut, |(at, time)| Outcome::New { name, at, time }))
                    });
                    self.change("Creating the branch…", done, job, window, cx);
                }
            }
            Some(Over::Rename { from }) => {
                if self.rename_problem(open, from, cx).is_none() {
                    let (repo, from, to) = (open.repo.clone(), from.clone(), self.name.read(cx).text().trim().to_string());
                    let done = format!("Renamed {from} to {to}");
                    let job = cx.background_spawn(async move { branch_ops::rename(&repo, &from, &to).map(|()| Outcome::Renamed { from, to }) });
                    self.change("Renaming…", done, job, window, cx);
                }
            }
            Some(Over::Push(pushing)) => {
                let (pushing, repo, done) = (pushing.clone(), open.repo.clone(), pushing.done());
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = Arc::clone(&cancel);
                let job = cx.background_spawn(async move { pushing.run(&repo, &cancel).map(|()| Outcome::Pushed) });
                self.change("Pushing…  ·  Esc: cancel", done, job, window, cx);
                if let Some(open) = &mut self.open {
                    open.stop = Some(stop);
                }
            }
            Some(Over::Join(joining)) => {
                let (joining, repo, done, doing) = (joining.clone(), open.repo.clone(), joining.done(), joining.running());
                let job = cx.background_spawn(async move {
                    Ok(match joining.run(&repo)? {
                        Joined::Done => Outcome::Joined,
                        Joined::Stopped => Outcome::Stopped,
                    })
                });
                self.change(doing, done, job, window, cx);
            }
            Some(Over::Delete(deletion)) => {
                let (deletion, repo, done) = (deletion.clone(), open.repo.clone(), deletion.done());
                // Only what waits for a remote can take long.
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = deletion.is_on_remote().then(|| Arc::clone(&cancel));
                let doing = if stop.is_some() { "Deleting on the remote…  ·  Esc: cancel" } else { "Deleting…" };
                let job = cx.background_spawn(async move {
                    deletion.run(&repo, &cancel)?;
                    Ok(Outcome::Deleted { section: deletion.section(), name: deletion.name })
                });
                self.change(doing, done, job, window, cx);
                if let Some(open) = &mut self.open {
                    open.stop = stop;
                }
            }
            None => {}
        }
    }

    /// Wait for `job`, then show what it did.
    fn change(&mut self, doing: &'static str, done: String, job: Task<anyhow::Result<Outcome>>, window: &mut Window, cx: &mut Context<Self>) {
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
                // It may have been closed, and opened again, meanwhile.
                let open = this.open.as_ref().is_some_and(|open| open.repo == repo && open.busy == Some(doing));
                match &result {
                    Ok(Outcome::CheckedOut) => {
                        if open {
                            this.close(cx);
                        }
                        return cx.emit(PickerEvent::CheckedOut);
                    }
                    // Changes has the conflicts.
                    Ok(Outcome::Stopped) => {
                        if open {
                            this.close(cx);
                        }
                        return cx.emit(PickerEvent::Stopped);
                    }
                    Ok(Outcome::Joined) => cx.emit(PickerEvent::CheckedOut),
                    Ok(_) => cx.emit(PickerEvent::Changed),
                    Err(_) => {}
                }
                if open {
                    this.changed(done, result, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn changed(&mut self, done: String, result: anyhow::Result<Outcome>, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        (open.busy, open.stop) = (None, None);
        cx.notify();
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                open.error = Some(parts::git_said(&format!("{error:#}")));
                return;
            }
        };
        open.note = Some(done);
        // A push or fast-forward changes it; a new or renamed branch has it to read.
        self.read_tracking(cx);
        let Some(open) = &mut self.open else { return };
        let shown = match outcome {
            Outcome::CheckedOut | Outcome::Pushed | Outcome::FastForwarded | Outcome::Joined | Outcome::Stopped => None,
            Outcome::New { name, at, time } => {
                // What was searched for would hide it.
                self.search.update(cx, |search, cx| search.clear(cx));
                open.catalog.add(&name, at, time)
            }
            Outcome::Renamed { from, to } => {
                let found = open.catalog.find("local", &from);
                if let Some((at, index)) = found {
                    open.catalog.change(at, index, Some(&to));
                }
                found
            }
            Outcome::Deleted { section, name } => {
                if let Some((at, index)) = open.catalog.find(&section, &name) {
                    let row = open.selected().unwrap_or(0);
                    open.catalog.change(at, index, None);
                    open.pick = None;
                    self.arrange(cx);
                    if let Some(open) = &mut self.open {
                        // The row that is in its place now, or the last one above.
                        let near = (0..=row).rev().find_map(|i| pick_of(&open.rows, i));
                        open.pick = pick_of(&open.rows, row).or(near).or(open.pick.take());
                    }
                }
                None
            }
        };
        if let (Some((at, index)), Some(open)) = (shown, &mut self.open) {
            open.pick = Some(Pick::Ref(at, index));
            // Its name may be in a closed folder, or not match the search.
            self.expanded.entry(open.repo.clone()).or_default().extend(open.catalog.ancestor_keys(at, index));
            self.arrange(cx);
        }
        self.reveal(gpui::ScrollStrategy::Nearest);
    }

    /// Up and down: in the menu, or between the choices of a new branch.
    fn step_over(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        if let Some(Over::New { checkout, .. }) = &mut open.over {
            *checkout = by < 0;
            return cx.notify();
        }
        if let Some(Over::Join(joining)) = &mut open.over {
            joining.no_ff = joining.can_fast_forward() && by > 0;
            return cx.notify();
        }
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
            parts::menu_item(i, act.label(branch), &act.hint(), i == at, can, theme).debug_selector(|| format!("branch-{}", act.label(branch))).when(can, |row| {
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
        let dialog = |title: String, body: gpui::Div, yes: String, ready: bool, cx: &mut Context<Self>| {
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
            Over::New { from, checkout } => {
                let problem = self.new_problem(open, cx);
                let shown = problem.clone().filter(|_| !self.name.read(cx).text().trim().is_empty());
                let from = match from {
                    Some(from) => format!("From {}", from.full),
                    None => "From the commit that is checked out".into(),
                };
                let choice = |i: usize, label: &'static str, value: bool, cx: &mut Context<Self>| {
                    parts::choice(i, label, *checkout == value, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(Over::New { checkout, .. }) = this.open.as_mut().and_then(|open| open.over.as_mut()) {
                            *checkout = value;
                            cx.notify();
                        }
                    }))
                };
                let body = div()
                    .child(parts::cut("from", from).text_color(color(theme.weak)))
                    .child(self.name.clone())
                    .child(warning(shown.unwrap_or_else(|| " ".into())))
                    .child(div().child(choice(0, "Create and check it out", true, cx)).child(choice(1, "Only create it", false, cx)));
                (dialog("New branch".into(), body, "Create".into(), problem.is_none(), cx), None)
            }
            Over::Rename { from } => {
                let problem = self.rename_problem(open, from, cx);
                // Nothing to say yet about a name that was not touched.
                let shown = problem.clone().filter(|_| !["", from].contains(&self.name.read(cx).text().trim()));
                let upstream = open.branch().and_then(|(_, _, branch)| branch.upstream.as_ref());
                let body = div()
                    .child(self.name.clone())
                    .children(upstream.map(|upstream| div().text_color(color(theme.weak)).child(format!("It still follows {upstream}, which keeps its name."))))
                    .child(warning(shown.unwrap_or_else(|| " ".into())));
                (dialog(format!("Rename {from}"), body, "Rename".into(), problem.is_none(), cx), None)
            }
            Over::Push(pushing) => (dialog(pushing.title(), div().child(pushing.question()), pushing.yes(), true, cx), None),
            Over::Join(joining) => {
                let choice = |i: usize, label: &'static str, no_ff: bool, cx: &mut Context<Self>| {
                    parts::choice(i, label, joining.no_ff == no_ff, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(Over::Join(joining)) = this.open.as_mut().and_then(|open| open.over.as_mut()) {
                            joining.no_ff = no_ff;
                            cx.notify();
                        }
                    }))
                };
                let body = div()
                    .child(joining.question())
                    .children(joining.warning().map(warning))
                    .when(joining.can_fast_forward(), |el| el.child(div().child(choice(0, "Move up to it (fast-forward)", false, cx)).child(choice(1, "Make a merge commit", true, cx))));
                (dialog(joining.title(), body, joining.yes(), true, cx), None)
            }
            Over::Delete(deletion) => {
                let body = div().child(deletion.question()).when(deletion.loses_commits(), |el| {
                    el.child(warning("They can be found again only by their hash, until git cleans up.".into()))
                });
                (dialog(deletion.title(), body, deletion.yes(), true, cx), None)
            }
        };
        let panel = panel
            .key_context("Dialog")
            .track_focus(&self.over_focus)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm_over(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_over(window, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step_over(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step_over(1, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_over(window, cx));
        Some(match position {
            Some(position) => parts::menu_over_window(panel, position, outside, window),
            None => parts::over_window(panel, outside, window),
        })
    }
}
