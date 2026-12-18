//! The interactive rebase window: the commits after the one picked in the
//! history, oldest first, each to keep, squash or fix up into the one above,
//! or drop; moved with Alt+Up and Alt+Down; the selected one's message below,
//! which can be changed. What it does is in `rebasing.rs`.

use std::path::PathBuf;

use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, MouseDownEvent, ScrollHandle, SharedString, Task, Window,
    actions, div, prelude::*,
};

use crate::changes::Changes;
use crate::field::{Changed, Field};
use crate::keys::{Cancel, Confirm, Down, Up, bind};
use crate::look::{self, pt};
use crate::parts;
use crate::rebasing::{Plan, Rebased, Step};
use crate::theme::{Theme, color};

actions!(rebase, [MoveUp, MoveDown, PickIt, SquashIt, FixupIt, DropIt]);

/// Keys of the list of commits; a message being typed has its own.
pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    vec![
        bind("alt-up", MoveUp, "RebaseList", cx),
        bind("alt-down", MoveDown, "RebaseList", cx),
        bind("p", PickIt, "RebaseList", cx),
        bind("s", SquashIt, "RebaseList", cx),
        bind("f", FixupIt, "RebaseList", cx),
        bind("d", DropIt, "RebaseList", cx),
    ]
}

pub enum RebaseEvent {
    /// Closed; the keyboard is free.
    Closed,
    /// It ran: HEAD is at the new commits.
    Done,
    /// It stopped on conflicts: Changes has them.
    Stopped,
}

struct Opened {
    repo: PathBuf,
    changes: Option<Entity<Changes>>,
    /// The plan once read, or why there is none.
    plan: Option<Result<Plan, String>>,
    selected: usize,
    running: bool,
    error: Option<String>,
}

pub struct RebaseView {
    focus: FocusHandle,
    message: Entity<Field>,
    open: Option<Opened>,
    scroll: ScrollHandle,
    job: Task<()>,
}

impl EventEmitter<RebaseEvent> for RebaseView {}

