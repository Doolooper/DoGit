//! The shortcut that brings DoGit forward from any app, also from the tray:
//! `show_window` in the config. Windows only; elsewhere `Hotkey::new` returns
//! `None`. Which key it is for the system is plain code with tests; only
//! `platform` asks the system. Free of the UI library.

use crate::shortcuts::Binding;

pub use platform::Hotkey;

const ALT: u32 = 1;
const CONTROL: u32 = 2;
const SHIFT: u32 = 4;

/// The modifiers and the virtual key that Windows has for `binding`.
#[cfg_attr(not(windows), allow(dead_code))]
fn code(binding: &Binding) -> Result<(u32, u32), &'static str> {
    let control = binding.cmd || binding.ctrl;
    // Other apps would not get the key any more.
    if !control && !binding.alt {
        return Err("needs Ctrl or Alt, as it works in every app");
    }
    let name = binding.key.name();
    let key = match name {
        "Backspace" => 0x08,
        "Tab" => 0x09,
        "Enter" => 0x0d,
        "Escape" => 0x1b,
        "Space" => 0x20,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "End" => 0x23,
        "Home" => 0x24,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Insert" => 0x2d,
        "Delete" => 0x2e,
        // Letters and digits are their own code.
        _ if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() => u32::from(name.as_bytes()[0]),
        _ => match name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
            Some(n @ 1..=24) => 0x6f + n,
            // Where the signs are depends on the keyboard.
            _ => return Err("works only with a letter, a digit, a function key or a key like Space or Home"),
        },
    };
    let modifiers = [(binding.alt, ALT), (control, CONTROL), (binding.shift, SHIFT)];
    Ok((modifiers.iter().filter(|(on, _)| *on).map(|(_, code)| code).sum(), key))
}

#[cfg(windows)]
mod platform {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::thread;

    use super::code;
    use crate::shortcuts::Binding;

    #[repr(C)]
    #[derive(Default)]
    struct Message {
        window: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        point: [i32; 2],
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterHotKey(window: isize, id: i32, modifiers: u32, key: u32) -> i32;
        fn UnregisterHotKey(window: isize, id: i32) -> i32;
        fn GetMessageW(message: *mut Message, window: isize, min: u32, max: u32) -> i32;
        fn PeekMessageW(message: *mut Message, window: isize, min: u32, max: u32, remove: u32) -> i32;
        fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    const WM_HOTKEY: u32 = 0x0312;
    /// There are other keys to listen for.
    const CHANGED: u32 = 0x8000;
    /// Once for a press, however long it is held.
    const NO_REPEAT: u32 = 0x4000;

    type Codes = Vec<(u32, u32)>;

    pub struct Hotkey {
        /// The thread that listens: Windows tells the one that asked for the keys.
        thread: u32,
        wanted: Sender<Codes>,
        /// For each key wanted, whether Windows gave it.
        given: Receiver<Vec<bool>>,
        pressed: Receiver<()>,
        now: Vec<Binding>,
    }

    impl Hotkey {
        /// Listens for no key yet. `wake` is called after each press, on a thread of its own.
        pub fn new(wake: impl Fn() + Send + 'static) -> Option<Hotkey> {
            let (started, start) = channel();
            let (wanted, codes) = channel::<Codes>();
            let (give, given) = channel();
            let (press, pressed) = channel();
            let listen = move || {
                let mut message = Message::default();
                // SAFETY: `message` is as Windows has it. Asking for one makes
                // the queue that `PostThreadMessageW` puts them in.
                let thread = unsafe {
                    PeekMessageW(&mut message, 0, 0, 0, 0);
                    GetCurrentThreadId()
                };
                let _ = started.send(thread);
                let mut count = 0;
                // SAFETY: as above; the keys are this thread's own.
                while unsafe { GetMessageW(&mut message, 0, 0, 0) } > 0 {
                    match message.message {
                        WM_HOTKEY => {
                            let _ = press.send(());
                            wake();
                        }
                        CHANGED => {
                            let Ok(codes) = codes.recv() else { return };
                            (0..count).for_each(|id| unsafe {
                                UnregisterHotKey(0, id);
                            });
                            count = codes.len() as i32;
                            let register = |(id, (modifiers, key))| unsafe { RegisterHotKey(0, id, modifiers | NO_REPEAT, key) != 0 };
                            let _ = give.send((0..).zip(codes).map(register).collect());
                        }
                        _ => {}
                    }
                }
            };
            thread::Builder::new().name("hotkey".into()).spawn(listen).ok()?;
            Some(Hotkey { thread: start.recv().ok()?, wanted, given, pressed, now: Vec::new() })
        }

