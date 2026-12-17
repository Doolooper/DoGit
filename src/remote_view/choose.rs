//! The dialog that asks where to push: the remote, the branch there, and
//! whether to follow it. What there is to choose is in `push_to.rs`.

use gpui::{ClickEvent, Context, MouseDownEvent, ScrollHandle, Window, div, prelude::*};

use super::{Ended, Remote};
use crate::keys::{Cancel, Confirm, Down, NextList, Up};
use crate::look::pt;
use crate::parts;
use crate::push_to::{Places, PushTo};
use crate::remote::RemoteOp;
use crate::theme::{Theme, color};

/// The branch there is in `Remote::there`.
pub(super) struct Choosing {
    places: Places,
    /// The place in `places.remotes`.
    at: usize,
    pub follow: bool,
    scroll: ScrollHandle,
}

impl Choosing {
    #[cfg(test)]
    pub fn remote(&self) -> &str {
        &self.places.remotes[self.at]
    }
}

impl Remote {
    /// Ask where to push the current branch.
    pub fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.changes.read(cx).status().and_then(|status| status.branch.clone()) else { return };
        if self.running.is_some() {
            return;
        }
        let path = self.path.clone();
        let job = cx.background_spawn(async move { Places::read(&path, &branch) });
        let focused = window.focused(cx);
        self.reading = cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            this.update_in(cx, |this, window, cx| {
                match read {
                    // Something else was opened or started meanwhile.
                    Ok(_) if window.focused(cx) != focused || this.running.is_some() => return,
                    Ok(places) => {
                        let (at, there) = places.start.clone();
                        this.there.update(cx, |field, cx| {
                            field.set_text(&there, cx);
                            field.take_focus(window, cx);
                        });
                        this.asking = None;
                        this.choosing = Some(Choosing { at, follow: !places.has_upstream(), places, scroll: ScrollHandle::new() });
                    }
                    Err(error) => {
                        this.refused = None;
                        this.last = Some(("Push", Ended::Failed(parts::git_said(&format!("{error:#}")))));
                    }
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// The push that is chosen, or what is wrong with the name.
    fn chosen_push(&self, choosing: &Choosing, cx: &Context<Self>) -> Result<PushTo, &'static str> {
        choosing.places.push(choosing.at, self.there.read(cx).text().trim(), choosing.follow)
    }

    /// Setting the upstream waits until no other git command runs.
    fn can_push_to(&self, push: &PushTo, cx: &Context<Self>) -> bool {
        !(push.follow && self.changes.read(cx).is_busy())
    }

    fn push_there(&mut self, cx: &mut Context<Self>) {
        let Some(push) = self.choosing.as_ref().and_then(|choosing| self.chosen_push(choosing, cx).ok()) else { return };
        if self.can_push_to(&push, cx) {
            self.start(RemoteOp::PushTo(push), cx);
        }
    }

    fn choose_remote(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(choosing) = &mut self.choosing
            && at < choosing.places.remotes.len()
        {
            choosing.at = at;
            choosing.scroll.scroll_to_item(at);
            cx.notify();
        }
    }

    fn step_remote(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(at) = self.choosing.as_ref().and_then(|choosing| choosing.at.checked_add_signed(by)) {
            self.choose_remote(at, cx);
        }
    }

    fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        if let Some(choosing) = &mut self.choosing {
            choosing.follow = !choosing.follow;
            cx.notify();
        }
    }

    pub(super) fn choice(&self, choosing: &Choosing, theme: &'static Theme, window: &Window, cx: &mut Context<Self>) -> gpui::Deferred {
        let Choosing { places, at, follow, scroll } = choosing;
        let name = self.there.read(cx).text().trim().to_string();
        let push = self.chosen_push(choosing, cx);
        let ready = push.as_ref().is_ok_and(|push| self.can_push_to(push, cx));
        let weak = color(theme.weak);
        let says = match &push {
            Ok(_) => div().text_color(weak).child(places.about(*at, &name)),
            Err(problem) => div().text_color(color(theme.palette.modified)).child(*problem),
        };
        let remotes = places.remotes.iter().enumerate().map(|(i, remote)| {
            parts::choice(i, remote.clone(), i == *at, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.choose_remote(i, cx)))
                .debug_selector(|| format!("push-remote-{remote}"))
        });
        let is_upstream = places.is_upstream(*at, &name);
        let follow = parts::check("follow", "Follow it: pull from there and push there from now on", *follow || is_upstream, !is_upstream, theme)
            .when(!is_upstream, |el| el.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_follow(cx))))
            .debug_selector(|| "follow".into())
            .tooltip(parts::tip("Tab"));
        let panel = parts::dialog_panel(format!("Push {}", places.branch), theme)
            .key_context("Dialog PushTo")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.push_there(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close_open(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step_remote(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step_remote(1, cx)))
            .on_action(cx.listener(|this, _: &NextList, _, cx| this.toggle_follow(cx)))
            .child(div().text_color(weak).child("To the remote"))
            .child(div().id("remotes").max_h(pt(150.0)).overflow_y_scroll().track_scroll(scroll).children(remotes.collect::<Vec<_>>()))
            .child(div().text_color(weak).child("and the branch there"))
            .child(self.there.clone())
            .child(says)
            .child(div().flex().child(follow))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("cancel", "Cancel", true, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_open(cx))))
                    .child(
                        parts::button("confirm", "Push", ready, theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.push_there(cx)))
                            .debug_selector(|| "confirm-push".into()),
                    ),
            );
        let close = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_open(cx));
        parts::over_window(panel, close, window)
    }
}
