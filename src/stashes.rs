//! The Stashes mode: the stash list, the selected stash's files and diff,
//! the right-click menu, and the dialogs to stash, to make a branch and to
//! drop. Git work is in `stash.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gix::ObjectId;
use gpui::{
    App, ClickEvent, ClipboardItem, Context, DragMoveEvent, Entity, FocusHandle, Focusable, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, ScrollStrategy, Task, UniformListScrollHandle, Window, div, prelude::*, relative, uniform_list,
};

use crate::changes::Changes;
use crate::commit_ops::check_name;
use crate::diff::{self, FileChange};
use crate::field::{Changed, Field};
use crate::files::{self, Files};
use crate::code_select::{self, CodeSelect};
use crate::find_bar::{self, FindBar};
use crate::keys::{Cancel, Collapse, Confirm, Down, DropStash, Expand, First, Last, PageDown, PageUp, Search, Up};
use crate::icons;
use crate::look::{self, pt};
use crate::nav::{self, TreeCursor};
use crate::parts::{self, EdgeAt};
use crate::stash::{self, Stash, StashOp};
use crate::stash_form::StashForm;
use crate::stop::Stop;
use crate::theme::{Theme, color};
use crate::shortcuts::Action;
use crate::{branches, diff_view, git, keys};

const ROW: f32 = 24.0;

#[derive(Clone)]
enum Dialog {
    /// What to take and the message are in `Stashes::form`.
    Push,
    /// The name of a new branch for the stash, in `Stashes::name`.
    Branch(Stash),
    /// Yes or no before dropping.
    Drop(Stash),
}

/// What a button or the menu does to a stash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Op(StashOp),
    /// Asks for the name first.
    Branch,
}

/// The right-click menu of a stash.
struct Menu {
    stash: Stash,
    /// The choice the arrow keys are on.
    at: usize,
    position: Point<Pixels>,
}

const MENU: [(Pick, &str, &str); 4] = [
    (Pick::Op(StashOp::Apply), "Apply", "Put the changes back, keep the stash"),
    (Pick::Op(StashOp::Pop), "Pop", "Put the changes back, drop the stash"),
    (Pick::Branch, "New branch…", "At the stash's commit, with its changes"),
    (Pick::Op(StashOp::Drop), "Drop…", "Delete the stash"),
];

pub struct Stashes {
    path: PathBuf,
    handle: gix::ThreadSafeRepository,
    /// The working copy: whether there is something to stash, and one git command at a time.
    changes: Entity<Changes>,
    focus: FocusHandle,
    /// The files of the selected stash.
    files_focus: FocusHandle,
    /// Newest first; `None` until read.
    stashes: Option<Result<Vec<Stash>, String>>,
    selected: Option<ObjectId>,
    /// The stash `files` is of, or is being read for.
    read: Option<ObjectId>,
    files: Option<Result<Files, String>>,
    /// Whether the stash `files` is of holds staged changes.
    has_staged: bool,
    /// Apply and Pop put back what was staged as staged (`--index`).
    keep_staged: bool,
    diff: Option<diff_view::Read>,
    /// Files and diffs are read only while the mode is shown.
    visible: bool,
    dialog: Option<Dialog>,
    menu: Option<Menu>,
    /// The keyboard's place in either.
    dialog_focus: FocusHandle,
    form: StashForm,
    /// The name of a new branch.
    name: Entity<Field>,
    /// What the running command is doing.
    running: Option<String>,
    /// The last command's result, shown until dismissed.
    result: Option<Result<String, String>>,
    list_scroll: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    /// The diff, once it was clicked.
    diff_focus: FocusHandle,
    find: Entity<FindBar>,
    /// The text selected in the diff.
    select: Entity<CodeSelect>,
    /// In points at zoom 1.0.
    details_width: f32,
    diff_height: f32,
    places: look::Places,
    /// Replacing one drops the older answer.
    listing: Task<()>,
    reading: Task<()>,
    /// Counts the lines of `files`.
    counting: Task<()>,
}

