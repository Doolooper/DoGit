//! The settings menu: the theme, its light and dark colours, the accent, and
//! the files behind them. It shares `config.toml` with the egui app and
//! stays open while clicked in, to compare colours in the window behind it.

use gpui::{ClickEvent, Context, Div, EventEmitter, FocusHandle, MouseDownEvent, Window, div, point, prelude::*, px};

use crate::config::{self, Config};
use crate::errlog;
use crate::keys::{Cancel, Collapse, Confirm, Down, Expand, Up};
use crate::parts;
use crate::presets::{ACCENTS, Preset};
use crate::theme::{self, Theme, color};

/// The menu closed; the keyboard is free.
pub struct Closed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Theme,
    /// The colours of light or of dark mode.
    Colours { dark: bool },
    Accent,
    ConfigFile,
    LogFolder,
}

impl Row {
    const CHOICES: [Row; 4] = [Row::Theme, Row::Colours { dark: false }, Row::Colours { dark: true }, Row::Accent];

    fn label(self) -> &'static str {
        match self {
            Row::Theme => "Theme",
            Row::Colours { dark: false } => "Light colours",
            Row::Colours { dark: true } => "Dark colours",
            Row::Accent => "Accent",
            Row::ConfigFile => "Edit config file",
            Row::LogFolder => "Open log folder",
        }
    }
}

type Accent = Option<[u8; 3]>;

pub struct Settings {
    focus: FocusHandle,
    config: Config,
    /// The row the arrow keys are on, while the menu is open.
    open: Option<Row>,
    /// Why a file or folder could not be opened.
    error: Option<String>,
}

impl EventEmitter<Closed> for Settings {}

impl Settings {
    /// Applies the colours in `config` too.
    pub fn new(config: Config, cx: &mut Context<Self>) -> Self {
        theme::apply(&config, cx);
        Self { focus: cx.focus_handle(), config, open: None, error: None }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Lines of the config file that could not be used.
    pub fn problems(&self) -> usize {
        self.config.problems.len()
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.open = Some(Row::Theme);
        self.error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.emit(Closed);
            cx.notify();
        }
    }

