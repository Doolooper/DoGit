//! The right-click menu of a commit in the history, the dialogs it opens (a
//! name for a branch or tag, a yes before a checkout or reset), and the git
//! command that follows. What each does is in `commit_ops.rs`; patches are
//! in `patches.rs`.

use std::path::PathBuf;
use std::sync::Arc;

use gix::ObjectId;
use gpui::{ClickEvent, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseDownEvent, MouseMoveEvent, PathPromptOptions, Pixels, Point, Task, Window, div, prelude::*};

use crate::bisecting::Mark;
use crate::changes::Changes;
use crate::commit_ops::{self, CommitOp, ResetMode, check_name};
use crate::compare::{Asked, Side, Way};
use crate::field::{Changed, Field};
use crate::git::{self, RepoData};
use crate::keys::{Cancel, Confirm, Down, NextList, Up};
use crate::parts;
use crate::patches;
use crate::theme::{Theme, color};

pub enum CommitEvent {
    /// The menu or dialog closed; the keyboard is free.
    Closed,
    /// Git is done. `moved`: HEAD is at another commit now.
    Done { moved: bool },
    /// Open the interactive rebase of the commits after `base`.
    Rebase { repo: PathBuf, base: String, changes: Option<Entity<Changes>> },
    /// Show the files and diffs between two commits.
    Compare(Asked),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    CopyHash,
    CopyMessage,
    CopyPatch,
    SavePatch,
    SavePatches,
    Checkout,
    NewBranch,
    NewTag,
    CherryPick,
    Revert,
    Merge,
    Rebase,
    Interactive,
    Undo,
    Reset(ResetMode),
    CompareHead,
    Choose,
    CompareChosen,
    Bisect(Mark),
}

impl Act {
    /// With `None` where a line goes between.
    const MENU: [Option<Act>; 29] = [
        Some(Act::CopyHash),
        Some(Act::CopyMessage),
        Some(Act::CopyPatch),
        None,
        Some(Act::CompareHead),
        Some(Act::Choose),
        Some(Act::CompareChosen),
        None,
        Some(Act::SavePatch),
        Some(Act::SavePatches),
        None,
        Some(Act::Checkout),
        Some(Act::NewBranch),
        Some(Act::NewTag),
        None,
        Some(Act::CherryPick),
        Some(Act::Revert),
        Some(Act::Merge),
        Some(Act::Rebase),
        Some(Act::Interactive),
        None,
        Some(Act::Undo),
        Some(Act::Reset(ResetMode::Soft)),
        Some(Act::Reset(ResetMode::Mixed)),
        Some(Act::Reset(ResetMode::Hard)),
        None,
        Some(Act::Bisect(Mark::Bad)),
        Some(Act::Bisect(Mark::Good)),
        Some(Act::Bisect(Mark::Skip)),
    ];

