//! The user's config file: `config.toml` in `~/.config/DoGit` (or
//! `$XDG_CONFIG_HOME/DoGit`) on every platform. Created with the defaults
//! and comments when missing; read again when it changes on disk.
//!
//! The file is TOML. To keep dependencies out, only the part of TOML the
//! file needs is read: `[section]` lines, `key = "text"` (or `'text'`, taken
//! as written, for Windows paths), `key = number` and one-line lists
//! `key = ["a", "b"]`, with `#` comments. Anything else is
//! reported as a problem and skipped. When the app changes a value (theme,
//! zoom) it rewrites only that line, so comments and edits stay. As it starts
//! it adds the shortcuts that `[keys]` does not have yet. UI-free.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::fetching::{AUTO_DEFAULT_MINUTES, AUTO_MINUTES, AutoFetch, FetchKind};

use crate::actions::Action;
use crate::presets::Preset;
use crate::shortcuts;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    /// Follow the operating system's light or dark setting.
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn name(self) -> &'static str {
        match self {
            Theme::System => "System",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == value)
    }
}

/// What closing the window does where there is a tray (Windows, macOS).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CloseToTray {
    /// Ask the first time, then remember the answer.
    #[default]
    Ask,
    /// Hide the window; DoGit keeps running in the tray.
    Yes,
    /// Quit.
    No,
}

impl CloseToTray {
    fn literal(self) -> &'static str {
        match self {
            CloseToTray::Ask => "\"ask\"",
            CloseToTray::Yes => "true",
            CloseToTray::No => "false",
        }
    }
}

pub const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;

/// Diff and blame text at zoom 1.0, in points; `code_size` scales the code font from it.
pub const CODE_SIZE: f32 = 12.5;
pub const CODE_SIZE_RANGE: std::ops::RangeInclusive<f32> = 8.0..=24.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub theme: Theme,
    /// The colours of light and of dark mode.
    pub light_theme: Preset,
    pub dark_theme: Preset,
    /// Accent colour for selections and the current branch; `None` keeps the theme's.
    pub accent: Option<[u8; 3]>,
    /// UI scale; 1.0 is actual size.
    pub zoom: f32,
    /// Font for everything but code, and for code: an installed font's
    /// name or a font file's path, as written; `""` for the built-in one.
    pub ui_font: String,
    pub code_font: String,
    /// Size of code text at zoom 1.0, in points.
    pub code_size: f32,
    /// Diffs and blame colour code by language.
    pub highlight: bool,
    /// Spaces and tabs of code are drawn as `·` and `→`.
    pub show_whitespace: bool,
    /// Diffs leave out changes of whitespace, as `git diff -w`.
    pub ignore_whitespace: bool,
    /// Diffs show every line of the file, not only those around the changes.
    pub whole_file: bool,
    /// Diffs show the old file on the left and the new one on the right.
    pub side_by_side: bool,
    /// Long lines of diffs go on in the next row instead of past the edge.
    pub word_wrap: bool,
    /// The Git commands are a panel along the bottom of the window, not a window of their own.
    pub dock_git_commands: bool,
    /// What the Fetch button runs.
    pub fetch: FetchKind,
    /// What fetches by itself, and every how many minutes.
    pub auto_fetch: AutoFetch,
    pub auto_fetch_minutes: u32,
    pub close_to_tray: CloseToTray,
    /// `[keys]` entries as written: action name and its keys.
    pub keys: Vec<(String, Vec<String>)>,
    /// Lines that could not be used, with their line numbers.
    pub problems: Vec<String>,
    /// The file's text, kept so a changed value replaces only its own line.
    text: String,
    file: Option<PathBuf>,
    modified: Option<SystemTime>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            light_theme: Preset::Light,
            dark_theme: Preset::Dark,
            accent: None,
            zoom: 1.0,
            ui_font: String::new(),
            code_font: String::new(),
            code_size: CODE_SIZE,
            highlight: true,
            show_whitespace: false,
            ignore_whitespace: false,
            whole_file: false,
            side_by_side: false,
            word_wrap: false,
            dock_git_commands: false,
            fetch: FetchKind::AllPrune,
            auto_fetch: AutoFetch::Off,
            auto_fetch_minutes: AUTO_DEFAULT_MINUTES,
            close_to_tray: CloseToTray::Ask, keys: Vec::new(),
            problems: Vec::new(),
            text: String::new(),
            file: None,
            modified: None,
        }
    }
}

/// `$XDG_CONFIG_HOME/DoGit`, else `~/.config/DoGit`.
pub fn config_dir() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    env("XDG_CONFIG_HOME")
        .or_else(|| env("HOME").or_else(|| env("USERPROFILE")).map(|home| home.join(".config")))
        .map(|dir| dir.join("DoGit"))
}

