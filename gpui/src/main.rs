//! DoGit's history, search, diffs, commits and stashes drawn with GPUI: an experiment
//! to compare with the egui app (see docs/GPUI.md).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The egui app's UI-free modules, unchanged. Only part of them is used here.
#[allow(dead_code)]
#[path = "../../src/actions.rs"]
mod actions;
#[allow(dead_code)]
#[path = "../../src/autostart.rs"]
mod autostart;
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
#[path = "../../src/instance.rs"]
mod instance;
#[allow(dead_code)]
#[path = "../../src/key_names.rs"]
mod key_names;
#[allow(dead_code)]
#[path = "../../src/nav.rs"]
mod nav;
#[allow(dead_code)]
#[path = "../../src/palette.rs"]
mod palette;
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
#[path = "../../src/tray.rs"]
mod tray;
#[allow(dead_code)]
#[path = "../../src/watch.rs"]
mod watch;
#[allow(dead_code)]
#[path = "../../src/worktree.rs"]
mod worktree;

mod blame_view;
mod branch_picker;
mod changes;
mod closing;
mod commit_menu;
mod diff_view;
mod edit;
mod field;
mod files;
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
mod title_bar;
mod view;

use std::path::PathBuf;
use std::time::Instant;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px, size};
use config::Config;
use instance::{Request, Start};
use keys::Quit;
use repos::RepoList;
use tray::Tray;
use view::DoGit;

fn main() {
    let started = Instant::now();
    // `dogit-gpui [path]`: that repository, the current folder if it is in one,
    // or the last one opened, here or in the egui app. With `--hidden` (start at
    // sign-in) it starts in the menu bar or tray, without a window.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let hidden = args.iter().any(|arg| arg == autostart::HIDDEN_ARG);
    let path = args
        .into_iter()
        .find(|arg| arg != autostart::HIDDEN_ARG)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok().filter(|dir| gix::discover(dir).is_ok()))
        .map(|path| repos::normalize(&path));
    // One at a time: a running one opens the repository, or just comes
    // forward, and this launch ends here. The egui app is not asked: it has a
    // file of its own, one folder up.
    let request = path.clone().map_or(Request::Show, Request::Open);
    let mut listener = match repos::settings_dir().map(|dir| instance::start(&dir.join("gpui"), &request)) {
        Some(Start::Handed) => return,
        Some(Start::First(listener)) => listener,
        None => None,
    };
    let path = path.or_else(|| RepoList::load().startup());
    if let Some(dir) = repos::settings_dir() {
        errlog::init(&dir);
    }
    let app = gpui_platform::application();
    // Out of the Dock from the start, as while hidden later. GPUI calls that headless.
    #[cfg(target_os = "macos")]
    let app = if hidden { app.with_windowing(gpui::WindowingRequest::Headless) } else { app };
    // macOS: opened again from Finder, Spotlight or the Dock while no window shows.
    app.on_reopen(|cx| {
        if let Some(window) = cx.windows().first().and_then(|window| window.downcast::<DoGit>()) {
            window.update(cx, |view, window, cx| view.come_forward(window, cx)).ok();
        }
    });
    app.run(move |cx: &mut App| {
        // Clicks in the tray's menu and later launches come on threads of their own.
        let (wake, woken) = async_channel::bounded(1);
        // When it is full, the window has yet to look.
        let wake = move || {
            let _ = wake.try_send(());
        };
        let requests = listener.as_ref().and_then(|listener| listener.serve(wake.clone()));
        let tray = Tray::new(wake, closing::decode_png);
        // Without an icon nothing could bring the window up.
        let (show, has_tray) = (!hidden || tray.is_none(), tray.is_some());
        // Dropped, it removes its file. The process ends without coming back here.
        cx.on_app_quit(move |_| {
            listener.take();
            async {}
        })
        .detach();
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let config = Config::load();
        let (x, y) = title_bar::buttons_at(title_bar::HEIGHT * config.zoom);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.0), px(800.0)), cx))),
            window_min_size: Some(size(px(title_bar::min_window_width()), px(400.0))),
            show,
            focus: show,
            titlebar: Some(TitlebarOptions { title: Some("DoGit (GPUI)".into()), appears_transparent: title_bar::IN_TOOLBAR, traffic_light_position: Some(point(px(x), px(y))) }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| DoGit::new(path, Box::new(RepoList::load), config, started, window, cx));
            view.update(cx, |view, cx| {
                view.serve(tray, requests, woken, window, cx);
                if !show {
                    view.started_hidden(cx);
                } else if hidden {
                    view.come_forward(window, cx);
                }
                if has_tray && autostart::supported() {
                    // On Windows this runs a program.
                    view.offer_sign_in(cx.background_spawn(async { autostart::refresh() }), autostart::set, cx);
                }
            });
            view
        })
        .detach_and_log_err(cx);
        if show {
            cx.activate(true);
        }
    });
}
