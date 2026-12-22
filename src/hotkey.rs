//! The shortcut that brings DoGit forward from any app, also from the tray or
//! menu bar: `show_window` in the config. Windows and macOS; on Linux
//! `Hotkey::new` returns `None`. Which key it is for the system is plain code
//! with tests; only `platform` asks the system. Free of the UI library.

use std::sync::mpsc::{Receiver, channel};

use crate::shortcuts::Binding;

/// The keys that can be used but for letters, digits and function keys:
/// their virtual key on Windows and on macOS, which has no Insert.
const KEYS: [(&str, u32, Option<u32>); 15] = [
    ("Backspace", 0x08, Some(51)),
    ("Tab", 0x09, Some(48)),
    ("Enter", 0x0d, Some(36)),
    ("Escape", 0x1b, Some(53)),
    ("Space", 0x20, Some(49)),
    ("PageUp", 0x21, Some(116)),
    ("PageDown", 0x22, Some(121)),
    ("End", 0x23, Some(119)),
    ("Home", 0x24, Some(115)),
    ("Left", 0x25, Some(123)),
    ("Up", 0x26, Some(126)),
    ("Right", 0x27, Some(124)),
    ("Down", 0x28, Some(125)),
    ("Insert", 0x2d, None),
    ("Delete", 0x2e, Some(117)),
];

/// Of A to Z, 0 to 9 and F1 to F20 on macOS: where they are on a US keyboard.
const MAC_LETTERS: [u32; 26] = [0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6];
const MAC_DIGITS: [u32; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
const MAC_FUNCTION: [u32; 20] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90];

/// The modifiers and the key that the system has for `binding`.
fn code(binding: &Binding, mac: bool) -> Result<(u32, u32), &'static str> {
    // Other apps would not get the key any more.
    if !(binding.cmd || binding.ctrl || binding.alt) {
        return Err(if mac { "needs Cmd, Ctrl or Alt, as it works in every app" } else { "needs Ctrl or Alt, as it works in every app" });
    }
    let name = binding.key.name();
    let key = match *name.as_bytes() {
        [letter @ b'A'..=b'Z'] => Some(if mac { MAC_LETTERS[usize::from(letter - b'A')] } else { letter.into() }),
        [digit @ b'0'..=b'9'] => Some(if mac { MAC_DIGITS[usize::from(digit - b'0')] } else { digit.into() }),
        _ => match name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
            Some(n) if mac => MAC_FUNCTION.get(n as usize - 1).copied(),
            Some(n) => (n <= 24).then_some(0x6f + n),
            None => KEYS.iter().find(|(key, ..)| *key == name).and_then(|&(_, windows, on_mac)| if mac { on_mac } else { Some(windows) }),
        },
    };
    // Where the signs are depends on the keyboard.
    let key = key.ok_or("works only with a letter, a digit, a function key or a key like Space or Home")?;
    let modifiers = if mac {
        [(binding.cmd, 0x100), (binding.shift, 0x200), (binding.alt, 0x800), (binding.ctrl, 0x1000)]
    } else {
        [(binding.alt, 1), (binding.cmd || binding.ctrl, 2), (binding.shift, 4), (false, 0)]
    };
    Ok((modifiers.iter().filter(|(on, _)| *on).map(|(_, code)| code).sum(), key))
}

pub struct Hotkey {
    system: platform::Keys,
    pressed: Receiver<()>,
    now: Vec<Binding>,
}

impl Hotkey {
    /// Listens for no key yet. To be called on the main thread, as `set`.
    /// `wake` is called after each press, on any thread.
    pub fn new(wake: impl Fn() + Send + 'static) -> Option<Hotkey> {
        let (press, pressed) = channel();
        let system = platform::Keys::new(move || {
            let _ = press.send(());
            wake();
        })?;
        Some(Hotkey { system, pressed, now: Vec::new() })
    }

