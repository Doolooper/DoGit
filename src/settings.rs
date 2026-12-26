//! The config, and the settings menu: the theme, its light and dark colours,
//! the accent, and the files behind them. Applies what the config says about
//! the keys, the zoom and the fonts too. The menu stays open while clicked in,
//! to compare colours in the window behind it.

use std::path::Path;

use gpui::{ClickEvent, Context, Div, EventEmitter, FocusHandle, MouseDownEvent, SharedString, Task, Window, div, point, prelude::*};

use crate::autostart;
use crate::config::{self, CloseToTray, Config};
use crate::fetching::{self, AutoFetch};
use crate::errlog;
use crate::fonts;
use crate::keys::{self, Cancel, Collapse, Confirm, Down, Expand, Up};
use crate::look::{self, pt};
use crate::parts;
use crate::presets::{ACCENTS, Preset};
use crate::shortcuts::Action;
use crate::theme::{self, Theme, color};
use crate::tray;

pub enum SettingsEvent {
    /// The menu closed; the keyboard is free.
    Closed,
    /// The Keyboard shortcuts window was asked for, in its place.
    Shortcuts,
    /// The same for the Log window.
    Log,
    /// The same for the Git commands window.
    GitCommands,
    /// Whether diffs ignore whitespace changed: they are to be read again.
    DiffOptions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Theme,
    /// The colours of light or of dark mode.
    Colours { dark: bool },
    Accent,
    /// Whether code is coloured by language.
    Highlight,
    /// Whether spaces and tabs are drawn as marks.
    Whitespace,
    /// What fetches by itself, and every how many minutes (while it is on).
    AutoFetch,
    AutoFetchEvery,
    /// What closing the window does, where there is a tray.
    Closing,
    /// Whether DoGit starts at sign-in.
    SignIn,
    Shortcuts,
    ConfigFile,
    GitCommands,
    Log,
}

impl Row {
    fn label(self) -> &'static str {
        match self {
            Row::Theme => "Theme",
            Row::Colours { dark: false } => "Light colours",
            Row::Colours { dark: true } => "Dark colours",
            Row::Accent => "Accent",
            Row::Highlight => "Code colours",
            Row::Whitespace => "Show whitespace",
            Row::AutoFetch => "Auto-fetch",
            Row::AutoFetchEvery => "Auto-fetch every",
            Row::Closing => "When closed",
            Row::SignIn => autostart::label(),
            Row::Shortcuts => "Keyboard shortcuts",
            Row::ConfigFile => "Edit config file",
            Row::GitCommands => "Git commands",
            Row::Log => "Show log",
        }
    }
}

type Accent = Option<[u8; 3]>;

/// Whether DoGit starts at sign-in, and what changes that.
struct SignIn {
    enabled: bool,
    set: Box<dyn Fn(bool) -> Result<(), String>>,
}

/// What closing the window can do: its name, and more about it.
const CLOSING: [(CloseToTray, &str, &str); 3] = [
    (CloseToTray::Ask, "Ask", "Ask when the window is closed"),
    (CloseToTray::Yes, "Keep running", "Closing the window leaves DoGit in the {place}, ready to open again at once"),
    (CloseToTray::No, "Quit", "Closing the window quits DoGit"),
];

pub struct Settings {
    focus: FocusHandle,
    config: Config,
    has_tray: bool,
    /// Not in the config: the system has it. `None` where it is not offered.
    sign_in: Option<SignIn>,
    /// The row the arrow keys are on, while the menu is open.
    open: Option<Row>,
    /// Why a file or folder could not be opened.
    error: Option<String>,
    /// The `[keys]` that are bound, and what is wrong with them.
    keys: Option<Vec<(String, Vec<String>)>>,
    key_problems: Vec<String>,
    /// The same for the key that brings DoGit forward, which the system may refuse.
    hotkey_problems: Vec<String>,
    /// The fonts last looked for, and what was found.
    wanted_fonts: fonts::Request,
    fonts: fonts::Found,
    finding: Task<()>,
    /// `ignore_whitespace` and `whole_file` as the diffs were read with them.
    diff_options: (bool, bool),
}

impl EventEmitter<SettingsEvent> for Settings {}

