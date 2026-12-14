// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod diff;
mod git;
mod graph;
mod remote;
mod remote_view;
mod worktree;
mod worktree_view;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // `dogit [path]` opens that repository; with no argument, the current folder if it is one.
    let initial = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok().filter(|dir| gix::discover(dir).is_ok()));

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("DoGit")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };
    eframe::run_native("DoGit", options, Box::new(|_cc| Ok(Box::new(app::DoGitApp::new(initial)))))
}
