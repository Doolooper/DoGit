//! The Stashes mode: the stash list, the selected stash's files and diff,
//! the right-click menu, and the dialogs to stash and to drop. Git work is in `stash.rs`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gix::ObjectId;
use gpui::{
    App, ClickEvent, ClipboardItem, Context, DragMoveEvent, Entity, FocusHandle, Focusable, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, ScrollStrategy, Task, UniformListScrollHandle, Window, div, prelude::*, relative, uniform_list,
};

use crate::changes::Changes;
use crate::diff::{self, FileChange};
use crate::field::Field;
use crate::file_tree::{self, TreeRow};
use crate::keys::{Cancel, Confirm, Down, Up};
use crate::icons;
use crate::look::{self, pt};
use crate::nav;
use crate::parts::{self, EdgeAt};
use crate::stash::{self, Include, Stash, StashOp};
use crate::theme::{Theme, color};
use crate::{branches, diff_view, git};

const ROW: f32 = 24.0;
const FILE_ROW: f32 = 22.0;

#[derive(Clone)]
enum Dialog {
    /// What to take; the message is in `Stashes::message`.
    Push(Include),
    /// Yes or no before dropping.
    Drop(Stash),
}

/// The right-click menu of a stash.
struct Menu {
    stash: Stash,
    /// The choice the arrow keys are on.
    at: usize,
    position: Point<Pixels>,
}

const MENU: [(StashOp, &str, &str); 3] = [
    (StashOp::Apply, "Apply", "Put the changes back, keep the stash"),
    (StashOp::Pop, "Pop", "Put the changes back, drop the stash"),
    (StashOp::Drop, "Drop…", "Delete the stash"),
];

/// The files of a stash, as a folder tree.
struct Files {
    files: Vec<FileChange>,
    rows: Rc<Vec<TreeRow>>,
}

/// What a click on a row of the tree is for.
enum Target {
    Folder(String),
    File(usize),
}

pub struct Stashes {
    path: PathBuf,
    handle: gix::ThreadSafeRepository,
    /// The working copy: whether there is something to stash, and one git command at a time.
    changes: Entity<Changes>,
    focus: FocusHandle,
    /// Newest first; `None` until read.
    stashes: Option<Result<Vec<Stash>, String>>,
    selected: Option<ObjectId>,
    /// The stash `files` is of, or is being read for.
    read: Option<ObjectId>,
    files: Option<Result<Files, String>>,
    collapsed: HashSet<String>,
    file: Option<usize>,
    diff: Option<diff_view::Read>,
    /// Files and diffs are read only while the mode is shown.
    visible: bool,
    dialog: Option<Dialog>,
    menu: Option<Menu>,
    /// The keyboard's place in either.
    dialog_focus: FocusHandle,
    message: Entity<Field>,
    /// What the running command is doing.
    running: Option<String>,
    /// The last command's result, shown until dismissed.
    result: Option<Result<String, String>>,
    list_scroll: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    /// In points at zoom 1.0.
    details_width: f32,
    diff_height: f32,
    places: look::Places,
    /// Replacing one drops the older answer.
    listing: Task<()>,
    reading: Task<()>,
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
        let mut this = Self {
            path,
            handle,
            changes,
            focus: cx.focus_handle(),
            stashes: None,
            selected: None,
            read: None,
            files: None,
            collapsed: HashSet::new(),
            file: None,
            diff: None,
            visible: false,
            dialog: None,
            menu: None,
            dialog_focus: cx.focus_handle(),
            message: cx.new(|cx| Field::new("Message (optional)", false, cx)),
            running: None,
            result: None,
            list_scroll: UniformListScrollHandle::new(),
            files_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            details_width: 380.0,
            diff_height: 300.0,
            places: look::Places::new(cx),
            listing: Task::ready(()),
            reading: Task::ready(()),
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
        self.file = None;
        self.diff = None;
        self.collapsed.clear();
        let Some(id) = self.selected else {
            self.reading = Task::ready(());
            return;
        };
        let handle = self.handle.clone();
        let job = cx.background_spawn(async move { stash::changes(&handle.to_thread_local(), id) });
        self.reading = cx.spawn(async move |this, cx| {
            let files = job.await;
            this.update(cx, |this, cx| {
                this.files = Some(files.map(|files| Files { rows: Rc::default(), files }).map_err(|e| format!("{e:#}")));
                this.arrange();
                this.files_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                this.select_file(0, cx);
                cx.notify();
            })
            .ok();
        });
    }

