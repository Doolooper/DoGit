//! Fetch, pull and push in the toolbar: the buttons with the commits behind
//! and ahead, or git's progress and Cancel while one runs, and how it ended.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use gpui::{ClickEvent, Context, Entity, EventEmitter, SharedString, Stateful, Task, Window, div, prelude::*, px, relative};

use crate::changes::Changes;
use crate::parts;
use crate::remote::{self, RemoteOp};
use crate::theme::{Theme, color};

/// Git is done; branches and the working copy may have changed, also when it failed.
pub struct Synced;

/// How often git's progress is read, and the window drawn with it.
const PROGRESS: Duration = Duration::from_millis(100);

struct Running {
    op: RemoteOp,
    progress: Receiver<String>,
    cancel: Arc<AtomicBool>,
    /// What git said last.
    line: String,
    percent: Option<f32>,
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
}

impl EventEmitter<Synced> for Remote {}

/// Whether staging, commits and checkouts wait for `op`: a pull changes the
/// files, and publishing sets the upstream of the branch that is checked out
/// when it ends. A fetch or a push can take long and leaves both alone.
fn holds(op: &RemoteOp) -> bool {
    matches!(op, RemoteOp::Pull | RemoteOp::Publish)
}

fn commits(n: u32, how: &str) -> String {
    if n == 0 { String::new() } else { format!(", {n} commit{} {how}", if n == 1 { "" } else { "s" }) }
}

/// `text` with its shortcut: `key` with Shift and Cmd or Ctrl.
fn with_key(text: &str, key: char) -> String {
    if cfg!(target_os = "macos") { format!("{text} (⇧⌘{key})") } else { format!("{text} (Ctrl+Shift+{key})") }
}

/// What git said, without our "git push failed: " before it: the bar has a title.
fn reason(error: &str) -> String {
    let said = error.strip_prefix("git ").and_then(|rest| rest.split_once(" failed: ")).map(|(_, said)| said);
    said.filter(|said| !said.trim().is_empty()).unwrap_or(error).to_string()
}

impl Remote {
    pub fn new(path: PathBuf, changes: Entity<Changes>, cx: &mut Context<Self>) -> Self {
        // The counts and the upstream are in the status.
        cx.observe(&changes, |_, _, cx| cx.notify()).detach();
        Self { path, changes, running: None, last: None, watching: Task::ready(()) }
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
        self.last = None;
        cx.notify();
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
        self.start(RemoteOp::Fetch, cx);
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
        self.last = None;
        self.running = Some(Running { op, progress, cancel, line: String::new(), percent: None });
        self.watching = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS).await;
                if this.update(cx, |this, cx| this.read_progress(cx)).is_err() {
                    break;
                }
            }
        });
        let changes = self.changes.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            changes.update(cx, |changes, cx| if holds { changes.release(cx) } else { changes.refresh(cx) });
            this.update(cx, |this, cx| {
                this.watching = Task::ready(());
                let cancelled = this.running.take().is_some_and(|running| running.cancel.load(Ordering::Relaxed));
                let ended = match result {
                    Ok(summary) => Ended::Done(summary),
                    Err(_) if cancelled => Ended::Cancelled,
                    Err(error) => Ended::Failed(reason(&format!("{error:#}"))),
                };
                this.last = Some((name, ended));
                cx.emit(Synced);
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
                    .w(px(320.0))
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .overflow_hidden()
                    .bg(color(theme.hover))
                    .child(div().absolute().top_0().left_0().h_full().w(relative(running.percent.unwrap_or(0.0))).bg(color(theme.selection)))
                    .child(div().relative().truncate().child(text)),
            )
            .child(cancel.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))).debug_selector(|| "cancel-remote".into()))
    }

    fn buttons(&self, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let ops = self.ops(cx);
        let changes = self.changes.read(cx);
        let status = changes.status();
        let (branch, upstream) = (status.and_then(|s| s.branch.as_ref()), status.and_then(|s| s.upstream.as_ref()));
        let (ahead, behind) = status.map_or((0, 0), |s| (s.ahead, s.behind));
        let count = |name: &str, arrow: char, n: u32| SharedString::from(if n > 0 { format!("{name} {arrow}{n}") } else { name.into() });

        let waits = |op: Option<&RemoteOp>| op.is_none() && changes.is_busy();
        let pull_tip = match (branch, upstream) {
            (Some(_), Some(_)) if waits(ops.pull.as_ref()) => "Pull: another git command is running".into(),
            (Some(_), Some(upstream)) => with_key(&format!("git pull from {upstream}{}", commits(behind, "behind")), 'L'),
            _ => "The current branch has no upstream to pull from".into(),
        };
        let (push_label, push_tip) = match (branch, upstream) {
            (None, _) => ("Push".into(), "Check out a branch to push".into()),
            (_, Some(upstream)) => (count("Push", '↑', ahead), with_key(&format!("git push to {upstream}{}", commits(ahead, "ahead")), 'P')),
            (Some(_), None) if waits(ops.push.as_ref()) => ("Publish".into(), "Publish: another git command is running".into()),
            (Some(branch), None) => ("Publish".into(), with_key(&format!("Push {branch} for the first time and track it"), 'P')),
        };
        let button = |id: &'static str, label: SharedString, enabled: bool, tip: String, act: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>| -> Stateful<gpui::Div> {
            parts::button(id, label, enabled, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| act(this, cx)))
                .tooltip(parts::tip(tip))
                .debug_selector(|| id.into())
        };
        let fetch_tip = with_key("git fetch from every remote, and forget branches deleted there", 'F');
        div()
            .child(button("fetch", "Fetch".into(), true, fetch_tip, Self::fetch, cx))
            .child(button("pull", count("Pull", '↓', behind), ops.pull.is_some(), pull_tip, Self::pull, cx))
            .child(button("push", push_label, ops.push.is_some(), push_tip, Self::push, cx))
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
}

impl Render for Remote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window, cx);
        let controls = match &self.running {
            Some(running) => self.progress(running, theme, cx).flex_shrink(1.0).min_w_0(),
            None => self.buttons(theme, cx).flex_shrink_0(),
        };
        controls.flex().items_center().gap_2()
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

        /// Show a running fetch that said `line`, to look at.
        pub fn pretend(&mut self, line: Option<&str>, cx: &mut Context<Self>) {
            self.last = None;
            self.running = line.map(|line| Running {
                op: RemoteOp::Fetch,
                progress: channel().1,
                cancel: Arc::new(AtomicBool::new(false)),
                line: line.into(),
                percent: remote::parse_percent(line),
            });
            cx.notify();
        }

        pub fn pretend_failed(&mut self, error: &str, cx: &mut Context<Self>) {
            self.last = Some(("Push", Ended::Failed(error.into())));
            cx.notify();
        }
    }

    #[test]
    fn keeps_what_git_said() {
        assert_eq!(reason("git push failed: To x\n ! [rejected] git failed: no"), "To x\n ! [rejected] git failed: no");
        assert_eq!(reason("git pull failed: "), "git pull failed: ");
        assert_eq!(reason("this repository has no remote to push to"), "this repository has no remote to push to");
    }

    #[test]
    fn counts_commits_in_words() {
        assert_eq!(commits(0, "behind"), "");
        assert_eq!(commits(1, "behind"), ", 1 commit behind");
        assert_eq!(commits(12, "ahead"), ", 12 commits ahead");
    }
}