/// The borders that can be dragged.
enum Edge {
    Details,
    Diff,
}

impl Focusable for Stashes {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Stashes {
    pub fn new(path: PathBuf, handle: gix::ThreadSafeRepository, changes: Entity<Changes>, cx: &mut Context<Self>) -> Self {
        // The buttons depend on what is changed and on a running command.
        cx.observe(&changes, |_, _, cx| cx.notify()).detach();
        let diff_focus = cx.focus_handle();
        let select = cx.new(|cx| CodeSelect::new(diff_focus.clone(), false, cx));
        cx.observe(&select, |_, _, cx| cx.notify()).detach();
        let name = cx.new(|cx| Field::new("Branch name", false, cx));
        // Whether the name will do is said as it is typed.
        cx.subscribe(&name, |_, _, _: &Changed, cx| cx.notify()).detach();
        let mut this = Self {
            path,
            handle,
            changes,
            focus: cx.focus_handle(),
            files_focus: cx.focus_handle(),
            stashes: None,
            selected: None,
            read: None,
            files: None,
            has_staged: false,
            keep_staged: true,
            diff: None,
            visible: false,
            dialog: None,
            menu: None,
            dialog_focus: cx.focus_handle(),
            form: StashForm::new(cx),
            name,
            running: None,
            result: None,
            list_scroll: UniformListScrollHandle::new(),
            files_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            find: cx.new(|cx| FindBar::new(diff_focus.clone(), cx)),
            select,
            diff_focus,
            details_width: 380.0,
            diff_height: 300.0,
            places: look::Places::new(cx),
            listing: Task::ready(()),
            reading: Task::ready(()),
            counting: Task::ready(()),
        };
        this.refresh(cx);
        this
    }

    fn list(&self) -> &[Stash] {
        match &self.stashes {
            Some(Ok(list)) => list,
            _ => &[],
        }
    }

    pub fn count(&self) -> usize {
        self.list().len()
    }

    /// The mode is shown or left. A dialog does not wait for it to come back.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.close_open();
        if visible {
            self.refresh(cx);
            self.read_files(cx);
        }
    }

    /// Close what is open over the window.
    pub fn close_open(&mut self) {
        self.dialog = None;
        self.menu = None;
    }

