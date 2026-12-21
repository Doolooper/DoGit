//! Fetch, pull and push in the toolbar: the buttons with the commits behind
//! and ahead, or git's progress and Cancel while one runs, and how it ended.
//! Also the question before a force push; `choose.rs` asks where to push.

mod choose;
mod fetch_menu;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use gpui::{ClickEvent, Context, Entity, EventEmitter, FocusHandle, MouseDownEvent, Stateful, Task, Window, div, prelude::*, relative};

use crate::changes::Changes;
use crate::fetching::{self, AutoFetch, Fetch, FetchKind};
use crate::field::{Changed, Field};
use crate::icons::{self, Icon};
use crate::keys::{self, Cancel, Confirm};
use crate::look::{self, pt};
use crate::parts;
use crate::remote::{self, ForcePush, RemoteOp};
use crate::shortcuts::Action;
use crate::theme::{Theme, color};
use choose::Choosing;
use fetch_menu::FetchMenu;
pub use fetch_menu::bindings;

/// Git is done; branches and the working copy may have changed, also when it failed.
pub struct Synced;

pub enum FetchEvent {
    /// Make this the way Fetch fetches.
    Default(FetchKind),
    /// The menu closed; the keyboard is free.
    MenuClosed,
}

/// How often git's progress is read, and the window drawn with it.
const PROGRESS: Duration = Duration::from_millis(100);

/// How often auto-fetch looks whether it is due.
const AUTO_TICK: Duration = Duration::from_secs(30);