    fn label(self) -> &'static str {
        match self {
            Act::CopyHash => "Copy hash",
            Act::CopyMessage => "Copy message",
            Act::CopyPatch => "Copy as patch",
            Act::SavePatch => "Save as patch…",
            Act::SavePatches => "Save as patches up to the current commit…",
            Act::Checkout => "Check out…",
            Act::NewBranch => "New branch here…",
            Act::NewTag => "New tag here…",
            Act::CherryPick => "Cherry-pick",
            Act::Revert => "Revert",
            Act::Merge => "Merge into the current branch…",
            Act::Rebase => "Rebase the current branch onto here…",
            Act::Interactive => "Interactive rebase from here…",
            Act::Undo => "Undo commit",
            Act::Reset(ResetMode::Soft) => "Reset to here, soft…",
            Act::Reset(ResetMode::Mixed) => "Reset to here, mixed…",
            Act::Reset(ResetMode::Hard) => "Reset to here, hard…",
            Act::CompareHead => "Compare with the current commit",
            Act::Choose => "Choose for comparing",
            Act::CompareChosen => "Compare with the chosen commit",
            Act::Bisect(Mark::Bad) => "Bisect: mark bad",
            Act::Bisect(Mark::Good) => "Bisect: mark good",
            Act::Bisect(Mark::Skip) => "Bisect: skip",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Act::CopyHash | Act::CopyMessage | Act::NewBranch | Act::NewTag => "",
            Act::CopyPatch => "Its message and diff, as git format-patch writes them",
            Act::SavePatch => "A .patch file (git format-patch)",
            Act::SavePatches => "A .patch file each, into a folder; merges are left out",
            Act::Checkout => "Leaves the branch",
            Act::CherryPick => "Apply it on the current branch",
            Act::Revert => "A new commit that undoes it",
            Act::Merge => "Join it to the current branch",
            Act::Rebase => "Its own commits, made again on this one",
            Act::Interactive => "Reorder, squash, drop or reword the commits after it",
            Act::Undo => "The last one, if not pushed; its changes stay staged",
            Act::Reset(ResetMode::Soft) => "Keep later changes, staged",
            Act::Reset(ResetMode::Mixed) => "Keep later changes, unstaged",
            Act::Reset(ResetMode::Hard) => "Drop later and uncommitted changes",
            Act::CompareHead => "Files and diffs between the two",
            Act::Choose => "Then pick another commit to compare it with",
            Act::CompareChosen => "With the one picked with Choose for comparing",
            Act::Bisect(Mark::Bad) => "It is broken here; the first mark starts a bisect",
            Act::Bisect(Mark::Good) => "It works here, before it broke",
            Act::Bisect(Mark::Skip) => "It cannot be tested here",
        }
    }

    fn can(self, now: Now) -> bool {
        let Now { is_head, merge, undoable, free, chosen } = now;
        match self {
            Act::CopyHash | Act::CopyMessage | Act::Choose => true,
            Act::CopyPatch => !merge,
            Act::SavePatch => free && !merge,
            Act::SavePatches => free && !merge && !is_head,
            Act::CompareHead => !is_head,
            Act::CompareChosen => chosen,
            Act::Undo => free && undoable,
            Act::NewBranch | Act::NewTag | Act::Revert | Act::Bisect(_) => free,
            Act::Checkout | Act::CherryPick | Act::Merge | Act::Rebase | Act::Interactive | Act::Reset(_) => free && !is_head,
        }
    }
}

/// What decides which choices of the menu there are.
#[derive(Clone, Copy, Default)]
struct Now {
    /// The commit is HEAD, so there is nothing to check out, cherry-pick or reset to.
    is_head: bool,
    /// It has several parents, and so no patch.
    merge: bool,
    /// It is the last commit and on no remote branch.
    undoable: bool,
    /// No git command is running.
    free: bool,
    /// Another commit was chosen for comparing.
    chosen: bool,
}

/// The commit a menu or dialog is about.
#[derive(Clone)]
pub struct Target {
    pub repo: Arc<RepoData>,
    /// Index into the repository's commits.
    pub commit: usize,
    /// The working copy; `None` for a bare repository.
    pub changes: Option<Entity<Changes>>,
}

impl Target {
    fn id(&self) -> ObjectId {
        self.repo.commits[self.commit].id
    }

    fn short(&self) -> String {
        self.id().to_hex_with_len(8).to_string()
    }

    fn is_head(&self) -> bool {
        self.repo.head_id == Some(self.id())
    }

    fn is_merge(&self) -> bool {
        self.repo.commits[self.commit].parents.len() > 1
    }

    /// Whether it is the last commit and not pushed. The first commit has
    /// nothing to go back to, and a merge would come back as a plain commit.
    fn is_undoable(&self) -> bool {
        self.is_head() && self.repo.commits[self.commit].parents.len() == 1 && !self.repo.is_pushed(self.commit)
    }
}

enum Open {
    /// `at` is the place in `Act::MENU` the arrow keys are on. `undoable` is
    /// found once, as it goes through the history.
    Menu { at: usize, undoable: bool, position: Point<Pixels> },
    /// The name is in `CommitMenu::name`, a tag's message in `message`.
    /// `checkout` is for a branch.
    Name { tag: bool, checkout: bool },
    Ask { op: CommitOp, text: String },
}

pub struct CommitMenu {
    focus: FocusHandle,
    /// `None` while nothing is open.
    open: Option<(Target, Open)>,
    name: Entity<Field>,
    /// A tag's message: with one, the tag is annotated.
    message: Entity<Field>,
    /// What the running command is doing.
    running: Option<String>,
    /// The last command's result, shown until dismissed: what it did, or its
    /// name and git's error.
    result: Option<Result<String, (String, String)>>,
    /// Waits for git. Replacing it drops the answer.
    job: Task<()>,
    /// The commit chosen to compare another with.
    chosen: Option<ObjectId>,
    /// Waits for a file to save a patch in, or for git to make one.
    patch_job: Task<()>,
}