impl Config {
    /// Read `config.toml`, creating it with the defaults if it is missing.
    pub fn load() -> Self {
        let Some(file) = config_dir().map(|dir| dir.join("config.toml")) else {
            return Self::from_text(&default_text(Theme::System, cfg!(target_os = "macos")));
        };
        if !file.exists() {
            // Keep a theme chosen before the config file existed (settings.txt, step 10).
            let theme = crate::repos::settings_dir().map_or(Theme::System, |dir| old_theme(&dir.join("settings.txt")));
            write_file(&file, &default_text(theme, cfg!(target_os = "macos")));
        }
        let mut config = Self::load_file(file);
        config.add_missing_keys(cfg!(target_os = "macos"));
        config
    }

    /// Write the actions that `[keys]` does not have to the file: those that
    /// came with a newer DoGit. A default key that the user gave to another
    /// action is left to that.
    fn add_missing_keys(&mut self, mac: bool) {
        if let (Some(file), Some(text)) = (&self.file, with_missing_keys(&self.text, &self.keys, mac)) {
            write_file(file, &text);
            *self = Self::load_file(file.clone());
        }
    }

    pub fn load_file(file: PathBuf) -> Self {
        let modified = modified(&file);
        let mut config = match std::fs::read_to_string(&file) {
            Ok(text) => Self::from_text(&text),
            Err(err) => Self { problems: vec![format!("{}: {err}", file.display())], ..Self::default() },
        };
        config.file = Some(file);
        config.modified = modified;
        config
    }