struct Running {
    op: RemoteOp,
    progress: Receiver<String>,
    cancel: Arc<AtomicBool>,
    /// What git said last.
    line: String,
    percent: Option<f32>,
    /// The branch that was checked out when it started.
    branch: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Ended {
    /// With git's closing messages.
    Done(String),
    Cancelled,
    Failed(String),
}

/// What the Pull and Push buttons would do now; `None` when they can't.
#[derive(Debug, Default, PartialEq)]
struct Ops {
    pull: Option<RemoteOp>,
    push: Option<RemoteOp>,
}

pub struct Remote {
    path: PathBuf,
    changes: Entity<Changes>,
    running: Option<Running>,
    last: Option<(&'static str, Ended)>,
    watching: Task<()>,
    /// The branch whose push was refused as only force would do, while that is shown.
    refused: Option<String>,
    /// What a force push would do is being read, to be asked about.
    reading: Task<()>,
    asking: Option<ForcePush>,
    /// Where to push is being chosen.
    choosing: Option<Choosing>,
    /// The name of the branch there, while `choosing`.
    there: Entity<Field>,
    /// The ways to fetch, under the arrow beside Fetch.
    fetch_menu: Option<FetchMenu>,
    focus: FocusHandle,
    /// Since the last fetch or pull ended, or the repository was opened:
    /// auto-fetch runs when it reaches `auto_fetch_minutes`.
    waited: Duration,
    /// Looks every `AUTO_TICK` whether an auto-fetch is due.
    _ticking: Task<()>,
    /// Why the last auto-fetch failed: the same again is not shown again.
    auto_failed: Option<String>,
}

impl EventEmitter<Synced> for Remote {}
impl EventEmitter<FetchEvent> for Remote {}

/// Whether staging, commits and checkouts wait for `op`: a pull changes the
/// files, and publishing sets the upstream of the branch that is checked out
/// when it ends, or of the one that is pushed, which must not be renamed before. A fetch or a push can take long and leaves both alone.
fn holds(op: &RemoteOp) -> bool {
    matches!(op, RemoteOp::Pull | RemoteOp::Publish) || matches!(op, RemoteOp::PushTo(push) if push.follow)
}

fn commits(n: u32, how: &str) -> String {
    if n == 0 { String::new() } else { format!(", {n} commit{} {how}", if n == 1 { "" } else { "s" }) }
}

impl Remote {
    pub fn new(path: PathBuf, changes: Entity<Changes>, cx: &mut Context<Self>) -> Self {
        // The counts and the upstream are in the status.
        cx.observe(&changes, |_, _, cx| cx.notify()).detach();
        let there = cx.new(|cx| Field::new("Branch on the remote", false, cx));
        // What a push there does is said as it is typed.
        cx.subscribe(&there, |_, _, _: &Changed, cx| cx.notify()).detach();
        Self {
            path,
            changes,
            running: None,
            last: None,
            watching: Task::ready(()),
            refused: None,
            reading: Task::ready(()),
            asking: None,
            choosing: None,
            there,
            fetch_menu: None,
            focus: cx.focus_handle(),
            waited: Duration::ZERO,
            _ticking: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(AUTO_TICK).await;
                    if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                        break;
                    }
                }
            }),
            auto_failed: None,
        }
    }

    /// Fetch by itself when that is on and due, unless git or a question is busy.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        self.waited += AUTO_TICK;
        let (auto, minutes) = look::auto_fetch(cx);
        let asking = self.asking.is_some() || self.choosing.is_some() || self.fetch_menu.is_some();
        if fetching::due(auto, self.waited, minutes) && !asking {
            self.start(RemoteOp::AutoFetch(auto), cx);
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Why the last one failed, until that is dismissed or another starts.
    pub fn error(&self) -> Option<(&'static str, &str)> {
        match &self.last {
            Some((name, Ended::Failed(error))) => Some((name, error)),
            _ => None,
        }
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        (self.last, self.refused) = (None, None);
        cx.notify();
    }

    /// The branch to offer a force push of: git refused to push it, and that is
    /// still so. Being apart from the upstream is not enough: most often a pull
    /// is what it needs.
    fn to_force(&self, cx: &Context<Self>) -> Option<String> {
        let status = self.changes.read(cx).status()?;
        let here = status.branch == self.refused && status.upstream.is_some() && status.behind > 0;
        self.refused.clone().filter(|_| here && self.running.is_none())
    }

    /// The button beside why a push was refused, when force would do it.
    pub fn force_button(&self, theme: &'static Theme, cx: &mut Context<Self>) -> Option<Stateful<gpui::Div>> {
        let branch = self.to_force(cx)?;
        Some(
            parts::button("force-push", "Force push…", true, theme)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_force(window, cx)))
                .tooltip(parts::tip(format!("Put {branch} in the place of its upstream, and drop the commits that only that has. It asks first.")))
                .debug_selector(|| "force-push".into()),
        )
    }

    /// Ask whether to push by force, with what that drops.
    fn ask_force(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.to_force(cx) else { return };
        let path = self.path.clone();
        let job = cx.background_spawn(async move { ForcePush::read(&path, &branch) });
        let focused = window.focused(cx);
        self.reading = cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            this.update_in(cx, |this, window, cx| {
                match read {
                    // Something else was opened meanwhile: leave the keyboard there.
                    Ok(_) if window.focused(cx) != focused => return,
                    Ok(push) => {
                        this.asking = Some(push);
                        this.focus.focus(window, cx);
                    }
                    Err(error) => {
                        this.refused = None;
                        this.last = Some(("Force push", Ended::Failed(parts::git_said(&format!("{error:#}")))));
                    }
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Close the question or the choice. The window gives the keyboard back to its mode.
    pub fn close_open(&mut self, cx: &mut Context<Self>) {
        self.reading = Task::ready(());
        if self.asking.take().is_some() | self.choosing.take().is_some() | self.fetch_menu.take().is_some() {
            cx.notify();
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(push) = self.asking.take() {
            self.start(RemoteOp::ForcePush(push), cx);
        }
    }

    fn ops(&self, cx: &Context<Self>) -> Ops {
        let changes = self.changes.read(cx);
        let Some(status) = changes.status().filter(|status| status.branch.is_some()) else { return Ops::default() };
        let ops = match &status.upstream {
            Some(_) => Ops { pull: Some(RemoteOp::Pull), push: Some(RemoteOp::Push) },
            None => Ops { pull: None, push: Some(RemoteOp::Publish) },
        };
        let free = |op: &RemoteOp| !(holds(op) && changes.is_busy());
        Ops { pull: ops.pull.filter(free), push: ops.push.filter(free) }
    }

    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        self.start(RemoteOp::Fetch(Fetch::Kind(look::fetch(cx))), cx);
    }

    pub fn pull(&mut self, cx: &mut Context<Self>) {
        if let Some(op) = self.ops(cx).pull {
            self.start(op, cx);
        }
    }

    /// Push, or publish a branch that has no upstream.
    pub fn push(&mut self, cx: &mut Context<Self>) {
        if let Some(op) = self.ops(cx).push {
            self.start(op, cx);
        }
    }

    fn start(&mut self, op: RemoteOp, cx: &mut Context<Self>) {
        let holds = holds(&op);
        if self.running.is_some() || holds && !self.changes.update(cx, |changes, cx| changes.hold(cx)) {
            return;
        }
        let (sender, progress) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let name = op.name();
        let job = {
            let (path, op, cancel) = (self.path.clone(), op.clone(), Arc::clone(&cancel));
            cx.background_spawn(async move { remote::run(&path, &op, &sender, &cancel) })
        };
        let auto = matches!(op, RemoteOp::AutoFetch(_));
        // What was asked about may not be so after it. Nobody asked for an auto-fetch: it leaves all as it is.
        if !auto {
            self.close_open(cx);
            (self.last, self.refused) = (None, None);
        }
        let branch = self.changes.read(cx).status().and_then(|status| status.branch.clone());
        self.running = Some(Running { op, progress, cancel, line: String::new(), percent: None, branch });
        self.watching = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS).await;
                if this.update(cx, |this, cx| this.read_progress(cx)).is_err() {
                    break;
                }
            }
        });
        let changes = self.changes.clone();
        let op_kind = self.running.as_ref().map(|running| running.op.clone()).unwrap_or(RemoteOp::Pull);
        cx.spawn(async move |this, cx| {
            let result = job.await;
            // An auto-fetch that brought nothing changed nothing.
            let nothing = auto && result.as_ref().is_ok_and(String::is_empty);
            if !nothing {
                changes.update(cx, |changes, cx| if holds { changes.release(cx) } else { changes.refresh(cx) });
            }
            this.update(cx, |this, cx| {
                this.watching = Task::ready(());
                let running = this.running.take();
                let cancelled = running.as_ref().is_some_and(|running| running.cancel.load(Ordering::Relaxed));
                if let (Some(Running { op, branch, .. }), Err(error)) = (running, &result)
                    && (op == RemoteOp::Push || matches!(&op, RemoteOp::PushTo(push) if push.is_upstream))
                    && remote::needs_force(&error.to_string())
                {
                    this.refused = branch;
                }
                if matches!(op_kind, RemoteOp::Fetch(_) | RemoteOp::AutoFetch(_) | RemoteOp::Pull) {
                    this.waited = Duration::ZERO;
                }
                let ended = match result {
                    Ok(summary) => Ended::Done(summary),
                    Err(_) if cancelled => Ended::Cancelled,
                    Err(error) => Ended::Failed(parts::git_said(&format!("{error:#}"))),
                };
                match (auto, ended) {
                    // Quiet when it works; a failure once, until it works again or fails otherwise.
                    (true, Ended::Failed(error)) if this.auto_failed.as_ref() != Some(&error) => {
                        this.auto_failed = Some(error.clone());
                        this.last = Some((name, Ended::Failed(error)));
                    }
                    (true, Ended::Done(_)) => this.auto_failed = None,
                    (true, _) => {}
                    (false, ended) => this.last = Some((name, ended)),
                }
                if !nothing {
                    cx.emit(Synced);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn read_progress(&mut self, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else { return };
        if let Some(line) = running.progress.try_iter().last() {
            running.percent = remote::parse_percent(&line);
            running.line = line;
            cx.notify();
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = &self.running {
            running.cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    /// Git's progress and Cancel.
    fn progress(&self, running: &Running, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let text = if running.line.is_empty() { format!("{}…", running.op.name()) } else { running.line.clone() };
        let cancelling = running.cancel.load(Ordering::Relaxed);
        let cancel = parts::button("cancel-remote", if cancelling { "Cancelling…" } else { "Cancel" }, !cancelling, theme);
        div()
            .child(
                div()
                    .relative()
                    .flex_shrink(1.0)
                    .min_w_0()
                    .w(pt(320.0))
                    .px_2()
                    .py(pt(2.0))
                    .rounded(pt(4.0))
                    .overflow_hidden()
                    .bg(color(theme.hover))
                    .child(div().absolute().top_0().left_0().h_full().w(relative(running.percent.unwrap_or(0.0))).bg(color(theme.selection)))
                    .child(parts::cut("progress", text).relative()),
            )
            .child(cancel.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))).occlude().debug_selector(|| "cancel-remote".into()))
    }

    fn buttons(&self, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let ops = self.ops(cx);
        let changes = self.changes.read(cx);
        let status = changes.status();
        let (branch, upstream) = (status.and_then(|s| s.branch.as_ref()), status.and_then(|s| s.upstream.as_ref()));
        let (ahead, behind) = status.map_or((0, 0), |s| (s.ahead, s.behind));
        // Icons, with the counts beside them and the names in the tooltips.
        let count = |n: u32| if n > 0 { n.to_string() } else { String::new() };

        let waits = |op: Option<&RemoteOp>| op.is_none() && changes.is_busy();
        let pull_tip = match (branch, upstream) {
            (Some(_), Some(_)) if waits(ops.pull.as_ref()) => "Pull: another git command is running".into(),
            (Some(_), Some(upstream)) => keys::tip(&format!("Pull: git pull from {upstream}{}", commits(behind, "behind")), Action::Pull, cx),
            _ => "Pull: the current branch has no upstream to pull from".into(),
        };
        let (push_icon, push_count, push_tip) = match (branch, upstream) {
            (None, _) => (icons::PUSH, String::new(), "Push: check out a branch to push".into()),
            (_, Some(upstream)) => (icons::PUSH, count(ahead), keys::tip(&format!("Push: git push to {upstream}{}", commits(ahead, "ahead")), Action::Push, cx)),
            (Some(_), None) if waits(ops.push.as_ref()) => (icons::PUBLISH, String::new(), "Publish: another git command is running".into()),
            (Some(branch), None) => (icons::PUBLISH, String::new(), keys::tip(&format!("Publish: push {branch} for the first time and track it"), Action::Push, cx)),
        };
        let button = |id: &'static str, icon: Icon, label: String, enabled: bool, tip: String, act: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>| -> Stateful<gpui::Div> {
            parts::button(id, label, enabled, theme)
                .icon(icon)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| act(this, cx)))
                .occlude()
                .tooltip(parts::tip(tip))
                .debug_selector(|| id.into())
        };
        let choose_tip = if branch.is_some() { keys::tip("Push to: choose the remote and the branch there", Action::PushTo, cx) } else { "Push to: check out a branch to push".into() };
        let choose = parts::button("push-to", "▾", branch.is_some(), theme)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.choose(window, cx)))
            .occlude()
            .px_1()
            .ml(-pt(5.0))
            .tooltip(parts::tip(choose_tip))
            .debug_selector(|| "push-to".into());
        let kind = look::fetch(cx);
        let mut fetch_tip = keys::tip(&format!("Fetch: {} {}", Fetch::Kind(kind).command(), kind.about()), Action::Fetch, cx);
        if let (auto @ (AutoFetch::Current | AutoFetch::All), minutes) = look::auto_fetch(cx) {
            fetch_tip.push_str(&format!("\nAuto-fetch every {minutes} min, {}, never pruning", auto.label().to_lowercase()));
        }
        let ways = parts::button("fetch-ways", "▾", true, theme)
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.open_fetch_menu(event.position(), window, cx)))
            .occlude()
            .px_1()
            .ml(-pt(5.0))
            .tooltip(parts::tip("Other ways to fetch, and which one Fetch runs"))
            .debug_selector(|| "fetch-ways".into());
        div()
            .child(button("fetch", icons::FETCH, String::new(), true, fetch_tip, Self::fetch, cx))
            .child(ways)
            .child(button("pull", icons::PULL, count(behind), ops.pull.is_some(), pull_tip, Self::pull, cx))
            .child(button("push", push_icon, push_count, ops.push.is_some(), push_tip, Self::push, cx))
            .child(choose)
            .children(match &self.last {
                Some((name, Ended::Done(summary))) => Some((format!("✓ {name} done"), summary.clone())),
                Some((name, Ended::Cancelled)) => Some((format!("{name} cancelled"), String::new())),
                // That has a bar of its own.
                Some((_, Ended::Failed(_))) | None => None,
            }
            .map(|(text, summary)| {
                let text = div().id("synced").text_color(color(theme.weak)).child(text);
                if summary.is_empty() { text } else { text.tooltip(parts::tip(summary)) }
            }))
    }

    fn question(&self, push: &ForcePush, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> gpui::Deferred {
        let close = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_open(cx));
        let panel = parts::dialog_panel(push.title(), theme)
            .key_context("Dialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close_open(cx)))
            .child(push.question())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("cancel", "Cancel", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_open(cx))))
                    .child(
                        parts::button("confirm", "Force push", true, theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx)))
                            .debug_selector(|| "confirm-force".into()),
                    ),
            );
        parts::over_window(panel, close, window)
    }
}