impl EventEmitter<CommitEvent> for CommitMenu {}

impl CommitMenu {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| Field::new("Name", false, cx));
        // Whether the name will do is said as it is typed.
        cx.subscribe(&name, |_, _, _: &Changed, cx| cx.notify()).detach();
        let message = cx.new(|cx| Field::new("Message (optional): makes it an annotated tag", false, cx));
        Self { focus: cx.focus_handle(), open: None, name, message, running: None, result: None, job: Task::ready(()), chosen: None, patch_job: Task::ready(()) }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// What git is doing, or did.
    pub fn status(&self) -> Option<String> {
        match (&self.running, &self.result) {
            (Some(doing), _) => Some(doing.clone()),
            (None, Some(Ok(done))) => Some(format!("✓ {done}")),
            _ => None,
        }
    }

    /// The command that failed and git's reason, until dismissed.
    pub fn error(&self) -> Option<(&str, &str)> {
        match &self.result {
            Some(Err((name, error))) => Some((name, error)),
            _ => None,
        }
    }

    /// Say that something done outside the menu failed, as its own commands do.
    pub fn report_error(&mut self, name: &str, error: String, cx: &mut Context<Self>) {
        self.result = Some(Err((name.into(), error)));
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.result = None;
        cx.notify();
    }

    /// Another repository is opened: what ran in the last one does not matter here.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        self.running = None;
        self.result = None;
        self.job = Task::ready(());
        self.chosen = None;
    }

    pub fn open(&mut self, target: Target, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let undoable = target.is_undoable();
        self.open = Some((target, Open::Menu { at: 0, undoable, position }));
        self.focus.focus(window, cx);
        // Or the press that opens it gives the keyboard to the list below.
        window.prevent_default();
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.emit(CommitEvent::Closed);
            cx.notify();
        }
    }

    /// No git command runs that this one would have to wait for.
    fn is_free(&self, target: &Target, cx: &Context<Self>) -> bool {
        self.running.is_none() && !target.changes.as_ref().is_some_and(|changes| changes.read(cx).is_busy())
    }

    fn now(&self, target: &Target, undoable: bool, cx: &Context<Self>) -> Now {
        let chosen = self.chosen.is_some_and(|id| id != target.id());
        Now { is_head: target.is_head(), merge: target.is_merge(), undoable, free: self.is_free(target, cx), chosen }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let now = match &self.open {
            Some((target, Open::Menu { undoable, .. })) => self.now(target, *undoable, cx),
            _ => Now::default(),
        };
        match &mut self.open {
            Some((_, Open::Menu { at, .. })) => *at = step_menu(*at, by, now),
            Some((_, Open::Name { tag: false, checkout })) => *checkout = by < 0,
            _ => {}
        }
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((target, open)) = &self.open else { return };
        let free = self.is_free(target, cx);
        let target = target.clone();
        match open {
            Open::Menu { at, undoable, .. } => {
                let now = self.now(&target, *undoable, cx);
                if let Some(act) = Act::MENU[*at].filter(|act| act.can(now)) {
                    self.pick(act, target, window, cx);
                }
            }
            // Another command may have started since the dialog opened: then it waits.
            _ if !free => {}
            Open::Name { tag, checkout } => {
                let name = self.name.read(cx).text().trim().to_string();
                if check_name(&name).is_ok() {
                    let message = self.message.read(cx).text().to_string();
                    let op = if *tag { CommitOp::NewTag { name, message } } else { CommitOp::NewBranch { name, checkout: *checkout } };
                    self.run(op, target, cx);
                }
            }
            Open::Ask { op, .. } => self.run(op.clone(), target, cx),
        }
    }

    /// From the tag's name to its message, or back.
    fn other_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.name.focus_handle(cx).is_focused(window) { &self.message } else { &self.name };
        // Its text stays as it was, not selected.
        to.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn pick(&mut self, act: Act, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let op = match act {
            Act::CopyHash => {
                cx.write_to_clipboard(ClipboardItem::new_string(target.id().to_string()));
                return self.close(cx);
            }
            Act::CopyMessage => {
                if let Ok(text) = git::commit_text(&target.repo.handle.to_thread_local(), target.id()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.message.trim_end().to_string()));
                }
                return self.close(cx);
            }
            Act::CopyPatch | Act::SavePatch | Act::SavePatches => return self.patch(act, target, cx),
            Act::NewBranch | Act::NewTag => {
                self.open = Some((target, Open::Name { tag: act == Act::NewTag, checkout: true }));
                self.message.update(cx, |message, cx| message.clear(cx));
                self.name.update(cx, |name, cx| {
                    name.clear(cx);
                    name.take_focus(window, cx);
                });
                return cx.notify();
            }
            Act::Choose => {
                self.chosen = Some(target.id());
                return self.close(cx);
            }
            Act::CompareHead | Act::CompareChosen => {
                self.close(cx);
                let this = Side::commit(target.id());
                let other = match act {
                    Act::CompareHead => target.repo.head_id.map(|id| Side::named(id, target.repo.head_branch.clone().unwrap_or_else(|| "HEAD".into()))),
                    _ => self.chosen.map(Side::commit),
                };
                if let Some(other) = other {
                    cx.emit(CommitEvent::Compare(Asked { from: this, to: other, way: Way::Commits }));
                }
                return;
            }
            Act::Interactive => {
                self.close(cx);
                let (repo, base, changes) = (target.repo.path.clone(), target.id().to_string(), target.changes.clone());
                return cx.emit(CommitEvent::Rebase { repo, base, changes });
            }
            Act::Checkout => CommitOp::Checkout,
            Act::CherryPick => CommitOp::CherryPick,
            Act::Revert => CommitOp::Revert,
            Act::Merge => CommitOp::Merge,
            Act::Rebase => CommitOp::Rebase,
            Act::Undo => CommitOp::Undo,
            Act::Reset(mode) => CommitOp::Reset(mode),
            Act::Bisect(mark) => CommitOp::Bisect(mark),
        };
        match op.confirmation(&target.short(), target.repo.head_branch.as_deref()) {
            Some(text) => {
                self.open = Some((target, Open::Ask { op, text }));
                self.focus.focus(window, cx);
                cx.notify();
            }
            None => self.run(op, target, cx),
        }
    }

    /// Copy the commit's patch, or save it, or those of the commits from it
    /// up to HEAD, in a file or folder asked for.
    fn patch(&mut self, act: Act, target: Target, cx: &mut Context<Self>) {
        self.close(cx);
        let (repo, id, short) = (target.repo.path.clone(), target.id().to_string(), target.short());
        let root = target.repo.commits[target.commit].parents.is_empty();
        let summary = target.repo.commits[target.commit].summary.clone();
        let asked = match act {
            Act::SavePatch => Some(cx.prompt_for_new_path(&repo, Some(&patches::file_name(1, &summary)))),
            _ => None,
        };
        let folder = (act == Act::SavePatches).then(|| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Save here".into()) }));
        self.patch_job = cx.spawn(async move |this, cx| {
            // Where it goes, when asked: nothing is done when the dialog is cancelled.
            let place = match (asked, folder) {
                (Some(asked), _) => match asked.await {
                    Ok(Ok(Some(file))) => Some(file),
                    _ => return,
                },
                (_, Some(folder)) => match folder.await {
                    Ok(Ok(Some(mut folders))) if !folders.is_empty() => Some(folders.remove(0)),
                    _ => return,
                },
                _ => None,
            };
            let started = this.update(cx, |this, cx| {
                if this.running.is_some() {
                    return false;
                }
                this.running = Some(format!("Making the patch of {short}…"));
                this.result = None;
                cx.notify();
                true
            });
            if !started.unwrap_or(false) {
                return;
            }
            let job = cx.background_spawn(async move {
                match (act, place) {
                    (Act::SavePatch, Some(file)) => patches::save(&repo, &id, &file).map(|()| (format!("Saved {}", file.display()), None)),
                    (Act::SavePatches, Some(folder)) => patches::save_up_to_head(&repo, &id, root, &folder).map(|n| (format!("Saved {n} patch{} in {}", if n == 1 { "" } else { "es" }, folder.display()), None)),
                    _ => patches::commit_text(&repo, &id).map(|text| (format!("Copied the patch of {short}"), Some(text))),
                }
            });
            let result = job.await;
            this.update(cx, |this, cx| {
                this.running = None;
                this.result = Some(match result {
                    Ok((done, copied)) => {
                        if let Some(text) = copied {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                        Ok(done)
                    }
                    Err(error) => Err((act.label().trim_end_matches('…').into(), parts::git_said(&format!("{error:#}")))),
                });
                cx.notify();
            })
            .ok();
        });
    }

    /// Mark the commit in the bisect, or end it (`None`), from the bisect's bar.
    pub fn bisect(&mut self, mark: Option<Mark>, target: Target, cx: &mut Context<Self>) {
        self.run(mark.map_or(CommitOp::BisectStop, CommitOp::Bisect), target, cx);
    }

    fn run(&mut self, op: CommitOp, target: Target, cx: &mut Context<Self>) {
        self.close(cx);
        let changes = target.changes.clone();
        if self.running.is_some() || changes.as_ref().is_some_and(|changes| !changes.update(cx, |changes, cx| changes.hold(cx))) {
            return;
        }
        let short = target.short();
        self.running = Some(op.running(&short));
        self.result = None;
        let (path, id, is_merge) = (target.repo.path.clone(), target.id(), target.repo.commits[target.commit].parents.len() > 1);
        let job = {
            let (op, handle) = (op.clone(), target.repo.handle.clone());
            cx.background_spawn(async move {
                commit_ops::run(&path, &op, id, is_merge)?;
                // Its message is for the commit box.
                Ok((op == CommitOp::Undo).then(|| git::commit_text(&handle.to_thread_local(), id).ok()).flatten())
            })
        };
        self.job = cx.spawn(async move |this, cx| {
            let result: anyhow::Result<Option<git::CommitText>> = job.await;
            if let Some(changes) = changes {
                changes.update(cx, |changes, cx| {
                    changes.release(cx);
                    if let Ok(Some(text)) = &result {
                        changes.give_back(&text.message, cx);
                    }
                });
            }
            this.update(cx, |this, cx| {
                this.running = None;
                let moved = result.is_ok() && op.moves_head();
                this.result = Some(match result {
                    Ok(_) => Ok(op.done(&short)),
                    Err(error) => Err((title(&op).into(), parts::git_said(&format!("{error:#}")))),
                });
                cx.emit(CommitEvent::Done { moved });
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn menu(&self, at: usize, now: Now, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let rows = Act::MENU.iter().enumerate().map(|(i, act)| {
            let Some(act) = act else { return parts::menu_line(theme).into_any_element() };
            let can = act.can(now);
            parts::menu_item(i, act.label(), act.hint(), i == at, can, theme)
                .debug_selector(|| format!("commit-{}", act.label()))
                .when(can, |row| {
                    row.on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if let Some((_, Open::Menu { at, .. })) = &mut this.open
                            && *at != i
                        {
                            *at = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if let Some((_, Open::Menu { at, .. })) = &mut this.open {
                            *at = i;
                        }
                        this.confirm(window, cx);
                    }))
                })
                .into_any_element()
        });
        parts::menu_panel(theme).children(rows.collect::<Vec<_>>())
    }

    /// The title, the yes button and the body of a dialog, and whether yes will do.
    fn dialog(&self, target: &Target, open: &Open, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let (title, yes, body, ready) = match open {
            Open::Name { tag, checkout } => {
                let name = self.name.read(cx).text().trim();
                let problem = check_name(name).err();
                let shown = problem.filter(|_| !name.is_empty()).unwrap_or(" ");
                let choice = |i: usize, label: &'static str, value: bool, cx: &mut Context<Self>| {
                    parts::choice(i, label, *checkout == value, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some((_, Open::Name { checkout, .. })) = &mut this.open {
                            *checkout = value;
                            cx.notify();
                        }
                    }))
                };
                let body = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(parts::cut("at", format!("At {} {}", target.short(), target.repo.commits[target.commit].summary)).text_color(color(theme.weak)))
                    .child(self.name.clone())
                    .child(div().text_color(color(theme.palette.modified)).child(shown))
                    // Tab goes between the two fields.
                    .when(*tag, |el| el.key_context("TwoFields").on_action(cx.listener(|this, _: &NextList, window, cx| this.other_field(window, cx))).child(self.message.clone()))
                    .when(!tag, |el| el.child(div().child(choice(0, "Create and check it out", true, cx)).child(choice(1, "Only create it", false, cx))));
                (if *tag { "New tag" } else { "New branch" }, "Create", body, problem.is_none())
            }
            Open::Ask { op, text } => {
                let hard = matches!(op, CommitOp::Reset(ResetMode::Hard));
                let body = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(text.clone())
                    .when(hard, |el| el.child(div().text_color(color(theme.palette.modified)).child("Uncommitted changes cannot be recovered.")));
                (title(op), if matches!(op, CommitOp::Reset(_)) { "Reset" } else { "Check out" }, body, true)
            }
            Open::Menu { .. } => ("", "", div(), false),
        };
        let ready = ready && self.is_free(target, cx);
        parts::dialog_panel(title, theme).child(body).child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(parts::button("cancel", "Cancel", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))))
                .child(parts::button("confirm", yes, ready, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.confirm(window, cx)))),
        )
    }
}

