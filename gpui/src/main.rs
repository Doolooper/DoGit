//! DoGit's history, commit details and diffs drawn with GPUI: an experiment
//! to compare with the egui app (see docs/GPUI.md).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The egui app's UI-free modules, unchanged. Only part of them is used here.
#[allow(dead_code)]
#[path = "../../src/badges.rs"]
mod badges;
#[allow(dead_code)]
#[path = "../../src/conflicts.rs"]
mod conflicts;
#[allow(dead_code)]
#[path = "../../src/diff.rs"]
mod diff;
#[allow(dead_code)]
#[path = "../../src/errlog.rs"]
mod errlog;
#[allow(dead_code)]
#[path = "../../src/file_history.rs"]
mod file_history;
#[allow(dead_code)]
#[path = "../../src/git.rs"]
mod git;
#[allow(dead_code)]
#[path = "../../src/graph.rs"]
mod graph;
#[allow(dead_code)]
#[path = "../../src/highlight.rs"]
mod highlight;
#[allow(dead_code)]
#[path = "../../src/stash.rs"]
mod stash;
#[allow(dead_code)]
#[path = "../../src/worktree.rs"]
mod worktree;

mod parts;
mod theme;
mod view;

use std::path::PathBuf;
use std::time::Instant;

use gpui::{App, Bounds, Focusable, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use view::{DoGit, Open, Quit, Reload};

fn main() {
    let started = Instant::now();
    // `dogit-gpui [path]`: that repository, or the current folder if it is one.
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok().filter(|dir| gix::discover(dir).is_ok()))
        .map(|path| std::path::absolute(&path).unwrap_or(path));
    gpui_platform::application().run(move |cx: &mut App| {
        view::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu::new("DoGit").items([MenuItem::action("Open…", Open), MenuItem::action("Reload", Reload), MenuItem::action("Quit DoGit", Quit)])]);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.0), px(800.0)), cx))),
            window_min_size: Some(size(px(640.0), px(400.0))),
            titlebar: Some(TitlebarOptions { title: Some("DoGit (GPUI)".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| DoGit::new(path, started, cx));
            view.focus_handle(cx).focus(window, cx);
            view
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