impl RebaseView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| Field::new("Message", true, cx));
        cx.subscribe(&message, |this, field, _: &Changed, cx| {
            let text = field.read(cx).text().to_string();
            if let Some(Opened { plan: Some(Ok(plan)), selected, .. }) = &mut this.open {
                plan.set_message(*selected, &text);
                cx.notify();
            }
        })
        .detach();
        Self { focus: cx.focus_handle(), message, open: None, scroll: ScrollHandle::new(), job: Task::ready(()) }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Open it for the commits after `base`, read in the background.
    pub fn open(&mut self, repo: PathBuf, base: String, changes: Option<Entity<Changes>>, window: &mut Window, cx: &mut Context<Self>) {
        self.open = Some(Opened { repo: repo.clone(), changes, plan: None, selected: 0, running: false, error: None });
        self.message.update(cx, |field, cx| field.clear(cx));
        self.focus.focus(window, cx);
        let job = cx.background_spawn(async move { Plan::read(&repo, &base).map_err(|error| parts::git_said(&format!("{error:#}"))) });
        self.job = cx.spawn(async move |this, cx| {
            let plan = job.await;
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.open {
                    open.plan = Some(plan);
                    this.show_message(cx);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|open| !open.running) && self.open.take().is_some() {
            self.job = Task::ready(());
            cx.emit(RebaseEvent::Closed);
            cx.notify();
        }
    }

    /// The plan, when read and nothing runs.
    fn plan_mut(&mut self) -> Option<(&mut Plan, &mut usize)> {
        match &mut self.open {
            Some(Opened { plan: Some(Ok(plan)), selected, running: false, .. }) => Some((plan, selected)),
            _ => None,
        }
    }

    /// The selected commit's message, in the field.
    fn show_message(&mut self, cx: &mut Context<Self>) {
        let Some(Opened { plan: Some(Ok(plan)), selected, .. }) = &self.open else { return };
        let Some(item) = plan.items.get(*selected) else { return };
        let text = item.new_message.clone().unwrap_or_else(|| item.message.clone());
        self.message.update(cx, |field, cx| field.set_text(&text, cx));
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((plan, selected)) = self.plan_mut() else { return };
        *selected = i.min(plan.items.len().saturating_sub(1));
        let at = *selected;
        self.scroll.scroll_to_item(at);
        self.show_message(cx);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some((_, selected)) = self.plan_mut() else { return };
        let to = selected.saturating_add_signed(by);
        self.select(to, cx);
    }

    fn move_selected(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some((plan, selected)) = self.plan_mut() else { return };
        *selected = plan.move_item(*selected, by);
        let at = *selected;
        self.scroll.scroll_to_item(at);
        cx.notify();
    }

    fn set_step(&mut self, step: Step, cx: &mut Context<Self>) {
        let Some((plan, selected)) = self.plan_mut() else { return };
        plan.set_step(*selected, step);
        cx.notify();
    }

    /// Escape in the message goes back to the list; in the list it closes.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.message.focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
            cx.notify();
        } else {
            self.close(cx);
        }
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(Ok(plan)) = &open.plan else { return };
        if open.running || plan.is_unchanged() || plan.problem().is_some() {
            return;
        }
        if open.changes.as_ref().is_some_and(|changes| !changes.update(cx, |changes, cx| changes.hold(cx))) {
            open.error = Some("Another git command is running; try again when it is done.".into());
            return cx.notify();
        }
        let (plan, repo, changes) = (plan.clone(), open.repo.clone(), open.changes.clone());
        (open.running, open.error) = (true, None);
        let job = cx.background_spawn(async move { plan.run(&repo) });
        self.job = cx.spawn(async move |this, cx| {
            let result = job.await;
            if let Some(changes) = changes {
                changes.update(cx, |changes, cx| changes.release(cx));
            }
            this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                open.running = false;
                match result {
                    Ok(done) => {
                        this.open = None;
                        cx.emit(RebaseEvent::Closed);
                        cx.emit(if done == Rebased::Done { RebaseEvent::Done } else { RebaseEvent::Stopped });
                    }
                    Err(error) => open.error = Some(parts::git_said(&format!("{error:#}"))),
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn list(&self, plan: &Plan, selected: usize, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let code = look::code_font(cx);
        let rows = plan.items.iter().enumerate().map(|(i, item)| {
            let hover = color(theme.hover);
            let dropped = item.step == Step::Drop;
            let step_hue = match item.step {
                Step::Pick => theme.text,
                Step::Squash | Step::Fixup => theme.palette.badge_current,
                Step::Drop => theme.palette.deleted,
            };
            let step = if item.step == Step::Pick && item.new_message.is_some() { "reword" } else { item.step.name() };
            div()
                .id(("rebase-row", i))
                .debug_selector(move || format!("rebase-{i}"))
                .flex()
                .items_center()
                .gap_3()
                .px_2()
                .py(pt(3.0))
                .rounded(pt(4.0))
                .map(|el| if i == selected { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(div().w(pt(56.0)).flex_shrink_0().font(code.clone()).text_size(pt(12.0)).text_color(color(step_hue)).child(step))
                .child(div().flex_shrink_0().font(code.clone()).text_size(pt(12.0)).text_color(color(theme.weak)).child(item.short.clone()))
                .child(parts::cut(("rebase-summary", i), SharedString::from(item.summary().to_string())).flex_1().when(dropped, |el| el.line_through().text_color(color(theme.weak))))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(i, cx);
                    this.focus.focus(window, cx);
                }))
        });
        div()
            .id("rebase-list")
            .max_h(pt(260.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
    }
}

#[cfg(test)]
impl RebaseView {
    /// The rows as the list shows them: step, then summary; the selected one in brackets.
    pub fn shown(&self) -> Vec<String> {
        let Some(Opened { plan: Some(Ok(plan)), selected, .. }) = &self.open else { return Vec::new() };
        let step = |item: &crate::rebasing::Item| if item.step == Step::Pick && item.new_message.is_some() { "reword" } else { item.step.name() };
        let row = |(i, item): (usize, &crate::rebasing::Item)| {
            let text = format!("{} {}", step(item), item.summary());
            if i == *selected { format!("[{text}]") } else { text }
        };
        plan.items.iter().enumerate().map(row).collect()
    }
}

impl Render for RebaseView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let weak = color(theme.weak);
        let (running, error, selected) = (open.running, open.error.clone(), open.selected);
        let title = match &open.plan {
            Some(Ok(plan)) => format!("Interactive rebase of {}", plan.branch.as_deref().unwrap_or("the checked-out commit")),
            _ => "Interactive rebase".into(),
        };
        let mut panel = parts::dialog_panel(title, theme).w(pt(720.0)).debug_selector(|| "rebase-window".into()).key_context("Dialog");
        let mut ready = false;
        match &open.plan {
            None => panel = panel.track_focus(&self.focus).child(div().text_color(weak).child("Reading the commits…")),
            Some(Err(error)) => panel = panel.track_focus(&self.focus).child(div().text_color(color(theme.palette.deleted)).child(error.clone())),
            Some(Ok(plan)) => {
                let plan = plan.clone();
                let intro = format!("The commits after {}, oldest first, are made again in this order. A squash or fixup goes into the commit above it.", plan.base_short);
                let steps = div().flex().gap_2().children(Step::ALL.map(|step| {
                    let (id, label): (&'static str, String) = match step {
                        Step::Pick => ("rebase-pick", "Pick (P)".into()),
                        Step::Squash => ("rebase-squash", "Squash (S)".into()),
                        Step::Fixup => ("rebase-fixup", "Fixup (F)".into()),
                        Step::Drop => ("rebase-drop", "Drop (D)".into()),
                    };
                    parts::button(id, label, !running, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_step(step, cx)))
                }));
                let moves = div()
                    .flex()
                    .gap_2()
                    .child(parts::button("rebase-up", "Move up (Alt+↑)", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_selected(-1, cx))))
                    .child(parts::button("rebase-down", "Move down (Alt+↓)", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_selected(1, cx))));
                let list = div()
                    .key_context("RebaseList")
                    .track_focus(&self.focus)
                    .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
                    .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_selected(-1, cx)))
                    .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_selected(1, cx)))
                    .on_action(cx.listener(|this, _: &PickIt, _, cx| this.set_step(Step::Pick, cx)))
                    .on_action(cx.listener(|this, _: &SquashIt, _, cx| this.set_step(Step::Squash, cx)))
                    .on_action(cx.listener(|this, _: &FixupIt, _, cx| this.set_step(Step::Fixup, cx)))
                    .on_action(cx.listener(|this, _: &DropIt, _, cx| this.set_step(Step::Drop, cx)))
                    .on_action(cx.listener(|this, _: &Confirm, _, cx| this.run(cx)))
                    .child(self.list(&plan, selected, theme, cx));
                let dropped = plan.items.get(selected).is_some_and(|item| item.step == Step::Drop);
                let message = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_size(pt(12.0)).text_color(weak).child(if dropped { "Its message (dropped: it goes)" } else { "Its message: change it to give the commit a new one" }))
                    .child(div().debug_selector(|| "rebase-message".into()).h(pt(96.0)).p_1().border_1().rounded(pt(4.0)).border_color(color(theme.line)).child(self.message.clone()));
                ready = !running && !plan.is_unchanged() && plan.problem().is_none();
                let about = match (&error, plan.problem(), running) {
                    (Some(error), _, _) => div().text_color(color(theme.palette.deleted)).child(error.clone()),
                    (_, _, true) => div().text_color(weak).child("Rebasing…"),
                    (_, Some(problem), _) => div().text_color(color(theme.palette.deleted)).child(problem),
                    _ if plan.is_unchanged() => div().text_color(weak).child("Nothing is changed yet."),
                    _ => div().text_color(weak).child(plan.summary()),
                };
                panel = panel
                    .child(div().text_size(pt(12.0)).text_color(weak).child(intro))
                    .child(list)
                    .child(div().flex().justify_between().gap_2().child(steps).child(moves))
                    .child(message)
                    .child(about.text_size(pt(12.0)));
            }
        }
        let panel = panel
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(parts::button("rebase-cancel", "Cancel", !running, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))))
                    .child(parts::button("rebase-run", "Rebase", ready, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run(cx)))),
            )
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel(window, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close(cx));
        parts::over_window(panel, outside, window).into_any_element()
    }
}
