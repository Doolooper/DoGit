//! The right-click menu of a file or folder, in a commit's files and in
//! Changes: its history, its blame, its changes in the diff tool, copying
//! its path or its changes as a patch, ignoring it when it is not tracked,
//! and discarding its changes.

use gpui::{ClickEvent, ClipboardItem, Context, EventEmitter, FocusHandle, MouseDownEvent, MouseMoveEvent, Pixels, Point, Window, prelude::*};

use crate::ignore;
use crate::keys::{Cancel, Confirm, Down, Up};
use crate::look::pt;
use crate::parts;
use crate::theme::Theme;

pub enum MenuEvent {
    /// The menu closed; the keyboard is free.
    Closed,
    /// Show the commits that changed the file with this path, or a file in
    /// the folder with this path (`true`).
    History(String, bool),
    Blame,
    /// Ask whether to discard the changes it was opened on.
    Discard,
    /// Add this line to the repository's `.gitignore`.
    Ignore(String),
    /// Copy the changes of the file it was opened on as a patch.
    CopyPatch,
    /// Show the changes of the file it was opened on in the diff tool.
    DiffTool,
}

/// The file or folder a menu is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: String,
    pub folder: bool,
    /// Its path in the history, when it has one there.
    pub history: Option<String>,
    pub blame: bool,
    /// What discarding its changes does, when it has any that are not staged.
    pub discard: Option<&'static str>,
    /// It is not tracked, so it can be ignored.
    pub ignore: bool,
    /// Its changes can be copied as a patch: a file with a diff of text.
    pub patch: bool,
    /// The diff tool its changes can be shown in.
    pub difftool: Option<String>,
}

/// Open the menu at this point: what a list of files asks of the window.
pub struct Ask(pub Target, pub Point<Pixels>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    History,
    Blame,
    DiffTool,
    Copy,
    CopyPatch,
    Ignore,
    IgnoreExtension,
    Discard,
}

impl Act {
    fn label(self, target: &Target) -> String {
        match self {
            Act::History if target.folder => "Show folder history".into(),
            Act::History => "Show file history".into(),
            Act::Blame => "Blame".into(),
            Act::DiffTool => format!("Open in {}", target.difftool.as_deref().unwrap_or("the diff tool")),
            Act::Copy => "Copy path".into(),
            Act::CopyPatch => "Copy diff as patch".into(),
            Act::Ignore if target.folder => "Ignore folder".into(),
            Act::Ignore => "Ignore".into(),
            Act::IgnoreExtension => format!("Ignore all {} files", ignore::extension_pattern(&target.path).unwrap_or_default()),
            Act::Discard => "Discard changes…".into(),
        }
    }

    /// The line it adds to `.gitignore`.
    fn pattern(self, target: &Target) -> Option<String> {
        match self {
            Act::Ignore => Some(ignore::path_pattern(&target.path, target.folder)),
            Act::IgnoreExtension => ignore::extension_pattern(&target.path),
            _ => None,
        }
    }
}

fn acts(target: &Target) -> Vec<Act> {
    let by_extension = target.ignore && !target.folder && ignore::extension_pattern(&target.path).is_some();
    let all = [
        (Act::History, target.history.is_some()),
        (Act::Blame, target.blame),
        (Act::DiffTool, target.difftool.is_some() && !target.folder),
        (Act::Copy, true),
        (Act::CopyPatch, target.patch && !target.folder),
        (Act::Ignore, target.ignore),
        (Act::IgnoreExtension, by_extension),
        (Act::Discard, target.discard.is_some()),
    ];
    all.into_iter().filter(|(_, can)| *can).map(|(act, _)| act).collect()
}

pub struct FileMenu {
    focus: FocusHandle,
    /// `None` while the menu is closed.
    open: Option<Opened>,
}

struct Opened {
    target: Target,
    acts: Vec<Act>,
    /// The choice the arrow keys are on.
    at: usize,
    position: Point<Pixels>,
}

impl EventEmitter<MenuEvent> for FileMenu {}