impl Render for Remote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window, cx);
        let controls = match &self.running {
            Some(running) => self.progress(running, theme, cx).flex_shrink(1.0).min_w_0(),
            None => self.buttons(theme, cx).flex_shrink_0(),
        };
        let question = self.asking.as_ref().map(|push| self.question(push, theme, window, cx));
        let choice = self.choosing.as_ref().map(|choosing| self.choice(choosing, theme, window, cx));
        let ways = self.fetch_menu.as_ref().map(|menu| self.fetch_menu_panel(menu, theme, window, cx));
        controls.flex().items_center().gap_2().children(question).children(choice).children(ways)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Remote {
        pub fn last(&self) -> Option<(&'static str, &Ended)> {
            self.last.as_ref().map(|(name, ended)| (*name, ended))
        }

        /// The names of what Pull and Push would do.
        pub fn offered(&self, cx: &Context<Self>) -> [Option<&'static str>; 2] {
            let ops = self.ops(cx);
            [ops.pull, ops.push].map(|op| op.map(|op| op.name()))
        }

        /// What is asked before a force push.
        pub fn asks_to_force(&self) -> Option<String> {
            self.asking.as_ref().map(ForcePush::question)
        }

        /// The choice of where to push: the remote, the branch there, and whether to follow it.
        pub fn chosen(&self, cx: &Context<Self>) -> Option<(String, String, bool)> {
            let choosing = self.choosing.as_ref()?;
            Some((choosing.remote().into(), self.there.read(cx).text().into(), choosing.follow))
        }

        /// Show a running fetch that said `line`, to look at.
        pub fn pretend(&mut self, line: Option<&str>, cx: &mut Context<Self>) {
            self.last = None;
            self.running = line.map(|line| Running {
                op: RemoteOp::Fetch(Fetch::Kind(FetchKind::AllPrune)),
                progress: channel().1,
                cancel: Arc::new(AtomicBool::new(false)),
                line: line.into(),
                percent: remote::parse_percent(line),
                branch: None,
            });
            cx.notify();
        }

        /// As if a push had failed. Only for the pictures, which a Mac draws.
        #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
        pub fn pretend_failed(&mut self, error: &str, cx: &mut Context<Self>) {
            self.last = Some(("Push", Ended::Failed(error.into())));
            cx.notify();
        }
    }

    #[test]
    fn counts_commits_in_words() {
        assert_eq!(commits(0, "behind"), "");
        assert_eq!(commits(1, "behind"), ", 1 commit behind");
        assert_eq!(commits(12, "ahead"), ", 12 commits ahead");
    }
}