    /// Read the list again; what is shown stays until it is there.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let handle = self.handle.clone();
        let job = cx.background_spawn(async move { stash::list(&handle.to_thread_local()) });
        self.listing = cx.spawn(async move |this, cx| {
            let list = job.await;
            this.update(cx, |this, cx| {
                this.show_list(list.map_err(|e| format!("{e:#}")), cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn show_list(&mut self, list: Result<Vec<Stash>, String>, cx: &mut Context<Self>) {
        // When the selected stash is gone, take the one now in its place.
        let at = self.position().unwrap_or(0);
        self.stashes = Some(list);
        if self.position().is_none() {
            let list = self.list();
            self.selected = list.get(at.min(list.len().saturating_sub(1))).map(|s| s.id);
        }
        // A menu about a stash that is gone, or has another number now.
        if self.menu.as_ref().is_some_and(|menu| !self.list().contains(&menu.stash)) {
            self.menu = None;
        }
        self.read_files(cx);
    }

    fn position(&self) -> Option<usize> {
        self.list().iter().position(|s| Some(s.id) == self.selected)
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(stash) = self.list().get(row) {
            self.selected = Some(stash.id);
            self.list_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            self.read_files(cx);
            cx.notify();
        }
    }

    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(to) = nav::step(self.position(), self.count(), by) {
            self.select(to, cx);
        }
    }

    /// Rows that fit in the list, less one to keep the place.
    pub fn page(&self, cx: &App) -> isize {
        parts::page(&self.list_scroll, ROW, cx)
    }

    /// Read the selected stash's files, unless they are already there.
    fn read_files(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.read == self.selected {
            return;
        }
        self.read = self.selected;
        self.files = None;
        self.has_staged = false;
        self.diff = None;
        self.counting = Task::ready(());
        let Some(id) = self.selected else {
            self.reading = Task::ready(());
            return;
        };
        let handle = self.handle.clone();
        let job = cx.background_spawn(async move {
            let repo = handle.to_thread_local();
            (stash::changes(&repo, id), stash::has_staged(&repo, id).unwrap_or(false))
        });
        self.reading = cx.spawn(async move |this, cx| {
            let (files, has_staged) = job.await;
            this.update(cx, |this, cx| {
                this.has_staged = has_staged;
                this.files = Some(files.map(Files::new).map_err(|e| format!("{e:#}")));
                this.files_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                this.select_file(0, cx);
                this.count_lines(cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn count_lines(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(files)) = &self.files else { return };
        let stop = Stop::default();
        let on_drop = stop.on_drop();
        let count = files.count(self.handle.clone(), stop);
        let job = cx.background_spawn(async move { count() });
        self.counting = cx.spawn(async move |this, cx| {
            let _on_drop = on_drop;
            let lines = job.await;
            this.update(cx, |this, cx| {
                if let Some(Ok(files)) = &mut this.files {
                    files.show_lines(lines);
                    cx.notify();
                }
            })
            .ok();
        });
    }

    fn select_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Ok(files)) = &mut self.files else { return };
        let Some(change) = files.open_file(index).cloned() else { return };
        self.diff = None;
        self.diff_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.read_diff(change, cx);
        cx.notify();
    }

    /// Read the diff of the open file again, as whitespace is ignored or not now.
    pub fn reread_diff(&mut self, cx: &mut Context<Self>) {
        if let Some(change) = self.files.as_ref().and_then(|files| files.as_ref().ok()?.open().cloned()) {
            self.read_diff(change, cx);
        }
    }

    fn read_diff(&mut self, change: FileChange, cx: &mut Context<Self>) {
        let (handle, options) = (self.handle.clone(), look::diff_options(cx));
        let job = cx.background_spawn(async move { diff::file_diff(&handle.to_thread_local(), &change, options) });
        self.reading = cx.spawn(async move |this, cx| {
            let diff = job.await;
            this.update(cx, |this, cx| {
                this.diff = Some(diff.map(Arc::new).map_err(|e| format!("{e:#}")));
                cx.notify();
            })
            .ok();
        });
    }

    fn can_write(&self, cx: &App) -> bool {
        !self.changes.read(cx).is_busy()
    }

    /// Why nothing can be stashed now, if so.
    fn cannot_stash(&self, cx: &App) -> Option<String> {
        self.changes.read(cx).cannot_stash()
    }

    /// Ask what to stash, and under which message.
    pub fn ask_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cannot_stash(cx).is_none()
            && let Some(status) = self.changes.read(cx).status().cloned()
        {
            self.dialog = Some(Dialog::Push);
            self.form.open(&status, window, cx);
            cx.notify();
        }
    }

    pub fn open_menu(&mut self, row: usize, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stash) = self.list().get(row).cloned() else { return };
        self.select(row, cx);
        self.menu = Some(Menu { stash, at: 0, position });
        self.dialog_focus.focus(window, cx);
        // Or the press that opens it gives the keyboard to the list below.
        window.prevent_default();
        cx.notify();
    }

    /// The menu of the selected stash, from the keyboard.
    pub fn show_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.position() {
            self.open_menu(row, parts::under_row(&self.list_scroll, row, ROW, cx), window, cx);
        }
    }

    /// Tab: from the stashes to the files of the selected one, and back.
    pub fn next_list(&self, window: &mut Window, cx: &mut Context<Self>) {
        let to = if !self.files_focus.is_focused(window) && self.selected.is_some() { &self.files_focus } else { &self.focus };
        to.focus(window, cx);
        cx.notify();
    }

    /// Move in the files with the keyboard; as in the history, a file it comes to opens.
    fn move_in_files(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Files, isize) -> Option<usize>) {
        let page = parts::page(&self.files_scroll, files::ROW, cx);
        let Some(Ok(files)) = &mut self.files else { return };
        let open = act(files, page);
        if let Some(row) = files.cursor_row() {
            self.files_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        if let Some(index) = open {
            self.select_file(index, cx);
        }
        cx.notify();
    }

    /// Run what the arrow keys are on in the menu, unless git is busy: then it waits.
    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_write(cx)
            && let Some(menu) = self.menu.take()
        {
            self.close_dialog(window, cx);
            self.start(MENU[menu.at].0, menu.stash, window, cx);
        }
    }

    /// Do `pick` to the selected stash; a branch and dropping ask first.
    fn start_selected(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.position() {
            self.start(pick, self.list()[at].clone(), window, cx);
        }
    }

    fn start(&mut self, pick: Pick, stash: Stash, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Branch => {
                self.dialog = Some(Dialog::Branch(stash));
                self.name.update(cx, |name, cx| {
                    name.clear(cx);
                    name.take_focus(window, cx);
                });
                cx.notify();
            }
            Pick::Op(StashOp::Drop) => {
                self.dialog = Some(Dialog::Drop(stash));
                self.dialog_focus.focus(window, cx);
                cx.notify();
            }
            Pick::Op(op) => self.run_op(op, stash, cx),
        }
    }

    fn run_op(&mut self, op: StashOp, stash: Stash, cx: &mut Context<Self>) {
        let name = format!("stash@{{{}}}", stash.index);
        let (doing, done) = (format!("{} {name}…", op.running()), format!("{} {name}", op.done()));
        // `--index` is harmless on a stash with nothing staged.
        let staged = self.keep_staged;
        self.run(doing, done, cx, move |repo| stash::run(repo, op, stash.index, stash.id, staged));
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_open();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Another command may have started since the dialog opened: then it waits.
        if !self.can_write(cx) {
            return;
        }
        let name = self.name.read(cx).text().trim().to_string();
        if matches!(self.dialog, Some(Dialog::Branch(_))) && check_name(&name).is_err() {
            return;
        }
        let dialog = self.dialog.take();
        self.close_dialog(window, cx);
        match dialog {
            Some(Dialog::Push) => {
                let push = self.form.push(cx);
                self.run("Stashing…".into(), "Stashed".into(), cx, push);
            }
            Some(Dialog::Branch(stash)) => {
                let doing = format!("Creating branch {name} from stash@{{{}}}…", stash.index);
                let done = format!("Created and checked out {name}, with the stash's changes");
                self.run(doing, done, cx, move |repo| stash::branch(repo, &name, stash.index, stash.id));
            }
            Some(Dialog::Drop(stash)) => self.run_op(StashOp::Drop, stash, cx),
            None => {}
        }
    }

    /// Choose the option `by` further down in the dialog.
    fn step_include(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(Dialog::Push) = &self.dialog {
            self.form.step(by);
            cx.notify();
        }
    }

    /// Run a git command in the background, then read the status and the list again.
    fn run(&mut self, doing: String, done: String, cx: &mut Context<Self>, action: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static) {
        // The Changes mode must not run one at the same time.
        if !self.changes.update(cx, |changes, cx| changes.hold(cx)) {
            return;
        }
        self.running = Some(doing);
        self.result = None;
        let path = self.path.clone();
        let job = cx.background_spawn(async move { action(&path) });
        let changes = self.changes.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            changes.update(cx, |changes, cx| changes.release(cx));
            this.update(cx, |this, cx| {
                this.running = None;
                this.result = Some(result.map(|()| done).map_err(|e| format!("{e:#}")));
                // Also after a failure: git may have changed something before it.
                this.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// "Stash changes…" and the last result, above the list.
    fn bar(&self, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let result = match (&self.running, &self.result) {
            (Some(doing), _) => Some((doing.clone(), theme.weak, false)),
            (None, Some(Ok(done))) => Some((format!("✓ {done}"), theme.weak, true)),
            (None, Some(Err(error))) => Some((error.clone(), theme.palette.deleted, true)),
            (None, None) => None,
        };
        let cannot = self.cannot_stash(cx);
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(color(theme.line))
            .child(
                parts::button("stash-changes", "Stash changes…", cannot.is_none(), theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_push(window, cx)))
                    .tooltip(parts::tip(cannot.unwrap_or_else(|| keys::tip("Put the uncommitted changes aside", Action::Stash, cx)))),
            )
            .when_some(result, |el, (text, text_color, dismiss)| {
                el.child(div().id("result").flex_1().min_w_0().max_h(pt(90.0)).overflow_y_scroll().text_color(color(text_color)).child(text))
                    .when(dismiss, |el| {
                        el.child(parts::button("dismiss", "", true, theme).icon(icons::CLOSE).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.result = None;
                            cx.notify();
                        })).tooltip(parts::tip("Dismiss")))
                    })
            })
    }

    fn stash_list(&self, theme: &'static Theme, cx: &mut Context<Self>) -> gpui::Div {
        let column = || div().flex().flex_col().flex_1().min_h_0();
        match &self.stashes {
            None => return column(),
            Some(Err(error)) => return column().p_3().text_color(color(theme.palette.deleted)).child(error.clone()),
            Some(Ok(list)) if list.is_empty() => {
                return column()
                    .items_center()
                    .justify_center()
                    .text_color(color(theme.weak))
                    .child("No stashes.")
                    .child("Stashing puts uncommitted changes aside, to bring back later.");
            }
            Some(Ok(_)) => {}
        }
        let rows = uniform_list(
            "stashes",
            self.count(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let now = now();
                range.filter_map(|row| this.stash_row(row, now, theme, cx)).collect()
            }),
        )
        .size_full()
        .track_scroll(&self.list_scroll);
        let handle = self.list_scroll.0.borrow().base_handle.clone();
        column().relative().child(rows).child(parts::scrollbar("stashes-bar", &handle, theme))
    }