/// The name of a command: the title of its question, and of its error.
fn title(op: &CommitOp) -> &'static str {
    match op {
        CommitOp::Checkout => "Check out",
        CommitOp::NewBranch { .. } => "New branch",
        CommitOp::NewTag { .. } => "New tag",
        CommitOp::CherryPick => "Cherry-pick",
        CommitOp::Revert => "Revert",
        CommitOp::Merge => "Merge",
        CommitOp::Rebase => "Rebase",
        CommitOp::Undo => "Undo commit",
        CommitOp::Reset(ResetMode::Soft) => "Reset (soft)",
        CommitOp::Reset(ResetMode::Mixed) => "Reset (mixed)",
        CommitOp::Reset(ResetMode::Hard) => "Reset (hard)",
        CommitOp::Bisect(_) => "Bisect",
        CommitOp::BisectStop => "End the bisect",
    }
}

/// The next place in the menu up or down that can be picked, or `at`.
fn step_menu(at: usize, by: isize, now: Now) -> usize {
    let mut next = at;
    while let Some(to) = next.checked_add_signed(by.signum()).filter(|&to| by != 0 && to < Act::MENU.len()) {
        if Act::MENU[to].is_some_and(|act| act.can(now)) {
            return to;
        }
        next = to;
    }
    at
}