impl FileMenu {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle(), open: None }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn open(&mut self, target: Target, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.open = Some(Opened { acts: acts(&target), target, at: 0, position });
        self.focus.focus(window, cx);
        // Or the press that opens it gives the keyboard to the list below.
        window.prevent_default();
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.emit(MenuEvent::Closed);
            cx.notify();
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            open.at = open.at.saturating_add_signed(by).min(open.acts.len() - 1);
            cx.notify();
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(Opened { target, acts, at, .. }) = self.open.take() else { return };
        cx.emit(MenuEvent::Closed);
        match acts[at] {
            Act::History => cx.emit(MenuEvent::History(target.history.unwrap_or(target.path), target.folder)),
            Act::Blame => cx.emit(MenuEvent::Blame),
            Act::DiffTool => cx.emit(MenuEvent::DiffTool),
            Act::Copy => cx.write_to_clipboard(ClipboardItem::new_string(target.path)),
            Act::CopyPatch => cx.emit(MenuEvent::CopyPatch),
            act @ (Act::Ignore | Act::IgnoreExtension) => cx.emit(MenuEvent::Ignore(act.pattern(&target).unwrap_or_default())),
            Act::Discard => cx.emit(MenuEvent::Discard),
        }
        cx.notify();
    }
}

impl Render for FileMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let rows = open.acts.iter().enumerate().map(|(i, &act)| {
            let added = act.pattern(&open.target).map(|pattern| format!("Adds {pattern} to .gitignore"));
            let hint = match act {
                Act::History if open.target.folder => "The commits that changed a file in it",
                Act::History => "The commits that changed it, across renames",
                Act::Blame => "Who last changed each line",
                Act::DiffTool => "Its changes, with git difftool",
                Act::Copy => &open.target.path,
                Act::CopyPatch => "Its changes, for git apply",
                Act::Ignore | Act::IgnoreExtension => added.as_deref().unwrap_or_default(),
                Act::Discard => open.target.discard.unwrap_or_default(),
            };
            parts::menu_row(i, &act.label(&open.target), hint, i == open.at, theme)
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                    if let Some(open) = &mut this.open
                        && open.at != i
                    {
                        open.at = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(open) = &mut this.open {
                        open.at = i;
                    }
                    this.confirm(cx);
                }))
        });
        let panel = parts::menu_panel(theme)
            .max_w(pt(480.0))
            .children(rows.collect::<Vec<_>>())
            .key_context("Dialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close(cx));
        parts::menu_over_window(panel, open.position, outside, window).into_any_element()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl FileMenu {
        /// The choices of the open menu, for the window's tests.
        pub fn shown(&self) -> Vec<String> {
            self.open.iter().flat_map(|open| open.acts.iter().map(|act| act.label(&open.target))).collect()
        }
    }

    #[test]
    fn offers_what_the_file_has() {
        let target = |history: Option<&str>, blame| Target { path: "a".into(), folder: false, history: history.map(String::from), blame, discard: None, ignore: false, patch: false, difftool: None };
        assert_eq!(acts(&target(Some("a"), true)), [Act::History, Act::Blame, Act::Copy]);
        assert_eq!(acts(&target(Some("old"), false)), [Act::History, Act::Copy]);
        assert_eq!(acts(&target(None, false)), [Act::Copy]);
        assert_eq!(acts(&Target { discard: Some("Delete it"), ..target(None, false) }), [Act::Copy, Act::Discard]);
        // Not tracked: ignored by its path, and by its extension when it has one.
        let new = Target { path: "logs/out.log".into(), ignore: true, discard: Some("Delete it"), ..target(None, true) };
        assert_eq!(acts(&new), [Act::Blame, Act::Copy, Act::Ignore, Act::IgnoreExtension, Act::Discard]);
        assert_eq!((Act::Ignore.pattern(&new), Act::IgnoreExtension.label(&new)), (Some("/logs/out.log".into()), "Ignore all *.log files".into()));
        assert_eq!(acts(&Target { path: "Makefile".into(), ..new.clone() }), [Act::Blame, Act::Copy, Act::Ignore, Act::Discard]);
        // A file with a diff of text, not a folder.
        assert_eq!(acts(&Target { patch: true, ..target(None, false) }), [Act::Copy, Act::CopyPatch]);
        assert_eq!(acts(&Target { patch: true, folder: true, ..target(None, false) }), [Act::Copy]);
        // With a diff tool, after the blame.
        let tool = Target { difftool: Some("meld".into()), ..target(None, true) };
        assert_eq!((acts(&tool), Act::DiffTool.label(&tool)), (vec![Act::Blame, Act::DiffTool, Act::Copy], "Open in meld".into()));
        let folder = Target { path: "logs".into(), folder: true, ..new };
        assert_eq!((Act::Ignore.label(&folder), Act::Ignore.pattern(&folder)), ("Ignore folder".into(), Some("/logs/".into())));
    }
}
