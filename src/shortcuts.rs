//! Keyboard shortcuts for actions, in one table: the defaults, the names
//! used in `config.toml`, parsing keys such as `Cmd+Shift+F`, the labels
//! shown in tooltips and the overview, and matching key presses.
//!
//! Moving around lists (arrows, Page Up/Down, Home/End, Tab, Enter, Esc) is
//! fixed and lives in `nav.rs`; those keys cannot be bound here.
//!
//! `Cmd` is the Command key on macOS and Ctrl on Windows and Linux, so one
//! config works everywhere; `Ctrl` is always the Control key. Uses egui's
//! key and event types only.

use eframe::egui::{Event, Key, Modifiers};

use crate::icons;

/// An action that can be bound to keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    OpenRepo,
    SwitchBranch,
    History,
    Changes,
    Stashes,
    Reload,
    Fetch,
    Pull,
    Push,
    Stage,
    Unstage,
    StageAll,
    UnstageAll,
    Commit,
    Search,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Shortcuts,
    Quit,
}

/// Where an action listens. Actions in different lists may share a key
/// (Space stages in the unstaged list and unstages in the staged one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Everywhere,
    UnstagedList,
    StagedList,
}

impl Scope {
    fn overlaps(self, other: Scope) -> bool {
        self == Scope::Everywhere || other == Scope::Everywhere || self == other
    }
}

struct Info {
    action: Action,
    name: &'static str,
    description: &'static str,
    scope: Scope,
    /// Default keys, written with `Cmd`; shown as `Ctrl` outside macOS.
    keys: &'static [&'static str],
}

const TABLE: &[Info] = &[
    Info { action: Action::OpenRepo, name: "open_repo", description: "Open or switch repository", scope: Scope::Everywhere, keys: &["Cmd+O"] },
    Info { action: Action::SwitchBranch, name: "switch_branch", description: "Switch branch", scope: Scope::Everywhere, keys: &["Cmd+B"] },
    Info { action: Action::History, name: "history", description: "History", scope: Scope::Everywhere, keys: &["Cmd+1"] },
    Info { action: Action::Changes, name: "changes", description: "Changes", scope: Scope::Everywhere, keys: &["Cmd+2"] },
    Info { action: Action::Stashes, name: "stashes", description: "Stashes", scope: Scope::Everywhere, keys: &["Cmd+3"] },
    Info { action: Action::Reload, name: "reload", description: "Reload", scope: Scope::Everywhere, keys: &["F5", "Cmd+R"] },
    Info { action: Action::Fetch, name: "fetch", description: "Fetch", scope: Scope::Everywhere, keys: &["Cmd+Shift+F"] },
    Info { action: Action::Pull, name: "pull", description: "Pull", scope: Scope::Everywhere, keys: &["Cmd+Shift+L"] },
    Info { action: Action::Push, name: "push", description: "Push (or Publish)", scope: Scope::Everywhere, keys: &["Cmd+Shift+P"] },
    Info { action: Action::Stage, name: "stage", description: "Stage the selected file or folder", scope: Scope::UnstagedList, keys: &["Space"] },
    Info { action: Action::Unstage, name: "unstage", description: "Unstage the selected file or folder", scope: Scope::StagedList, keys: &["Space"] },
    Info { action: Action::StageAll, name: "stage_all", description: "Stage all", scope: Scope::Everywhere, keys: &["Cmd+Shift+S"] },
    Info { action: Action::UnstageAll, name: "unstage_all", description: "Unstage all", scope: Scope::Everywhere, keys: &["Cmd+Shift+U"] },
    Info { action: Action::Commit, name: "commit", description: "Commit", scope: Scope::Everywhere, keys: &["Cmd+Enter"] },
    Info { action: Action::Search, name: "search", description: "Search the history", scope: Scope::Everywhere, keys: &["Cmd+F"] },
    Info { action: Action::ZoomIn, name: "zoom_in", description: "Zoom in", scope: Scope::Everywhere, keys: &["Cmd+=", "Cmd+Plus"] },
    Info { action: Action::ZoomOut, name: "zoom_out", description: "Zoom out", scope: Scope::Everywhere, keys: &["Cmd+-"] },
    Info { action: Action::ZoomReset, name: "zoom_reset", description: "Actual size", scope: Scope::Everywhere, keys: &["Cmd+0"] },
    Info { action: Action::Shortcuts, name: "shortcuts", description: "Keyboard shortcuts", scope: Scope::Everywhere, keys: &["F1"] },
    Info { action: Action::Quit, name: "quit", description: "Quit DoGit", scope: Scope::Everywhere, keys: &["Cmd+Q"] },
];