    /// Listen for these keys instead. Returns what is wrong with them, or `None` if they are the same.
    pub fn set(&mut self, bindings: Vec<Binding>) -> Option<Vec<String>> {
        if bindings == self.now {
            return None;
        }
        let mac = cfg!(target_os = "macos");
        let mut problems = Vec::new();
        let (mut codes, mut labels) = (Vec::new(), Vec::new());
        for binding in &bindings {
            // Of a key, as in the config: the signs of macOS are in the icon font.
            let label = binding.label(false);
            match code(binding, mac) {
                Ok(code) => {
                    codes.push(code);
                    labels.push(label);
                }
                Err(why) => problems.push(format!("[keys] show_window: {label} {why}")),
            }
        }
        self.now = bindings;
        let given = self.system.set(codes);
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

#[cfg(windows)]
mod platform {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::thread;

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

    pub struct Keys {
        /// The thread that listens: Windows tells the one that asked for the keys.
        thread: u32,
        wanted: Sender<Codes>,
        /// For each key wanted, whether Windows gave it.
        given: Receiver<Vec<bool>>,
    }

    impl Keys {
        pub fn new(pressed: impl Fn() + Send + 'static) -> Option<Keys> {
            let (started, start) = channel();
            let (wanted, codes) = channel::<Codes>();
            let (give, given) = channel();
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
                        WM_HOTKEY => pressed(),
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
            Some(Keys { thread: start.recv().ok()?, wanted, given })
        }

        /// For each of `codes`, whether it is DoGit's now.
        pub fn set(&mut self, codes: Codes) -> Vec<bool> {
            // SAFETY: only posts a message to a thread of this process.
            let told = self.wanted.send(codes).is_ok() && unsafe { PostThreadMessageW(self.thread, CHANGED, 0, 0) } != 0;
            told.then(|| self.given.recv().ok()).flatten().unwrap_or_default()
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    type Ref = *mut c_void;

    #[repr(C)]
    struct EventType {
        class: u32,
        kind: u32,
    }

    #[repr(C)]
    struct HotKeyId {
        signature: u32,
        id: u32,
    }

    type Handler = extern "C" fn(call: Ref, event: Ref, data: *mut c_void) -> i32;

    #[cfg_attr(target_os = "macos", link(name = "Carbon", kind = "framework"))]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> Ref;
        fn InstallEventHandler(target: Ref, handler: Handler, count: usize, types: *const EventType, data: *mut c_void, installed: *mut Ref) -> i32;
        fn RegisterEventHotKey(key: u32, modifiers: u32, id: HotKeyId, target: Ref, options: u32, hotkey: *mut Ref) -> i32;
        fn UnregisterEventHotKey(hotkey: Ref) -> i32;
    }

    const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
    const HOT_KEY_PRESSED: u32 = 5;
    const SIGNATURE: u32 = u32::from_be_bytes(*b"DoGt");

    type Pressed = Box<dyn Fn() + Send>;

    /// macOS calls this on the main thread, as the app handles its events.
    extern "C" fn on_pressed(_: Ref, _: Ref, data: *mut c_void) -> i32 {
        // SAFETY: `data` is the `Pressed` that `Keys::new` leaked for this.
        let pressed = unsafe { &*data.cast::<Pressed>() };
        pressed();
        0
    }

    pub struct Keys {
        registered: Vec<Ref>,
    }

    impl Keys {
        pub fn new(pressed: impl Fn() + Send + 'static) -> Option<Keys> {
            // Once, for as long as DoGit runs.
            let pressed: Box<Pressed> = Box::new(Box::new(pressed));
            let data = Box::into_raw(pressed).cast();
            let types = EventType { class: KEYBOARD, kind: HOT_KEY_PRESSED };
            // SAFETY: one event type is given, and `data` is never freed.
            let status = unsafe { InstallEventHandler(GetApplicationEventTarget(), on_pressed, 1, &types, data, null_mut()) };
            (status == 0).then_some(Keys { registered: Vec::new() })
        }

        /// For each of `codes`, whether macOS took it. It does not say when another app has it too.
        pub fn set(&mut self, codes: Vec<(u32, u32)>) -> Vec<bool> {
            for hotkey in self.registered.drain(..) {
                // SAFETY: it was registered below, and only once.
                unsafe { UnregisterEventHotKey(hotkey) };
            }
            let mut register = |(id, (modifiers, key))| {
                let mut hotkey = null_mut();
                // SAFETY: `hotkey` is set when the status is 0.
                let status = unsafe { RegisterEventHotKey(key, modifiers, HotKeyId { signature: SIGNATURE, id }, GetApplicationEventTarget(), 0, &mut hotkey) };
                if status == 0 {
                    self.registered.push(hotkey);
                }
                status == 0
            };
            (0..).zip(codes).map(&mut register).collect()
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    /// Not on this system: `new` returns `None`.
    pub struct Keys;

    impl Keys {
        pub fn new(_pressed: impl Fn() + Send + 'static) -> Option<Keys> {
            None
        }
        pub fn set(&mut self, _codes: Vec<(u32, u32)>) -> Vec<bool> {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;

    #[test]
    fn keys_have_their_codes_on_windows_and_macos() {
        let codes = |text: &str| [false, true].map(|mac| code(&Binding::parse(text).unwrap(), mac).ok());
        assert_eq!(codes("Ctrl+Alt+Shift+G"), [Some((7, 0x47)), Some((0x1a00, 5))]);
        // Cmd is the Command key on macOS, and Ctrl on Windows.
        assert_eq!(codes("Cmd+Alt+5"), [Some((3, 0x35)), Some((0x900, 23))]);
        assert_eq!(codes("Alt+F1"), [Some((1, 0x70)), Some((0x800, 122))]);
        assert_eq!(codes("Ctrl+F24"), [Some((2, 0x87)), None]);
        assert_eq!(codes("Ctrl+Z"), [Some((2, 0x5a)), Some((0x1000, 6))]);
        assert_eq!(codes("Ctrl+Alt+Home"), [Some((3, 0x24)), Some((0x1800, 115))]);
        assert_eq!(codes("Ctrl+Insert"), [Some((2, 0x2d)), None]);
        for text in ["F5", "Shift+G", "Ctrl+Alt+;", "Ctrl+F25"] {
            assert_eq!(codes(text), [None, None], "{text}");
        }
        // No two keys have the same code.
        let mut all: Vec<u32> = KEYS.iter().filter_map(|key| key.2).chain(MAC_LETTERS).chain(MAC_DIGITS).chain(MAC_FUNCTION).collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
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
