//! The tray icon (menu bar icon on macOS) and its menu: Show DoGit, Open
//! recent ▸, Fetch, Quit. Windows and macOS only; on Linux `Tray::new`
//! returns `None` and closing the window quits as usual.
//!
//! Menu clicks arrive on the tray library's own thread; they are sent over a
//! channel and wake egui with `request_repaint`, so the app sees them in
//! `App::logic` even while its window is hidden. What the menu holds and
//! what each item means is plain code with tests; only `platform` touches
//! the tray library.

use std::path::PathBuf;

use crate::repos;

/// What a tray menu item (or a click on the icon) asks the app to do.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))] // no tray on Linux
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    Open(PathBuf),
    Fetch,
    Quit,
}

/// At most this many repositories in "Open recent".
pub const MAX_RECENT: usize = 10;

// Menu item ids. No tray on Linux, so there these and the menu helpers
// below are used only by the tests.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
const SHOW: &str = "show";
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
const FETCH: &str = "fetch";
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
const QUIT: &str = "quit";
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
const RECENT: &str = "recent:";

/// Where DoGit stays when its window is closed, as the user calls it.
pub fn place() -> &'static str {
    if cfg!(target_os = "macos") { "menu bar" } else { "tray" }
}

/// The repositories for "Open recent": pinned first, then recent, each once.
pub fn recent_entries(pinned: &[PathBuf], recent: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for path in pinned.iter().chain(recent) {
        if out.len() == MAX_RECENT {
            break;
        }
        if !out.iter().any(|p| repos::same_path(p, path)) {
            out.push(path.clone());
        }
    }
    out
}

/// Menu labels for `paths`: the folder name, with its parent folder when
/// two repositories share a name.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub fn labels(paths: &[PathBuf]) -> Vec<String> {
    let names: Vec<String> = paths.iter().map(|p| repos::display_name(p)).collect();
    names
        .iter()
        .zip(paths)
        .map(|(name, path)| {
            let shared = names.iter().filter(|n| *n == name).count() > 1;
            match path.parent().and_then(|p| p.file_name()) {
                Some(parent) if shared => format!("{name} ({})", parent.to_string_lossy()),
                _ => name.clone(),
            }
        })
        .collect()
}

/// The command for a menu item id, given the repositories the menu shows.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn command(id: &str, repos: &[PathBuf]) -> Option<TrayCommand> {
    match id {
        SHOW => Some(TrayCommand::Show),
        FETCH => Some(TrayCommand::Fetch),
        QUIT => Some(TrayCommand::Quit),
        _ => id.strip_prefix(RECENT)?.parse::<usize>().ok().and_then(|i| repos.get(i)).map(|p| TrayCommand::Open(p.clone())),
    }
}

pub use platform::Tray;

