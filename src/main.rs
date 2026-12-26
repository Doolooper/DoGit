//! DoGit: a small, fast desktop Git GUI, drawn with GPUI. This file starts it
//! and opens the window; `view.rs` is what is in it.

// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod autostart;
mod badges;
mod bisecting;
mod blame_view;
mod branch_ops;
mod branch_picker;
mod branches;
mod caption;
mod changes;
mod cloning;
mod closing;
mod commit_help;
mod commit_menu;
mod commit_ops;
mod compare;
mod config;
mod conflicts;
mod diff;
mod diff_view;
mod difftool;
mod discard;
mod edit;
mod errlog;
mod fetching;
mod code_select;
mod field;
mod file_history;
mod file_menu;
mod file_tree;
mod files;
mod filters;
mod fonts;
mod find;
mod find_bar;
mod fuzzy;
mod git;
mod gitlog;
mod gitlog_view;
mod graph;
mod highlight;
mod hotkey;
mod icons;
mod ignore;
mod instance;
mod key_names;
mod keys;
mod selection;
mod joining;
mod log_view;
mod look;
mod nav;
mod palette;
mod partial;
mod patches;
mod pickaxe;
mod parts;
mod picker;
mod presets;
mod rebase_view;
mod rebasing;
mod reflog;
mod reflog_view;
mod rows;
mod push_to;
mod remote;
mod remote_view;
mod remotes;
mod remotes_view;
mod repo_picker;
mod repos;
mod search;
mod settings;
mod shortcut_list;
mod shortcuts;
mod stash;
mod stash_form;
mod stashes;
mod stop;
mod suggest;
mod theme;
mod title_bar;
mod tray;
mod view;
mod watch;
mod whitespace;
mod words;
mod worktree;
mod worktrees;

use std::path::PathBuf;
use std::time::Instant;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px, size};
use config::Config;
use hotkey::Hotkey;
use instance::{Request, Start};
use keys::Quit;
use repos::RepoList;
use tray::Tray;
use view::DoGit;

fn main() {
    let started = Instant::now();
    // `dogit [path]`: that repository, the current folder if it is in one,
    // or the last one opened. With `--hidden` (start at sign-in) it starts in
    // the menu bar or tray, without a window.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let hidden = args.iter().any(|arg| arg == autostart::HIDDEN_ARG);
    let path = args
        .into_iter()
        .find(|arg| arg != autostart::HIDDEN_ARG)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok().filter(|dir| gix::discover(dir).is_ok()))
        .map(|path| repos::normalize(&path));
    // One at a time: a running one opens the repository, or just comes
    // forward, and this launch ends here.
    let request = path.clone().map_or(Request::Show, Request::Open);
    let mut listener = match repos::settings_dir().map(|dir| instance::start(&dir, &request)) {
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
        let hotkey = Hotkey::new(wake.clone());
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
            titlebar: Some(TitlebarOptions { title: Some("DoGit".into()), appears_transparent: title_bar::IN_TOOLBAR, traffic_light_position: Some(point(px(x), px(y))) }),
            app_id: Some("dogit".into()),
            #[cfg(target_os = "linux")]
            icon: window_icon(),
            ..Default::default()
        };
        #[cfg(target_os = "macos")]
        set_dock_icon();
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| DoGit::new(path, Box::new(RepoList::load), config, started, window, cx));
            view.update(cx, |view, cx| {
                view.serve(tray, hotkey, requests, woken, window, cx);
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

/// The Dock's icon is drawn on Apple's grid (a smaller tile with a shadow);
/// elsewhere the tile fills the icon. An app bundle would bring its own.
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};

    let data = objc2_foundation::NSData::with_bytes(include_bytes!("../assets/icon/icon-mac-512.png"));
    if let (Some(main), Some(image)) = (MainThreadMarker::new(), NSImage::initWithData(NSImage::alloc(), &data)) {
        // SAFETY: a valid image, set on the main thread.
        unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&image)) };
    }
}

/// X11 shows this one; Wayland takes the icon of an installed app named like
/// the window's `app_id`. On Windows `build.rs` puts it in the .exe.
#[cfg(target_os = "linux")]
fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let (rgba, width, height) = closing::decode_png(include_bytes!("../assets/icon/icon-256.png"))?;
    image::RgbaImage::from_raw(width, height, rgba).map(std::sync::Arc::new)
}