impl Action {
    pub const ALL: [Action; 20] = [
        Action::OpenRepo,
        Action::SwitchBranch,
        Action::History,
        Action::Changes,
        Action::Stashes,
        Action::Reload,
        Action::Fetch,
        Action::Pull,
        Action::Push,
        Action::Stage,
        Action::Unstage,
        Action::StageAll,
        Action::UnstageAll,
        Action::Commit,
        Action::Search,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomReset,
        Action::Shortcuts,
        Action::Quit,
    ];

    fn info(self) -> &'static Info {
        TABLE.iter().find(|i| i.action == self).expect("every action is in the table")
    }

    /// Name in `config.toml`.
    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn description(self) -> &'static str {
        self.info().description
    }

    pub fn scope(self) -> Scope {
        self.info().scope
    }

    /// Default keys as written in a new config file for this platform.
    pub fn default_keys(self, mac: bool) -> Vec<String> {
        self.info().keys.iter().map(|k| if mac { k.to_string() } else { k.replace("Cmd+", "Ctrl+") }).collect()
    }

    fn from_name(name: &str) -> Option<Action> {
        TABLE.iter().find(|i| i.name == name).map(|i| i.action)
    }
}

/// A key with modifiers, as written in the config: `Cmd+Shift+F`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub key: Key,
    /// Command on macOS, Ctrl elsewhere.
    pub cmd: bool,
    /// The Control key; on Windows and Linux the same as `cmd`.
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Keys used to move around lists; they cannot be bound to actions.
const FIXED: [Key; 9] =
    [Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight, Key::PageUp, Key::PageDown, Key::Home, Key::End, Key::Tab];

/// Symbols that need Shift on common layouts: `Cmd+Plus` also matches with Shift held.
const SHIFTED_SYMBOLS: [Key; 4] = [Key::Plus, Key::Questionmark, Key::Colon, Key::Exclamationmark];

impl Binding {
    pub fn parse(text: &str) -> Result<Binding, String> {
        let mut binding = Binding { key: Key::Escape, cmd: false, ctrl: false, alt: false, shift: false };
        let text = text.trim();
        // "Cmd++" ends with the `+` key itself.
        let (mods, key) = match text.strip_suffix("++") {
            Some(rest) => (rest, "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        for part in mods.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "cmd" | "command" | "super" | "meta" => binding.cmd = true,
                "ctrl" | "control" => binding.ctrl = true,
                "alt" | "option" | "opt" => binding.alt = true,
                "shift" => binding.shift = true,
                _ => return Err(format!("unknown modifier \"{part}\" in \"{text}\" (use Cmd, Ctrl, Alt or Shift)")),
            }
        }
        let key = key.trim();
        binding.key = Key::from_name(key)
            .or_else(|| Key::from_name(&key.to_ascii_uppercase()))
            .ok_or_else(|| format!("unknown key \"{key}\" in \"{text}\""))?;
        if FIXED.contains(&binding.key) && !(binding.cmd || binding.ctrl || binding.alt) {
            return Err(format!("\"{text}\" moves around lists and cannot be changed"));
        }
        Ok(binding)
    }

    /// Needs Cmd, Ctrl or Alt, or is a function key: such keys still work
    /// while typing in a text box; plain keys like Space do not.
    fn works_while_typing(&self) -> bool {
        self.cmd || self.ctrl || self.alt || self.key.name().starts_with('F') && self.key.name().len() > 1
    }