        /// Listen for these keys instead. Returns what is wrong with them, or `None` if they are the same.
        pub fn set(&mut self, bindings: Vec<Binding>) -> Option<Vec<String>> {
            if bindings == self.now {
                return None;
            }
            let mut problems = Vec::new();
            let mut codes = Codes::new();
            let mut labels = Vec::new();
            for binding in &bindings {
                match code(binding) {
                    Ok(code) => {
                        codes.push(code);
                        labels.push(binding.label(false));
                    }
                    Err(why) => problems.push(format!("[keys] show_window: {} {why}", binding.label(false))),
                }
            }
            self.now = bindings;
            // SAFETY: only posts a message to a thread of this process.
            let told = self.wanted.send(codes).is_ok() && unsafe { PostThreadMessageW(self.thread, CHANGED, 0, 0) } != 0;
            let given = told.then(|| self.given.recv().ok()).flatten().unwrap_or_default();
            for (i, label) in labels.iter().enumerate() {
                if !given.get(i).is_some_and(|given| *given) {
                    problems.push(format!("[keys] show_window: {label} is already used by another app"));
                }
            }
            Some(problems)
        }

        /// Whether it was pressed since the last call.
        pub fn poll(&self) -> bool {
            self.pressed.try_iter().count() > 0
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use crate::shortcuts::Binding;

    /// Not on this system: `new` returns `None`.
    pub struct Hotkey;

    impl Hotkey {
        pub fn new(_wake: impl Fn() + Send + 'static) -> Option<Hotkey> {
            None
        }
        pub fn set(&mut self, _bindings: Vec<Binding>) -> Option<Vec<String>> {
            None
        }
        pub fn poll(&self) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;

    #[test]
    fn keys_have_their_codes_for_windows() {
        let code = |text: &str| code(&Binding::parse(text).unwrap());
        assert_eq!(code("Ctrl+Alt+Shift+G"), Ok((ALT | CONTROL | SHIFT, 0x47)));
        assert_eq!(code("Cmd+Alt+5"), Ok((ALT | CONTROL, 0x35)));
        assert_eq!(code("Alt+F1"), Ok((ALT, 0x70)));
        assert_eq!(code("Ctrl+F24"), Ok((CONTROL, 0x87)));
        assert_eq!(code("Ctrl+Alt+Home"), Ok((ALT | CONTROL, 0x24)));
        assert!(code("F5").unwrap_err().contains("needs Ctrl or Alt"));
        assert!(code("Shift+G").is_err() && code("Ctrl+Alt+;").is_err() && code("Ctrl+F25").is_err());
        for mac in [true, false] {
            assert_eq!(Action::ShowWindow.default_keys(mac), ["Ctrl+Alt+Shift+G"]);
        }
    }

    /// With a key that no app has: it is taken from the whole system.
    #[cfg(windows)]
    #[test]
    fn windows_gives_a_key_once() {
        let keys = |text: &str| vec![Binding::parse(text).unwrap()];
        let [mut first, mut second] = [(); 2].map(|()| Hotkey::new(|| {}).unwrap());
        assert_eq!(first.set(Vec::new()), None);
        assert_eq!(first.set(keys("Ctrl+Alt+Shift+F23")), Some(vec![]));
        assert_eq!(first.set(keys("Ctrl+Alt+Shift+F23")), None, "the same");
        let taken = second.set(keys("Ctrl+Alt+Shift+F23")).unwrap();
        assert!(taken.len() == 1 && taken[0].contains("Ctrl+Alt+Shift+F23 is already used"), "{taken:?}");
        // Changed, the first one lets go of it.
        assert_eq!(first.set(Vec::new()), Some(vec![]));
        assert_eq!(second.set(Vec::new()), Some(vec![]));
        assert_eq!(second.set(keys("Ctrl+Alt+Shift+F23")), Some(vec![]));
        assert!(!first.poll() && !second.poll());
    }
}
