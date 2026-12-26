//! The Keyboard shortcuts window: every action with its keys, the fixed keys
//! of lists, and the problems of the config file, where the keys are changed.

use gpui::{
    App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, MouseDownEvent, Pixels, ScrollHandle, SharedString, Window, div, prelude::*, px,
};

use crate::keys::{self, Cancel, Confirm, Down, First, Last, PageDown, PageUp, Up};
use crate::look::{self, pt};
use crate::parts;
use crate::parts::WithScrollbar;
use crate::settings::Settings;
use crate::shortcuts::{self, Action};
use crate::theme::{Theme, color};

/// How far an arrow key scrolls.
const LINE: f32 = 40.0;

/// What the config cannot change.
pub fn fixed() -> Vec<(&'static str, String)> {
    vec![
        ("Previous / next row", "Up / Down".into()),
        ("One screen up / down", "Page Up / Page Down".into()),
        ("First / last row", "Home / End".into()),
        ("Close / open a folder", "Left / Right".into()),
        ("From the history to a commit's files, or from changed files to the diff, and back", "Tab".into()),
        ("With the blame shown: to its lines, and the commit of a line", "Tab, Enter".into()),
        ("A conflicted file in Changes: Resolve menu", "Enter".into()),
        ("In the diff of a changed file: a single line / the whole hunk", "Right / Left".into()),
        ("In a diff or blame: copy the selected text / select all", format!("{} / {}", shortcuts::cmd("C"), shortcuts::cmd("A"))),
        ("In the diff of a changed file: pick more", "Shift+Up / Shift+Down".into()),
        ("In the branch window: new / rename / delete", format!("{} / F2 / Delete", shortcuts::cmd("N"))),
        ("In the stashes: the menu / drop / to the files and back", "Enter / Delete / Tab".into()),
        ("In the commit message: back to the files", "Esc".into()),
        ("Next / previous match, in the search box", "Enter / Shift+Enter".into()),
        ("Settings", shortcuts::cmd(",")),
    ]
}

/// The window closed; the keyboard is free.
pub struct Closed;

pub struct ShortcutList {
    focus: FocusHandle,
    settings: Entity<Settings>,
    open: bool,
    scroll: ScrollHandle,
    places: look::Places,
}

impl EventEmitter<Closed> for ShortcutList {}

impl ShortcutList {
    pub fn new(settings: Entity<Settings>, cx: &mut Context<Self>) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        Self { focus: cx.focus_handle(), settings, open: false, scroll: ScrollHandle::new(), places: look::Places::new(cx) }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        self.scroll.set_offset(Default::default());
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.open) {
            cx.emit(Closed);
            cx.notify();
        }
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

    fn edit(&mut self, cx: &mut Context<Self>) {
        if self.settings.update(cx, Settings::edit_file) {
            self.close(cx);
        } else {
            cx.notify();
        }
    }
}

fn heading(text: &'static str) -> Div {
    div().pt_3().pb_1().font_weight(FontWeight::SEMIBOLD).child(text)
}

fn line(what: &'static str, keys: Vec<String>, theme: &Theme) -> Div {
    let keys = if keys.is_empty() { div().text_color(color(theme.weak)).child("none") } else { div().flex().gap_4().children(keys) };
    div()
        .flex()
        .justify_between()
        .gap_4()
        .py(pt(3.0))
        .border_b_1()
        .border_color(color(theme.line))
        .debug_selector(|| format!("shortcut: {what}"))
        // Wraps when it is long, or it would push the keys out of the row.
        .child(div().min_w_0().debug_selector(|| format!("shortcut-what: {what}")).child(what))
        .child(keys.flex_shrink_0().debug_selector(|| format!("shortcut-keys: {what}")))
}

impl Render for ShortcutList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        let theme = Theme::of(window, cx);
        self.places.keep([self.scroll.clone()], cx);
        let settings = self.settings.read(cx);
        let problems = settings.problems();
        let error = settings.error().map(str::to_owned);
        let path = settings.file().map(|path| path.display().to_string());
        let weak = color(theme.weak);
        let rows = div()
            .id("shortcuts")
            .max_h(window.viewport_size().height * 0.8 - look::scaled(130.0, cx))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .pr_4()
            .children(Action::ALL.map(|action| line(action.description(), keys::labels(action, cx), theme)))
            .child(heading("Always"))
            .children(fixed().into_iter().map(|(what, keys)| line(what, vec![keys], theme)))
            .when(!problems.is_empty(), |el| {
                let problems = problems.into_iter().map(|problem| div().py(pt(2.0)).child(SharedString::from(problem)));
                el.child(heading("Problems in the config file").text_color(color(theme.palette.modified))).children(problems)
            });
        let edit = path.is_some().then(|| parts::button("edit-config", "Edit config file", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.edit(cx))));
        let about = match (error, path) {
            (Some(error), _) => div().text_color(color(theme.palette.deleted)).child(error),
            (None, Some(path)) => div().text_color(weak).child(format!("Change keys in {path}")),
            (None, None) => div(),
        };
        let panel = parts::dialog_panel("Keyboard shortcuts", theme)
            .w(pt(560.0))
            .debug_selector(|| "shortcuts-window".into())
            .child(div().relative().child(rows).scrollbar("shortcuts-bar", &self.scroll, theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(about.flex_1().min_w_0().text_size(pt(12.0)))
                    .children(edit)
                    .child(parts::button("close-shortcuts", "Close", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))),
            )
            .key_context("Dialog ShortcutList")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.close(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.scroll(-look::scaled(LINE, cx), cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.scroll(look::scaled(LINE, cx), cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll(-this.page(cx), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll(this.page(cx), cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.scroll(-this.scroll.max_offset().y, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.scroll(this.scroll.max_offset().y, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close(cx));
        parts::over_window(panel, outside, window).into_any_element()
    }
}
