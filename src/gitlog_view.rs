//! The Git commands (View → Git Commands…): each command DoGit ran, newest
//! first, with how it ended and what git answered (`gitlog.rs`). A window of
//! their own, or a panel along the bottom of the main window when
//! `dock_git_commands` is set. They follow new commands while shown.

use std::collections::HashSet;
use std::time::Duration;

use gpui::{AnyElement, App, ClickEvent, ClipboardItem, Context, DragMoveEvent, EventEmitter, FocusHandle, FontWeight, MouseButton, MouseDownEvent, Pixels, ScrollHandle, SharedString, Task, Window, div, prelude::*, px};

use crate::gitlog::{self, Command};
use crate::icons::{self, Icon};
use crate::keys::{Cancel, Confirm, Down, First, Last, PageDown, PageUp, Up};
use crate::look::{self, pt};
use crate::parts::{self, EdgeAt};
use crate::shortcut_list::Closed;
use crate::theme::{Theme, color};

/// How far an arrow key scrolls.
const LINE: f32 = 40.0;

/// The height of the docked panel at first, and the least it can be.
const DOCK_HEIGHT: f32 = 220.0;
const LEAST_HEIGHT: f32 = 90.0;
/// The most of the window it can take.
const MOST_HEIGHT: f32 = 0.7;

/// The docked panel is wanted along the bottom (`true`) or as a window.
pub struct Docking(pub bool);

/// The docked panel's top edge is dragged.
struct DockEdge;

pub struct GitLogView {
    focus: FocusHandle,
    open: bool,
    commands: Vec<Command>,
    /// The log's version they were read at.
    read_at: u64,
    /// The commands whose answer is shown.
    expanded: HashSet<u64>,
    /// Statuses, logs, diffs and other reads are left out.
    changes_only: bool,
    note: Option<String>,
    scroll: ScrollHandle,
    places: look::Places,
    /// Reads new commands, and redraws how long ago, while open.
    following: Task<()>,
    /// Of the docked panel, in points.
    height: f32,
}

impl EventEmitter<Closed> for GitLogView {}
impl EventEmitter<Docking> for GitLogView {}