    fn stash_row(&self, row: usize, now: i64, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let stash = self.list().get(row)?;
        let (weak, hover) = (color(theme.weak), color(theme.hover));
        let (font, code_size) = (look::code_font(cx), look::code_size(cx));
        let mono = |width: f32| div().flex_shrink_0().font(font.clone()).text_size(code_size).text_color(weak).w(pt(look::for_code(width, cx)));
        Some(
            div()
                .id(row)
                .flex()
                .items_center()
                .w_full()
                .h(pt(ROW))
                .px_3()
                .map(|el| if self.selected == Some(stash.id) { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(mono(24.0).child(stash.index.to_string()))
                .child(parts::cut("title", stash.title.clone()).flex_1())
                .child(
                    parts::cut("branch", stash.branch.clone().unwrap_or_else(|| "detached".into())).w(pt(150.0)).pl_3().flex_shrink_0().text_color(weak),
                )
                .child(div().w(pt(100.0)).pl_2().flex_shrink_0().text_color(weak).child(format!("{} ago", branches::relative_age(now, stash.time_seconds))))
                .child(mono(72.0).child(stash.id.to_hex_with_len(8).to_string()))
                .debug_selector(|| format!("stash-{row}"))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| this.open_menu(row, event.position, window, cx)),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.select(row, cx);
                })),
        )
    }

    /// What the selected stash is, Apply / Pop / Drop, and its files.
    fn details(&self, stash: &Stash, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = color(theme.weak);
        let can_write = self.can_write(cx);
        let op = |id: &'static str, label: &'static str, pick: Pick, cx: &mut Context<Self>| {
            parts::button(id, label, can_write, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.start_selected(pick, window, cx)))
                .debug_selector(|| id.into())
                .tooltip(parts::tip(match pick {
                    Pick::Op(StashOp::Apply) => "Put the changes back and keep the stash",
                    Pick::Op(StashOp::Pop) => "Put the changes back and drop the stash",
                    Pick::Branch => "Check out a new branch at the commit the stash was made on, with its changes",
                    Pick::Op(StashOp::Drop) => "Delete the stash (Del)",
                }))
        };
        let origin = match &stash.branch {
            Some(branch) => format!("on {branch}"),
            None => "on a detached HEAD".into(),
        };
        let id = stash.id.to_string();
        let files = match &self.files {
            None => parts::hint("Reading the stash…", theme),
            Some(Err(error)) => div().px_3().text_color(color(theme.palette.deleted)).child(error.clone()),
            Some(Ok(shown)) => {
                let rows = uniform_list(
                    "stash-files",
                    shown.rows(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.filter_map(|row| this.file_row(row, theme, cx)).collect()),
                )
                .size_full()
                .track_scroll(&self.files_scroll);
                let handle = self.files_scroll.0.borrow().base_handle.clone();
                div()
                    .debug_selector(|| "stash-files".into())
                    .key_context("Files")
                    .track_focus(&self.files_focus)
                    .on_action(cx.listener(|this, _: &Up, _, cx| this.move_in_files(cx, |files, _| files.step(-1))))
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.move_in_files(cx, |files, _| files.step(1))))
                    .on_action(cx.listener(|this, _: &PageUp, _, cx| this.move_in_files(cx, |files, page| files.step(-page))))
                    .on_action(cx.listener(|this, _: &PageDown, _, cx| this.move_in_files(cx, |files, page| files.step(page))))
                    .on_action(cx.listener(|this, _: &First, _, cx| this.move_in_files(cx, |files, _| files.step(isize::MIN))))
                    .on_action(cx.listener(|this, _: &Last, _, cx| this.move_in_files(cx, |files, _| files.step(isize::MAX))))
                    .on_action(cx.listener(|this, _: &Expand, _, cx| this.move_in_files(cx, |files, _| files.fold(true))))
                    .on_action(cx.listener(|this, _: &Collapse, _, cx| this.move_in_files(cx, |files, _| files.fold(false))))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    // An outline while the keyboard is used here, as in the history.
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|el| el.border_color(color(theme.weak)))
                    .child(div().px_3().pb_1().font_weight(FontWeight::SEMIBOLD).child(format!("Files ({})", shown.all().len())))
                    .child(div().relative().flex_1().min_h_0().child(rows).child(parts::scrollbar("stash-files-bar", &handle, theme)))
            }
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(pt(self.details_width))
            .max_w(relative(parts::MOST_WIDTH))
            .h_full()
            .border_l_1()
            .border_color(color(theme.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap_2()
                    .p_3()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(stash.title.clone()))
                    .child(div().text_color(weak).child(format!(
                        "stash@{{{}}} · {origin} · {}",
                        stash.index,
                        git::format_time(stash.time_seconds, stash.time_offset)
                    )))
                    .child(
                        div()
                            .id("copy-hash")
                            .font(look::code_font(cx))
                            .text_size(look::code_size(cx))
                            .text_color(weak)
                            .cursor_pointer()
                            .hover(move |el| el.text_color(color(theme.text)))
                            .child(format!("{}  (click to copy)", stash.id.to_hex_with_len(8)))
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(op("apply", "Apply", Pick::Op(StashOp::Apply), cx))
                            .child(op("pop", "Pop", Pick::Op(StashOp::Pop), cx))
                            .child(op("stash-branch", "New branch…", Pick::Branch, cx))
                            .child(op("drop", "Drop…", Pick::Op(StashOp::Drop), cx)),
                    )
                    .when(self.has_staged, |el| {
                        el.child(
                            parts::check("stash-index", "Restore what was staged", self.keep_staged, true, theme)
                                .debug_selector(|| "stash-index".into())
                                .tooltip(parts::tip("Apply and Pop put back what was staged as staged; off, everything comes back unstaged"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.keep_staged = !this.keep_staged;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(files)
            .child(parts::splitter("stash-details-edge", EdgeAt::Left, || Edge::Details))
    }

    fn file_row(&self, row: usize, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let Some(Ok(files)) = &self.files else { return None };
        let (el, target) = files.row(row, theme)?;
        Some(el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match (&target, &mut this.files) {
            (TreeCursor::Folder(key), Some(Ok(files))) => {
                files.press(key);
                cx.notify();
            }
            (TreeCursor::File(index), _) => this.select_file(*index, cx),
            _ => {}
        })))
    }

    pub fn find(&self) -> &Entity<FindBar> {
        &self.find
    }

    fn diff(&self, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let file = match &self.files {
            Some(Ok(files)) => files.open(),
            _ => None,
        };
        let path = file.map(|file| match &file.old_path {
            Some(old) => format!("{old} → {}", file.path),
            None => file.path.clone(),
        });
        let file = file.zip(path.as_ref()).map(|(file, path)| (file.kind.letter(), theme.change(file.kind), path.as_str()));
        let marks = self.find.update(cx, |find, cx| find.look_in(diff_view::text(self.diff.as_ref()), &self.diff_scroll, cx));
        let select = self.select.update(cx, |select, cx| select.look_in(diff_view::text(self.diff.as_ref()), &self.diff_scroll, cx));
        let switch = file.is_some().then(|| [diff_view::switches(theme, cx).into_any_element(), find_bar::switch(&self.find, theme, cx).into_any_element()]);
        code_select::on_keys(div(), &self.select)
            .key_context("Code")
            .flex()
            .flex_col()
            .track_focus(&self.diff_focus)
            .on_action(cx.listener(|this, _: &Search, window, cx| this.find.update(cx, |find, cx| find.open(window, cx))))
            .child(diff_view::header(file, self.diff.as_ref(), theme).child(div().flex_1()).children(switch.into_iter().flatten()))
            .child(self.find.clone())
            .child(self.select.clone())
            .child(div().flex_1().min_h_0().child(diff_view::body(self.diff.as_ref(), &self.diff_scroll, None, marks, select, theme, cx)))
            .relative()
            .flex_shrink_0()
            .h(pt(self.diff_height))
            .max_h(relative(parts::MOST_HEIGHT))
            .border_t_1()
            .border_color(color(theme.line))
            .child(parts::splitter("stash-diff-edge", EdgeAt::Top, || Edge::Diff))
    }

    fn dialog(&self, dialog: &Dialog, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (title, confirm, body, ready) = match dialog {
            Dialog::Push => {
                let this = cx.weak_entity();
                let pick = move |option, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        this.form.choose(option);
                        cx.notify();
                    })
                    .ok();
                };
                ("Stash changes", "Stash", self.form.draw(theme, pick), true)
            }
            Dialog::Branch(stash) => {
                let name = self.name.read(cx).text().trim();
                let problem = check_name(name).err();
                let shown = problem.filter(|_| !name.is_empty()).unwrap_or(" ");
                let text = format!(
                    "At the commit stash@{{{}}} \"{}\" was made on, checked out. Its changes are put back there; the stash is dropped if they go back cleanly.",
                    stash.index, stash.title
                );
                let body = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_color(color(theme.weak)).child(text))
                    .child(self.name.clone())
                    .child(div().text_color(color(theme.palette.modified)).child(shown));
                ("New branch from a stash", "Create", body, problem.is_none())
            }
            Dialog::Drop(stash) => {
                let text = format!("Delete stash@{{{}}} \"{}\"? Its changes are lost.", stash.index, stash.title);
                ("Drop stash", "Drop", div().child(text), true)
            }
        };
        let cancel = cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| this.close_dialog(window, cx));
        let panel = parts::dialog_panel(title, theme)
            .key_context("Dialog")
            .track_focus(&self.dialog_focus)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_dialog(window, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step_include(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step_include(1, cx)))
            .child(body)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("cancel", "Cancel", true, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_dialog(window, cx))))
                    .child(
                        parts::button("confirm", confirm, ready && self.can_write(cx), theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.confirm(window, cx))),
                    ),
            );
        parts::over_window(panel, cancel, window)
    }
}