    fn same_keys(&self, other: &Binding, mac: bool) -> bool {
        let control = |b: &Binding| if mac { (b.cmd, b.ctrl) } else { (b.cmd || b.ctrl, false) };
        self.key == other.key && self.alt == other.alt && self.shift == other.shift && control(self) == control(other)
    }

    /// Does a key press with egui's `modifiers` match? Modifiers must match exactly.
    pub fn matches(&self, key: Key, modifiers: Modifiers, mac: bool) -> bool {
        if key != self.key || modifiers.alt != self.alt {
            return false;
        }
        let shift_ok = modifiers.shift == self.shift || (!self.shift && SHIFTED_SYMBOLS.contains(&key));
        let control_ok =
            if mac { modifiers.mac_cmd == self.cmd && modifiers.ctrl == self.ctrl } else { modifiers.ctrl == (self.cmd || self.ctrl) };
        shift_ok && control_ok
    }

    /// `⇧⌘F` on macOS, `Ctrl+Shift+F` elsewhere.
    pub fn label(&self, mac: bool) -> String {
        let key = key_label(self.key);
        if mac {
            let mut out = String::new();
            for (on, sign) in [(self.ctrl, icons::CONTROL), (self.alt, icons::OPTION), (self.shift, icons::SHIFT), (self.cmd, icons::COMMAND)] {
                if on {
                    out.push_str(sign);
                }
            }
            out + key
        } else {
            let mut parts = Vec::new();
            if self.cmd || self.ctrl {
                parts.push("Ctrl");
            }
            if self.alt {
                parts.push("Alt");
            }
            if self.shift {
                parts.push("Shift");
            }
            parts.push(key);
            parts.join("+")
        }
    }
}

fn key_label(key: Key) -> &'static str {
    match key {
        Key::Equals => "=",
        Key::Minus => "-",
        Key::Plus => "+",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Questionmark => "?",
        Key::Slash => "/",
        other => other.name(),
    }
}

/// The keys of every action: the defaults, replaced by the `[keys]` entries
/// of the config file.
pub struct Keymap {
    bindings: Vec<Vec<Binding>>,
    mac: bool,
}

impl Keymap {
    #[cfg(test)]
    pub fn defaults(mac: bool) -> Keymap {
        Self::new(&[], mac).0
    }

    /// Apply `entries` (action name and keys) over the defaults. Returns the
    /// problems found: unknown names, keys that do not parse (an entry with
    /// no readable key keeps the default), and keys already used by another
    /// action where both listen (the first keeps it).
    pub fn new(entries: &[(String, Vec<String>)], mac: bool) -> (Keymap, Vec<String>) {
        let mut problems = Vec::new();
        let mut texts: Vec<Vec<String>> = Action::ALL.iter().map(|a| a.default_keys(mac)).collect();
        for (name, keys) in entries {
            match Action::from_name(name) {
                // When none of the keys can be read, keep the default rather than leave the action without a key.
                Some(_) if !keys.is_empty() && keys.iter().all(|k| Binding::parse(k).is_err()) => {
                    for key in keys {
                        let err = Binding::parse(key).err().unwrap_or_default();
                        problems.push(format!("[keys] {name}: {err}; keeping the default"));
                    }
                }
                Some(action) => texts[action as usize] = keys.clone(),
                None => problems.push(format!("[keys] {name}: no such action")),
            }
        }
        let mut bindings: Vec<Vec<Binding>> = vec![Vec::new(); Action::ALL.len()];
        for action in Action::ALL {
            for text in &texts[action as usize] {
                let binding = match Binding::parse(text) {
                    Ok(b) => b,
                    Err(err) => {
                        problems.push(format!("[keys] {}: {err}", action.name()));
                        continue;
                    }
                };
                let taken = Action::ALL.iter().find(|&&other| {
                    other.scope().overlaps(action.scope()) && bindings[other as usize].iter().any(|b| b.same_keys(&binding, mac))
                });
                match taken {
                    Some(other) => problems.push(format!("[keys] {}: \"{text}\" is already used by {}", action.name(), other.name())),
                    None => bindings[action as usize].push(binding),
                }
            }
        }
        (Keymap { bindings, mac }, problems)
    }