impl GitLogView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            open: false,
            commands: Vec::new(),
            read_at: 0,
            expanded: HashSet::new(),
            changes_only: false,
            note: None,
            scroll: ScrollHandle::new(),
            places: look::Places::new(cx),
            following: Task::ready(()),
            height: DOCK_HEIGHT,
        }
    }

    /// Open as a window, over the others: docked, the panel is not.
    pub fn is_open(&self, cx: &App) -> bool {
        self.open && !look::dock_git_commands(cx)
    }

    /// Shown, docked or not.
    pub fn is_shown(&self) -> bool {
        self.open
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// Shown, with the keyboard.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(cx);
        self.focus.focus(window, cx);
    }

    /// Shown, leaving the keyboard where it is: the docked panel as DoGit starts.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.note = None;
            cx.notify();
            return;
        }
        (self.open, self.note) = (true, None);
        self.read();
        self.scroll.set_offset(Default::default());
        self.following = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let Ok(open) = this.update(cx, |this, cx| {
                    if this.read_at != gitlog::version() {
                        this.read();
                    }
                    cx.notify();
                    this.open
                }) else {
                    return;
                };
                if !open {
                    return;
                }
            }
        });
        cx.notify();
    }

    fn read(&mut self) {
        self.read_at = gitlog::version();
        self.commands = gitlog::commands();
    }

    /// The window closes, as the others do when one opens; the docked panel stays.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !look::dock_git_commands(cx) {
            self.hide(cx);
        }
    }

    /// Not shown, docked or not.
    pub fn hide(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.open) {
            self.following = Task::ready(());
            self.commands.clear();
            cx.emit(Closed);
            cx.notify();
        }
    }

    fn shown(&self) -> impl Iterator<Item = &Command> {
        self.commands.iter().filter(|command| !self.changes_only || !command.reads())
    }

    fn scroll(&mut self, by: Pixels, cx: &mut Context<Self>) {
        let mut offset = self.scroll.offset();
        offset.y = (offset.y - by).clamp(-self.scroll.max_offset().y, px(0.0));
        self.scroll.set_offset(offset);
        cx.notify();
    }

    fn page(&self, cx: &App) -> Pixels {
        self.scroll.bounds().size.height - look::scaled(LINE, cx)
    }

    /// The commands shown, with their answers, as text.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let text: Vec<String> = self
            .shown()
            .map(|command| {
                let end = match command.took {
                    None => "running".to_string(),
                    Some(took) => format!("{}, {}", if command.ok { "ok" } else { "failed" }, gitlog::took(took)),
                };
                let mut entry = format!("git {}  ({}; {end})", command.line, command.repo);
                if !command.output.is_empty() {
                    entry.push('\n');
                    entry.push_str(&command.output);
                }
                entry
            })
            .collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\n\n")));
        self.note = Some("Copied".into());
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        gitlog::clear();
        self.read();
        self.expanded.clear();
        cx.notify();
    }

    fn row(&self, i: usize, command: &Command, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = command.id;
        let expanded = self.expanded.contains(&id);
        let (mark, mark_color) = match (command.took, command.ok) {
            (None, _) => ("…", theme.weak),
            (Some(_), true) => ("✓", theme.palette.added),
            (Some(_), false) => ("✗", theme.palette.deleted),
        };
        let about = match command.took {
            None => format!("{} · running", command.repo),
            Some(took) => format!("{} · {} · {}", command.repo, gitlog::took(took), gitlog::ago(command.started)),
        };
        let code = look::code_font(cx);
        div()
            .id(("git-command", i))
            .debug_selector(move || format!("git-command-{i}"))
            .flex()
            .flex_col()
            .gap_1()
            .py_1()
            .border_b_1()
            .border_color(color(theme.line))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.expanded.remove(&id) {
                    this.expanded.insert(id);
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(pt(14.0)).flex_shrink_0().text_center().text_color(color(mark_color)).font_weight(FontWeight::SEMIBOLD).child(mark))
                    .child(parts::cut("line", format!("git {}", command.line)).flex_1().font(code.clone()).text_size(look::code_size(cx)))
                    .child(div().flex_shrink_0().text_size(pt(12.0)).text_color(color(theme.weak)).child(about)),
            )
            .when(expanded, |el| {
                let output = if command.output.is_empty() { "(no output)".to_string() } else { command.output.clone() };
                el.child(
                    div()
                        .id(("git-output", i))
                        .ml(pt(22.0))
                        .max_h(pt(220.0))
                        .overflow_y_scroll()
                        .font(code)
                        .text_size(look::code_size(cx))
                        .text_color(color(if command.ok || command.took.is_none() { theme.weak } else { theme.palette.deleted }))
                        .child(SharedString::from(output)),
                )
            })
    }
}

#[cfg(test)]
impl GitLogView {
    /// The command lines shown, with whether each answer is open.
    pub fn lines(&self) -> Vec<(String, bool)> {
        self.shown().map(|command| (command.line.clone(), self.expanded.contains(&command.id))).collect()
    }

    pub fn height(&self) -> f32 {
        self.height
    }
}