impl Settings {
    /// Applies what is in `config` too.
    pub fn new(config: Config, cx: &mut Context<Self>) -> Self {
        let diff_options = (config.ignore_whitespace, config.whole_file);
        let mut this = Self {
            focus: cx.focus_handle(),
            config,
            has_tray: false,
            sign_in: None,
            open: None,
            error: None,
            keys: None,
            key_problems: Vec::new(),
            hotkey_problems: Vec::new(),
            wanted_fonts: fonts::Request::default(),
            fonts: fonts::Found::default(),
            finding: Task::ready(()),
            diff_options,
        };
        this.apply(cx);
        this
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        theme::apply(&self.config, cx);
        if self.keys.as_ref() != Some(&self.config.keys) {
            self.key_problems = keys::apply(&self.config.keys, cx);
            self.keys = Some(self.config.keys.clone());
        }
        let wanted = fonts::Request::of(&self.config);
        if wanted != self.wanted_fonts {
            self.wanted_fonts = wanted.clone();
            let installed = cx.text_system().clone();
            let job = cx.background_spawn(async move { wanted.find(&installed) });
            self.finding = cx.spawn(async move |this, cx| {
                let found = job.await;
                this.update(cx, |this, cx| {
                    this.fonts = found;
                    this.apply_look(cx);
                })
                .ok();
            });
        }
        self.apply_look(cx);
        if self.diff_options != (self.config.ignore_whitespace, self.config.whole_file) {
            self.diff_options = (self.config.ignore_whitespace, self.config.whole_file);
            cx.emit(SettingsEvent::DiffOptions);
        }
    }

    /// Ignore changes of whitespace in diffs, or show them again.
    pub fn set_ignore_whitespace(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(|config| config.set_ignore_whitespace(on), cx);
    }

    /// Show the whole file in diffs, or only the lines around the changes.
    pub fn set_whole_file(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(|config| config.set_whole_file(on), cx);
    }

    /// Draw diffs side by side, or as one column.
    pub fn set_fetch(&mut self, kind: crate::fetching::FetchKind, cx: &mut Context<Self>) {
        self.change(|config| config.set_fetch(kind), cx);
    }

    pub fn set_side_by_side(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(|config| config.set_side_by_side(on), cx);
    }

    /// Wrap the long lines of diffs, or scroll sideways to their ends.
    pub fn set_word_wrap(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(|config| config.set_word_wrap(on), cx);
    }

    pub fn set_dock_git_commands(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(|config| config.set_dock_git_commands(on), cx);
    }

    /// The sizes, and the fonts found so far.
    fn apply_look(&self, cx: &mut Context<Self>) {
        look::apply(&self.config, self.fonts.ui.clone(), self.fonts.code.clone(), cx);
        cx.notify();
    }

    /// Change the zoom by `steps` of a tenth, or go back to 1.0 without.
    pub fn zoom(&mut self, steps: Option<f32>, cx: &mut Context<Self>) {
        self.change(
            |config| {
                let zoom = steps.map_or(1.0, |steps| config.zoom + steps / 10.0);
                config.set_zoom((zoom * 10.0).round() / 10.0);
            },
            cx,
        );
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// What in the config file could not be used.
    pub fn problems(&self) -> Vec<String> {
        [&self.config.problems, &self.key_problems, &self.hotkey_problems, &self.fonts.problems].into_iter().flatten().cloned().collect()
    }

    pub fn set_hotkey_problems(&mut self, problems: Vec<String>, cx: &mut Context<Self>) {
        self.hotkey_problems = problems;
        cx.notify();
    }

    /// Why the file could not be opened.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The config file.
    pub fn file(&self) -> Option<&Path> {
        self.config.path()
    }

    /// Open the config file in the user's editor. False if it failed.
    pub fn edit_file(&mut self, _: &mut Context<Self>) -> bool {
        let opened = match self.config.path() {
            Some(file) => config::open_in_editor(file).map_err(|error| format!("Could not open the config file: {error}")),
            None => Err("There is no settings folder.".into()),
        };
        self.error = opened.err();
        self.error.is_none()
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
            cx.emit(SettingsEvent::Closed);
            cx.notify();
        }
    }

