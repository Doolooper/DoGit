//! Sizes and fonts from the config: the zoom, the code size and the two
//! fonts. Sizes in the views are in points at zoom 1.0 (`pt`), which GPUI
//! scales with its rem; only what is measured or painted needs `scaled`.

use gpui::{App, Font, Global, Pixels, Rems, ScrollHandle, SharedString, UniformListScrollHandle, Window, font, px, rems};

use crate::config::{CODE_SIZE, Config};
use crate::diff;

/// GPUI's rem at zoom 1.0.
const REM: f32 = 16.0;

struct Look {
    zoom: f32,
    code_size: f32,
    ui_font: Option<SharedString>,
    code_font: Option<SharedString>,
    /// Code is coloured by language.
    highlight: bool,
    show_whitespace: bool,
    side_by_side: bool,
    word_wrap: bool,
    dock_git_commands: bool,
    fetch: crate::fetching::FetchKind,
    auto_fetch: (crate::fetching::AutoFetch, u32),
    diff: diff::Options,
}

impl Global for Look {}

/// Use the sizes of `config` from the next frame on, with fonts GPUI has (`fonts.rs`).
pub fn apply(config: &Config, ui_font: Option<SharedString>, code_font: Option<SharedString>, cx: &mut App) {
    cx.set_global(Look { zoom: config.zoom, code_size: config.code_size, ui_font, code_font, highlight: config.highlight, show_whitespace: config.show_whitespace, side_by_side: config.side_by_side, word_wrap: config.word_wrap, dock_git_commands: config.dock_git_commands, fetch: config.fetch, auto_fetch: (config.auto_fetch, config.auto_fetch_minutes), diff: diff::Options { ignore_space: config.ignore_whitespace, whole: config.whole_file } });
    cx.refresh_windows();
}

/// `points` at zoom 1.0, for the size of an element.
pub fn pt(points: f32) -> Rems {
    rems(points / REM)
}

/// Whether diffs and blame colour code by language (`highlight` in the config).
pub fn highlight(cx: &App) -> bool {
    cx.try_global::<Look>().is_none_or(|look| look.highlight)
}

/// Whether spaces and tabs of code are drawn as `·` and `→` (`show_whitespace`).
pub fn show_whitespace(cx: &App) -> bool {
    cx.try_global::<Look>().is_some_and(|look| look.show_whitespace)
}

/// What the Fetch button runs (`fetch`).
pub fn fetch(cx: &App) -> crate::fetching::FetchKind {
    cx.try_global::<Look>().map(|look| look.fetch).unwrap_or_default()
}

/// What fetches by itself, and every how many minutes (`auto_fetch`, `auto_fetch_minutes`).
pub fn auto_fetch(cx: &App) -> (crate::fetching::AutoFetch, u32) {
    cx.try_global::<Look>().map_or((Default::default(), crate::fetching::AUTO_DEFAULT_MINUTES), |look| look.auto_fetch)
}

/// Whether diffs are drawn side by side (`side_by_side`).
pub fn side_by_side(cx: &App) -> bool {
    cx.try_global::<Look>().is_some_and(|look| look.side_by_side)
}

/// Whether the long lines of diffs go on in the next row (`word_wrap`).
pub fn word_wrap(cx: &App) -> bool {
    cx.try_global::<Look>().is_some_and(|look| look.word_wrap)
}

/// Whether the Git commands are docked at the bottom of the window (`dock_git_commands`).
pub fn dock_git_commands(cx: &App) -> bool {
    cx.try_global::<Look>().is_some_and(|look| look.dock_git_commands)
}

/// How diffs are made: without changes of whitespace (`ignore_whitespace`),
/// the whole file (`whole_file`).
pub fn diff_options(cx: &App) -> diff::Options {
    cx.try_global::<Look>().map_or_else(diff::Options::default, |look| look.diff)
}

pub fn zoom(cx: &App) -> f32 {
    cx.try_global::<Look>().map_or(1.0, |look| look.zoom)
}

/// Tell GPUI the zoom; before anything is laid out.
pub fn set_zoom(window: &mut Window, cx: &App) {
    window.set_rem_size(px(REM * zoom(cx)));
}

/// `points` at zoom 1.0 as they are on the screen.
pub fn scaled(points: f32, cx: &App) -> Pixels {
    px(points * zoom(cx))
}

/// What `scaled` makes into `pixels`.
pub fn points(pixels: Pixels, cx: &App) -> f32 {
    pixels / px(zoom(cx))
}

/// Keeps lists where they are when the zoom changes: GPUI has their places in pixels.
pub struct Places(f32);

impl Places {
    pub fn new(cx: &App) -> Self {
        Self(zoom(cx))
    }

    /// Call it before drawing the lists.
    pub fn keep<const N: usize>(&mut self, lists: [ScrollHandle; N], cx: &App) {
        let by = zoom(cx) / std::mem::replace(&mut self.0, zoom(cx));
        if by != 1.0 {
            for list in lists {
                list.set_offset(list.offset() * by);
            }
        }
    }
}

/// The scroll position of a list, for `Places::keep`.
pub fn of_list(list: &UniformListScrollHandle) -> ScrollHandle {
    list.0.borrow().base_handle.clone()
}

/// The size of code, and of hashes.
pub fn code_size(cx: &App) -> Rems {
    pt(code_points(cx))
}

fn code_points(cx: &App) -> f32 {
    cx.try_global::<Look>().map_or(CODE_SIZE, |look| look.code_size)
}

/// The height of a row or the width of a column of code, in points: `points`
/// at the usual code size, more for a larger one.
pub fn for_code(points: f32, cx: &App) -> f32 {
    (points * (code_points(cx) / CODE_SIZE).max(1.0)).round()
}

/// The size of code text on the screen.
pub fn code_pixels(cx: &App) -> Pixels {
    scaled(code_points(cx), cx)
}


pub fn code_font(cx: &App) -> Font {
    font(cx.try_global::<Look>().and_then(|look| look.code_font.clone()).unwrap_or_else(|| built_in_code_font().into()))
}

pub fn built_in_code_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "monospace"
    }
}

/// The font for everything else; `None` for the system's.
pub fn ui_font(cx: &App) -> Option<SharedString> {
    cx.try_global::<Look>()?.ui_font.clone()
}