    /// Lay out the folder tree again.
    fn arrange(&mut self) {
        if let Some(Ok(shown)) = &mut self.files {
            let paths: Vec<&str> = shown.files.iter().map(|f| f.path.as_str()).collect();
            shown.rows = Rc::new(file_tree::rows(&paths, &self.collapsed));
        }
    }

    fn select_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Ok(shown)) = &self.files else { return };
        let Some(change) = shown.files.get(index).cloned() else { return };
        self.file = Some(index);
        self.diff = None;
        self.diff_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        let handle = self.handle.clone();
        let job = cx.background_spawn(async move { diff::file_diff(&handle.to_thread_local(), &change) });
        self.reading = cx.spawn(async move |this, cx| {
            let diff = job.await;
            this.update(cx, |this, cx| {
                this.diff = Some(diff.map(Arc::new).map_err(|e| format!("{e:#}")));
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn can_write(&self, cx: &App) -> bool {
        !self.changes.read(cx).is_busy()
    }

    fn can_stash(&self, cx: &App) -> bool {
        self.can_write(cx) && self.changes.read(cx).count().is_some_and(|n| n > 0)
    }

    /// Ask what to stash, and under which message.
    pub fn ask_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_stash(cx) {
            self.dialog = Some(Dialog::Push(Include::Tracked));
            self.message.update(cx, |message, cx| {
                message.clear(cx);
                message.take_focus(window, cx);
            });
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

    /// Run what the arrow keys are on in the menu, unless git is busy: then it waits.
    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_write(cx)
            && let Some(menu) = self.menu.take()
        {
            self.close_dialog(window, cx);
            self.start(MENU[menu.at].0, menu.stash, window, cx);
        }
    }

    /// Run `op` on the selected stash; dropping asks first.
    fn start_selected(&mut self, op: StashOp, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.position() {
            self.start(op, self.list()[at].clone(), window, cx);
        }
    }

    fn start(&mut self, op: StashOp, stash: Stash, window: &mut Window, cx: &mut Context<Self>) {
        if op == StashOp::Drop {
            self.dialog = Some(Dialog::Drop(stash));
            self.dialog_focus.focus(window, cx);
            cx.notify();
        } else {
            self.run_op(op, stash, cx);
        }
    }

    fn run_op(&mut self, op: StashOp, stash: Stash, cx: &mut Context<Self>) {
        let name = format!("stash@{{{}}}", stash.index);
        let (doing, done) = (format!("{} {name}…", op.running()), format!("{} {name}", op.done()));
        self.run(doing, done, cx, move |repo| stash::run(repo, op, stash.index, stash.id));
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
        let dialog = self.dialog.take();
        self.close_dialog(window, cx);
        match dialog {
            Some(Dialog::Push(include)) => {
                let message = self.message.read(cx).text().to_string();
                self.run("Stashing…".into(), "Stashed".into(), cx, move |repo| stash::push(repo, &message, include));
            }
            Some(Dialog::Drop(stash)) => self.run_op(StashOp::Drop, stash, cx),
            None => {}
        }
    }

    /// Choose the option `by` further down in the dialog.
    fn step_include(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(Dialog::Push(include)) = &mut self.dialog {
            let at = Include::ALL.iter().position(|option| option == include).unwrap_or(0);
            *include = Include::ALL[at.saturating_add_signed(by).min(Include::ALL.len() - 1)];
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
                parts::button("stash-changes", "Stash changes…", self.can_stash(cx), theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_push(window, cx)))
                    .tooltip(parts::tip("Put the uncommitted changes aside")),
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
        let op = |id: &'static str, label: &'static str, op: StashOp, cx: &mut Context<Self>| {
            parts::button(id, label, can_write, theme).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.start_selected(op, window, cx))).tooltip(parts::tip(match op {
                StashOp::Apply => "Put the changes back and keep the stash",
                StashOp::Pop => "Put the changes back and drop the stash",
                _ => "Delete the stash",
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
                    shown.rows.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.filter_map(|row| this.file_row(row, theme, cx)).collect()),
                )
                .size_full()
                .track_scroll(&self.files_scroll);
                let handle = self.files_scroll.0.borrow().base_handle.clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(div().px_3().pb_1().font_weight(FontWeight::SEMIBOLD).child(format!("Files ({})", shown.files.len())))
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
                            .child(op("apply", "Apply", StashOp::Apply, cx))
                            .child(op("pop", "Pop", StashOp::Pop, cx))
                            .child(op("drop", "Drop…", StashOp::Drop, cx)),
                    ),
            )
            .child(files)
            .child(parts::splitter("stash-details-edge", EdgeAt::Left, || Edge::Details))
    }

    fn file_row(&self, row: usize, theme: &'static Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let Some(Ok(shown)) = &self.files else { return None };
        let (label, target) = match shown.rows.get(row)? {
            TreeRow::Folder { key, name, depth, expanded, files } => {
                (parts::folder_label(*depth, *expanded, name, files.len(), theme), Target::Folder(key.clone()))
            }
            TreeRow::File { index, depth, name } => {
                let file = &shown.files[*index];
                let name = match &file.old_path {
                    Some(old) => format!("{name} ← {old}"),
                    None => name.clone(),
                };
                (parts::tree_label(*depth, file.kind.letter(), theme.change(file.kind), name), Target::File(*index))
            }
        };
        let selected = matches!(target, Target::File(index) if self.file == Some(index));
        let hover = color(theme.hover);
        Some(
            div()
                .id(row)
                .flex()
                .items_center()
                .w_full()
                .h(pt(FILE_ROW))
                .px_3()
                .map(|el| if selected { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match &target {
                    Target::Folder(key) => {
                        if !this.collapsed.remove(key) {
                            this.collapsed.insert(key.clone());
                        }
                        this.arrange();
                        cx.notify();
                    }
                    Target::File(index) => this.select_file(*index, cx),
                })),
        )
    }

    fn diff(&self, theme: &'static Theme) -> impl IntoElement + use<> {
        let file = match &self.files {
            Some(Ok(shown)) => self.file.and_then(|i| shown.files.get(i)),
            _ => None,
        };
        let path = file.map(|file| match &file.old_path {
            Some(old) => format!("{old} → {}", file.path),
            None => file.path.clone(),
        });
        let file = file.zip(path.as_ref()).map(|(file, path)| (file.kind.letter(), theme.change(file.kind), path.as_str()));
        diff_view::panel(file, self.diff.as_ref(), &self.diff_scroll, theme)
            .relative()
            .flex_shrink_0()
            .h(pt(self.diff_height))
            .max_h(relative(parts::MOST_HEIGHT))
            .border_t_1()
            .border_color(color(theme.line))
            .child(parts::splitter("stash-diff-edge", EdgeAt::Top, || Edge::Diff))
    }

    fn dialog(&self, dialog: &Dialog, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (title, confirm, body) = match dialog {
            Dialog::Push(include) => {
                let options = Include::ALL.into_iter().enumerate().map(|(i, option)| {
                    parts::choice(i, option.label(), option == *include, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.dialog = Some(Dialog::Push(option));
                        cx.notify();
                    }))
                });
                let options: Vec<_> = options.collect();
                ("Stash changes", "Stash", div().flex().flex_col().gap_2().child(self.message.clone()).child(div().children(options)))
            }
            Dialog::Drop(stash) => {
                let text = format!("Delete stash@{{{}}} \"{}\"? Its changes are lost.", stash.index, stash.title);
                ("Drop stash", "Drop", div().child(text))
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
                        parts::button("confirm", confirm, self.can_write(cx), theme)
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
            .track_focus(&self.focus)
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
                    .when(selected.is_some(), |el| el.child(self.diff(theme))),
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
        /// The titles in the list, for the window's tests.
        pub fn titles(&self) -> Vec<&str> {
            self.list().iter().map(|s| s.title.as_str()).collect()
        }

        pub fn selected_title(&self) -> Option<&str> {
            self.position().map(|at| self.list()[at].title.as_str())
        }

        pub fn paths(&self) -> Vec<&str> {
            match &self.files {
                Some(Ok(shown)) => shown.files.iter().map(|f| f.path.as_str()).collect(),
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
            self.start_selected(op, window, cx);
        }

        /// The choice of the open menu the arrow keys are on.
        pub fn menu(&self) -> Option<&'static str> {
            self.menu.as_ref().map(|menu| MENU[menu.at].1)
        }
    }
}
