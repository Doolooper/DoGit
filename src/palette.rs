//! The app's own colours, one palette per theme preset (`presets.rs`): graph
//! lanes, change letters (A/M/D/R), diff line backgrounds, history badges and
//! code highlighting; and the panels, text and controls of the presets that
//! are ours. UI-free: each front end turns the numbers into its own colour
//! type (`themes.rs` for egui, `gpui/src/theme.rs`).
//!
//! The tests of both front ends hold them to the same contrast rules
//! (`tests::check`), against the background each one draws on.

use crate::diff::ChangeKind;
use crate::highlight::Token;

/// Colours are `0xrrggbb`, but those of the diff rows `0xrrggbbaa`, until a
/// front end makes them its own `C`.
#[derive(Clone)]
pub struct Palette<C = u32> {
    /// Graph lines and dots, picked by lane number.
    pub lanes: [C; 8],
    pub added: C,
    pub deleted: C,
    pub modified: C,
    pub renamed: C,
    pub diff_added_bg: C,
    pub diff_removed_bg: C,
    pub diff_hunk_bg: C,
    /// Filled badge of the checked-out branch; its text is white.
    pub badge_current: C,
    /// Outline of local-branch badges.
    pub badge_local: C,
    /// Outline and mark of tag badges.
    pub badge_tag: C,
    /// Code highlighting, in `Token` order: keyword, string, comment,
    /// constant, function, type.
    pub code: [C; 6],
}

impl<C: Copy> Palette<C> {
    pub fn lane(&self, lane: usize) -> C {
        self.lanes[lane % self.lanes.len()]
    }

    pub fn token(&self, token: Token) -> C {
        self.code[match token {
            Token::Keyword => 0,
            Token::String => 1,
            Token::Comment => 2,
            Token::Constant => 3,
            Token::Function => 4,
            Token::Type => 5,
        }]
    }

    pub fn change(&self, kind: ChangeKind) -> C {
        match kind {
            ChangeKind::Added => self.added,
            ChangeKind::Deleted => self.deleted,
            ChangeKind::Modified => self.modified,
            ChangeKind::Renamed | ChangeKind::Copied => self.renamed,
        }
    }
}

/// Tuned for egui's dark panel (gray 27).
pub const DARK: Palette = Palette {
    lanes: [0x4c9aff, 0x3fb950, 0xf0883e, 0xbc8cff, 0xff7b72, 0x39c5cf, 0xd29922, 0xf778ba],
    added: 0x3fb950,
    deleted: 0xf85149,
    modified: 0xd29922,
    renamed: 0x4c9aff,
    diff_added_bg: 0x2ea0432d,
    diff_removed_bg: 0xf851492d,
    diff_hunk_bg: 0x388bfd1e,
    badge_current: 0x2f6fd6,
    badge_local: 0x3fb950,
    badge_tag: 0xd29922,
    code: [0xff7b72, 0xa5d6ff, 0x8b949e, 0x79c0ff, 0xd2a8ff, 0xffa657],
};

/// Darker versions of the same hues, readable on white.
pub const LIGHT: Palette = Palette {
    lanes: [0x0969da, 0x1a7f37, 0xbc4c00, 0x8250df, 0xcf222e, 0x1b7c83, 0x9a6700, 0xbf3989],
    added: 0x1a7f37,
    deleted: 0xcf222e,
    modified: 0x9a6700,
    renamed: 0x0969da,
    diff_added_bg: 0xdafbe1ff,
    diff_removed_bg: 0xffebe9ff,
    diff_hunk_bg: 0xddf4ffff,
    badge_current: 0x2f6fd6,
    badge_local: 0x1a7f37,
    badge_tag: 0x9a6700,
    code: [0xcf222e, 0x0a3069, 0x57606a, 0x0550ae, 0x6639ba, 0x953800],
};

/// Warm versions for the Paper preset, darker to read on its cream panel.
pub const PAPER: Palette = Palette {
    lanes: [0x1d5fa6, 0x2f6b14, 0xb04a0c, 0x7442b8, 0xb8222c, 0x16717a, 0x865a00, 0xa63478],
    added: 0x2f6b14,
    deleted: 0xb3261e,
    modified: 0x825700,
    renamed: 0x1d5fa6,
    diff_added_bg: 0xe3ebccff,
    diff_removed_bg: 0xf5dcd3ff,
    diff_hunk_bg: 0xdfe5ecff,
    badge_current: 0x8f5a1e,
    badge_local: 0x2f6b14,
    badge_tag: 0x865a00,
    code: [0xa12a2a, 0x2f6b14, 0x6a5e4f, 0x1d5fa6, 0x6b3fa0, 0x8a4d00],
};

