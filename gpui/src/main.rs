//! DoGit's history, search, diffs, commits and stashes drawn with GPUI: an experiment
//! to compare with the egui app (see docs/GPUI.md).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The egui app's UI-free modules, unchanged. Only part of them is used here.
#[allow(dead_code)]
#[path = "../../src/actions.rs"]
mod actions;
#[allow(dead_code)]
#[path = "../../src/badges.rs"]
mod badges;
#[allow(dead_code)]
#[path = "../../src/branches.rs"]
mod branches;
#[allow(dead_code)]
#[path = "../../src/commit_ops.rs"]
mod commit_ops;
#[allow(dead_code)]
#[path = "../../src/config.rs"]
mod config;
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
#[path = "../../src/file_tree.rs"]
mod file_tree;
#[allow(dead_code)]
#[path = "../../src/fuzzy.rs"]
mod fuzzy;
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
#[path = "../../src/key_names.rs"]
mod key_names;
#[path = "../../src/presets.rs"]
mod presets;
#[path = "../../src/remote.rs"]
mod remote;
#[allow(dead_code)]
#[path = "../../src/repos.rs"]
mod repos;
#[allow(dead_code)]
#[path = "../../src/search.rs"]
mod search;
// Its egui half uses the scopes.
#[allow(dead_code, unused_imports)]
#[path = "../../src/shortcuts.rs"]
mod shortcuts;
#[allow(dead_code)]
#[path = "../../src/stash.rs"]
mod stash;
#[allow(dead_code)]
#[path = "../../src/watch.rs"]
mod watch;
#[allow(dead_code)]
#[path = "../../src/worktree.rs"]
mod worktree;

mod blame_view;
mod branch_picker;
mod changes;
mod commit_menu;
mod diff_view;
mod edit;
mod field;
mod file_menu;
mod fonts;
mod icons;
mod keys;
mod look;
mod parts;
mod picker;
mod remote_view;
mod repo_picker;
mod settings;
mod shortcut_list;
mod stashes;
mod theme;
mod view;

use std::path::PathBuf;
use std::time::Instant;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use config::Config;
use keys::Quit;
use repos::RepoList;
use view::DoGit;

fn main() {
    let started = Instant::now();
    // `dogit-gpui [path]`: that repository, the current folder if it is in one,
    // or the last one opened, here or in the egui app.
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok().filter(|dir| gix::discover(dir).is_ok()))
        .map(|path| repos::normalize(&path))
        .or_else(|| RepoList::load().startup());
    if let Some(dir) = repos::settings_dir() {
        errlog::init(&dir);
    }
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.0), px(800.0)), cx))),
            window_min_size: Some(size(px(760.0), px(400.0))),
            titlebar: Some(TitlebarOptions { title: Some("DoGit (GPUI)".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| cx.new(|cx| DoGit::new(path, Box::new(RepoList::load), Config::load(), started, window, cx)))
            .detach_and_log_err(cx);
        cx.activate(true);
    });
}
