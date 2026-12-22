//! Keyboard shortcuts for the actions in `actions.rs`: parsing keys such as
//! `Cmd+Shift+F`, the labels shown in tooltips and the overview, and
//! which keys clash. `keys.rs` gives them to GPUI.
//!
//! Moving around lists (arrows, Page Up/Down, Home/End, Tab, Enter, Esc) is
//! fixed and lives in `nav.rs`; those keys cannot be bound here.
//!
//! `Cmd` is the Command key on macOS and Ctrl on Windows and Linux, so one
//! config works everywhere; `Ctrl` is always the Control key. UI-free, but for
//! the signs of the modifiers, which are characters of the icon font.

pub use crate::actions::Action;
use crate::icons;
use crate::key_names::Key;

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
const FIXED: [&str; 9] = ["Up", "Down", "Left", "Right", "PageUp", "PageDown", "Home", "End", "Tab"];

impl Binding {
    pub fn parse(text: &str) -> Result<Binding, String> {
        let text = text.trim();
        // "Cmd++" ends with the `+` key itself.
        let (mods, key) = match text.strip_suffix("++") {
            Some(rest) => (rest, "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let key = key.trim();
        let key = Key::from_name(key)
            .or_else(|| Key::from_name(&key.to_ascii_uppercase()))
            .ok_or_else(|| format!("unknown key \"{key}\" in \"{text}\""))?;
        let mut binding = Binding { key, cmd: false, ctrl: false, alt: false, shift: false };
        for part in mods.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "cmd" | "command" | "super" | "meta" => binding.cmd = true,
                "ctrl" | "control" => binding.ctrl = true,
                "alt" | "option" | "opt" => binding.alt = true,
                "shift" => binding.shift = true,
                _ => return Err(format!("unknown modifier \"{part}\" in \"{text}\" (use Cmd, Ctrl, Alt or Shift)")),
            }
        }
        if FIXED.contains(&key.name()) && !(binding.cmd || binding.ctrl || binding.alt) {
            return Err(format!("\"{text}\" moves around lists and cannot be changed"));
        }
        Ok(binding)
    }

    /// Needs Cmd, Ctrl or Alt, or is a function key: such keys still work
    /// while typing in a text box; plain keys like Space do not.
    pub fn works_while_typing(&self) -> bool {
        self.cmd || self.ctrl || self.alt || self.key.is_function()
    }

    fn same_keys(&self, other: &Binding, mac: bool) -> bool {
        let control = |b: &Binding| if mac { (b.cmd, b.ctrl) } else { (b.cmd || b.ctrl, false) };
        self.key == other.key && self.alt == other.alt && self.shift == other.shift && control(self) == control(other)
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
    match key.name() {
        "Equals" => "=",
        "Minus" => "-",
        "Plus" => "+",
        "Comma" => ",",
        "Period" => ".",
        "Questionmark" => "?",
        "Slash" => "/",
        other => other,
    }
}

/// The default keys of `action` that no other action has in `entries`.
pub fn free_defaults(action: Action, entries: &[(String, Vec<String>)], mac: bool) -> Vec<String> {
    let taken = |key: &Binding| {
        entries.iter().filter_map(|(name, keys)| Some((Action::from_name(name)?, keys))).any(|(other, keys)| {
            other != action && other.scope().overlaps(action.scope()) && keys.iter().filter_map(|k| Binding::parse(k).ok()).any(|k| k.same_keys(key, mac))
        })
    };
    let mut keys = action.default_keys(mac);
    keys.retain(|key| Binding::parse(key).is_ok_and(|key| !taken(&key)));
    keys
}

/// The keys of every action: the defaults, replaced by the `[keys]` entries
/// of the config file.
pub struct Keymap {
    bindings: Vec<Vec<Binding>>,
    pub(crate) mac: bool,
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
    use crate::config::{self, Config, Theme};

    #[test]
    fn command_key_per_platform() {
        assert_eq!(format_cmd("B", true), format!("{}B", icons::COMMAND));
        assert_eq!(format_cmd("B", false), "Ctrl+B");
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

    /// "Current branch only" got its key later than the others: config files
    /// from before may use that key for something else.
    #[test]
    fn a_key_chosen_before_it_was_a_default_still_works() {
        let (map, problems) = Keymap::new(&[("stage_all".into(), vec!["Cmd+Shift+B".into()])], true);
        assert_eq!(map.bindings(Action::StageAll), [Binding::parse("Cmd+Shift+B").unwrap()]);
        assert!(map.bindings(Action::CurrentBranch).is_empty());
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn the_default_config_has_no_problems() {
        for mac in [true, false] {
            let config = Config::from_text(&config::default_text(Theme::System, mac));
            let (_, problems) = Keymap::new(&config.keys, mac);
            assert!(problems.is_empty(), "{problems:?}");
        }
    }

    #[test]
    fn parses_modifiers_and_keys() {
        let b = Binding::parse("Cmd+Shift+f").unwrap();
        assert_eq!((b.key.name(), b.cmd, b.shift, b.ctrl, b.alt), ("F", true, true, false, false));
        assert_eq!(Binding::parse("option+ctrl+1").unwrap().key.name(), "1");
        assert_eq!(Binding::parse("Cmd++").unwrap().key.name(), "Plus");
        assert_eq!(Binding::parse("Cmd+=").unwrap().key.name(), "Equals");
        assert_eq!(Binding::parse("Space").unwrap().key.name(), "Space");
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
}
