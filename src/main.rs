// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod autostart;
mod badge_view;
mod badges;
mod blame_view;
mod config;
mod conflicts;
mod branch_picker;
mod branches;
mod code_view;
mod commit_ops;
mod diff;
mod dock;
mod errlog;
mod file_history;
mod highlight;
mod file_tree;
mod fonts;
mod fuzzy;
mod git;
mod instance;
mod graph;
mod nav;
mod icons;
mod palette;
mod key_input;
mod key_names;
mod picker;
mod presets;
mod remote;
mod remote_view;
mod repo_picker;
mod repos;
mod search;
mod search_view;
mod shortcuts;
mod stash;
mod stash_view;
mod title_bar;
mod themes;
mod tray;
mod watch;
mod worktree;
mod worktree_view;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // `dogit [path]` opens that repository; with no argument, the current folder if it is one,
    // otherwise the app reopens the last repository used. `--hidden` (start at sign-in)
    // starts in the menu bar or tray without a window.
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let hidden = args.iter().any(|arg| arg == autostart::HIDDEN_ARG);
    let initial = args
        .into_iter()
        .find(|arg| arg != autostart::HIDDEN_ARG)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok().filter(|dir| gix::discover(dir).is_ok()))
        .map(|path| std::path::absolute(&path).unwrap_or(path));

    // One DoGit at a time: if one is running, it opens the repository (or
    // just comes forward) and this launch ends here.
    let request = initial.clone().map_or(instance::Request::Show, instance::Request::Open);
    let listener = match repos::settings_dir().map(|dir| instance::start(&dir, &request)) {
        Some(instance::Start::Handed) => return Ok(()),
        Some(instance::Start::First(listener)) => listener,
        None => None,
    };
    if let Some(dir) = repos::settings_dir() {
        errlog::init(&dir);
    }

    // macOS draws app icons on Apple's grid (a smaller tile with a shadow), so the
    // Dock gets its own version; elsewhere the tile fills the icon.
    #[cfg(target_os = "macos")]
    const APP_ICON: &[u8] = include_bytes!("../assets/icon/icon-mac-512.png");
    #[cfg(not(target_os = "macos"))]
    const APP_ICON: &[u8] = include_bytes!("../assets/icon/icon-256.png");

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_visible(!hidden)
            .with_title("DoGit")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0])
            .with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(APP_ICON).expect("bundled icon is a valid PNG"))),
        ..Default::default()
    };
    // The toolbar goes in the title bar, beside the window buttons (step 23).
    #[cfg(target_os = "macos")]
    {
        options.viewport = options.viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    }
    // Hidden at login: out of the Dock from the start, as while hidden later.
    #[cfg(target_os = "macos")]
    if hidden {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            builder.with_activation_policy(ActivationPolicy::Accessory);
        }));
    }
    // Fonts named in the config are looked up while the window opens (step 24).
    let config = config::Config::load();
    let fonts = fonts::Loading::start(&config);
    eframe::run_native("DoGit", options, Box::new(|cc| {
        Ok(Box::new(app::DoGitApp::new(&cc.egui_ctx, config, fonts, initial, listener, hidden)))
    }))
}
