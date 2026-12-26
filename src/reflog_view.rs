//! The undo history window: where HEAD has been (its reflog), newest first,
//! to show one of those commits in the history, to go back to it, or to keep
//! it on a new branch. What it does is in `reflog.rs`.

use std::sync::Arc;

use gix::ObjectId;
use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, KeyBinding, MouseDownEvent, ScrollStrategy, SharedString, Task, UniformListScrollHandle,
    Window, actions, div, prelude::*, uniform_list,
};

use crate::changes::Changes;
use crate::commit_ops::check_name;
use crate::field::{Changed, Field};
use crate::git::{self, RepoData};
use crate::keys::{Cancel, Confirm, Down, First, Last, PageDown, PageUp, Up, bind};
use crate::look::{self, pt};
use crate::reflog::{self, Entry};
use crate::theme::{Theme, color};
use crate::parts::WithScrollbar;
use crate::{nav, parts};

actions!(reflog, [ResetHere, BranchHere]);

/// Keys of the list; a branch name being typed has its own.
pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    vec![bind("r", ResetHere, "ReflogList", cx), bind("b", BranchHere, "ReflogList", cx)]
}

pub enum ReflogEvent {
    /// Closed; the keyboard is free.
    Closed,
    /// Select this commit in the history.
    Show(ObjectId),
    /// HEAD went back to another commit.
    Moved,
    /// A branch was made.
    Branched,
}

/// A question over the list.
enum Over {
    Reset(String),
    /// The name is in `ReflogView::name`.
    Branch,
}

struct Opened {
    repo: Arc<RepoData>,
    changes: Option<Entity<Changes>>,
    entries: Option<Result<Vec<Entry>, String>>,
    selected: usize,
    over: Option<Over>,
    running: bool,
    error: Option<String>,
}

impl Opened {
    fn entry(&self) -> Option<&Entry> {
        self.entries.as_ref()?.as_ref().ok()?.get(self.selected)
    }

    /// The commit is in the history as it is loaded.
    fn is_shown(&self, id: ObjectId) -> bool {
        self.repo.index_of.contains_key(&id)
    }
}

pub struct ReflogView {
    focus: FocusHandle,
    name: Entity<Field>,
    open: Option<Opened>,
    scroll: UniformListScrollHandle,
    job: Task<()>,
}

const ROW: f32 = 26.0;

impl EventEmitter<ReflogEvent> for ReflogView {}

