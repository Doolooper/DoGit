//! The Remotes window: the repository's remotes and their URLs, to add one,
//! change its URL, rename or remove it. What it does is in `remotes.rs`.

use std::path::PathBuf;

use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, MouseDownEvent, SharedString, Task, Window, actions, div, prelude::*,
};

use crate::field::{Changed, Field};
use crate::keys::{Cancel, Confirm, Down, Up, bind};
use crate::look::{self, pt};
use crate::parts;
use crate::remotes::{self, Remote};
use crate::theme::{Theme, color};

actions!(remotes, [AddRemote, EditUrl, RenameRemote, RemoveRemote, NextField]);

/// Keys of the list; the fields have their own, and Tab moves between them.
pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    vec![
        bind("a", AddRemote, "RemoteList", cx),
        bind("e", EditUrl, "RemoteList", cx),
        bind("r", RenameRemote, "RemoteList", cx),
        bind("delete", RemoveRemote, "RemoteList", cx),
        bind("tab", NextField, "RemoteForm", cx),
    ]
}

pub enum RemotesEvent {
    /// Closed; the keyboard is free.
    Closed,
    /// A remote was added: fetch it.
    Added,
    /// Remotes were renamed or removed, or a URL changed.
    Changed,
}

/// What is being asked, over the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Over {
    /// A name and a URL in the fields.
    Add,
    /// The selected remote's new URL in the URL field.
    Url,
    /// Its new name in the name field.
    Rename,
    Remove(String),
}

struct Opened {
    repo: PathBuf,
    remotes: Option<Result<Vec<Remote>, String>>,
    selected: usize,
    over: Option<Over>,
    running: bool,
    error: Option<String>,
    /// Something changed since it opened.
    changed: bool,
    /// The list takes the keyboard back at the next drawing, which has the window.
    refocus: bool,
}

impl Opened {
    fn list(&self) -> &[Remote] {
        match &self.remotes {
            Some(Ok(remotes)) => remotes,
            _ => &[],
        }
    }

    fn remote(&self) -> Option<&Remote> {
        self.list().get(self.selected)
    }
}

pub struct RemotesView {
    focus: FocusHandle,
    name: Entity<Field>,
    url: Entity<Field>,
    open: Option<Opened>,
    job: Task<()>,
}

impl EventEmitter<RemotesEvent> for RemotesView {}