impl Render for CommitMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((target, open)) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let panel = match open {
            Open::Menu { at, undoable, .. } => self.menu(*at, self.now(target, *undoable, cx), theme, cx),
            _ => self.dialog(target, open, theme, cx),
        };
        let panel = panel
            .key_context("Dialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close(cx));
        match open {
            Open::Menu { position, .. } => parts::menu_over_window(panel, *position, outside, window).into_any_element(),
            _ => parts::over_window(panel, outside, window).into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl CommitMenu {
        /// What is open: the choice of the menu the arrow keys are on, or a dialog's title.
        pub fn shown(&self) -> Option<&'static str> {
            Some(match &self.open.as_ref()?.1 {
                Open::Menu { at, .. } => Act::MENU[*at]?.label(),
                Open::Name { tag: true, .. } => "New tag",
                Open::Name { tag: false, .. } => "New branch",
                Open::Ask { op, .. } => title(op),
            })
        }
    }

    #[test]
    fn steps_over_lines_and_what_cannot_be_done() {
        let down = |now: Now| {
            let mut at = 0;
            let mut seen = vec![Act::MENU[0].unwrap()];
            loop {
                let next = step_menu(at, 1, now);
                if next == at {
                    // And all the way back up.
                    for _ in 0..seen.len() {
                        at = step_menu(at, -1, now);
                    }
                    assert_eq!(at, 0);
                    return seen;
                }
                seen.push(Act::MENU[next].unwrap());
                at = next;
            }
        };
        assert_eq!(down(Now { free: true, chosen: true, ..Now::default() }).len(), 22);
        let bisect = [Act::Bisect(Mark::Bad), Act::Bisect(Mark::Good), Act::Bisect(Mark::Skip)];
        let head = [Act::CopyHash, Act::CopyMessage, Act::CopyPatch, Act::Choose, Act::SavePatch, Act::NewBranch, Act::NewTag, Act::Revert];
        let at_head = Now { is_head: true, free: true, ..Now::default() };
        assert_eq!(down(at_head), [&head[..], &bisect[..]].concat());
        assert_eq!(down(Now { undoable: true, ..at_head }), [&head[..], &[Act::Undo], &bisect[..]].concat());
        assert_eq!(down(Now::default()), [Act::CopyHash, Act::CopyMessage, Act::CopyPatch, Act::CompareHead, Act::Choose]);
    }
}
