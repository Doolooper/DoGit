//! macOS: leaving the Dock while DoGit is hidden in the menu bar (`tray.rs`),
//! and being opened again there. Elsewhere nothing here does anything.

/// Leave the Dock while the window is hidden, as menu bar apps do; return to the Dock when it is shown. Must run on the main thread, as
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
    #[cfg(not(target_os = "macos"))]
    let _ = in_dock;
}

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
