//! What is asked before stashing, in the Changes and the Stashes mode: a
//! message and what to take. The dialog around it is the mode's.

use std::path::Path;

use gpui::{App, ClickEvent, Div, Entity, SharedString, Window, div, prelude::*};

use crate::field::Field;
use crate::parts;
use crate::stash::{self, Include};
use crate::theme::Theme;
use crate::worktree::WorkingStatus;

pub struct StashForm {
    message: Entity<Field>,
    include: Include,
}

impl StashForm {
    pub fn new(cx: &mut App) -> Self {
        Self { message: cx.new(|cx| Field::new("Message (optional)", false, cx)), include: Include::Tracked }
    }

    /// Start again, with the keyboard in the message.
    pub fn open(&mut self, status: &WorkingStatus, window: &mut Window, cx: &mut App) {
        self.include = Include::fitting(status);
        self.message.update(cx, |message, cx| {
            message.clear(cx);
            message.take_focus(window, cx);
        });
    }

    pub fn choose(&mut self, include: Include) {
        self.include = include;
    }

    /// Choose the option `by` further down.
    pub fn step(&mut self, by: isize) {
        let at = Include::ALL.iter().position(|option| *option == self.include).unwrap_or(0);
        self.include = Include::ALL[at.saturating_add_signed(by).min(Include::ALL.len() - 1)];
    }

    /// The git command for what is asked now.
    pub fn push(&self, cx: &App) -> impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static {
        let (message, include) = (self.message.read(cx).text().to_string(), self.include);
        move |repo| stash::push(repo, &message, include)
    }

    /// `pick` is called with the option that is clicked.
    pub fn draw(&self, theme: &'static Theme, pick: impl Fn(Include, &mut Window, &mut App) + Clone + 'static) -> Div {
        let options = Include::ALL.into_iter().enumerate().map(|(i, option)| {
            let pick = pick.clone();
            parts::choice(i, SharedString::from(option.label()), option == self.include, theme)
                .on_click(move |_: &ClickEvent, window, cx| pick(option, window, cx))
        });
        div().flex().flex_col().gap_2().child(self.message.clone()).child(div().children(options))
    }
}
