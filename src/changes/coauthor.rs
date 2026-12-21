//! The list under Co-author… in the commit box: the people who made the
//! repository's recent commits, searched by name or email; one picked is
//! named in the message with `Co-authored-by:`. Git work is in
//! `commit_help.rs`.

use gpui::{ClickEvent, Context, MouseDownEvent, MouseMoveEvent, Pixels, Point, Window, div, prelude::*};

use super::Changes;
use super::resolve::Popup;
use crate::commit_help::{self, Author};
use crate::look::pt;
use crate::parts;
use crate::theme::{Theme, color};

/// As many people are listed; the search finds the others.
const SHOWN: usize = 10;

impl Changes {
    /// Open the list at `position`, reading the people in the background.
    pub(super) fn ask_coauthor(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.popup = Some(Popup::CoAuthor { authors: None, at: 0, position });
        self.coauthor_search.update(cx, |search, cx| {
            search.clear(cx);
            search.take_focus(window, cx);
        });
        let repo = self.path.clone();
        let job = cx.background_spawn(async move { commit_help::authors(&repo) });
        self.reading_authors = cx.spawn(async move |this, cx| {
            let authors = job.await;
            this.update(cx, |this, cx| {
                if let Some(Popup::CoAuthor { authors: list, .. }) = &mut this.popup {
                    *list = Some(authors.unwrap_or_default());
                    cx.notify();
                }
            })
            .ok();
        });
        cx.notify();
    }

    /// The people the search finds, the most commits first.
    pub(super) fn found_authors(&self, cx: &gpui::App) -> Vec<Author> {
        let Some(Popup::CoAuthor { authors: Some(authors), .. }) = &self.popup else { return Vec::new() };
        let query = self.coauthor_search.read(cx).text().trim().to_lowercase();
        authors.iter().filter(|author| author.matches(&query)).take(SHOWN).cloned().collect()
    }

    /// Name the one the keys are on in the message.
    pub(super) fn add_coauthor(&mut self, author: Author, window: &mut Window, cx: &mut Context<Self>) {
        let text = commit_help::with_coauthor(self.message.read(cx).text(), &author);
        // Back to writing, at the end of the summary.
        let summary = text.find('\n').unwrap_or(text.len());
        self.message.update(cx, |message, cx| {
            message.set_text(&text, cx);
            message.take_focus(window, cx);
            message.put_cursor(summary, cx);
        });
        cx.notify();
    }

    pub(super) fn coauthor_panel(&self, panel: gpui::Div, at: usize, position: Point<Pixels>, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> gpui::Deferred {
        let reading = matches!(self.popup, Some(Popup::CoAuthor { authors: None, .. }));
        let found = self.found_authors(cx);
        let rows: Vec<_> = found
            .iter()
            .enumerate()
            .map(|(i, author)| {
                let commits = format!("{} <{}> · {} commit{}", author.name, author.email, author.commits, if author.commits == 1 { "" } else { "s" });
                parts::menu_row(i, &author.name, &commits, i == at, theme)
                    .debug_selector(move || format!("coauthor-{i}"))
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if let Some(Popup::CoAuthor { at, .. }) = &mut this.popup
                            && *at != i
                        {
                            *at = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if let Some(Popup::CoAuthor { at, .. }) = &mut this.popup {
                            *at = i;
                        }
                        this.confirm_popup(window, cx);
                    }))
            })
            .collect();
        let empty = match (reading, found.is_empty()) {
            (true, _) => Some("Reading who made the recent commits…"),
            (false, true) if self.coauthor_search.read(cx).text().trim().is_empty() => Some("Nobody else made the recent commits."),
            (false, true) => Some("Nobody of the recent commits matches."),
            _ => None,
        };
        let panel = panel
            .w(pt(380.0))
            .debug_selector(|| "coauthor-menu".into())
            .child(div().p_1().child(self.coauthor_search.clone()))
            .children(rows)
            .children(empty.map(|text| div().px_2().py_1().text_size(pt(12.0)).text_color(color(theme.weak)).child(text)));
        let outside = cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_popup(window, cx));
        parts::menu_over_window(panel, position, outside, window)
    }
}