    pub fn bindings(&self, action: Action) -> &[Binding] {
        &self.bindings[action as usize]
    }

    /// The first key of `action`, as shown to the user.
    pub fn label(&self, action: Action) -> Option<String> {
        self.bindings(action).first().map(|b| b.label(self.mac))
    }

    /// `text` followed by the action's key in parentheses, when it has one.
    pub fn tip(&self, text: &str, action: Action) -> String {
        match self.label(action) {
            Some(key) => format!("{text} ({key})"),
            None => text.to_string(),
        }
    }

    /// Remove a press of one of `action`'s keys from `events` and say whether
    /// there was one. While `typing` in a text box, plain keys are left alone.
    pub fn take(&self, events: &mut Vec<Event>, action: Action, typing: bool) -> bool {
        let wanted = |key: Key, modifiers: Modifiers| {
            self.bindings(action).iter().any(|b| (!typing || b.works_while_typing()) && b.matches(key, modifiers, self.mac))
        };
        let found = events.iter().position(|e| matches!(e, Event::Key { key, pressed: true, modifiers, .. } if wanted(*key, *modifiers)));
        match found {
            Some(i) => {
                events.remove(i);
                true
            }
            None => false,
        }
    }
}

/// `key` with the command modifier: "⌘B" on macOS, "Ctrl+B" elsewhere. For
/// the fixed keys of the branch and repository windows.
pub fn cmd(key: &str) -> String {
    format_cmd(key, cfg!(target_os = "macos"))
}

