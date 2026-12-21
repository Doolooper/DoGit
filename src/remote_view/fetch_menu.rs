//! The menu under the arrow beside Fetch: the ways to fetch with their git
//! commands, and each remote when there are several. A choice runs once;
//! its pin (or Ctrl+Enter) makes a way the one Fetch runs.

use gpui::{App, ClickEvent, Context, KeyBinding, MouseDownEvent, MouseMoveEvent, Pixels, Point, Window, actions, div, prelude::*};

use super::{FetchEvent, Remote};
use crate::fetching::{self, Fetch};
use crate::icons;
use crate::keys::{Cancel, Confirm, Down, Up, bind};
use crate::look::{self, pt};
use crate::parts;
use crate::remote::RemoteOp;
use crate::theme::{Theme, color};

actions!(fetch_menu, [MakeDefault]);

/// The ids of the buttons of the kinds, which come first.
const PINS: [&str; 4] = ["fetch-pin-0", "fetch-pin-1", "fetch-pin-2", "fetch-pin-3"];

pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    vec![bind("secondary-enter", MakeDefault, "FetchMenu", cx)]
}

pub(super) struct FetchMenu {
    items: Vec<Fetch>,
    /// The row the arrow keys are on.
    at: usize,
    position: Point<Pixels>,
}

impl Remote {
    /// Open it under `position`, on the default.
    pub(super) fn open_fetch_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        // In-process and quick: the names are in the repository's config.
        let remotes: Vec<String> = gix::open(&self.path).map(|repo| repo.remote_names().iter().map(|name| name.to_string()).collect()).unwrap_or_default();
        let items = fetching::menu(&remotes);
        let default = Fetch::Kind(look::fetch(cx));
        let at = items.iter().position(|item| *item == default).unwrap_or(0);
        self.close_open(cx);
        self.fetch_menu = Some(FetchMenu { items, at, position });
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Close it; the window gives the keyboard back to its mode.
    pub(super) fn close_fetch_menu(&mut self, cx: &mut Context<Self>) {
        if self.fetch_menu.take().is_some() {
            cx.emit(FetchEvent::MenuClosed);
            cx.notify();
        }
    }

    fn fetch_step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.fetch_menu {
            menu.at = menu.at.saturating_add_signed(by).min(menu.items.len() - 1);
            cx.notify();
        }
    }

    /// Run the chosen way, this once.
    fn fetch_chosen(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.fetch_menu.as_ref().map(|menu| menu.items[menu.at].clone()) else { return };
        self.close_fetch_menu(cx);
        self.start(RemoteOp::Fetch(item), cx);
    }

    /// Make the way on row `i` the one Fetch runs; a single remote cannot be.
    fn make_default(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(Fetch::Kind(kind)) = self.fetch_menu.as_ref().and_then(|menu| menu.items.get(i)) {
            cx.emit(FetchEvent::Default(*kind));
            cx.notify();
        }
    }

    pub(super) fn fetch_menu_panel(&self, menu: &FetchMenu, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> gpui::Deferred {
        let default = Fetch::Kind(look::fetch(cx));
        let weak = color(theme.weak);
        let rows = menu.items.iter().enumerate().map(|(i, item)| {
            // The default's pin is in the accent colour; the others are faint until hovered.
            let side = match item {
                Fetch::Kind(_) => Some(
                    parts::button(PINS[i.min(PINS.len() - 1)], "", true, theme)
                        .icon(icons::PIN)
                        .hue(if *item == default { theme.palette.badge_current } else { theme.weak })
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.make_default(i, cx);
                            // The press takes the keyboard from the menu, after this.
                            cx.defer_in(window, |this, window, cx| this.focus.focus(window, cx));
                        }))
                        .debug_selector(move || format!("fetch-pin-{i}"))
                        .tooltip(parts::tip(if *item == default { "Fetch runs this" } else { "Make this what Fetch runs (Ctrl+Enter)" }))
                        .into_any_element(),
                ),
                // A single remote cannot be the default: room where the pin would be.
                Fetch::Remote(_) => Some(div().w(pt(30.0)).flex_shrink_0().into_any_element()),
            };
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    parts::menu_row(i, &item.label(), &item.command(), i == menu.at, theme)
                        .flex_1()
                        .debug_selector(move || format!("fetch-way-{i}"))
                        .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                            if let Some(menu) = &mut this.fetch_menu
                                && menu.at != i
                            {
                                menu.at = i;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(menu) = &mut this.fetch_menu {
                                menu.at = i;
                            }
                            this.fetch_chosen(cx);
                        })),
                )
                .children(side)
        });
        let hint = div().px_2().pt_1().text_size(pt(11.0)).text_color(weak).child("Enter runs it once; the pin or Ctrl+Enter makes it what Fetch runs");
        let panel = parts::menu_panel(theme)
            .min_w(pt(380.0))
            .debug_selector(|| "fetch-menu".into())
            .children(rows.collect::<Vec<_>>())
            .child(hint)
            .key_context("Dialog FetchMenu")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.fetch_chosen(cx)))
            .on_action(cx.listener(|this, _: &MakeDefault, _, cx| {
                if let Some(at) = this.fetch_menu.as_ref().map(|menu| menu.at) {
                    this.make_default(at, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close_fetch_menu(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.fetch_step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.fetch_step(1, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_fetch_menu(cx));
        parts::menu_over_window(panel, menu.position, outside, window)
    }
}
