//! The names keys have in `config.toml`, for both front ends: a key is its
//! name, which each turns into its own key type. The names and the other
//! spellings are egui's, which the file has used from the start. UI-free.

/// A key, without modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(&'static str);

/// Each name, then what else it may be written as.
const NAMES: &[&[&str]] = &[
    &["Down", "⏷", "ArrowDown"],
    &["Left", "⏴", "ArrowLeft"],
    &["Right", "⏵", "ArrowRight"],
    &["Up", "⏶", "ArrowUp"],
    &["Escape", "Esc"],
    &["Enter", "Return", "NumpadEnter"],
    &["Space", " "],
    &["Colon", ":"],
    &["Comma", ",", "NumpadComma"],
    &["Minus", "-", "−", "NumpadSubtract"],
    &["Period", ".", "NumpadDecimal"],
    &["Plus", "+", "NumpadAdd"],
    &["Equals", "=", "Equal", "NumpadEqual"],
    &["Semicolon", ";"],
    &["Backslash", "\\"],
    &["Slash", "/", "NumpadDivide"],
    &["Pipe", "|"],
    &["Questionmark", "?"],
    &["Exclamationmark", "!"],
    &["OpenBracket", "[", "BracketLeft"],
    &["CloseBracket", "]", "BracketRight"],
    &["OpenCurlyBracket", "{"],
    &["CloseCurlyBracket", "}"],
    &["Backtick", "`", "Backquote", "Grave"],
    &["Quote", "'"],
    &["SuperLeft", "MetaLeft", "OSLeft"],
    &["SuperRight", "MetaRight", "OSRight"],
    &["Menu", "ContextMenu", "Apps"],
    &["Fn", "FnLock", "Globe"],
    &["Sleep", "Standby"],
    &["A", "a", "KeyA"],
    &["B", "b", "KeyB"],
    &["C", "c", "KeyC"],
    &["D", "d", "KeyD"],
    &["E", "e", "KeyE"],
    &["F", "f", "KeyF"],
    &["G", "g", "KeyG"],
    &["H", "h", "KeyH"],
    &["I", "i", "KeyI"],
    &["J", "j", "KeyJ"],
    &["K", "k", "KeyK"],
    &["L", "l", "KeyL"],
    &["M", "m", "KeyM"],
    &["N", "n", "KeyN"],
    &["O", "o", "KeyO"],
    &["P", "p", "KeyP"],
    &["Q", "q", "KeyQ"],
    &["R", "r", "KeyR"],
    &["S", "s", "KeyS"],
    &["T", "t", "KeyT"],
    &["U", "u", "KeyU"],
    &["V", "v", "KeyV"],
    &["W", "w", "KeyW"],
    &["X", "x", "KeyX"],
    &["Y", "y", "KeyY"],
    &["Z", "z", "KeyZ"],
    &["0", "Digit0", "Numpad0"],
    &["1", "Digit1", "Numpad1"],
    &["2", "Digit2", "Numpad2"],
    &["3", "Digit3", "Numpad3"],
    &["4", "Digit4", "Numpad4"],
    &["5", "Digit5", "Numpad5"],
    &["6", "Digit6", "Numpad6"],
    &["7", "Digit7", "Numpad7"],
    &["8", "Digit8", "Numpad8"],
    &["9", "Digit9", "Numpad9"],
    &["F1"], &["F2"], &["F3"], &["F4"], &["F5"], &["F6"], &["F7"], &["F8"], &["F9"], &["F10"], &["F11"],
    &["F12"], &["F13"], &["F14"], &["F15"], &["F16"], &["F17"], &["F18"], &["F19"], &["F20"], &["F21"],
    &["F22"], &["F23"], &["F24"], &["F25"], &["F26"], &["F27"], &["F28"], &["F29"], &["F30"], &["F31"],
    &["F32"], &["F33"], &["F34"], &["F35"], &["Tab"], &["Backspace"], &["Insert"], &["Delete"], &["Home"],
    &["End"], &["PageUp"], &["PageDown"], &["Copy"], &["Cut"], &["Paste"], &["BrowserBack"],
    &["BrowserForward"], &["BrowserRefresh"], &["BrowserSearch"], &["BrowserHome"], &["BrowserFavorites"],
    &["BrowserStop"], &["MediaPlayPause"], &["MediaTrackNext"], &["MediaTrackPrevious"], &["MediaStop"],
    &["AudioVolumeMute"], &["AudioVolumeDown"], &["AudioVolumeUp"], &["LaunchMail"], &["LaunchApp1"],
    &["LaunchApp2"], &["ShiftLeft"], &["ShiftRight"], &["ControlLeft"], &["ControlRight"], &["AltLeft"],
    &["AltRight"], &["IntlBackslash"], &["CapsLock"], &["NumLock"], &["ScrollLock"], &["PrintScreen"],
    &["Pause"], &["Eject"], &["Help"], &["Power"], &["Clear"],
];

impl Key {
    pub fn from_name(text: &str) -> Option<Key> {
        NAMES.iter().find(|names| names.contains(&text)).map(|names| Key(names[0]))
    }

    pub fn name(self) -> &'static str {
        self.0
    }

    /// F1 to F35.
    pub fn is_function(self) -> bool {
        self.0.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_key_by_each_spelling_and_by_no_other() {
        let name = |text: &str| Key::from_name(text).map(Key::name);
        assert_eq!(name("="), Some("Equals"));
        assert_eq!(name("Esc"), Some("Escape"));
        assert_eq!(name("a"), Some("A"));
        assert_eq!((name("Banana"), name("")), (None, None));
        let mut all: Vec<&str> = NAMES.iter().flat_map(|names| names.iter().copied()).collect();
        all.sort_unstable();
        assert!(all.windows(2).all(|two| two[0] != two[1]), "a spelling stands for two keys");
        assert!(Key::from_name("F12").unwrap().is_function());
        assert!(!Key::from_name("F").unwrap().is_function() && !Key::from_name("Fn").unwrap().is_function());
    }
}