fn format_cmd(key: &str, mac: bool) -> String {
    if mac { format!("{}{key}", icons::COMMAND) } else { format!("Ctrl+{key}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    const MAC_CMD: Modifiers = Modifiers { alt: false, ctrl: false, shift: false, mac_cmd: true, command: true };
    const PC_CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

    #[test]
    fn command_key_per_platform() {
        assert_eq!(format_cmd("B", true), "\u{E1C4}B");
        assert_eq!(format_cmd("B", false), "Ctrl+B");
    }

    #[test]
    fn every_action_is_in_the_table_once() {
        for action in Action::ALL {
            assert_eq!(TABLE.iter().filter(|i| i.action == action).count(), 1, "{action:?}");
            assert_eq!(Action::from_name(action.name()), Some(action));
        }
        assert_eq!(TABLE.len(), Action::ALL.len());
    }

    #[test]
    fn defaults_have_no_problems_on_either_platform() {
        for mac in [true, false] {
            let (map, problems) = Keymap::new(&[], mac);
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(map.bindings(Action::Reload).len(), 2);
        }
        assert_eq!(Action::Fetch.default_keys(false), vec!["Ctrl+Shift+F"]);
        assert_eq!(Action::Fetch.default_keys(true), vec!["Cmd+Shift+F"]);
    }

    #[test]
    fn parses_modifiers_and_keys() {
        let b = Binding::parse("Cmd+Shift+f").unwrap();
        assert_eq!((b.key, b.cmd, b.shift, b.ctrl, b.alt), (Key::F, true, true, false, false));
        assert_eq!(Binding::parse("option+ctrl+1").unwrap().key, Key::Num1);
        assert_eq!(Binding::parse("Cmd++").unwrap().key, Key::Plus);
        assert_eq!(Binding::parse("Cmd+=").unwrap().key, Key::Equals);
        assert_eq!(Binding::parse("Space").unwrap().key, Key::Space);
        assert!(Binding::parse("Hyper+X").is_err());
        assert!(Binding::parse("Cmd+Banana").is_err());
        assert!(Binding::parse("Down").is_err(), "list keys are fixed");
        assert!(Binding::parse("Cmd+Down").is_ok());
    }

    #[test]
    fn labels_per_platform() {
        let b = Binding::parse("Cmd+Shift+F").unwrap();
        assert_eq!(b.label(false), "Ctrl+Shift+F");
        assert_eq!(b.label(true), format!("{}{}F", icons::SHIFT, icons::COMMAND));
        assert_eq!(Binding::parse("Cmd+=").unwrap().label(false), "Ctrl+=");
        assert_eq!(Binding::parse("F5").unwrap().label(true), "F5");
    }

    #[test]
    fn matching_is_exact_and_cmd_means_ctrl_off_mac() {
        let save = Binding::parse("Cmd+S").unwrap();
        assert!(save.matches(Key::S, MAC_CMD, true));
        assert!(save.matches(Key::S, PC_CTRL, false));
        assert!(!save.matches(Key::S, PC_CTRL, true), "Control is not Command on a Mac");
        assert!(!save.matches(Key::S, Modifiers { shift: true, ..MAC_CMD }, true), "extra Shift");
        let mac_ctrl = Binding::parse("Ctrl+S").unwrap();
        assert!(mac_ctrl.matches(Key::S, Modifiers { ctrl: true, ..Default::default() }, true));
        assert!(mac_ctrl.matches(Key::S, PC_CTRL, false));
        // A shifted symbol matches with or without Shift.
        let plus = Binding::parse("Cmd+Plus").unwrap();
        assert!(plus.matches(Key::Plus, Modifiers { shift: true, ..MAC_CMD }, true));
    }

    #[test]
    fn overrides_unknowns_and_conflicts() {
        let entries = vec![
            ("fetch".to_string(), vec!["Cmd+G".to_string()]),
            ("nope".to_string(), vec!["F9".to_string()]),
            ("pull".to_string(), vec!["Cmd+O".to_string(), "Cmd+Shift+?".to_string(), "Cmd+Shift+L".to_string()]),
            ("unstage".to_string(), vec!["Space".to_string()]),
        ];
        let (map, problems) = Keymap::new(&entries, false);
        assert_eq!(map.label(Action::Fetch).as_deref(), Some("Ctrl+G"));
        // Cmd+O belongs to open_repo, which comes first; `?` parses.
        assert_eq!(map.bindings(Action::Pull).len(), 2);
        assert_eq!(map.label(Action::OpenRepo).as_deref(), Some("Ctrl+O"));
        // Space in the staged list does not clash with Space in the unstaged list.
        assert_eq!(map.bindings(Action::Unstage).len(), 1);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("nope"));
        assert!(problems[1].contains("already used by open_repo"));
        // An empty list turns an action's keys off.
        let (map, _) = Keymap::new(&[("reload".to_string(), vec![])], true);
        assert!(map.label(Action::Reload).is_none());
        assert_eq!(map.tip("Reload", Action::Reload), "Reload");
        // An entry with no readable key keeps the default.
        let (map, problems) = Keymap::new(&[("pull".to_string(), vec!["Cmd+Nope".to_string()])], true);
        assert_eq!(map.label(Action::Pull), Keymap::defaults(true).label(Action::Pull));
        assert!(problems.len() == 1 && problems[0].contains("keeping the default"), "{problems:?}");
    }

    #[test]
    fn take_consumes_one_press_and_respects_typing() {
        let map = Keymap::defaults(true);
        let mut events = vec![press(Key::Num1, MAC_CMD), press(Key::Space, Modifiers::NONE)];
        assert!(!map.take(&mut events, Action::Changes, false));
        assert!(map.take(&mut events, Action::History, false));
        assert_eq!(events.len(), 1);
        assert!(!map.take(&mut events, Action::Stage, true), "Space types a space in a text box");
        assert!(map.take(&mut events, Action::Stage, false));
        assert!(events.is_empty());
        let mut events = vec![press(Key::F5, Modifiers::NONE)];
        assert!(map.take(&mut events, Action::Reload, true), "function keys work while typing");
    }
}