    pub fn path(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Read the file again if it changed on disk since it was read. Returns whether it did.
    pub fn reload_if_changed(&mut self) -> bool {
        let Some(file) = self.file.clone() else {
            return false;
        };
        if modified(&file) == self.modified {
            return false;
        }
        *self = Self::load_file(file);
        true
    }

    pub fn from_text(text: &str) -> Self {
        let mut config = Self { text: text.to_string(), ..Self::default() };
        let mut section = String::new();
        for (n, raw) in text.lines().enumerate() {
            let line_no = n + 1;
            let line = strip_comment(raw).trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_string();
                continue;
            }
            let problem = |what: String| format!("line {line_no}: {what}");
            let Some((key, value)) = line.split_once('=') else {
                config.problems.push(problem(format!("expected key = value, found \"{line}\"")));
                continue;
            };
            let key = key.trim().trim_matches('"');
            let value = match parse_value(value.trim()) {
                Ok(v) => v,
                Err(err) => {
                    config.problems.push(problem(format!("{key}: {err}")));
                    continue;
                }
            };
            match (section.as_str(), key, value) {
                ("general", "theme", Value::Text(t)) => match Theme::parse(&t) {
                    Some(theme) => config.theme = theme,
                    None => config.problems.push(problem(format!("theme: \"{t}\" is not system, light or dark"))),
                },
                ("general", key @ ("light_theme" | "dark_theme"), Value::Text(t)) => {
                    let dark = key == "dark_theme";
                    match Preset::parse(&t).filter(|p| p.is_dark() == dark) {
                        Some(preset) if dark => config.dark_theme = preset,
                        Some(preset) => config.light_theme = preset,
                        None => config.problems.push(problem(format!("{key}: \"{t}\" is not {}", preset_list(dark)))),
                    }
                }
                ("general", key @ ("light_theme" | "dark_theme"), _) => {
                    config.problems.push(problem(format!("{key}: in quotes, {}", preset_list(key == "dark_theme"))));
                }
                ("general", "ui_font", Value::Text(t)) => config.ui_font = t.trim().to_string(),
                ("general", "code_font", Value::Text(t)) => config.code_font = t.trim().to_string(),
                ("general", key @ ("ui_font" | "code_font"), _) => {
                    config.problems.push(problem(format!("{key}: a font name or file in quotes, like \"Inter\"")));
                }
                ("general", "code_size", Value::Number(n)) if CODE_SIZE_RANGE.contains(&(n as f32)) => config.code_size = n as f32,
                ("general", "code_size", _) => config.problems.push(problem("code_size: a number from 8 to 24".to_string())),
                ("general", "accent", Value::Text(t)) => match parse_color(&t) {
                    Some(accent) => config.accent = accent,
                    None => config.problems.push(problem(format!("accent: \"{t}\" is not a colour like \"#2f6fd6\", or \"\""))),
                },
                ("general", "accent", _) => config.problems.push(problem("accent: a colour in quotes, like \"#2f6fd6\"".to_string())),
                ("general", "highlight", Value::Bool(on)) => config.highlight = on,
                ("general", "highlight", _) => config.problems.push(problem("highlight: true or false".to_string())),
                ("general", "show_whitespace", Value::Bool(on)) => config.show_whitespace = on,
                ("general", "ignore_whitespace", Value::Bool(on)) => config.ignore_whitespace = on,
                ("general", "whole_file", Value::Bool(on)) => config.whole_file = on,
                ("general", "side_by_side", Value::Bool(on)) => config.side_by_side = on,
                ("general", "word_wrap", Value::Bool(on)) => config.word_wrap = on,
                ("general", "dock_git_commands", Value::Bool(on)) => config.dock_git_commands = on,
                ("general", "fetch", Value::Text(t)) if FetchKind::from_key(&t).is_some() => config.fetch = FetchKind::from_key(&t).unwrap_or_default(),
                ("general", "auto_fetch", Value::Text(t)) if AutoFetch::from_key(&t).is_some() => config.auto_fetch = AutoFetch::from_key(&t).unwrap_or_default(),
                ("general", "auto_fetch", _) => config.problems.push(problem("auto_fetch: \"off\", \"current\" or \"all\"".to_string())),
                ("general", "auto_fetch_minutes", Value::Number(n)) if n.fract() == 0.0 && AUTO_MINUTES.contains(&(n as u32)) => config.auto_fetch_minutes = n as u32,
                ("general", "auto_fetch_minutes", _) => config.problems.push(problem(format!("auto_fetch_minutes: a whole number from {} to {}", AUTO_MINUTES.start(), AUTO_MINUTES.end()))),
                ("general", "fetch", _) => config.problems.push(problem("fetch: \"current\", \"all\", \"all-prune\" or \"all-prune-tags\"".to_string())),
                ("general", key @ ("show_whitespace" | "ignore_whitespace" | "whole_file" | "side_by_side" | "word_wrap" | "dock_git_commands"), _) => config.problems.push(problem(format!("{key}: true or false"))),
                ("general", "zoom", Value::Number(z)) if ZOOM_RANGE.contains(&(z as f32)) => config.zoom = z as f32,
                ("general", "zoom", _) => config.problems.push(problem("zoom: a number from 0.5 to 3.0".to_string())),
                ("general", "close_to_tray", Value::Bool(yes)) => config.close_to_tray = if yes { CloseToTray::Yes } else { CloseToTray::No },
                ("general", "close_to_tray", Value::Text(t)) if t == "ask" => config.close_to_tray = CloseToTray::Ask,
                ("general", "close_to_tray", _) => config.problems.push(problem("close_to_tray: true, false or \"ask\"".to_string())),
                ("keys", name, Value::Text(t)) => config.keys.push((name.to_string(), vec![t])),
                ("keys", name, Value::List(list)) => config.keys.push((name.to_string(), list)),
                ("keys", name, Value::Number(_) | Value::Bool(_)) => config.problems.push(problem(format!("{name}: keys are text, like \"Cmd+B\""))),
                (section, key, _) => config.problems.push(problem(format!("unknown setting {key} in [{section}]"))),
            }
        }
        config
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.set_value("general", "theme", &format!("\"{}\"", theme.key()));
        }
    }

    /// Use `preset` for its mode (light or dark).
    pub fn set_preset(&mut self, preset: Preset) {
        let (slot, key) = if preset.is_dark() { (&mut self.dark_theme, "dark_theme") } else { (&mut self.light_theme, "light_theme") };
        if *slot != preset {
            *slot = preset;
            self.set_value("general", key, &format!("\"{}\"", preset.key()));
        }
    }

    pub fn set_accent(&mut self, accent: Option<[u8; 3]>) {
        if self.accent != accent {
            self.accent = accent;
            self.set_value("general", "accent", &format!("\"{}\"", accent.map_or(String::new(), color_text)));
        }
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
        if self.zoom != zoom {
            self.zoom = zoom;
            self.set_value("general", "zoom", &format!("{zoom:.2}"));
        }
    }

    pub fn set_highlight(&mut self, on: bool) {
        if self.highlight != on {
            self.highlight = on;
            self.set_value("general", "highlight", if on { "true" } else { "false" });
        }
    }

    pub fn set_show_whitespace(&mut self, on: bool) {
        if self.show_whitespace != on {
            self.show_whitespace = on;
            self.set_value("general", "show_whitespace", if on { "true" } else { "false" });
        }
    }

    pub fn set_ignore_whitespace(&mut self, on: bool) {
        if self.ignore_whitespace != on {
            self.ignore_whitespace = on;
            self.set_value("general", "ignore_whitespace", if on { "true" } else { "false" });
        }
    }

    pub fn set_whole_file(&mut self, on: bool) {
        if self.whole_file != on {
            self.whole_file = on;
            self.set_value("general", "whole_file", if on { "true" } else { "false" });
        }
    }

    pub fn set_fetch(&mut self, kind: FetchKind) {
        if self.fetch != kind {
            self.fetch = kind;
            self.set_value("general", "fetch", &format!("\"{}\"", kind.key()));
        }
    }

    pub fn set_side_by_side(&mut self, on: bool) {
        if self.side_by_side != on {
            self.side_by_side = on;
            self.set_value("general", "side_by_side", if on { "true" } else { "false" });
        }
    }

    pub fn set_word_wrap(&mut self, on: bool) {
        if self.word_wrap != on {
            self.word_wrap = on;
            self.set_value("general", "word_wrap", if on { "true" } else { "false" });
        }
    }

    pub fn set_auto_fetch(&mut self, auto: AutoFetch) {
        if self.auto_fetch != auto {
            self.auto_fetch = auto;
            self.set_value("general", "auto_fetch", &format!("\"{}\"", auto.key()));
        }
    }

    pub fn set_auto_fetch_minutes(&mut self, minutes: u32) {
        let minutes = minutes.clamp(*AUTO_MINUTES.start(), *AUTO_MINUTES.end());
        if self.auto_fetch_minutes != minutes {
            self.auto_fetch_minutes = minutes;
            self.set_value("general", "auto_fetch_minutes", &minutes.to_string());
        }
    }

    pub fn set_dock_git_commands(&mut self, on: bool) {
        if self.dock_git_commands != on {
            self.dock_git_commands = on;
            self.set_value("general", "dock_git_commands", if on { "true" } else { "false" });
        }
    }

    pub fn set_close_to_tray(&mut self, value: CloseToTray) {
        if self.close_to_tray != value {
            self.close_to_tray = value;
            self.set_value("general", "close_to_tray", value.literal());
        }
    }

    fn set_value(&mut self, section: &str, key: &str, literal: &str) {
        self.text = replace_value(&self.text, section, key, literal);
        if let Some(file) = &self.file {
            write_file(file, &self.text);
            self.modified = modified(file);
        }
    }
}

