//! Windows: the minimise, maximise and close buttons at the right end of the
//! toolbar, which is the title bar there. The system does what they do: GPUI
//! tells it which area is which (`window_control_area`), so the maximise
//! button also opens Windows 11's snap layouts, and a press on the toolbar's
//! empty part moves the window. Like the system's own, they do not zoom.
//!
//! Built on every system, so that CI checks it everywhere; only Windows
//! draws it.

use gpui::{Div, IntoElement, ParentElement, PathBuilder, Styled, Window, WindowControlArea, canvas, div, point, prelude::*, px};

use crate::theme::{Theme, color};
use crate::title_bar;

/// The red of the system's close button under the mouse, and its glyph.
const CLOSE_HOVER: u32 = 0xc42b1c;
const CLOSE_GLYPH: u32 = 0xffffff;

#[derive(Clone, Copy)]
enum Glyph {
    Minimise,
    Maximise,
    Restore,
    Close,
}

/// The three buttons, as high as the toolbar; none in full screen.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn buttons(window: &Window, theme: &'static Theme) -> Option<Div> {
    if window.is_fullscreen() {
        return None;
    }
    // As the system's, quieter while another window is in front.
    let hue = if window.is_window_active() { theme.text } else { theme.weak };
    let size = if window.is_maximized() { Glyph::Restore } else { Glyph::Maximise };
    let buttons = div()
        .flex()
        .flex_shrink_0()
        .h_full()
        .child(button("caption-minimise", Glyph::Minimise, WindowControlArea::Min, hue, (theme.hover, hue)))
        .child(button("caption-maximise", size, WindowControlArea::Max, hue, (theme.hover, hue)))
        .child(button("caption-close", Glyph::Close, WindowControlArea::Close, hue, (CLOSE_HOVER, CLOSE_GLYPH)));
    Some(buttons)
}

/// `hover` is the background and the glyph's colour under the mouse.
fn button(id: &'static str, glyph: Glyph, area: WindowControlArea, hue: u32, hover: (u32, u32)) -> Div {
    div()
        .debug_selector(|| id.into())
        .window_control_area(area)
        // Or the toolbar's own area, which moves the window, would be found first.
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .h_full()
        .w(px(title_bar::CAPTION_BUTTON))
        .text_color(color(hue))
        .hover(move |el| el.bg(color(hover.0)).text_color(color(hover.1)))
        .child(paint(glyph))
}

/// The glyph, 10 pixels square with lines 1 pixel wide as the system's, in
/// the text colour of its button, which changes under the mouse.
fn paint(glyph: Glyph) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(1.0));
            let mut lines = |points: &[(f32, f32)]| {
                for (i, &(x, y)) in points.iter().enumerate() {
                    if i == 0 {
                        path.move_to(at(x, y));
                    } else {
                        path.line_to(at(x, y));
                    }
                }
            };
            match glyph {
                Glyph::Minimise => lines(&[(0.0, 5.5), (10.0, 5.5)]),
                Glyph::Maximise => lines(&[(0.5, 0.5), (9.5, 0.5), (9.5, 9.5), (0.5, 9.5), (0.5, 0.0)]),
                Glyph::Restore => {
                    lines(&[(0.5, 2.5), (7.5, 2.5), (7.5, 9.5), (0.5, 9.5), (0.5, 2.0)]);
                    lines(&[(2.5, 2.5), (2.5, 0.5), (9.5, 0.5), (9.5, 7.5), (7.5, 7.5)]);
                }
                Glyph::Close => {
                    lines(&[(0.0, 0.0), (10.0, 10.0)]);
                    lines(&[(10.0, 0.0), (0.0, 10.0)]);
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .flex_shrink_0()
    .size(px(10.0))
}