/// Softer versions for the Dim preset (as GitHub's dark dimmed).
pub const DIM: Palette = Palette {
    lanes: [0x539bf5, 0x57ab5a, 0xe0823d, 0xb083f0, 0xf47067, 0x39c5cf, 0xc69026, 0xe275ad],
    added: 0x57ab5a,
    deleted: 0xf47067,
    modified: 0xc69026,
    renamed: 0x539bf5,
    diff_added_bg: 0x57ab5a20,
    diff_removed_bg: 0xe5534b20,
    diff_hunk_bg: 0x4184e41a,
    badge_current: 0x316dca,
    badge_local: 0x57ab5a,
    badge_tag: 0xc69026,
    code: [0xf8857d, 0x96d0ff, 0x9fabb7, 0x6cb6ff, 0xdcbdfb, 0xf69d50],
};

/// The colours around them: panels, text and controls. Light and Dark leave
/// these to the front end.
pub struct Surfaces {
    /// Panels, windows and menus.
    pub panel: u32,
    /// Text fields and the scroll area behind lists.
    pub field: u32,
    /// Striped rows and other barely-there fills.
    pub faint: u32,
    /// Separators, window and menu outlines.
    pub line: u32,
    pub text: u32,
    /// Buttons at rest: fill and text.
    pub button: u32,
    pub button_text: u32,
    /// Checkbox and radio fill at rest.
    pub check: u32,
    /// Hovered buttons: fill, outline and text.
    pub hover: u32,
    pub hover_line: u32,
    pub hover_text: u32,
    /// Pressed buttons: fill and text (also the outline).
    pub press: u32,
    pub press_text: u32,
    pub selection: u32,
    /// Selected text and the outline of selected and focused things.
    pub selection_line: u32,
    pub link: u32,
    pub warn: u32,
    pub error: u32,
    pub code_bg: u32,
}

pub const PAPER_SURFACES: Surfaces = Surfaces {
    panel: 0xf4efe4,
    field: 0xfcf9f2,
    faint: 0xede6d7,
    line: 0xd6cbb6,
    text: 0x463c2e,
    button: 0xe6ddca,
    button_text: 0x3b3125,
    check: 0xe6ddca,
    hover: 0xdcd1ba,
    hover_line: 0x8f7f61,
    hover_text: 0x1f1a12,
    press: 0xc8b999,
    press_text: 0x1f1a12,
    selection: 0xe9c46f,
    selection_line: 0x6b4700,
    link: 0x1d5fa6,
    warn: 0xa65000,
    error: 0xb8222c,
    code_bg: 0xe8dfcc,
};

pub const DIM_SURFACES: Surfaces = Surfaces {
    panel: 0x22272e,
    field: 0x1c2128,
    faint: 0x262c34,
    line: 0x444c56,
    text: 0xadbac7,
    button: 0x373e47,
    button_text: 0xcdd9e5,
    check: 0x444c56,
    hover: 0x444c56,
    hover_line: 0x768390,
    hover_text: 0xe6edf3,
    press: 0x2d333b,
    press_text: 0xe6edf3,
    selection: 0x24476e,
    selection_line: 0xb4d4ff,
    link: 0x6cb6ff,
    warn: 0xdaaa3f,
    error: 0xf47067,
    code_bg: 0x2d333b,
};

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::presets::{hex, luminance};

    pub(crate) fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// `top` (`0xrrggbbaa`) painted over `bottom`.
    fn over(top: u32, bottom: u32) -> u32 {
        let [r, g, b, a] = top.to_be_bytes();
        let mix = |top: u8, bottom: u8| ((top as f32 * a as f32 + bottom as f32 * (255 - a) as f32) / 255.0).round() as u8;
        let [_, x, y, z] = bottom.to_be_bytes();
        hex([mix(r, x), mix(g, y), mix(b, z)])
    }

    /// Can `palette` be read on `bg`, with body text in `text` (WCAG: 4.5:1
    /// for text, 3:1 for lines and shapes)? `diff_text` is the least contrast
    /// for text on the diff rows. Line numbers there are in weak text, which
    /// is less, so they are not checked.
    pub(crate) fn check(name: &str, palette: &Palette, text: u32, bg: u32, diff_text: f64) {
        let least = |what: &str, fg: u32, bg: u32, least: f64| {
            let found = contrast(fg, bg);
            assert!(found >= least, "{name}: {what} {fg:06x} on {bg:06x}: {found:.2}, wanted {least}");
        };
        for lane in palette.lanes {
            least("a lane", lane, bg, 3.0);
        }
        for letter in [palette.added, palette.deleted, palette.modified, palette.renamed] {
            least("a change letter", letter, bg, 4.5);
        }
        for outline in [palette.badge_local, palette.badge_tag] {
            least("a badge's outline", outline, bg, 3.0);
        }
        for row in [palette.diff_added_bg, palette.diff_removed_bg, palette.diff_hunk_bg].map(|row| over(row, bg)) {
            least("text on a diff row", text, row, diff_text);
            for code in palette.code {
                least("code on a diff row", code, row, diff_text);
            }
        }
        for code in palette.code {
            least("code", code, bg, 4.5);
        }
        least("white on the current branch's badge", 0xffffff, palette.badge_current, 4.5);
    }
}
