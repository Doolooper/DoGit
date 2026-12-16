//! The toolbar as the window's title bar, on macOS: the window draws under a
//! transparent title bar, and its close, minimise and zoom buttons sit in the
//! toolbar, which leaves room for them. Windows and Linux keep the system's
//! title bar above the toolbar.
//!
//! The egui app (`src/title_bar.rs`) moves the toolbar to the buttons; GPUI can
//! move the buttons. They do not zoom, so these numbers are real pixels (`px`).

/// The toolbar's height at zoom 1.0.
pub const HEIGHT: f32 = 38.0;

pub const IN_TOOLBAR: bool = cfg!(target_os = "macos");

/// The window buttons on macOS 26 and later; they are 14 high before that.
const BUTTON: f32 = 16.0;
/// From the left edge of the first to the right edge of the third.
const BUTTONS_WIDTH: f32 = 62.0;
const LEFT: f32 = 12.0;

/// The corner of the first window button, for a toolbar `height` pixels high.
pub fn buttons_at(height: f32) -> (f32, f32) {
    (LEFT, ((height - BUTTON) / 2.0).max(1.0))
}

/// The narrowest window: the toolbar fits in 760 pixels up to zoom 1.5, and the window buttons come on top.
pub fn min_window_width() -> f32 {
    760.0 + if IN_TOOLBAR { room() - LEFT } else { 0.0 }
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
}