    /// Read the config file again if it was changed elsewhere.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.config.reload_if_changed() {
            theme::apply(&self.config, cx);
            cx.notify();
        }
    }

    fn change(&mut self, act: impl FnOnce(&mut Config), cx: &mut Context<Self>) {
        // Or a change made elsewhere would be written over.
        self.config.reload_if_changed();
        act(&mut self.config);
        theme::apply(&self.config, cx);
        cx.notify();
    }

    fn set_theme(&mut self, theme: config::Theme, cx: &mut Context<Self>) {
        self.change(|config| config.set_theme(theme), cx);
    }

    /// Use `preset` for its mode. A fixed theme changes to that mode, so the choice shows.
    fn set_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        self.change(
            |config| {
                config.set_preset(preset);
                if config.theme != config::Theme::System {
                    config.set_theme(if preset.is_dark() { config::Theme::Dark } else { config::Theme::Light });
                }
            },
            cx,
        );
    }

    fn set_accent(&mut self, accent: Accent, cx: &mut Context<Self>) {
        self.change(|config| config.set_accent(accent), cx);
    }

    fn preset(&self, dark: bool) -> Preset {
        if dark { self.config.dark_theme } else { self.config.light_theme }
    }

    /// The theme's own, the ones offered, and one from the config file that is none of them.
    fn accents(&self) -> Vec<(&'static str, Accent)> {
        let custom = self.config.accent.filter(|accent| !ACCENTS.iter().any(|(_, offered)| offered == accent));
        let offered = ACCENTS.iter().map(|&(name, accent)| (name, Some(accent)));
        let custom = custom.map(|accent| ("From the config file", Some(accent)));
        std::iter::once(("The theme's own", None)).chain(offered).chain(custom).collect()
    }

    fn rows() -> Vec<Row> {
        let mut rows = Row::CHOICES.to_vec();
        rows.push(Row::ConfigFile);
        rows.extend(errlog::folder().map(|_| Row::LogFolder));
        rows
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = Self::rows();
        self.open = self.open.map(|row| {
            let at = rows.iter().position(|&other| other == row).unwrap_or(0);
            rows[at.saturating_add_signed(by).min(rows.len() - 1)]
        });
        cx.notify();
    }

    /// Take the next choice of the row the keys are on.
    fn turn(&mut self, by: isize, cx: &mut Context<Self>) {
        fn next<T: Clone + PartialEq>(all: &[T], now: &T, by: isize) -> Option<T> {
            let at = all.iter().position(|one| one == now)?;
            all.get(at.checked_add_signed(by)?).cloned()
        }
        match self.open {
            Some(Row::Theme) => {
                if let Some(theme) = next(&config::Theme::ALL, &self.config.theme, by) {
                    self.set_theme(theme, cx);
                }
            }
            Some(Row::Colours { dark }) => {
                let presets: Vec<Preset> = Preset::of_mode(dark).collect();
                if let Some(preset) = next(&presets, &self.preset(dark), by) {
                    self.set_preset(preset, cx);
                }
            }
            Some(Row::Accent) => {
                let accents: Vec<Accent> = self.accents().into_iter().map(|(_, accent)| accent).collect();
                if let Some(accent) = next(&accents, &self.config.accent, by) {
                    self.set_accent(accent, cx);
                }
            }
            Some(Row::ConfigFile | Row::LogFolder) | None => {}
        }
    }

    /// Enter: open the file or folder the keys are on; on a choice, which is made already, close.
    fn confirm(&mut self, cx: &mut Context<Self>) {
        let opened = match self.open {
            Some(Row::ConfigFile) => match self.config.path() {
                Some(file) => config::open_in_editor(file).map_err(|error| format!("Could not open the config file: {error}")),
                None => Err("There is no settings folder.".into()),
            },
            Some(Row::LogFolder) => errlog::open_folder().map_err(|error| format!("Could not open the log folder: {error}")),
            _ => Ok(()),
        };
        match opened {
            Ok(()) => self.close(cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn choices(&self, row: Row, theme: &'static Theme, cx: &mut Context<Self>) -> Div {
        let list = div().flex().items_center();
        match row {
            Row::Theme => list.gap_1().children(config::Theme::ALL.map(|choice| {
                let (on, hover) = (self.config.theme == choice, color(theme.hover));
                div()
                    .id(choice.name())
                    .debug_selector(|| format!("theme-{}", choice.name()))
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(color(theme.line))
                    .map(|el| if on { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                    .child(choice.name())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_theme(choice, cx)))
            })),
            // Each in its own colours.
            Row::Colours { dark } => list.gap_2().children(Preset::of_mode(dark).map(|preset| {
                let look = theme::of_preset(preset);
                let swatch = div().w(px(64.0)).py(px(2.0)).rounded(px(4.0)).border_1().border_color(color(look.line)).bg(color(look.panel));
                let mode = if dark { "dark" } else { "light" };
                ring(self.preset(dark) == preset, 6.0, theme)
                    .id(preset.key())
                    .debug_selector(|| format!("colours-{}", preset.key()))
                    .child(swatch.text_center().text_color(color(look.text)).child(preset.name()))
                    .tooltip(parts::tip(format!("{}. Used when the theme is {mode}.", preset.description())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_preset(preset, cx)))
            })),
            Row::Accent => list.gap(px(2.0)).children(self.accents().into_iter().enumerate().map(|(i, (name, accent))| {
                // Without an accent, what is selected has the preset's own colour.
                let fill = accent.map_or_else(|| theme::own_selection(&self.config, theme), theme::hex);
                let text = accent.map_or(name.to_string(), |accent| format!("{name} {}", config::color_text(accent)));
                ring(self.config.accent == accent, 10.0, theme)
                    .id(("accent", i))
                    .debug_selector(|| format!("accent-{i}"))
                    .child(div().size(px(14.0)).rounded_full().bg(color(fill)))
                    .tooltip(parts::tip(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_accent(accent, cx)))
            })),
            Row::ConfigFile | Row::LogFolder => list,
        }
    }

    fn row(&self, row: Row, theme: &'static Theme, cx: &mut Context<Self>) -> Div {
        let on = self.open == Some(row);
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(3.0))
            .rounded(px(4.0))
            .when(on, |el| el.bg(color(theme.hover)))
            .child(div().w(px(104.0)).flex_shrink_0().text_color(color(theme.weak)).child(row.label()))
            .child(self.choices(row, theme, cx))
    }

    fn problem_lines(&self) -> Vec<String> {
        const SHOWN: usize = 4;
        let problems = &self.config.problems;
        let mut lines: Vec<String> = problems.iter().take(SHOWN).cloned().collect();
        if problems.len() > SHOWN {
            lines.push(format!("and {} more", problems.len() - SHOWN));
        }
        lines
    }
}

/// The outline of a swatch, in the text colour for the one in use.
fn ring(on: bool, radius: f32, theme: &'static Theme) -> Div {
    let outline = if on { color(theme.text) } else { gpui::transparent_black() };
    div().p(px(1.5)).rounded(px(radius)).border(px(1.5)).border_color(outline).when(!on, |el| el.hover(move |el| el.border_color(color(theme.line))))
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(at) = self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let choices = Row::CHOICES.map(|row| self.row(row, theme, cx));
        let mut files = Vec::new();
        for (i, row) in Self::rows().into_iter().skip(Row::CHOICES.len()).enumerate() {
            let about = if row == Row::ConfigFile {
                let path = self.config.path().map_or(String::new(), |path| path.display().to_string());
                format!("{path}\nShared with the egui app. Here only the theme, its colours and the accent are used so far.")
            } else {
                format!("Failed git commands and crashes are written to {}", errlog::folder().unwrap_or_default().join(errlog::FILE).display())
            };
            files.push(
                parts::menu_item(i, row.label(), "", at == row, true, theme)
                    .debug_selector(|| row.label().into())
                    .tooltip(parts::tip(about))
                    .when(at != row, |el| el.hover(move |el| el.bg(color(theme.hover))))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open = Some(row);
                        this.confirm(cx);
                    })),
            );
        }
        let message = |text: String, hue: u32| div().px_2().py(px(2.0)).text_size(px(12.0)).text_color(color(hue)).child(text);
        let problems = self.problem_lines();
        let panel = parts::menu_panel(theme)
            .w(px(370.0))
            .children(choices)
            .child(parts::menu_line(theme))
            .children(files)
            .when(!problems.is_empty(), |el| {
                el.child(parts::menu_line(theme)).child(message("In the config file:".into(), theme.modified)).children(problems.into_iter().map(|line| message(line, theme.modified)))
            })
            .children(self.error.clone().map(|error| message(error, theme.deleted)))
            .key_context("Dialog Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Collapse, _, cx| this.turn(-1, cx)))
            .on_action(cx.listener(|this, _: &Expand, _, cx| this.turn(1, cx)));
        let outside = cx.listener(|this, _: &MouseDownEvent, _, cx| this.close(cx));
        // Below its button, at the right end of the toolbar.
        let corner = point(window.viewport_size().width, px(40.0));
        parts::menu_over_window(panel, corner, outside, window).into_any_element()
    }
}

/// The settings' button in the toolbar, with the number of problems.
pub fn label(problems: usize) -> String {
    match problems {
        0 => "⚙".into(),
        problems => format!("⚙ {problems}"),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl Settings {
        /// Choose colours, for the pictures of the window.
        pub fn look(&mut self, preset: Preset, accent: Accent, cx: &mut Context<Self>) {
            self.set_theme(config::Theme::Light, cx);
            self.set_preset(preset, cx);
            self.set_accent(accent, cx);
        }
    }
}