impl ReflogView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| Field::new("Name of the new branch", false, cx));
        // Whether the name will do is said as it is typed.
        cx.subscribe(&name, |_, _, _: &Changed, cx| cx.notify()).detach();
        Self { focus: cx.focus_handle(), name, open: None, scroll: UniformListScrollHandle::new(), job: Task::ready(()) }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Open it for `repo`, reading HEAD's reflog in the background.
    pub fn open(&mut self, repo: Arc<RepoData>, changes: Option<Entity<Changes>>, window: &mut Window, cx: &mut Context<Self>) {
        let handle = repo.handle.clone();
        self.open = Some(Opened { repo, changes, entries: None, selected: 0, over: None, running: false, error: None });
        self.focus.focus(window, cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        let job = cx.background_spawn(async move { reflog::read(&handle.to_thread_local()).map_err(|error| format!("{error:#}")) });
        self.job = cx.spawn(async move |this, cx| {
            let entries = job.await;
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.open {
                    open.entries = Some(entries);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|open| !open.running) && self.open.take().is_some() {
            self.job = Task::ready(());
            cx.emit(ReflogEvent::Closed);
            cx.notify();
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|open| open.over.is_none()) else { return };
        let count = open.entries.as_ref().and_then(|entries| entries.as_ref().ok()).map_or(0, Vec::len);
        if let Some(to) = nav::step(Some(open.selected), count, by) {
            open.selected = to;
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn select(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|open| open.over.is_none()) else { return };
        open.selected = i;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Show the selected commit in the history, when it is there.
    fn show(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(id) = open.entry().map(|entry| entry.id).filter(|&id| open.is_shown(id)) else { return };
        self.close(cx);
        cx.emit(ReflogEvent::Show(id));
    }

    fn ask_reset(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|open| !open.running) else { return };
        let Some(entry) = open.entry() else { return };
        if open.repo.head_id == Some(entry.id) {
            open.error = Some("HEAD is at this commit already.".into());
            return cx.notify();
        }
        open.over = Some(Over::Reset(reflog::reset_question(entry, open.repo.head_branch.as_deref())));
        open.error = None;
        cx.notify();
    }

    fn ask_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|open| !open.running && open.entry().is_some()) else { return };
        open.over = Some(Over::Branch);
        open.error = None;
        self.name.update(cx, |name, cx| {
            name.clear(cx);
            name.take_focus(window, cx);
        });
        cx.notify();
    }

    /// Enter: the question's yes, or show the commit.
    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        match &open.over {
            None => self.show(cx),
            Some(Over::Reset(_)) => self.run(None, cx),
            Some(Over::Branch) => {
                let name = self.name.read(cx).text().trim().to_string();
                if check_name(&name).is_ok() {
                    self.run(Some(name), cx);
                }
            }
        }
    }

    /// Esc: back from a question, or close.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.open {
            Some(open) if open.over.is_some() && !open.running => {
                open.over = None;
                self.focus.focus(window, cx);
                cx.notify();
            }
            _ => self.close(cx),
        }
    }

    /// Go back to the selected commit, or make the branch `name` there.
    fn run(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|open| !open.running) else { return };
        let Some(id) = open.entry().map(|entry| entry.id) else { return };
        let resets = branch.is_none();
        if resets && open.changes.as_ref().is_some_and(|changes| !changes.update(cx, |changes, cx| changes.hold(cx))) {
            open.error = Some("Another git command is running; try again when it is done.".into());
            return cx.notify();
        }
        let (path, changes) = (open.repo.path.clone(), open.changes.clone().filter(|_| resets));
        (open.running, open.error) = (true, None);
        let job = cx.background_spawn(async move {
            match &branch {
                Some(name) => reflog::branch_at(&path, name, id),
                None => reflog::reset_to(&path, id),
            }
        });
        self.job = cx.spawn(async move |this, cx| {
            let result = job.await;
            if let Some(changes) = changes {
                changes.update(cx, |changes, cx| changes.release(cx));
            }
            this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                open.running = false;
                match result {
                    Ok(()) => {
                        this.open = None;
                        cx.emit(ReflogEvent::Closed);
                        cx.emit(if resets { ReflogEvent::Moved } else { ReflogEvent::Branched });
                    }
                    Err(error) => {
                        open.over = None;
                        open.error = Some(parts::git_said(&format!("{error:#}")));
                    }
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn row(&self, open: &Opened, i: usize, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let entry = open.entries.as_ref()?.as_ref().ok()?.get(i)?;
        let code = look::code_font(cx);
        let weak = color(theme.weak);
        let hover = color(theme.hover);
        let what_hue = match entry.what.split([' ', '(']).next().unwrap_or("") {
            "reset" | "rebase" => theme.palette.modified,
            "checkout" => theme.palette.renamed,
            _ => theme.text,
        };
        let here = open.repo.head_id == Some(entry.id);
        let gone = !open.is_shown(entry.id);
        let summary = entry.summary.clone().unwrap_or_else(|| "(git has dropped this commit)".into());
        Some(
            div()
                .id(("reflog-row", i))
                .debug_selector(move || format!("reflog-{i}"))
                .flex()
                .items_center()
                .gap_3()
                .h(pt(ROW))
                .px_2()
                .rounded(pt(4.0))
                .map(|el| if i == open.selected { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(div().w(pt(110.0)).flex_shrink_0().overflow_hidden().whitespace_nowrap().text_color(color(what_hue)).child(entry.what.clone()))
                .child(div().flex_shrink_0().font(code).text_size(pt(12.0)).text_color(weak).child(entry.short()))
                .child(parts::cut(("reflog-summary", i), SharedString::from(summary)).flex_1())
                .when(here, |el| el.child(div().flex_shrink_0().text_size(pt(12.0)).text_color(color(theme.palette.badge_current)).child("HEAD is here")))
                .when(gone && !here, |el| el.child(div().flex_shrink_0().text_size(pt(12.0)).text_color(color(theme.palette.modified)).child("on no branch")))
                .child(div().flex_shrink_0().text_size(pt(12.0)).text_color(weak).child(git::format_time(entry.time_seconds, entry.time_offset)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.select(i, window, cx))),
        )
    }
}

#[cfg(test)]
impl ReflogView {
    /// The rows: what moved HEAD and the commit's summary; the selected one in brackets.
    pub fn shown(&self) -> Vec<String> {
        let Some(Opened { entries: Some(Ok(entries)), selected, .. }) = &self.open else { return Vec::new() };
        let row = |(i, entry): (usize, &Entry)| {
            let text = format!("{} {}", entry.what, entry.summary.as_deref().unwrap_or("?"));
            if i == *selected { format!("[{text}]") } else { text }
        };
        entries.iter().enumerate().map(row).collect()
    }
}

impl Render for ReflogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let weak = color(theme.weak);
        let running = open.running;
        let mut panel = parts::dialog_panel("Undo history", theme).w(pt(760.0)).debug_selector(|| "reflog-window".into()).key_context("Dialog");
        let entry = open.entry().cloned();
        let shown = entry.as_ref().is_some_and(|entry| open.is_shown(entry.id));
        match &open.entries {
            None => panel = panel.child(div().text_color(weak).child("Reading where HEAD has been…")),
            Some(Err(error)) => panel = panel.child(div().text_color(color(theme.palette.deleted)).child(error.clone())),
            Some(Ok(entries)) if entries.is_empty() => panel = panel.child(div().text_color(weak).child("HEAD has no reflog yet.")),
            Some(Ok(entries)) => {
                let intro = "Where HEAD has been, newest first (git reflog). Go back to before a reset, rebase, amend or checkout, or keep a commit that no branch has on a new branch.";
                let height = look::scaled(ROW * entries.len().min(14) as f32, cx);
                let list = uniform_list(
                    "reflog",
                    entries.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let Some(open) = &this.open else { return Vec::new() };
                        range.filter_map(|i| this.row(open, i, theme, cx)).collect::<Vec<_>>()
                    }),
                )
                .size_full()
                .track_scroll(&self.scroll);
                let handle = self.scroll.0.borrow().base_handle.clone();
                let page = parts::page(&self.scroll, ROW, cx);
                panel = panel.child(div().text_size(pt(12.0)).text_color(weak).child(intro)).child(
                    div()
                        .key_context("ReflogList")
                        .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
                        .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
                        .on_action(cx.listener(move |this, _: &PageUp, _, cx| this.step(-page, cx)))
                        .on_action(cx.listener(move |this, _: &PageDown, _, cx| this.step(page, cx)))
                        .on_action(cx.listener(|this, _: &First, _, cx| this.step(isize::MIN, cx)))
                        .on_action(cx.listener(|this, _: &Last, _, cx| this.step(isize::MAX, cx)))
                        .on_action(cx.listener(|this, _: &ResetHere, _, cx| this.ask_reset(cx)))
                        .on_action(cx.listener(|this, _: &BranchHere, window, cx| this.ask_branch(window, cx)))
                        .track_focus(&self.focus)
                        .relative()
                        .h(height)
                        .child(list)
                        .scrollbar("reflog-bar", &handle, theme),
                );
            }
        }
        if !matches!(&open.entries, Some(Ok(entries)) if !entries.is_empty()) {
            panel = panel.track_focus(&self.focus);
        }
        let status = match (&open.over, &open.error, running) {
            (_, _, true) => Some((match open.over {
                Some(Over::Branch) => "Making the branch…".to_string(),
                _ => "Going back…".to_string(),
            }, theme.weak)),
            (_, Some(error), _) => Some((error.clone(), theme.palette.deleted)),
            (Some(Over::Reset(question)), ..) => Some((question.clone(), theme.text)),
            _ => None,
        };
        if let Some((text, hue)) = status {
            panel = panel.child(div().text_size(pt(12.0)).text_color(color(hue)).debug_selector(|| "reflog-status".into()).child(text));
        }
        if let Some(Over::Branch) = &open.over {
            let name = self.name.read(cx).text().trim();
            let problem = check_name(name).err().filter(|_| !name.is_empty());
            panel = panel
                .child(div().debug_selector(|| "reflog-name".into()).child(self.name.clone()))
                .when_some(problem, |el, problem| el.child(div().text_size(pt(12.0)).text_color(color(theme.palette.modified)).child(problem)));
        }
        let buttons = match &open.over {
            None => div()
                .flex()
                .gap_2()
                .child(parts::button("reflog-show", "Show in history (Enter)", shown && !running, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.show(cx))))
                .child(div().flex_1())
                .child(parts::button("reflog-branch", "New branch here… (B)", entry.is_some() && !running, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_branch(window, cx))))
                .child(parts::button("reflog-reset", "Go back here… (R)", entry.is_some() && !running, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.ask_reset(cx))))
                .child(parts::button("reflog-close", "Close", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))),
            Some(over) => {
                let (yes, ready) = match over {
                    Over::Reset(_) => ("Go back", !running),
                    Over::Branch => ("Create", !running && check_name(self.name.read(cx).text().trim()).is_ok()),
                };
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("reflog-back", "Back", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.cancel(window, cx))))
                    .child(parts::button("reflog-yes", yes, ready, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx))))
            }
        };
        let panel = panel
            .child(buttons)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel(window, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close(cx));
        parts::over_window(panel, outside, window).into_any_element()
    }
}