impl GitLogView {
    /// The keys of the list, docked or not.
    /// Docked, the shortcuts of the main window still work there.
    fn keys(&self, el: gpui::Div, docked: bool, cx: &mut Context<Self>) -> gpui::Div {
        el.key_context(if docked { "GitCommands ShortcutList" } else { "Dialog ShortcutList" })
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Up, _, cx| this.scroll(-look::scaled(LINE, cx), cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.scroll(look::scaled(LINE, cx), cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll(-this.page(cx), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll(this.page(cx), cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.scroll(-this.scroll.max_offset().y, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.scroll(this.scroll.max_offset().y, cx)))
    }

    fn docking(on: bool) -> impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) {
        move |_, _, _, cx| cx.emit(Docking(on))
    }
}

impl Render for GitLogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        let theme = Theme::of(window, cx);
        self.places.keep([self.scroll.clone()], cx);
        let docked = look::dock_git_commands(cx);
        let weak = color(theme.weak);
        let shown: Vec<Command> = self.shown().cloned().collect();
        let body = if shown.is_empty() {
            let text = if self.commands.is_empty() { "No git command has run yet." } else { "Only reads have run since: untick Changes only to see them." };
            div().py_2().text_color(weak).child(text).into_any_element()
        } else {
            div().children(shown.iter().enumerate().map(|(i, command)| self.row(i, command, theme, cx).into_any_element()).collect::<Vec<_>>()).into_any_element()
        };
        let rows = div().id("git-commands").overflow_y_scroll().track_scroll(&self.scroll).pr_4().child(body);
        let about = self.note.clone().unwrap_or_else(|| format!("The newest first, at most {}. Click one for git's answer.", gitlog::KEPT));
        let label = if docked { "Changes only" } else { "Changes only: leave out status, logs, diffs and other reads" };
        let changes_only = parts::check("changes-only", label, self.changes_only, true, theme).debug_selector(|| "changes-only".into()).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.changes_only = !this.changes_only;
            cx.notify();
        }));
        // Docked, icons with tips: the panel's header is one line.
        let button = |id: &'static str, label: &'static str, icon: Icon, tip: &'static str, enabled: bool| {
            let button = parts::button(id, if docked { "" } else { label }, enabled, theme);
            (if docked { button.icon(icon) } else { button }, tip)
        };
        let (copy, copy_tip) = button("copy-commands", "Copy", icons::COPY, "Copy the commands shown, with git's answers", !shown.is_empty());
        let copy = copy.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy(cx))).debug_selector(|| "copy-commands".into()).when(docked, |el| el.tooltip(parts::tip(copy_tip)));
        let (clear, clear_tip) = button("clear-commands", "Clear", icons::TRASH, "Clear the list", !self.commands.is_empty());
        let clear = clear.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear(cx))).debug_selector(|| "clear-commands".into()).when(docked, |el| el.tooltip(parts::tip(clear_tip)));
        if docked {
            return self.docked(rows, changes_only, copy, clear, about, theme, cx);
        }
        let panel = parts::dialog_panel("Git commands", theme)
            .w(pt(760.0))
            .debug_selector(|| "git-commands-window".into())
            .child(div().flex().child(changes_only))
            .child(div().relative().child(rows.max_h(window.viewport_size().height * 0.8 - look::scaled(150.0, cx))).child(parts::scrollbar("git-commands-bar", &self.scroll, theme)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().text_size(pt(12.0)).text_color(weak).child(about))
                    .child(copy)
                    .child(clear)
                    .child(parts::button("dock-commands", "Dock", true, theme).on_click(cx.listener(Self::docking(true))).debug_selector(|| "dock-commands".into()))
                    .child(parts::button("close-commands", "Close", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.hide(cx)))),
            )
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.hide(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.hide(cx)));
        let panel = self.keys(panel, false, cx);
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.hide(cx));
        parts::over_window(panel, outside, window).into_any_element()
    }
}

impl GitLogView {
    /// Along the bottom of the main window, its top edge dragged to size it.
    #[allow(clippy::too_many_arguments)]
    fn docked(
        &self,
        rows: gpui::Stateful<gpui::Div>,
        changes_only: impl IntoElement,
        copy: impl IntoElement,
        clear: impl IntoElement,
        about: String,
        theme: &'static Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = div()
            .debug_selector(|| "git-commands-panel".into())
            .relative()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .h(pt(self.height))
            .max_h(gpui::relative(MOST_HEIGHT))
            .px_3()
            .border_t_1()
            .border_color(color(theme.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child("Git commands"))
                    .child(changes_only)
                    .child(parts::cut("about", about).flex_1().text_size(pt(12.0)).text_color(color(theme.weak)))
                    .child(copy)
                    .child(clear)
                    .child(
                        parts::button("float-commands", "", true, theme)
                            .icon(icons::FLOAT)
                            .on_click(cx.listener(Self::docking(false)))
                            .debug_selector(|| "float-commands".into())
                            .tooltip(parts::tip("Show as a window")),
                    )
                    .child(
                        parts::button("hide-commands", "", true, theme)
                            .icon(icons::CLOSE)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.hide(cx)))
                            .debug_selector(|| "hide-commands".into())
                            .tooltip(parts::tip(match crate::keys::labels(crate::actions::Action::GitCommands, cx).into_iter().next() {
                                Some(key) => format!("Hide ({key})"),
                                None => "Hide".to_string(),
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().relative().child(rows.size_full()).child(parts::scrollbar("git-commands-bar", &self.scroll, theme)))
            .child(parts::splitter("git-commands-edge", EdgeAt::Top, || DockEdge))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DockEdge>, window, cx| {
                let most = window.viewport_size().height * MOST_HEIGHT;
                let height = (event.bounds.bottom() - event.event.position.y).min(most);
                this.height = look::points(height, cx).max(LEAST_HEIGHT);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| this.focus.focus(window, cx)))
            // The keyboard goes back to the list or files it came from.
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(Closed)));
        self.keys(panel, true, cx).into_any_element()
    }
}
