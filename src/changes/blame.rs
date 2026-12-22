//! The blame of the shown file as it is in the working copy, in place of
//! its diff in the Changes mode: the lines not committed yet, and who last
//! changed the others. Read by `file_history::blame`, drawn by `blame_view.rs`.

use std::rc::Rc;
use std::sync::Arc;

use gix::ObjectId;
use gpui::{AnyElement, App, ClickEvent, Context, ScrollStrategy, Task, Window, div, prelude::*};

use super::{Changes, ShowCommit};
use crate::code_select::Selecting;
use crate::diff::ChangeKind;
use crate::find::Text;
use crate::find_bar::Marks;
use crate::look::pt;
use crate::theme::{Theme, color};
use crate::worktree::StatusEntry;
use crate::shortcuts::Action;
use crate::{blame_view, diff_view, file_history, keys, parts};

/// Whether the file is there in the working copy to be blamed.
pub(super) fn can_blame(entry: &StatusEntry) -> bool {
    !entry.nested && entry.unstaged != Some(ChangeKind::Deleted) && entry.staged != Some(ChangeKind::Deleted)
}

impl Changes {
    /// Show the blame in place of the diff, or the diff again.
    pub fn show_blame(&mut self, on: bool, cx: &mut Context<Self>) {
        self.blame_on = on;
        self.read_blame(cx);
        cx.notify();
    }

    /// Read the shown file's blame, while the blame is shown: also again
    /// after the file changed.
    pub(super) fn read_blame(&mut self, cx: &mut Context<Self>) {
        let entry = self.shown_entry().filter(|_| self.blame_on).cloned();
        let path = entry.as_ref().map(|entry| entry.path.clone());
        if path != self.blame_of {
            self.blame = None;
            self.blame_of = path;
            self.blame_at = None;
            self.blame_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        let Some(entry) = entry.filter(can_blame) else {
            self.blaming = Task::ready(());
            return;
        };
        let repo = self.path.clone();
        let job = cx.background_spawn(async move {
            if entry.untracked { file_history::blame_untracked(&repo, &entry.path) } else { file_history::blame(&repo, None, &entry.path) }
        });
        self.blaming = cx.spawn(async move |this, cx| {
            let blame = job.await.map_err(|e| format!("{e:#}"));
            this.update(cx, |this, cx| {
                // Read again without a change: the same, so that what was found stays.
                if !matches!((&this.blame, &blame), (Some(Ok(old)), Ok(new)) if **old == *new) {
                    this.blame = Some(blame.map(Arc::new));
                    cx.notify();
                }
            })
            .ok();
        });
    }

    /// The blame, once read, while it is shown.
    pub(super) fn shown_blame(&self) -> Option<Arc<file_history::Blame>> {
        match &self.blame {
            Some(Ok(blame)) if self.blame_on => Some(Arc::clone(blame)),
            _ => None,
        }
    }

    /// Move the blame's line `by` lines.
    pub(super) fn step_blame(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(blame) = self.shown_blame() {
            self.blame_at = blame_view::step(&blame, self.blame_at, by, &self.blame_scroll);
            cx.notify();
        }
    }

    /// Its name in the history: before a rename that is staged.
    fn history_path(entry: &StatusEntry) -> String {
        entry.orig_path.clone().unwrap_or_else(|| entry.path.clone())
    }

    /// Enter in the blame: the commit that last changed the line, in the history.
    pub(super) fn open_blame_line(&mut self, cx: &mut Context<Self>) {
        let (Some(blame), Some(entry)) = (self.shown_blame(), self.shown_entry()) else { return };
        if let Some(id) = blame_view::commit_of(&blame, self.blame_at) {
            cx.emit(ShowCommit(id, Self::history_path(entry)));
        }
    }

    /// What the find bar looks in while the blame is shown.
    pub(super) fn blame_text(&self) -> Option<Text> {
        match &self.blame {
            Some(Ok(blame)) => Some(Text::Blame(Arc::clone(blame))),
            _ => None,
        }
    }

    /// Diff | Blame, for the line above them.
    pub(super) fn blame_switch(&self, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let side = |id: &'static str, label: &'static str, on: bool, tip: String, cx: &mut Context<Self>| {
            let hover = color(theme.hover);
            div()
                .id(id)
                .debug_selector(|| id.into())
                .px_2()
                .rounded(pt(4.0))
                .map(|el| if self.blame_on == on { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(label)
                .tooltip(parts::tip(tip))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.show_blame(on, cx)))
        };
        let blame_tip = keys::tip("Who last changed each line, and which are not committed yet", Action::Blame, cx);
        div()
            .flex()
            .flex_shrink_0()
            .gap_1()
            .child(side("changes-diff", "Diff", false, "What is changed".into(), cx))
            .child(side("changes-blame", "Blame", true, blame_tip, cx))
    }

    /// The lines of the blame; a click on a committed one shows its commit in the history.
    pub(super) fn blame_body(&self, marks: Option<Marks>, select: Selecting, theme: &'static Theme, cx: &mut Context<Self>) -> AnyElement {
        let weak = color(theme.weak);
        match (self.shown_entry(), &self.blame) {
            (None, _) => gpui::Empty.into_any_element(),
            (Some(entry), _) if entry.nested => diff_view::note("A repository of its own has no blame.", weak),
            (Some(entry), _) if !can_blame(entry) => diff_view::note("The file is not in the working copy.", weak),
            (_, None) => diff_view::note("Running git blame…", weak),
            (_, Some(Err(error))) => diff_view::note(error, color(theme.palette.deleted)),
            (Some(entry), Some(Ok(blame))) => {
                let (this, path) = (cx.weak_entity(), Self::history_path(entry));
                let pick = move |id: ObjectId, _: &mut Window, cx: &mut App| {
                    this.update(cx, |_, cx| cx.emit(ShowCommit(id, path.clone()))).ok();
                };
                let this = cx.weak_entity();
                let press = move |line: usize, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        this.lines_focus.focus(window, cx);
                        this.blame_at = Some(line);
                        cx.notify();
                    })
                    .ok();
                };
                let none = ObjectId::null(gix::hash::Kind::Sha1);
                blame_view::body(blame, none, &self.blame_scroll, marks, select, self.blame_at, theme, Rc::new(pick), Rc::new(press))
            }
        }
    }
}

#[cfg(test)]
impl Changes {
    pub fn blame_at(&self) -> Option<usize> {
        self.blame_at
    }

    /// Each line of the blame: the summary of its commit, or "-" when not committed, and its text.
    pub fn blamed(&self) -> Vec<(String, String)> {
        let Some(Ok(blame)) = &self.blame else { return Vec::new() };
        let by = |commit: &file_history::BlameCommit| if commit.id.is_null() { "-".to_string() } else { commit.summary.clone() };
        blame.lines.iter().map(|line| (by(&blame.commits[line.commit]), line.text.clone())).collect()
    }
}