#[derive(Debug, PartialEq)]
enum Value {
    Text(String),
    Number(f64),
    Bool(bool),
    List(Vec<String>),
}

fn parse_value(value: &str) -> Result<Value, String> {
    if let Some(body) = value.strip_prefix('\'') {
        let (text, rest) = body.split_once('\'').ok_or("text in quotes is not closed")?;
        if !rest.trim().is_empty() {
            return Err(format!("unexpected \"{}\" after the text", rest.trim()));
        }
        return Ok(Value::Text(text.to_string()));
    }
    if value.starts_with('"') {
        let (text, rest) = parse_string(value)?;
        if !rest.trim().is_empty() {
            return Err(format!("unexpected \"{}\" after the text", rest.trim()));
        }
        return Ok(Value::Text(text));
    }
    if let Some(inner) = value.strip_prefix('[') {
        let mut items = Vec::new();
        let mut rest = inner.trim_start();
        loop {
            if let Some(after) = rest.strip_prefix(']') {
                if !after.trim().is_empty() {
                    return Err("unexpected text after ]".to_string());
                }
                return Ok(Value::List(items));
            }
            if rest.is_empty() {
                return Err("a list must end with ] on the same line".to_string());
            }
            let (item, after) = parse_string(rest)?;
            items.push(item);
            rest = after.trim_start();
            rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        }
    }
    match value {
        "true" => return Ok(Value::Bool(true)),
        "false" => return Ok(Value::Bool(false)),
        _ => {}
    }
    value.parse::<f64>().map(Value::Number).map_err(|_| format!("cannot read \"{value}\"; put text in quotes"))
}

/// The presets of light or dark mode, for messages: `"light" or "paper"`.
fn preset_list(dark: bool) -> String {
    Preset::of_mode(dark).map(|p| format!("\"{}\"", p.key())).collect::<Vec<_>>().join(" or ")
}

/// `#rrggbb` or `#rgb` (the `#` optional) as a colour; `""` as no colour.
fn parse_color(text: &str) -> Option<Option<[u8; 3]>> {
    let hex = text.trim();
    if hex.is_empty() {
        return Some(None);
    }
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).unwrap_or(0);
    match hex.len() {
        3 => Some(Some([digit(0) * 17, digit(1) * 17, digit(2) * 17])),
        6 => Some(Some([digit(0) * 16 + digit(1), digit(2) * 16 + digit(3), digit(4) * 16 + digit(5)])),
        _ => None,
    }
}

/// A colour as `#rrggbb`.
pub fn color_text([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// A `"…"` string at the start of `text` (with `\"` and `\\`), and what follows it.
fn parse_string(text: &str) -> Result<(String, &str), String> {
    let body = text.strip_prefix('"').ok_or_else(|| format!("expected text in quotes, found \"{text}\""))?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, &body[i + 1..])),
            '\\' => match chars.next() {
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                _ => return Err("only \\\" and \\\\ are understood inside quotes".to_string()),
            },
            c => out.push(c),
        }
    }
    Err("text in quotes is not closed".to_string())
}

/// The line without a `#` comment; a `#` inside quotes is kept.
fn strip_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut in_literal = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            '\\' if in_quotes && !escaped => {
                escaped = true;
                continue;
            }
            '"' if !escaped && !in_literal => in_quotes = !in_quotes,
            '\'' if !in_quotes => in_literal = !in_literal,
            '#' if !in_quotes && !in_literal => return &line[..i],
            _ => {}
        }
        escaped = false;
    }
    line
}

