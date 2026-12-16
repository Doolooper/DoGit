//! The shortcuts of `shortcuts.rs`, the list keys of `nav.rs` and egui's key
//! events: which press is which action. Uses egui's key and event types only.

use eframe::egui::{self, Event, Modifiers};

use crate::nav::NavKeys;
use crate::shortcuts::{Action, Binding, Keymap};

/// Symbols that need Shift on common layouts: `Cmd+Plus` also matches with Shift held.
const SHIFTED_SYMBOLS: [egui::Key; 4] = [egui::Key::Plus, egui::Key::Questionmark, egui::Key::Colon, egui::Key::Exclamationmark];

impl Binding {
    /// Does a key press with egui's `modifiers` match? Modifiers must match exactly.
    pub fn matches(&self, key: egui::Key, modifiers: Modifiers, mac: bool) -> bool {
        if egui::Key::from_name(self.key.name()) != Some(key) || modifiers.alt != self.alt {
            return false;
        }
        let shift_ok = modifiers.shift == self.shift || (!self.shift && SHIFTED_SYMBOLS.contains(&key));
        let control_ok =
            if mac { modifiers.mac_cmd == self.cmd && modifiers.ctrl == self.ctrl } else { modifiers.ctrl == (self.cmd || self.ctrl) };
        shift_ok && control_ok
    }
}

impl Keymap {
    /// Remove a press of one of `action`'s keys from `events` and say whether
    /// there was one. While `typing` in a text box, plain keys are left alone.
    pub fn take(&self, events: &mut Vec<Event>, action: Action, typing: bool) -> bool {
        let wanted = |key: egui::Key, modifiers: Modifiers| {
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

impl NavKeys {
    /// Take the navigation keys (without Cmd, Ctrl or Alt) out of `events`, one per press.
    pub fn take(events: &mut Vec<Event>) -> Vec<NavKeys> {
        let mut presses = Vec::new();
        events.retain(|event| {
            let Event::Key { key, pressed: true, modifiers, .. } = event else {
                return true;
            };
            if modifiers.command || modifiers.ctrl || modifiers.alt || modifiers.mac_cmd {
                return true;
            }
            let mut keys = NavKeys::default();
            match (key, modifiers.shift) {
                (egui::Key::ArrowUp, false) => keys.rows -= 1,
                (egui::Key::ArrowDown, false) => keys.rows += 1,
                (egui::Key::PageUp, false) => keys.pages -= 1,
                (egui::Key::PageDown, false) => keys.pages += 1,
                (egui::Key::Home, false) => keys.home = true,
                (egui::Key::End, false) => keys.end = true,
                (egui::Key::ArrowLeft, false) => keys.left = true,
                (egui::Key::ArrowRight, false) => keys.right = true,
                (egui::Key::Tab, shift) => keys.tab += if shift { -1 } else { 1 },
                _ => return true,
            }
            presses.push(keys);
            false
        });
        presses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_names::Key;

    fn press(key: egui::Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    const MAC_CMD: Modifiers = Modifiers { alt: false, ctrl: false, shift: false, mac_cmd: true, command: true };
    const PC_CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

    /// Every key of egui can be written in the config, by the name egui gives it.
    #[test]
    fn knows_the_keys_of_egui() {
        for &key in egui::Key::ALL {
            let ours = Key::from_name(key.name()).unwrap_or_else(|| panic!("no key {}", key.name()));
            assert_eq!(egui::Key::from_name(ours.name()), Some(key));
        }
    }

    #[test]
    fn matching_is_exact_and_cmd_means_ctrl_off_mac() {
        let save = Binding::parse("Cmd+S").unwrap();
        assert!(save.matches(egui::Key::S, MAC_CMD, true));
        assert!(save.matches(egui::Key::S, PC_CTRL, false));
        assert!(!save.matches(egui::Key::S, PC_CTRL, true), "Control is not Command on a Mac");
        assert!(!save.matches(egui::Key::S, Modifiers { shift: true, ..MAC_CMD }, true), "extra Shift");
        let mac_ctrl = Binding::parse("Ctrl+S").unwrap();
        assert!(mac_ctrl.matches(egui::Key::S, Modifiers { ctrl: true, ..Default::default() }, true));
        assert!(mac_ctrl.matches(egui::Key::S, PC_CTRL, false));
        // A shifted symbol matches with or without Shift.
        let plus = Binding::parse("Cmd+Plus").unwrap();
        assert!(plus.matches(egui::Key::Plus, Modifiers { shift: true, ..MAC_CMD }, true));
    }

    #[test]
    fn take_consumes_one_press_and_respects_typing() {
        let map = Keymap::defaults(true);
        let mut events = vec![press(egui::Key::Num1, MAC_CMD), press(egui::Key::Space, Modifiers::NONE)];
        assert!(!map.take(&mut events, Action::Changes, false));
        assert!(map.take(&mut events, Action::History, false));
        assert_eq!(events.len(), 1);
        assert!(!map.take(&mut events, Action::Stage, true), "Space types a space in a text box");
        assert!(map.take(&mut events, Action::Stage, false));
        assert!(events.is_empty());
        let mut events = vec![press(egui::Key::F5, Modifiers::NONE)];
        assert!(map.take(&mut events, Action::Reload, true), "function keys work while typing");
    }

    #[test]
    fn takes_only_plain_navigation_keys() {
        let mut events = vec![
            press(egui::Key::ArrowDown, Modifiers::NONE),
            press(egui::Key::ArrowDown, Modifiers::NONE),
            press(egui::Key::ArrowUp, Modifiers::COMMAND),
            press(egui::Key::Tab, Modifiers::SHIFT),
            press(egui::Key::Space, Modifiers::NONE),
            press(egui::Key::PageDown, Modifiers::NONE),
        ];
        let presses = NavKeys::take(&mut events);
        let down = NavKeys { rows: 1, ..Default::default() };
        let expected =
            [down, down, NavKeys { tab: -1, ..Default::default() }, NavKeys { pages: 1, ..Default::default() }];
        assert_eq!(presses, expected);
        assert_eq!(events.len(), 2, "Cmd+Up and Space are left for others");
    }
}