#[cfg(any(windows, target_os = "macos"))]
mod platform {
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, channel};

    use eframe::egui;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

    use super::{FETCH, QUIT, RECENT, SHOW, TrayCommand, command, labels};

    pub struct Tray {
        /// Kept alive: dropping it removes the icon.
        icon: TrayIcon,
        recent_menu: Submenu,
        /// The repositories "Open recent" shows, by item index.
        repos: Vec<PathBuf>,
        tooltip: String,
        rx: Receiver<String>,
    }

    impl Tray {
        /// Put the icon in the tray. `None` if the system refuses.
        pub fn new(ctx: &egui::Context) -> Option<Tray> {
            let (tx, rx) = channel::<String>();
            let menu_ctx = ctx.clone();
            let menu_tx = tx.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                let _ = menu_tx.send(event.id.0);
                menu_ctx.request_repaint();
            })));
            // Windows: a left click on the icon shows the window; the menu is on the right button.
            #[cfg(windows)]
            {
                use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
                let click_ctx = ctx.clone();
                TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        let _ = tx.send(SHOW.to_string());
                        click_ctx.request_repaint();
                    }
                }));
            }
            #[cfg(not(windows))]
            drop(tx);

            let menu = Menu::new();
            let recent_menu = Submenu::new("Open recent", false);
            let items: [&dyn tray_icon::menu::IsMenuItem; 5] = [
                &MenuItem::with_id(SHOW, "Show DoGit", true, None),
                &recent_menu,
                &MenuItem::with_id(FETCH, "Fetch", true, None),
                &PredefinedMenuItem::separator(),
                &MenuItem::with_id(QUIT, "Quit DoGit", true, None),
            ];
            for item in items {
                menu.append(item).ok()?;
            }

            let builder = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("DoGit");
            #[cfg(target_os = "macos")]
            let builder = builder.with_icon_templated(icon()?);
            #[cfg(windows)]
            let builder = builder.with_icon(icon()?).with_menu_on_left_click(false);
            let icon = builder.build().ok()?;
            Some(Tray { icon, recent_menu, repos: Vec::new(), tooltip: "DoGit".to_string(), rx })
        }

        /// Commands from menu clicks since the last call.
        pub fn poll(&mut self) -> Vec<TrayCommand> {
            self.rx.try_iter().filter_map(|id| command(&id, &self.repos)).collect()
        }

        /// Show these repositories under "Open recent" (rebuilt only when they change).
        pub fn set_repos(&mut self, repos: Vec<PathBuf>) {
            if repos == self.repos {
                return;
            }
            while self.recent_menu.remove_at(0).is_some() {}
            for (i, label) in labels(&repos).iter().enumerate() {
                let _ = self.recent_menu.append(&MenuItem::with_id(format!("{RECENT}{i}"), label, true, None));
            }
            self.recent_menu.set_enabled(!repos.is_empty());
            self.repos = repos;
        }

        pub fn set_tooltip(&mut self, text: &str) {
            if text != self.tooltip {
                let _ = self.icon.set_tooltip(Some(text));
                self.tooltip = text.to_string();
            }
        }
    }

    /// macOS: the black sprout as a template image, which the menu bar tints;
    /// 64 px drawn at 16 pt. Windows: the coloured app icon.
    fn icon() -> Option<Icon> {
        #[cfg(target_os = "macos")]
        let (png, scale) = (&include_bytes!("../assets/icon/tray-64.png")[..], 4.0);
        #[cfg(windows)]
        let (png, scale) = (&include_bytes!("../assets/icon/icon-32.png")[..], 1.0);
        let data = eframe::icon_data::from_png_bytes(png).ok()?;
        Icon::from_rgba_with_scale(data.rgba, data.width, data.height, scale).ok()
    }

    /// macOS: while the window is hidden, leave the Dock, as menu bar apps
    /// do; return to the Dock when it is shown. Must run on the main thread, as
    /// `App::logic` and `App::ui` do.
    pub fn set_in_dock(in_dock: bool) {
        #[cfg(target_os = "macos")]
        {
            use objc2::MainThreadMarker;
            use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let app = NSApplication::sharedApplication(mtm);
            let policy = if in_dock { NSApplicationActivationPolicy::Regular } else { NSApplicationActivationPolicy::Accessory };
            app.setActivationPolicy(policy);
            if in_dock {
                #[allow(deprecated)] // `activate` needs macOS 14
                app.activateIgnoringOtherApps(true);
            }
        }
        #[cfg(windows)]
        let _ = in_dock;
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use std::path::PathBuf;

    use eframe::egui;

    use super::TrayCommand;

    /// No tray on this system: `new` returns `None`.
    pub struct Tray;

    impl Tray {
        pub fn new(_ctx: &egui::Context) -> Option<Tray> {
            None
        }
        pub fn poll(&mut self) -> Vec<TrayCommand> {
            Vec::new()
        }
        pub fn set_repos(&mut self, _repos: Vec<PathBuf>) {}
        pub fn set_tooltip(&mut self, _text: &str) {}
    }

    pub fn set_in_dock(_in_dock: bool) {}
}

