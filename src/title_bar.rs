//! Where the toolbar goes when it is the window's title bar (step 23).
//!
//! On macOS the window draws under a transparent title bar, so the toolbar
//! sits beside the close, minimise and zoom buttons. It has to leave room
//! for them, and its row is centred on them whatever the zoom. The numbers
//! are in macOS points, measured on macOS 26; egui's points are those divided
//! by the zoom. Windows and Linux keep their system title bar. UI-free.

/// Right edge of the window buttons, plus a gap.
const BUTTONS_WIDTH: f32 = 76.0;
/// Height of the window buttons' centre line.
const BUTTONS_CENTER: f32 = 16.0;

/// Room the toolbar leaves for the window buttons, in egui points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    /// Space before the first toolbar button.
    pub left: f32,
    /// Space above and below the toolbar row.
    pub above: f32,
}

/// The toolbar's room around the window buttons, or `None` where there are
/// none to make room for: other systems, and full screen (the title bar is
/// hidden there). `row` is the toolbar row's height and `margin` the panel's
/// top margin, both in egui points; `zoom` is egui's zoom factor.
pub fn room(mac: bool, fullscreen: bool, zoom: f32, row: f32, margin: f32) -> Option<Room> {
    if !mac || fullscreen {
        return None;
    }
    Some(Room { left: BUTTONS_WIDTH / zoom, above: (BUTTONS_CENTER / zoom - row / 2.0 - margin).max(1.0) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centres_the_row_on_the_window_buttons() {
        assert_eq!(room(false, false, 1.0, 20.0, 2.0), None);
        assert_eq!(room(true, true, 1.0, 20.0, 2.0), None);
        for zoom in [0.5, 0.75, 1.0, 1.1] {
            let room = room(true, false, zoom, 20.0, 2.0).unwrap();
            // The row's centre, in macOS points, is on the buttons' centre line.
            let centre = (2.0 + room.above + 10.0) * zoom;
            assert!((centre - BUTTONS_CENTER).abs() < 0.01, "zoom {zoom}: {centre}");
            assert!((room.left * zoom - BUTTONS_WIDTH).abs() < 0.01);
        }
        // Zoomed in, the row cannot rise above the top edge.
        assert_eq!(room(true, false, 3.0, 20.0, 2.0).unwrap().above, 1.0);
    }
}