impl RemotesView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| Field::new("Name, as origin or upstream", false, cx));
        let url = cx.new(|cx| Field::new("URL or path of the repository", false, cx));
        // What is wrong with them is said as they are typed.
        for field in [&name, &url] {
            cx.subscribe(field, |_, _, _: &Changed, cx| cx.notify()).detach();
        }
        Self { focus: cx.focus_handle(), name, url, open: None, job: Task::ready(()) }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Open it for the repository at `repo`, reading its remotes.
    pub fn open(&mut self, repo: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open = Some(Opened { repo, remotes: None, selected: 0, over: None, running: false, error: None, changed: false, refocus: false });
        self.focus.focus(window, cx);
        self.read(None, cx);
        cx.notify();
    }

    /// Read the remotes in the background, then select `select` if it is there.
    fn read(&mut self, select: Option<String>, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let repo = open.repo.clone();
        let job = cx.background_spawn(async move {
            let handle = gix::open(&repo).map_err(|error| format!("{error:#}"))?;
            remotes::list(&handle).map_err(|error| format!("{error:#}"))
        });
        self.job = cx.spawn(async move |this, cx| {
            let remotes = job.await;
            this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                if let (Some(name), Ok(list)) = (&select, &remotes) {
                    open.selected = list.iter().position(|remote| &remote.name == name).unwrap_or(0);
                }
                open.selected = open.selected.min(remotes.as_ref().map_or(0, |list| list.len().saturating_sub(1)));
                open.remotes = Some(remotes);
                cx.notify();
            })
            .ok();
        });
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|open| !open.running)
            && let Some(open) = self.open.take()
        {
            self.job = Task::ready(());
            cx.emit(RemotesEvent::Closed);
            if open.changed {
                cx.emit(RemotesEvent::Changed);
            }
            cx.notify();
        }
    }

    /// The window, when nothing is asked or running.
    fn idle(&mut self) -> Option<&mut Opened> {
        self.open.as_mut().filter(|open| open.over.is_none() && !open.running)
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(open) = self.idle() else { return };
        let last = open.list().len().saturating_sub(1);
        open.selected = open.selected.saturating_add_signed(by).min(last);
        cx.notify();
    }

    fn select(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.idle() else { return };
        open.selected = i;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn ask(&mut self, over: Over, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.idle() else { return };
        let remote = open.remote().cloned();
        if over != Over::Add && remote.is_none() {
            return;
        }
        let (name, url) = match &over {
            Over::Add => (String::new(), String::new()),
            Over::Url => (String::new(), remote.as_ref().and_then(|r| r.url.clone()).unwrap_or_default()),
            Over::Rename => (remote.as_ref().map(|r| r.name.clone()).unwrap_or_default(), String::new()),
            Over::Remove(_) => (String::new(), String::new()),
        };
        let focus = match over {
            Over::Add | Over::Rename => Some(self.name.clone()),
            Over::Url => Some(self.url.clone()),
            Over::Remove(_) => None,
        };
        let Some(open) = self.idle() else { return };
        (open.over, open.error) = (Some(over), None);
        self.name.update(cx, |field, cx| field.set_text(&name, cx));
        self.url.update(cx, |field, cx| field.set_text(&url, cx));
        if let Some(field) = focus {
            field.update(cx, |field, cx| field.take_focus(window, cx));
        }
        cx.notify();
    }

    fn ask_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = self.idle().and_then(|open| open.remote()).map(remotes::remove_question) else { return };
        self.ask(Over::Remove(question), window, cx);
    }

    /// Tab: from the name to the URL when adding, and back.
    fn next_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_ref().and_then(|open| open.over.as_ref()) != Some(&Over::Add) {
            return;
        }
        let to = if self.name.focus_handle(cx).is_focused(window) { &self.url } else { &self.name };
        to.update(cx, |field, cx| field.take_focus(window, cx));
    }

    /// What is wrong with what is typed, or `None` when it can be done.
    fn problem(&self, cx: &App) -> Option<&'static str> {
        let open = self.open.as_ref()?;
        let (name, url) = (self.name.read(cx).text().trim(), self.url.read(cx).text().trim());
        let others: Vec<Remote> = match open.over {
            Some(Over::Rename) => open.list().iter().filter(|r| Some(&r.name) != open.remote().map(|r| &r.name)).cloned().collect(),
            _ => open.list().to_vec(),
        };
        match &open.over {
            Some(Over::Add) => remotes::name_problem(name, &others).or_else(|| remotes::url_problem(url)),
            Some(Over::Url) => remotes::url_problem(url),
            Some(Over::Rename) if open.remote().is_some_and(|r| r.name == name) => Some("Enter another name"),
            Some(Over::Rename) => remotes::name_problem(name, &others),
            _ => None,
        }
    }

    /// Enter: do what is asked.
    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref().filter(|open| !open.running) else { return };
        let Some(over) = open.over.clone() else { return };
        if self.problem(cx).is_some() {
            return;
        }
        let (name, url) = (self.name.read(cx).text().trim().to_string(), self.url.read(cx).text().trim().to_string());
        let current = open.remote().map(|r| r.name.clone()).unwrap_or_default();
        let repo = open.repo.clone();
        let select = match &over {
            Over::Add | Over::Rename => Some(name.clone()),
            Over::Url => Some(current.clone()),
            Over::Remove(_) => None,
        };
        let added = over == Over::Add;
        let job = cx.background_spawn(async move {
            match over {
                Over::Add => remotes::add(&repo, &name, &url),
                Over::Url => remotes::set_url(&repo, &current, &url),
                Over::Rename => remotes::rename(&repo, &current, &name),
                Over::Remove(_) => remotes::remove(&repo, &current),
            }
        });
        if let Some(open) = &mut self.open {
            (open.running, open.error) = (true, None);
        }
        self.job = cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                open.running = false;
                match result {
                    Ok(()) => {
                        (open.over, open.changed, open.refocus) = (None, true, true);
                        if added {
                            cx.emit(RemotesEvent::Added);
                        }
                        this.read(select, cx);
                    }
                    Err(error) => open.error = Some(parts::git_said(&format!("{error:#}"))),
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Esc: back from a question, or close.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.open {
            Some(open) if open.over.is_some() && !open.running => {
                (open.over, open.error) = (None, None);
                self.focus.focus(window, cx);
                cx.notify();
            }
            _ => self.close(cx),
        }
    }

    fn rows(&self, open: &Opened, theme: &'static Theme, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let code = look::code_font(cx);
        let weak = color(theme.weak);
        open.list()
            .iter()
            .enumerate()
            .map(|(i, remote)| {
                let hover = color(theme.hover);
                let url = remote.url.clone().unwrap_or_else(|| "(no URL)".into());
                div()
                    .id(("remote-row", i))
                    .debug_selector(move || format!("remote-{i}"))
                    .flex()
                    .flex_col()
                    .px_2()
                    .py(pt(4.0))
                    .rounded(pt(4.0))
                    .map(|el| if i == open.selected { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(remote.name.clone()))
                    .child(parts::cut(("remote-url", i), SharedString::from(url)).font(code.clone()).text_size(pt(12.0)).text_color(weak))
                    .when_some(remote.push_url.clone(), |el, push| {
                        el.child(parts::cut(("remote-push", i), SharedString::from(format!("push: {push}"))).font(code.clone()).text_size(pt(12.0)).text_color(weak))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.select(i, window, cx)))
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
impl RemotesView {
    /// The remotes as listed, name and URL; the selected one in brackets.
    pub fn shown(&self) -> Vec<String> {
        let Some(open) = &self.open else { return Vec::new() };
        let row = |(i, r): (usize, &Remote)| {
            let text = format!("{} {}", r.name, r.url.as_deref().unwrap_or("-"));
            if i == open.selected { format!("[{text}]") } else { text }
        };
        open.list().iter().enumerate().map(row).collect()
    }
}

impl Render for RemotesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(open) = self.open.as_mut().filter(|open| open.refocus) {
            open.refocus = false;
            self.focus.focus(window, cx);
        }
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let weak = color(theme.weak);
        let (running, has_one) = (open.running, open.remote().is_some());
        let mut panel = parts::dialog_panel("Remotes", theme).w(pt(620.0)).debug_selector(|| "remotes-window".into()).key_context("Dialog");
        let list = match &open.remotes {
            None => div().text_color(weak).child("Reading the remotes…").into_any_element(),
            Some(Err(error)) => div().text_color(color(theme.palette.deleted)).child(error.clone()).into_any_element(),
            Some(Ok(list)) if list.is_empty() => div().text_color(weak).child("This repository has no remotes. Add one to fetch from it and push to it.").into_any_element(),
            Some(Ok(_)) => div().id("remote-list").max_h(pt(300.0)).overflow_y_scroll().children(self.rows(open, theme, cx)).into_any_element(),
        };
        panel = panel.child(
            div()
                .key_context("RemoteList")
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
                .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
                .on_action(cx.listener(|this, _: &AddRemote, window, cx| this.ask(Over::Add, window, cx)))
                .on_action(cx.listener(|this, _: &EditUrl, window, cx| this.ask(Over::Url, window, cx)))
                .on_action(cx.listener(|this, _: &RenameRemote, window, cx| this.ask(Over::Rename, window, cx)))
                .on_action(cx.listener(|this, _: &RemoveRemote, window, cx| this.ask_remove(window, cx)))
                .child(list),
        );
        let problem = self.problem(cx);
        let typed = !self.name.read(cx).text().trim().is_empty() || !self.url.read(cx).text().trim().is_empty();
        let label = |text: &'static str| div().text_size(pt(12.0)).text_color(weak).child(text);
        let field = |id: &'static str, field: &Entity<Field>| {
            div().debug_selector(move || id.into()).px_1().border_1().rounded(pt(4.0)).border_color(color(theme.line)).child(field.clone())
        };
        let form = match &open.over {
            Some(Over::Add) => Some(div().flex().flex_col().gap_1().child(label("Name")).child(field("remote-name", &self.name)).child(label("URL")).child(field("remote-url", &self.url))),
            Some(Over::Url) => Some(div().flex().flex_col().gap_1().child(label("New URL")).child(field("remote-url", &self.url))),
            Some(Over::Rename) => Some(div().flex().flex_col().gap_1().child(label("New name")).child(field("remote-name", &self.name))),
            _ => None,
        };
        if let Some(form) = form {
            panel = panel.child(form.key_context("RemoteForm").on_action(cx.listener(|this, _: &NextField, window, cx| this.next_field(window, cx))));
        }
        let status = match (&open.over, &open.error, running) {
            (_, _, true) => Some(("Running git remote…".to_string(), theme.weak)),
            (_, Some(error), _) => Some((error.clone(), theme.palette.deleted)),
            (Some(Over::Remove(question)), ..) => Some((question.clone(), theme.text)),
            (Some(_), ..) => problem.filter(|_| typed).map(|problem| (problem.to_string(), theme.palette.modified)),
            _ => None,
        };
        if let Some((text, hue)) = status {
            panel = panel.child(div().text_size(pt(12.0)).text_color(color(hue)).debug_selector(|| "remotes-status".into()).child(text));
        }
        let buttons = match &open.over {
            None => div()
                .flex()
                .gap_2()
                .child(parts::button("remote-add", "Add… (A)", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask(Over::Add, window, cx))))
                .child(parts::button("remote-edit", "Edit URL… (E)", has_one && !running, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask(Over::Url, window, cx))))
                .child(parts::button("remote-rename", "Rename… (R)", has_one && !running, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask(Over::Rename, window, cx))))
                .child(parts::button("remote-remove", "Remove…", has_one && !running, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_remove(window, cx))))
                .child(div().flex_1())
                .child(parts::button("remotes-close", "Close", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))),
            Some(over) => {
                let yes = match over {
                    Over::Add => "Add",
                    Over::Url => "Change URL",
                    Over::Rename => "Rename",
                    Over::Remove(_) => "Remove",
                };
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("remotes-back", "Back", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.cancel(window, cx))))
                    .child(parts::button("remotes-yes", yes, !running && problem.is_none(), theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx))))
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