pub use platform::set_in_dock;
pub use reopen::{take_reopen, watch_reopen};

/// macOS: opening DoGit again from Finder, Spotlight or the Dock while it
/// runs sends it a "reopen" event instead of starting a second copy. winit
/// does not pass that on, so this adds the app delegate method AppKit asks
/// (`applicationShouldHandleReopen:hasVisibleWindows:`) to winit's delegate
/// class. The app checks `take_reopen` in `App::logic` and shows its window
/// if it was hidden in the menu bar. Elsewhere both do nothing.
#[cfg(target_os = "macos")]
mod reopen {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use eframe::egui;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{Encode, MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;

    static CTX: OnceLock<egui::Context> = OnceLock::new();
    static REOPENED: AtomicBool = AtomicBool::new(false);

    type Handler = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, Bool) -> Bool;

    extern "C-unwind" fn should_handle_reopen(_this: *mut AnyObject, _cmd: Sel, _app: *mut AnyObject, _visible: Bool) -> Bool {
        REOPENED.store(true, Ordering::Relaxed);
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
        Bool::YES // AppKit still does its part: un-minimize a window from the Dock
    }

    pub fn watch_reopen(ctx: &egui::Context) {
        let _ = CTX.set(ctx.clone());
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(delegate) = app.delegate() else {
            return;
        };
        let object: &AnyObject = (*delegate).as_ref();
        let class: &AnyClass = object.class();
        let name = sel!(applicationShouldHandleReopen:hasVisibleWindows:);
        if class.instance_method(name).is_some() {
            return; // a newer winit handles it
        }
        let types = format!("{}{}{}{}{}", Bool::ENCODING, <*mut AnyObject>::ENCODING, Sel::ENCODING, <*mut AnyObject>::ENCODING, Bool::ENCODING);
        let Ok(types) = std::ffi::CString::new(types) else {
            return;
        };
        // SAFETY: the function has the C signature named by `types`
        // (BOOL, self, _cmd, NSApplication *, BOOL), as the runtime expects
        // of a method implementation; the class outlives the process.
        unsafe {
            let imp: Imp = std::mem::transmute::<Handler, Imp>(should_handle_reopen);
            objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), name, imp, types.as_ptr());
        }
        // AppKit notes which methods a delegate has when it is set.
        app.setDelegate(Some(&delegate));
    }

    /// True once after each reopen event.
    pub fn take_reopen() -> bool {
        REOPENED.swap(false, Ordering::Relaxed)
    }
}

#[cfg(not(target_os = "macos"))]
mod reopen {
    pub fn watch_reopen(_ctx: &eframe::egui::Context) {}
    pub fn take_reopen() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn recent_is_pinned_first_without_repeats_and_capped() {
        let pinned = paths(&["/a", "/b"]);
        let recent = paths(&["/b", "/c"]);
        assert_eq!(recent_entries(&pinned, &recent), paths(&["/a", "/b", "/c"]));
        let many: Vec<PathBuf> = (0..20).map(|i| PathBuf::from(format!("/r{i}"))).collect();
        assert_eq!(recent_entries(&[], &many).len(), MAX_RECENT);
    }

    #[test]
    fn labels_add_the_parent_when_names_clash() {
        let list = paths(&["/work/api", "/home/api", "/work/web"]);
        assert_eq!(labels(&list), vec!["api (work)", "api (home)", "web"]);
    }

    #[test]
    fn menu_ids_become_commands() {
        let list = paths(&["/a", "/b"]);
        assert_eq!(command(SHOW, &list), Some(TrayCommand::Show));
        assert_eq!(command(FETCH, &list), Some(TrayCommand::Fetch));
        assert_eq!(command(QUIT, &list), Some(TrayCommand::Quit));
        assert_eq!(command("recent:1", &list), Some(TrayCommand::Open(PathBuf::from("/b"))));
        assert_eq!(command("recent:7", &list), None);
        assert_eq!(command("other", &list), None);
    }
}