    /// Read the config file again if it was changed elsewhere.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.config.reload_if_changed() {
            self.apply(cx);
        }
    }

    fn change(&mut self, act: impl FnOnce(&mut Config), cx: &mut Context<Self>) {
        // Or a change made elsewhere would be written over.
        self.config.reload_if_changed();
        act(&mut self.config);
        self.apply(cx);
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

    pub fn set_tray(&mut self, has_tray: bool, cx: &mut Context<Self>) {
        self.has_tray = has_tray;
        cx.notify();
    }

    /// What closing the window does, as the file says now.
    pub fn close_to_tray(&mut self, cx: &mut Context<Self>) -> CloseToTray {
        self.refresh(cx);
        self.config.close_to_tray
    }

    pub fn set_close_to_tray(&mut self, choice: CloseToTray, cx: &mut Context<Self>) {
        self.change(|config| config.set_close_to_tray(choice), cx);
    }

    /// Show whether DoGit starts at sign-in, to be changed with `set`.
    pub fn offer_sign_in(&mut self, enabled: bool, set: impl Fn(bool) -> Result<(), String> + 'static, cx: &mut Context<Self>) {
        self.sign_in = Some(SignIn { enabled, set: Box::new(set) });
        cx.notify();
    }

    fn set_sign_in(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(sign_in) = self.sign_in.as_mut().filter(|sign_in| sign_in.enabled != enabled) else { return };
        match (sign_in.set)(enabled) {
            Ok(()) => {
                sign_in.enabled = enabled;
                self.error = None;
            }
            Err(error) => self.error = Some(format!("Could not change \"{}\": {error}", autostart::label())),
        }
        cx.notify();
    }

    /// The rows with choices, above the line.
    fn choice_rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Theme, Row::Colours { dark: false }, Row::Colours { dark: true }, Row::Accent, Row::Highlight, Row::Whitespace];
        rows.extend(self.has_tray.then_some(Row::Closing));
        rows.extend(self.sign_in.is_some().then_some(Row::SignIn));
        rows.push(Row::AutoFetch);
        rows.extend((self.config.auto_fetch != AutoFetch::Off).then_some(Row::AutoFetchEvery));
        rows
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = self.choice_rows();
        rows.extend([Row::Shortcuts, Row::ConfigFile, Row::GitCommands]);
        rows.extend(errlog::folder().map(|_| Row::Log));
        rows
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.rows();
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
            Some(Row::Closing) => {
                if let Some((choice, ..)) = next(&CLOSING, &CLOSING.into_iter().find(|(choice, ..)| *choice == self.config.close_to_tray).unwrap_or(CLOSING[0]), by) {
                    self.set_close_to_tray(choice, cx);
                }
            }
            Some(Row::SignIn) => self.set_sign_in(by > 0, cx),
            Some(Row::Highlight) => self.change(|config| config.set_highlight(by > 0), cx),
            Some(Row::Whitespace) => self.change(|config| config.set_show_whitespace(by > 0), cx),
            Some(Row::AutoFetch) => {
                if let Some(auto) = next(&AutoFetch::ALL, &self.config.auto_fetch, by) {
                    self.change(|config| config.set_auto_fetch(auto), cx);
                }
            }
            Some(Row::AutoFetchEvery) => {
                if let Some(minutes) = next(&fetching::minute_choices(self.config.auto_fetch_minutes), &self.config.auto_fetch_minutes, by) {
                    self.change(|config| config.set_auto_fetch_minutes(minutes), cx);
                }
            }
            Some(Row::Shortcuts | Row::ConfigFile | Row::GitCommands | Row::Log) | None => {}
        }
    }

    /// Enter: open the window, file or folder the keys are on; on a choice, which is made already, close.
    fn confirm(&mut self, cx: &mut Context<Self>) {
        match self.open {
            Some(Row::Shortcuts) => {
                self.open = None;
                cx.emit(SettingsEvent::Shortcuts);
            }
            Some(Row::ConfigFile) => {
                if self.edit_file(cx) {
                    self.close(cx);
                }
            }
            Some(Row::Log) => {
                self.open = None;
                cx.emit(SettingsEvent::Log);
            }
            Some(Row::GitCommands) => {
                self.open = None;
                cx.emit(SettingsEvent::GitCommands);
            }
            _ => self.close(cx),
        }
        cx.notify();
    }

    fn choices(&self, row: Row, theme: &'static Theme, cx: &mut Context<Self>) -> Div {
        let list = div().flex().items_center();
        let option = |name: SharedString, on: bool| {
            let hover = color(theme.hover);
            div()
                // Rows have the same names, as Off and On: the row tells them apart.
                .id(gpui::SharedString::from(format!("{row:?}-{name}")))
                .px_2()
                .py(pt(2.0))
                .rounded(pt(4.0))
                .border_1()
                .border_color(color(theme.line))
                .map(|el| if on { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                .child(name)
        };
        match row {
            Row::Theme => list.gap_1().children(config::Theme::ALL.map(|choice| {
                option(choice.name().into(), self.config.theme == choice)
                    .debug_selector(|| format!("theme-{}", choice.name()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_theme(choice, cx)))
            })),
            // Each in its own colours.
            Row::Colours { dark } => list.gap_2().children(Preset::of_mode(dark).map(|preset| {
                let look = theme::of_preset(preset);
                let swatch = div().w(pt(64.0)).py(pt(2.0)).rounded(pt(4.0)).border_1().border_color(color(look.line)).bg(color(look.panel));
                let mode = if dark { "dark" } else { "light" };
                ring(self.preset(dark) == preset, 6.0, theme)
                    .id(preset.key())
                    .debug_selector(|| format!("colours-{}", preset.key()))
                    .child(swatch.text_center().text_color(color(look.text)).child(preset.name()))
                    .tooltip(parts::tip(format!("{}. Used when the theme is {mode}.", preset.description())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_preset(preset, cx)))
            })),
            Row::Accent => list.gap(pt(2.0)).children(self.accents().into_iter().enumerate().map(|(i, (name, accent))| {
                // Without an accent, what is selected has the preset's own colour.
                let fill = accent.map_or_else(|| theme::own_selection(&self.config, theme), crate::presets::hex);
                let text = accent.map_or(name.to_string(), |accent| format!("{name} {}", config::color_text(accent)));
                ring(self.config.accent == accent, 10.0, theme)
                    .id(("accent", i))
                    .debug_selector(|| format!("accent-{i}"))
                    .child(div().size(pt(14.0)).rounded_full().bg(color(fill)))
                    .tooltip(parts::tip(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_accent(accent, cx)))
            })),
            Row::Closing => list.gap_1().children(CLOSING.map(|(choice, name, about)| {
                option(name.into(), self.config.close_to_tray == choice)
                    .debug_selector(|| format!("closing-{name}"))
                    .tooltip(parts::tip(about.replace("{place}", tray::place())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_close_to_tray(choice, cx)))
            })),
            Row::Highlight => list.gap_1().children([(false, "Off"), (true, "On")].map(|(choice, name)| {
                option(name.into(), self.config.highlight == choice)
                    .debug_selector(|| format!("highlight-{name}"))
                    .when(choice, |el| el.tooltip(parts::tip("Colour keywords, strings and comments in diffs and blame")))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.change(|config| config.set_highlight(choice), cx)))
            })),
            Row::Whitespace => list.gap_1().children([(false, "Off"), (true, "On")].map(|(choice, name)| {
                option(name.into(), self.config.show_whitespace == choice)
                    .debug_selector(|| format!("whitespace-{name}"))
                    .when(choice, |el| el.tooltip(parts::tip("Draw spaces as · and tabs as → in diffs and blame")))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.change(|config| config.set_show_whitespace(choice), cx)))
            })),
            Row::AutoFetch => list.gap_1().children(AutoFetch::ALL.map(|choice| {
                option(choice.label().into(), self.config.auto_fetch == choice)
                    .debug_selector(|| format!("auto-fetch-{}", choice.key()))
                    .tooltip(parts::tip(choice.about()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.change(|config| config.set_auto_fetch(choice), cx)))
            })),
            // The numbers alone, and the unit once: the menu is narrow.
            Row::AutoFetchEvery => list
                .gap_1()
                .children(fetching::minute_choices(self.config.auto_fetch_minutes).into_iter().map(|minutes| {
                    option(minutes.to_string().into(), self.config.auto_fetch_minutes == minutes)
                        .debug_selector(move || format!("auto-fetch-every-{minutes}"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.change(|config| config.set_auto_fetch_minutes(minutes), cx)))
                }))
                .child(div().pl_1().text_color(color(theme.weak)).child("min")),
            Row::SignIn => list.gap_1().children([(false, "Off"), (true, "On")].map(|(choice, name)| {
                option(name.into(), self.sign_in.as_ref().is_some_and(|sign_in| sign_in.enabled == choice))
                    .debug_selector(|| format!("sign-in-{name}"))
                    .when(choice, |el| el.tooltip(parts::tip(format!("Start DoGit in the {} when you sign in, without opening a window", tray::place()))))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_sign_in(choice, cx)))
            })),
            Row::Shortcuts | Row::ConfigFile | Row::GitCommands | Row::Log => list,
        }
    }

    fn row(&self, row: Row, theme: &'static Theme, cx: &mut Context<Self>) -> Div {
        let on = self.open == Some(row);
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(pt(3.0))
            .rounded(pt(4.0))
            .when(on, |el| el.bg(color(theme.hover)))
            .child(div().w(pt(116.0)).flex_shrink_0().text_color(color(theme.weak)).child(row.label()))
            .child(self.choices(row, theme, cx))
    }

    fn problem_lines(&self) -> Vec<String> {
        const SHOWN: usize = 4;
        let problems = self.problems();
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
    div().p(pt(1.5)).rounded(pt(radius)).border(pt(1.5)).border_color(outline).when(!on, |el| el.hover(move |el| el.border_color(color(theme.line))))
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(at) = self.open else { return gpui::Empty.into_any_element() };
        let theme = Theme::of(window, cx);
        let choices: Vec<Div> = self.choice_rows().into_iter().map(|row| self.row(row, theme, cx)).collect();
        let mut files = Vec::new();
        for (i, row) in self.rows().into_iter().skip(choices.len()).enumerate() {
            let (about, hint) = match row {
                Row::ConfigFile => (format!("{}\nAlso has the keys, the zoom and the fonts.", self.file().unwrap_or(Path::new("")).display()), None),
                Row::Log => (format!("Failed git commands and crashes, written to {}", errlog::folder().unwrap_or_default().join(errlog::FILE).display()), None),
                Row::GitCommands => ("What DoGit asked git and what git answered".into(), keys::labels(Action::GitCommands, cx).into_iter().next()),
                _ => ("All actions and their keys".into(), keys::labels(Action::Shortcuts, cx).into_iter().next()),
            };
            files.push(
                parts::menu_item(i, row.label(), &hint.unwrap_or_default(), at == row, true, theme)
                    .debug_selector(|| row.label().into())
                    .tooltip(parts::tip(about))
                    .when(at != row, |el| el.hover(move |el| el.bg(color(theme.hover))))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open = Some(row);
                        this.confirm(cx);
                    })),
            );
        }
        let message = |text: String, hue: u32| div().px_2().py(pt(2.0)).text_size(pt(12.0)).text_color(color(hue)).child(text);
        let problems = self.problem_lines();
        let panel = parts::menu_panel(theme)
            .debug_selector(|| "settings-menu".into())
            .w(pt(382.0))
            .children(choices)
            .child(parts::menu_line(theme))
            .children(files)
            .when(!problems.is_empty(), |el| {
                el.child(parts::menu_line(theme)).child(message("In the config file:".into(), theme.palette.modified)).children(problems.into_iter().map(|line| message(line, theme.palette.modified)))
            })
            .children(self.error.clone().map(|error| message(error, theme.palette.deleted)))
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
        let corner = point(window.viewport_size().width, look::scaled(40.0, cx));
        parts::menu_over_window(panel, corner, outside, window).into_any_element()
    }
}

/// What is beside the gear in the toolbar: the number of problems.
pub fn label(problems: usize) -> String {
    match problems {
        0 => String::new(),
        problems => problems.to_string(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl Settings {
        /// As if the config file said so. Only for the pictures, which a Mac draws.
        #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
        pub fn configure(&mut self, act: impl FnOnce(&mut Config), cx: &mut Context<Self>) {
            self.change(act, cx);
        }

        /// Choose colours, for the pictures of the window.
        pub fn look(&mut self, preset: Preset, accent: Accent, cx: &mut Context<Self>) {
            self.set_theme(config::Theme::Light, cx);
            self.set_preset(preset, cx);
            self.set_accent(accent, cx);
        }
    }
}
