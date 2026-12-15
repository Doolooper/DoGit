// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod badge_view;
mod badges;
mod config;
mod branch_picker;
mod branches;
mod diff;
mod file_tree;
mod fuzzy;
mod git;
mod instance;
mod graph;
mod nav;
mod icons;
mod palette;
mod picker;
mod remote;
mod remote_view;
mod repo_picker;
mod repos;
mod shortcuts;
mod tray;
mod worktree;
mod worktree_view;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // `dogit [path]` opens that repository; with no argument, the current folder if it is one,
    // otherwise the app reopens the last repository used.
    let initial = std::env::args_os()
        .nth(1)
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

    // macOS draws app icons on Apple's grid (a smaller tile with a shadow), so the
    // Dock gets its own version; elsewhere the tile fills the icon.
    #[cfg(target_os = "macos")]
    const APP_ICON: &[u8] = include_bytes!("../assets/icon/icon-mac-512.png");
    #[cfg(not(target_os = "macos"))]
    const APP_ICON: &[u8] = include_bytes!("../assets/icon/icon-256.png");

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("DoGit")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0])
            .with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(APP_ICON).expect("bundled icon is a valid PNG"))),
        ..Default::default()
    };
    eframe::run_native("DoGit", options, Box::new(|cc| {
        icons::install(&cc.egui_ctx);
        Ok(Box::new(app::DoGitApp::new(&cc.egui_ctx, initial, listener)))
    }))
}