/// `text` with `key = literal` in `[section]`: the existing line replaced,
/// or a new line added under the section (and the section added if missing).
fn replace_value(text: &str, section: &str, key: &str, literal: &str) -> String {
    let new_line = format!("{key} = {literal}");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut current = String::new();
    let mut header = None;
    for (i, line) in lines.iter().enumerate() {
        let bare = strip_comment(line).trim();
        if let Some(name) = bare.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = name.trim().to_string();
            if current == section {
                header = Some(i);
            }
            continue;
        }
        if current == section && bare.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            lines[i] = new_line;
            return lines.join("\n") + "\n";
        }
    }
    match header {
        Some(i) => lines.insert(i + 1, new_line),
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[{section}]"));
            lines.push(new_line);
        }
    }
    lines.join("\n") + "\n"
}

/// The line of `action` in `[keys]`, its `=` after `width` characters.
fn key_line(action: Action, keys: &[String], width: usize) -> String {
    let value = match keys {
        [one] => format!("\"{one}\""),
        many => format!("[{}]", many.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ")),
    };
    format!("{:<width$} = {:<24} # {}", action.name(), value, action.description())
}

/// `text` with a line for each action that has none in `[keys]`, after the
/// one that comes before it; the other lines stay as they are. `None` when
/// none is missing, or when there is no `[keys]`: that file is kept short.
/// `entries` are the keys read from `text`.
fn with_missing_keys(text: &str, entries: &[(String, Vec<String>)], mac: bool) -> Option<String> {
    let name_of = |line: &str| Some(strip_comment(line).split_once('=')?.0.trim().trim_matches('"').to_string());
    let is_header = |line: &str| strip_comment(line).trim().starts_with('[') && name_of(line).is_none();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let header = lines.iter().position(|line| strip_comment(line).trim().strip_prefix('[').and_then(|l| l.strip_suffix(']')).is_some_and(|name| name.trim() == "keys"))?;
    let mut end = lines[header + 1..].iter().position(|line| is_header(line)).map_or(lines.len(), |i| header + 1 + i);
    // Under the comments about all of them, and in line with the first.
    let mut next = (header + 1..end).find(|&i| !lines[i].trim_start().starts_with('#')).unwrap_or(end);
    let width = (header + 1..end).find(|&i| name_of(&lines[i]).is_some()).and_then(|i| lines[i].find('=')).map_or(0, |at| at.saturating_sub(1));
    let mut added = false;
    for action in Action::ALL {
        // Also one that could not be read: it is there to be put right.
        if let Some(at) = (header + 1..end).find(|&i| name_of(&lines[i]).as_deref() == Some(action.name())) {
            next = at + 1;
            continue;
        }
        lines.insert(next, key_line(action, &shortcuts::free_defaults(action, entries, mac), width));
        (next, end, added) = (next + 1, end + 1, true);
    }
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    added.then(|| lines.join(ending) + ending)
}

/// The new config file: every setting with its default and a comment.
pub fn default_text(theme: Theme, mac: bool) -> String {
    let mut out = String::from(
        "# DoGit settings. DoGit reads this file again when its window comes to the\n\
         # front, so changes apply without a restart. Delete a line to get its\n\
         # default back; the keyboard shortcuts window (F1) lists any problems.\n\
         \n\
         [general]\n\
         # \"system\" follows the operating system; or \"light\" or \"dark\".\n",
    );
    out += &format!("theme = \"{}\"\n", theme.key());
    out += "# Colours of the light and the dark theme: light_theme \"light\" or \"paper\"\n\
            # (warm); dark_theme \"dark\" or \"dim\" (softer blue-gray).\n\
            light_theme = \"light\"\ndark_theme = \"dark\"\n";
    out += "# Accent colour for selections, outlines and the current-branch badge,\n\
            # like \"#2f6fd6\"; \"\" keeps the theme's own. It is made lighter or darker\n\
            # to stay readable.\naccent = \"\"\n";
    out += "# Size of everything; 1.0 is actual size (0.5 to 3.0).\nzoom = 1.0\n";
    out += "# Fonts: an installed font's name, like \"Inter\" or \"JetBrains Mono\", or the\n\
            # path of a .ttf, .otf or .ttc file (on Windows in single quotes, like\n\
            # 'C:\\Fonts\\x.ttf'); \"\" for the built-in font. ui_font is for everything\n\
            # but code; code_font for diffs, blame and commit hashes.\n\
            ui_font = \"\"\ncode_font = \"\"\n\
            # Size of code text in points at zoom 1.0 (8 to 24).\ncode_size = 12.5\n";
    out += "# Colour code in diffs and blame by its language: keywords, strings, comments.\nhighlight = true\n";
    out += "# Draw spaces and tabs of code as · and →.\nshow_whitespace = false\n";
    out += "# Leave changes of whitespace out of diffs, as git diff -w.\nignore_whitespace = false\n";
    out += "# Show the whole file in diffs, not only the lines around the changes.\nwhole_file = false\n";
    out += "# Show diffs side by side: the old file on the left, the new one on the right.\nside_by_side = false\n";
    out += "# Wrap long lines in diffs instead of scrolling sideways.\nword_wrap = false\n";
    out += "# Show the Git commands (View → Git Commands…) as a panel along the bottom\n\
            # of the window instead of a window of their own.\ndock_git_commands = false\n";
    out += "# What Fetch runs: \"current\" (git fetch), \"all\" (--all), \"all-prune\"\n\
            # (--all --prune) or \"all-prune-tags\" (--all --prune --tags).\nfetch = \"all-prune\"\n";
    out += "# Fetch by itself, never pruning: \"off\", \"current\" (git fetch --no-prune)\n\
            # or \"all\" (git fetch --all --no-prune), every auto_fetch_minutes (1 to 120).\n\
            auto_fetch = \"off\"\nauto_fetch_minutes = 10\n";
    out += "# Closing the window keeps DoGit running in the tray (Windows) or menu bar\n\
            # (macOS): \"ask\" the first time, then true or false. Linux always quits.\n\
            close_to_tray = \"ask\"\n\n[keys]\n";
    out += "# Modifiers: Cmd, Ctrl, Alt (Option) and Shift, joined with +, e.g. \"Cmd+Shift+F\".\n\
            # Cmd is the Command key on macOS and Ctrl on Windows and Linux; Ctrl is\n\
            # always the Control key. Several keys: [\"F5\", \"Cmd+R\"]; none: [].\n\
            # Arrows, Page Up/Down, Home/End and Tab move around lists and are fixed.\n";
    let width = Action::ALL.iter().map(|a| a.name().len()).max().unwrap_or(0);
    for action in Action::ALL {
        out += &(key_line(action, &action.default_keys(mac), width) + "\n");
    }
    out
}

/// The theme saved in `settings.txt` before this file existed.
fn old_theme(file: &Path) -> Theme {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().find_map(|l| l.strip_prefix("theme\t")).and_then(|v| Theme::parse(v.trim_end_matches('\r'))).unwrap_or_default()
}

fn modified(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// Write to a temporary file, then rename, so a crash never leaves half a file.
fn write_file(file: &Path, text: &str) {
    // One that is a link, to a folder of dotfiles, stays one.
    let real = file.canonicalize();
    let file = real.as_deref().unwrap_or(file);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = file.with_extension("toml.tmp");
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Open `file` in the user's text editor.
pub fn open_in_editor(file: &Path) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-t");
        c
    } else if cfg!(windows) {
        std::process::Command::new("notepad")
    } else {
        std::process::Command::new("xdg-open")
    };
    command.arg(file).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_reads_back_without_problems() {
        for mac in [true, false] {
            let config = Config::from_text(&default_text(Theme::Dark, mac));
            assert!(config.problems.is_empty(), "{:?}", config.problems);
            assert_eq!(config.theme, Theme::Dark);
            assert_eq!(config.zoom, 1.0);
            assert_eq!(config.keys.len(), Action::ALL.len());
        }
        let pc = default_text(Theme::System, false);
        assert!(pc.contains("\"Ctrl+Shift+F\"") && !pc.contains("Cmd+B\""));
        assert!(default_text(Theme::System, true).contains("reload            = [\"F5\", \"Cmd+R\"]"));
    }

    #[test]
    fn reads_values_lists_and_comments() {
        let text = "[general]\ntheme = \"light\" # bright\nzoom = 1.25\n\n[keys]\nreload = [\"F5\", \"Cmd+R\",]\nfetch = \"Cmd+#\"\ncommit = []\n";
        let config = Config::from_text(text);
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert_eq!(config.theme, Theme::Light);
        assert_eq!(config.zoom, 1.25);
        assert_eq!(
            config.keys,
            vec![
                ("reload".to_string(), vec!["F5".to_string(), "Cmd+R".to_string()]),
                ("fetch".to_string(), vec!["Cmd+#".to_string()]),
                ("commit".to_string(), vec![]),
            ]
        );
    }

    #[test]
    fn reports_problems_with_line_numbers() {
        let text = "[general]\ntheme = \"purple\"\nzoom = 9\nfont = 3\n[keys]\nfetch = Cmd+F\npull = [\"Cmd+L\"\njunk\n";
        let config = Config::from_text(text);
        assert_eq!(config.theme, Theme::System);
        assert_eq!(config.zoom, 1.0);
        let lines: Vec<&str> = config.problems.iter().map(|p| p.split(':').next().unwrap()).collect();
        assert_eq!(lines, vec!["line 2", "line 3", "line 4", "line 6", "line 7", "line 8"], "{:?}", config.problems);
    }

    #[test]
    fn reads_and_writes_the_accent() {
        let read = |value: &str| Config::from_text(&format!("[general]\naccent = {value}\n"));
        assert_eq!(read("\"#2f6fd6\"").accent, Some([0x2f, 0x6f, 0xd6]));
        assert_eq!(read("\"E01B24\"").accent, Some([0xe0, 0x1b, 0x24]));
        assert_eq!(read("\"#0f8\"").accent, Some([0x00, 0xff, 0x88]));
        assert_eq!(read("\"\"").accent, None);
        for bad in ["\"#12345\"", "\"blue\"", "\"#ééé\"", "3"] {
            let config = read(bad);
            assert_eq!((config.accent, config.problems.len()), (None, 1), "{bad}");
        }
        let mut config = Config::from_text(&default_text(Theme::System, true));
        assert_eq!(config.accent, None);
        config.set_accent(Some([0xe0, 0x1b, 0x24]));
        assert!(config.text.contains("accent = \"#e01b24\"\n"));
        assert_eq!(Config::from_text(&config.text).accent, Some([0xe0, 0x1b, 0x24]));
        config.set_accent(None);
        assert!(config.text.contains("accent = \"\"\n"));
    }

    #[test]
    fn reads_and_writes_theme_presets() {
        let config = Config::from_text("[general]\nlight_theme = \"paper\"\ndark_theme = \"dim\"\n");
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert_eq!((config.light_theme, config.dark_theme), (Preset::Paper, Preset::Dim));
        // A dark preset is not a light theme, and the other way round.
        let wrong = Config::from_text("[general]\nlight_theme = \"dim\"\ndark_theme = \"paper\"\nlight_theme = 2\n");
        assert_eq!((wrong.light_theme, wrong.dark_theme), (Preset::Light, Preset::Dark));
        assert_eq!(wrong.problems.len(), 3, "{:?}", wrong.problems);
        assert!(wrong.problems[0].contains("\"light\" or \"paper\""), "{:?}", wrong.problems);

        let mut config = Config::from_text(&default_text(Theme::System, false));
        assert_eq!((config.light_theme, config.dark_theme), (Preset::Light, Preset::Dark));
        config.set_preset(Preset::Dim);
        config.set_preset(Preset::Paper);
        assert!(config.text.contains("\nlight_theme = \"paper\"\ndark_theme = \"dim\"\n"), "{}", config.text);
        let again = Config::from_text(&config.text);
        assert_eq!((again.light_theme, again.dark_theme), (Preset::Paper, Preset::Dim));
    }

    #[test]
    fn reads_fonts_and_code_size() {
        let text = "[general]\nui_font = \" Inter \"\ncode_font = 'C:\\Fonts\\Mono #2.ttf' # mine\ncode_size = 14\n";
        let config = Config::from_text(text);
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert_eq!(config.ui_font, "Inter");
        assert_eq!(config.code_font, "C:\\Fonts\\Mono #2.ttf");
        assert_eq!(config.code_size, 14.0);
        let defaults = Config::from_text(&default_text(Theme::System, true));
        assert_eq!((defaults.ui_font.as_str(), defaults.code_font.as_str(), defaults.code_size), ("", "", CODE_SIZE));
        for bad in ["code_size = 30", "code_size = \"big\"", "ui_font = 3", "code_font = 'open", "ui_font = 'a' b"] {
            let config = Config::from_text(&format!("[general]\n{bad}\n"));
            assert_eq!(config.problems.len(), 1, "{bad}: {:?}", config.problems);
            assert_eq!((config.ui_font.as_str(), config.code_font.as_str(), config.code_size), ("", "", CODE_SIZE), "{bad}");
        }
    }

    #[test]
    fn close_to_tray_reads_and_writes() {
        let read = |v: &str| Config::from_text(&format!("[general]\nclose_to_tray = {v}\n"));
        assert_eq!(read("true").close_to_tray, CloseToTray::Yes);
        assert_eq!(read("false").close_to_tray, CloseToTray::No);
        assert_eq!(read("\"ask\"").close_to_tray, CloseToTray::Ask);
        assert_eq!(read("\"yes\"").problems.len(), 1);
        assert_eq!(Config::from_text("[keys]\nfetch = true\n").problems.len(), 1);
        let mut config = Config::from_text(&default_text(Theme::System, true));
        assert_eq!(config.close_to_tray, CloseToTray::Ask);
        config.set_close_to_tray(CloseToTray::Yes);
        assert!(config.text.contains("\nclose_to_tray = true\n"), "{}", config.text);
        assert_eq!(Config::from_text(&config.text).close_to_tray, CloseToTray::Yes);
    }

    #[test]
    fn auto_fetch_reads_and_writes() {
        let read = |text: &str| Config::from_text(&format!("[general]\n{text}\n"));
        assert_eq!(read("auto_fetch = \"all\"").auto_fetch, AutoFetch::All);
        assert_eq!(read("auto_fetch_minutes = 3").auto_fetch_minutes, 3);
        for wrong in ["auto_fetch = \"all-prune\"", "auto_fetch = true", "auto_fetch_minutes = 0", "auto_fetch_minutes = 121", "auto_fetch_minutes = 2.5"] {
            assert_eq!(read(wrong).problems.len(), 1, "{wrong}");
        }
        let mut config = Config::from_text(&default_text(Theme::System, true));
        assert_eq!((config.auto_fetch, config.auto_fetch_minutes), (AutoFetch::Off, 10));
        config.set_auto_fetch(AutoFetch::Current);
        config.set_auto_fetch_minutes(500);
        assert!(config.text.contains("\nauto_fetch = \"current\"\nauto_fetch_minutes = 120\n"), "{}", config.text);
        let again = Config::from_text(&config.text);
        assert_eq!((again.auto_fetch, again.auto_fetch_minutes), (AutoFetch::Current, 120));
    }

    #[test]
    fn changing_a_value_keeps_the_rest_of_the_file() {
        let text = "# mine\n[general]\ntheme = \"dark\"  # keep me? no, the line is replaced\n\n[keys]\nfetch = \"Cmd+G\" # mine\n";
        let replaced = replace_value(text, "general", "theme", "\"light\"");
        assert_eq!(replaced, "# mine\n[general]\ntheme = \"light\"\n\n[keys]\nfetch = \"Cmd+G\" # mine\n");
        let added = replace_value(&replaced, "general", "zoom", "1.10");
        assert!(added.contains("[general]\nzoom = 1.10\ntheme = \"light\""));
        let new_section = replace_value("[keys]\n", "general", "zoom", "2.00");
        assert_eq!(new_section, "[keys]\n\n[general]\nzoom = 2.00\n");
    }

    #[test]
    fn adds_the_shortcuts_an_older_file_does_not_have() {
        let missing = |text: &str| with_missing_keys(text, &Config::from_text(text).keys, false);
        let full = default_text(Theme::System, false);
        assert_eq!(missing(&full), None);
        // Whichever are gone come back to where they were.
        let old: Vec<&str> = full.lines().filter(|line| !["open_repo ", "menu ", "blame ", "quit "].iter().any(|name| line.starts_with(name))).collect();
        let old = old.join("\n") + "\n";
        assert_eq!(missing(&old).as_deref(), Some(full.as_str()));
        assert_eq!(missing(&old.replace('\n', "\r\n")), Some(full.replace('\n', "\r\n")));

        // What the user wrote stays, also what cannot be read, and what is after it.
        let text = "[keys]\n# mine\nfetch = \"Ctrl+M\" # my key\npull = Ctrl+L\ncommit = []\n\n[general]\nblame = 1\nzoom = 1.5\n";
        let new = missing(text).unwrap();
        for line in text.lines() {
            assert!(new.lines().any(|l| l == line), "{line}");
        }
        let config = Config::from_text(&new);
        assert_eq!((config.zoom, config.keys.len()), (1.5, Action::ALL.len() - 1), "pull cannot be read");
        assert_eq!(new.lines().filter(|l| l.starts_with("pull")).count(), 1);
        // Its key is the user's for another action: it has none, and nothing clashes.
        let keys = |name: &str| config.keys.iter().find(|(n, _)| n == name).unwrap().1.clone();
        assert_eq!((keys("message"), keys("fetch"), keys("blame")), (vec![], vec!["Ctrl+M".to_string()], vec!["Ctrl+Alt+L".to_string()]));
        let (_, problems) = shortcuts::Keymap::new(&config.keys, false);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(missing(&new), None, "only once");

        // Without the section nothing is written.
        assert_eq!(missing("[general]\nzoom = 1.5\n"), None);
        assert_eq!(missing(""), None);
    }

    #[test]
    fn missing_shortcuts_are_saved_to_the_file() {
        let tmp = crate::worktree::tests_support::temp_dir();
        let file = tmp.0.join("config.toml");
        std::fs::write(&file, "[keys]\nfetch = \"Ctrl+G\"\n").unwrap();
        let mut config = Config::load_file(file.clone());
        config.add_missing_keys(false);
        assert_eq!(config.keys.len(), Action::ALL.len());
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert!(!config.reload_if_changed(), "own writes are not changes");
        assert!(std::fs::read_to_string(&file).unwrap().contains("fetch = \"Ctrl+G\"\n"));
    }

    #[test]
    fn creates_saves_and_notices_changes() {
        let tmp = crate::worktree::tests_support::temp_dir();
        let file = tmp.0.join("DoGit").join("config.toml");
        write_file(&file, &default_text(Theme::System, true));
        let mut config = Config::load_file(file.clone());
        config.set_theme(Theme::Light);
        config.set_zoom(1.5);
        assert!(!config.reload_if_changed(), "own writes are not changes");
        let again = Config::load_file(file.clone());
        assert_eq!((again.theme, again.zoom), (Theme::Light, 1.5));
        assert!(again.problems.is_empty(), "{:?}", again.problems);

        // An edit made outside the app is picked up.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let edited = std::fs::read_to_string(&file).unwrap().replace("theme = \"light\"", "theme = \"dark\"");
        std::fs::write(&file, edited).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(2);
        let _ = std::fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(later));
        assert!(config.reload_if_changed());
        assert_eq!(config.theme, Theme::Dark);
    }

    #[test]
    fn migrates_the_old_theme() {
        let tmp = crate::worktree::tests_support::temp_dir();
        let old = tmp.0.join("settings.txt");
        std::fs::write(&old, "theme\tdark\n").unwrap();
        assert_eq!(old_theme(&old), Theme::Dark);
        assert_eq!(old_theme(&tmp.0.join("missing.txt")), Theme::System);
    }
}