impl Stashes {
    fn menu_over(&self, menu: &Menu, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let can_write = self.can_write(cx);
        let rows = MENU.iter().enumerate().map(|(i, (_, label, hint))| {
            parts::menu_item(i, label, hint, i == menu.at, can_write, theme)
                .debug_selector(|| format!("stash-{label}"))
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                    if let Some(menu) = &mut this.menu
                        && menu.at != i
                    {
                        menu.at = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if let Some(menu) = &mut this.menu {
                        menu.at = i;
                    }
                    this.pick(window, cx);
                }))
        });
        let rows: Vec<_> = rows.collect();
        let step = |by: isize| {
            move |this: &mut Self, cx: &mut Context<Self>| {
                if let Some(menu) = &mut this.menu {
                    menu.at = menu.at.saturating_add_signed(by).min(MENU.len() - 1);
                    cx.notify();
                }
            }
        };
        let (up, down) = (step(-1), step(1));
        let panel = parts::menu_panel(theme)
            .children(rows)
            .key_context("Dialog")
            .track_focus(&self.dialog_focus)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.pick(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_dialog(window, cx)))
            .on_action(cx.listener(move |this, _: &Up, _, cx| up(this, cx)))
            .on_action(cx.listener(move |this, _: &Down, _, cx| down(this, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_dialog(window, cx));
        parts::menu_over_window(panel, menu.position, outside, window)
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Render for Stashes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.places.keep([&self.list_scroll, &self.files_scroll, &self.diff_scroll].map(look::of_list), cx);
        let theme = Theme::of(window, cx);
        let selected = self.position().map(|at| self.list()[at].clone());
        div()
            .key_context("Stashes")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &DropStash, window, cx| {
                if this.can_write(cx) {
                    this.start_selected(Pick::Op(StashOp::Drop), window, cx);
                }
            }))
            .flex()
            .size_full()
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Edge>, _, cx| {
                let (at, bounds) = (event.event.position, event.bounds);
                match event.drag(cx) {
                    Edge::Details => this.details_width = look::points((bounds.right() - at.x).min(bounds.size.width * parts::MOST_WIDTH), cx).max(240.0),
                    Edge::Diff => this.diff_height = look::points((bounds.bottom() - at.y).min(bounds.size.height * parts::MOST_HEIGHT), cx).max(80.0),
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(self.bar(theme, cx))
                    .child(self.stash_list(theme, cx))
                    .when(selected.is_some(), |el| el.child(self.diff(theme, cx))),
            )
            .when_some(selected.as_ref(), |el, stash| el.child(self.details(stash, theme, cx)))
            .when_some(self.menu.as_ref(), |el, menu| el.child(self.menu_over(menu, theme, window, cx)))
            .when_some(self.dialog.clone(), |el, dialog| el.child(self.dialog(&dialog, theme, window, cx)))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl Stashes {
        pub fn files(&self) -> &Files {
            self.files.as_ref().unwrap().as_ref().unwrap()
        }

        /// The titles in the list, for the window's tests.
        pub fn titles(&self) -> Vec<&str> {
            self.list().iter().map(|s| s.title.as_str()).collect()
        }

        pub fn selected_title(&self) -> Option<&str> {
            self.position().map(|at| self.list()[at].title.as_str())
        }

        pub fn paths(&self) -> Vec<&str> {
            match &self.files {
                Some(Ok(files)) => files.all().iter().map(|f| f.path.as_str()).collect(),
                _ => Vec::new(),
            }
        }

        pub fn additions(&self) -> Option<usize> {
            self.diff.as_ref()?.as_ref().ok().map(|diff| diff.additions as usize)
        }

        pub fn result(&self) -> Option<&Result<String, String>> {
            self.result.as_ref()
        }

        pub fn dialog_open(&self) -> bool {
            self.dialog.is_some()
        }

        /// As the Apply, Pop and Drop… buttons.
        pub fn press(&mut self, op: StashOp, window: &mut Window, cx: &mut Context<Self>) {
            self.start_selected(Pick::Op(op), window, cx);
        }

        /// The choice of the open menu the arrow keys are on.
        pub fn menu(&self) -> Option<&'static str> {
            self.menu.as_ref().map(|menu| MENU[menu.at].1)
        }
    }
}
