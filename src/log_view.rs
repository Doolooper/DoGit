//! The Show log window: the entries of the error log (`errlog.rs`), newest
//! first, with what failed, when, and what it said.

use gpui::{
    App, ClickEvent, ClipboardItem, Context, EventEmitter, FocusHandle, FontWeight, MouseDownEvent, Pixels, ScrollHandle, SharedString, Window, div, prelude::*, px,
};

use crate::errlog::{self, Entry};
use crate::keys::{Cancel, Confirm, Down, First, Last, PageDown, PageUp, Up};
use crate::look::{self, pt};
use crate::parts;
use crate::parts::WithScrollbar;
use crate::shortcut_list::Closed;
use crate::theme::{Theme, color};

/// How far an arrow key scrolls.
const LINE: f32 = 40.0;

pub struct LogView {
    focus: FocusHandle,
    open: bool,
    /// The entries once read, or why they could not be.
    entries: Option<Result<Vec<Entry>, String>>,
    /// Said under the list: copied, or the folder could not be opened.
    note: Option<String>,
    scroll: ScrollHandle,
    places: look::Places,
}

impl EventEmitter<Closed> for LogView {}

impl LogView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle(), open: false, entries: None, note: None, scroll: ScrollHandle::new(), places: look::Places::new(cx) }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open it, and read the log in the background.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(None, window, cx);
        let job = cx.background_spawn(async move { errlog::read().map_err(|error| format!("Could not read the log: {error}")) });
        cx.spawn(async move |this, cx| {
            let entries = job.await;
            this.update(cx, |this, cx| {
                this.entries = Some(entries);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Open it with these entries, or with none read yet.
    pub fn show(&mut self, entries: Option<Vec<Entry>>, window: &mut Window, cx: &mut Context<Self>) {
        (self.open, self.entries, self.note) = (true, entries.map(Ok), None);
        self.scroll.set_offset(Default::default());
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.open) {
            self.entries = None;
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

    /// Every entry shown, as text, for a bug report.
    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(Ok(entries)) = &self.entries {
            let text: Vec<String> = entries.iter().map(|e| format!("{}  {}\n{}", e.time, e.what, e.message)).collect();
            cx.write_to_clipboard(ClipboardItem::new_string(text.join("\n\n")));
            self.note = Some("Copied".into());
            cx.notify();
        }
    }

    fn open_folder(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = errlog::open_folder() {
            self.note = Some(format!("Could not open the log folder: {error}"));
            cx.notify();
        }
    }
}

fn entry_row(i: usize, entry: &Entry, theme: &Theme, cx: &App) -> gpui::Div {
    div()
        .debug_selector(move || format!("log-{i}"))
        .flex()
        .flex_col()
        .gap_1()
        .py_2()
        .border_b_1()
        .border_color(color(theme.line))
        .child(
            div()
                .flex()
                .justify_between()
                .gap_4()
                .child(div().min_w_0().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(entry.what.clone())))
                .child(div().flex_shrink_0().text_color(color(theme.weak)).child(SharedString::from(entry.time.clone()))),
        )
        .when(!entry.message.is_empty(), |el| {
            el.child(div().font(look::code_font(cx)).text_size(look::code_size(cx)).text_color(color(theme.weak)).child(SharedString::from(entry.message.clone())))
        })
}

impl Render for LogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        let theme = Theme::of(window, cx);
        self.places.keep([self.scroll.clone()], cx);
        let weak = color(theme.weak);
        let body = match &self.entries {
            None => div().py_2().text_color(weak).child("Reading the log…"),
            Some(Err(error)) => div().py_2().text_color(color(theme.palette.deleted)).child(error.clone()),
            Some(Ok(entries)) if entries.is_empty() => div().py_2().text_color(weak).child("Nothing went wrong yet: failed git commands and crashes are written here."),
            Some(Ok(entries)) => div().children(entries.iter().enumerate().map(|(i, entry)| entry_row(i, entry, theme, cx))),
        };
        let rows = div()
            .id("log")
            .max_h(window.viewport_size().height * 0.8 - look::scaled(130.0, cx))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .pr_4()
            .child(body);
        let about = match &self.note {
            Some(note) => note.clone(),
            None => format!("The newest first, at most {}", errlog::SHOWN),
        };
        let can_copy = matches!(&self.entries, Some(Ok(entries)) if !entries.is_empty());
        let panel = parts::dialog_panel("Log", theme)
            .w(pt(680.0))
            .debug_selector(|| "log-window".into())
            .child(div().relative().child(rows).scrollbar("log-bar", &self.scroll, theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().text_size(pt(12.0)).text_color(weak).child(about))
                    .child(parts::button("copy-log", "Copy", can_copy, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy(cx))))
                    .when(errlog::folder().is_some(), |el| {
                        el.child(parts::button("log-folder", "Open log folder", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_folder(cx))))
                    })
                    .child(parts::button("close-log", "Close", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))),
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
