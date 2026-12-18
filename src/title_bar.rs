//! The toolbar as the window's title bar, on macOS and Windows. On macOS the
//! window draws under a transparent title bar, and its close, minimise and
//! zoom buttons sit in the toolbar, which leaves room for them. On Windows
//! there is no system title bar, and the toolbar ends in buttons of our own
//! (`caption.rs`). Linux keeps the system's title bar above the toolbar.
//!
//! The window buttons do not zoom, on either system, so these numbers are
//! real pixels (`px`).

/// The toolbar's height at zoom 1.0.
pub const HEIGHT: f32 = 38.0;

pub const IN_TOOLBAR: bool = cfg!(any(target_os = "macos", windows));

/// Windows: the width of each of our minimise, maximise and close buttons, as
/// the system's.
pub const CAPTION_BUTTON: f32 = 46.0;

/// The window buttons on macOS 26 and later; they are 14 high before that.
const BUTTON: f32 = 16.0;
/// From the left edge of the first to the right edge of the third.
const BUTTONS_WIDTH: f32 = 62.0;
const LEFT: f32 = 12.0;

/// The corner of the first window button, for a toolbar `height` pixels high.
pub fn buttons_at(height: f32) -> (f32, f32) {
    (LEFT, ((height - BUTTON) / 2.0).max(1.0))
}

/// The narrowest window: the toolbar fits in this up to zoom 1.5, and the window buttons come on top.
const TOOLBAR: f32 = 820.0;

pub fn min_window_width() -> f32 {
    TOOLBAR + buttons_width()
}

/// What the window buttons take of the toolbar, beside what it has anyway.
fn buttons_width() -> f32 {
    if cfg!(target_os = "macos") {
        room() - LEFT
    } else if cfg!(windows) {
        3.0 * CAPTION_BUTTON
    } else {
        0.0
    }
}

/// Where the toolbar's own content starts.
pub fn room() -> f32 {
    LEFT + BUTTONS_WIDTH + 12.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_buttons_are_in_the_middle_of_the_toolbar() {
        for zoom in [0.5, 1.0, 1.1, 3.0] {
            let (x, y) = buttons_at(HEIGHT * zoom);
            assert!((y + BUTTON / 2.0 - HEIGHT * zoom / 2.0).abs() < 0.01, "zoom {zoom}");
            assert!(x + BUTTONS_WIDTH < room());
        }
    }

    #[test]
    fn the_narrowest_window_has_room_for_the_window_buttons() {
        let room = min_window_width() - TOOLBAR;
        if cfg!(target_os = "macos") {
            assert!(room >= BUTTONS_WIDTH);
        } else if cfg!(windows) {
            assert_eq!(room, 138.0);
        } else {
            assert_eq!(room, 0.0);
        }
    }
}
