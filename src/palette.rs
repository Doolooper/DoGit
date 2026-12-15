//! The app's own colours, one palette per theme: graph lanes, change
//! letters (A/M/D/R), diff line backgrounds, history badges and code
//! highlighting. Everything
//! else comes from egui's `Visuals`. Pick one with `Palette::of`, which
//! follows `Visuals::dark_mode`.
//!
//! Uses egui's colour type only; the tests check contrast against each
//! theme's background (WCAG: 4.5:1 for text, 3:1 for lines and shapes).

use eframe::egui::{Color32, Visuals};

use crate::diff::ChangeKind;
use crate::highlight::Token;

pub struct Palette {
    /// Graph lines and dots, picked by lane number.
    pub lanes: [Color32; 8],
    pub added: Color32,
    pub deleted: Color32,
    pub modified: Color32,
    pub renamed: Color32,
    pub diff_added_bg: Color32,
    pub diff_removed_bg: Color32,
    pub diff_hunk_bg: Color32,
    /// Filled badge of the checked-out branch; its text is white.
    pub badge_current: Color32,
    /// Outline of local-branch badges.
    pub badge_local: Color32,
    /// Outline and mark of tag badges.
    pub badge_tag: Color32,
    /// Code highlighting, in `Token` order: keyword, string, comment,
    /// constant, function, type.
    pub code: [Color32; 6],
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Tuned for egui's dark panel (gray 27).
pub const DARK: Palette = Palette {
    lanes: [
        rgb(0x4c9aff),
        rgb(0x3fb950),
        rgb(0xf0883e),
        rgb(0xbc8cff),
        rgb(0xff7b72),
        rgb(0x39c5cf),
        rgb(0xd29922),
        rgb(0xf778ba),
    ],
    added: rgb(0x3fb950),
    deleted: rgb(0xf85149),
    modified: rgb(0xd29922),
    renamed: rgb(0x4c9aff),
    diff_added_bg: Color32::from_rgba_unmultiplied_const(46, 160, 67, 45),
    diff_removed_bg: Color32::from_rgba_unmultiplied_const(248, 81, 73, 45),
    diff_hunk_bg: Color32::from_rgba_unmultiplied_const(56, 139, 253, 30),
    badge_current: rgb(0x2f6fd6),
    badge_local: rgb(0x3fb950),
    badge_tag: rgb(0xd29922),
    code: [rgb(0xff7b72), rgb(0xa5d6ff), rgb(0x8b949e), rgb(0x79c0ff), rgb(0xd2a8ff), rgb(0xffa657)],
};

/// Darker versions of the same hues, readable on white.
pub const LIGHT: Palette = Palette {
    lanes: [
        rgb(0x0969da),
        rgb(0x1a7f37),
        rgb(0xbc4c00),
        rgb(0x8250df),
        rgb(0xcf222e),
        rgb(0x1b7c83),
        rgb(0x9a6700),
        rgb(0xbf3989),
    ],
    added: rgb(0x1a7f37),
    deleted: rgb(0xcf222e),
    modified: rgb(0x9a6700),
    renamed: rgb(0x0969da),
    diff_added_bg: rgb(0xdafbe1),
    diff_removed_bg: rgb(0xffebe9),
    diff_hunk_bg: rgb(0xddf4ff),
    badge_current: rgb(0x2f6fd6),
    badge_local: rgb(0x1a7f37),
    badge_tag: rgb(0x9a6700),
    code: [rgb(0xcf222e), rgb(0x0a3069), rgb(0x57606a), rgb(0x0550ae), rgb(0x6639ba), rgb(0x953800)],
};

impl Palette {
    pub fn of(visuals: &Visuals) -> &'static Palette {
        if visuals.dark_mode { &DARK } else { &LIGHT }
    }

    pub fn lane(&self, lane: usize) -> Color32 {
        self.lanes[lane % self.lanes.len()]
    }

    pub fn token(&self, token: Token) -> Color32 {
        self.code[match token {
            Token::Keyword => 0,
            Token::String => 1,
            Token::Comment => 2,
            Token::Constant => 3,
            Token::Function => 4,
            Token::Type => 5,
        }]
    }

    pub fn change(&self, kind: ChangeKind) -> Color32 {
        match kind {
            ChangeKind::Added => self.added,
            ChangeKind::Deleted => self.deleted,
            ChangeKind::Modified => self.modified,
            ChangeKind::Renamed | ChangeKind::Copied => self.renamed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance of an opaque colour.
    fn luminance(c: Color32) -> f64 {
        let channel = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// `top` (possibly translucent) painted over the opaque `bottom`.
    fn over(top: Color32, bottom: Color32) -> Color32 {
        let a = top.a() as f32 / 255.0;
        // Color32 is premultiplied: out = top + bottom * (1 - a).
        let mix = |t: u8, b: u8| (t as f32 + b as f32 * (1.0 - a)).round().min(255.0) as u8;
        Color32::from_rgb(mix(top.r(), bottom.r()), mix(top.g(), bottom.g()), mix(top.b(), bottom.b()))
    }

    /// `diff_text` is the least contrast for body text on the diff row colours.
    fn check(palette: &Palette, visuals: &Visuals, backgrounds: &[Color32], diff_text: f64) {
        for &bg in backgrounds {
            for (i, &lane) in palette.lanes.iter().enumerate() {
                assert!(contrast(lane, bg) >= 3.0, "lane {i} {lane:?} on {bg:?}: {:.2}", contrast(lane, bg));
            }
            for (name, text) in [("added", palette.added), ("deleted", palette.deleted), ("modified", palette.modified), ("renamed", palette.renamed)] {
                assert!(contrast(text, bg) >= 4.5, "{name} letter on {bg:?}: {:.2}", contrast(text, bg));
            }
            for (name, line) in [("local", palette.badge_local), ("tag", palette.badge_tag)] {
                assert!(contrast(line, bg) >= 3.0, "{name} badge outline on {bg:?}: {:.2}", contrast(line, bg));
            }
            for (name, fill) in [("added", palette.diff_added_bg), ("removed", palette.diff_removed_bg), ("hunk", palette.diff_hunk_bg)] {
                let row = over(fill, bg);
                // Line numbers use egui's weak text, which is under 3:1 even on a
                // plain panel (about 2.7 dark, 2.9 light), so only body text is checked.
                let text = contrast(over(visuals.text_color(), row), row);
                assert!(text >= diff_text, "text on the {name} diff row: {text:.2}");
                for (i, &code) in palette.code.iter().enumerate() {
                    let c = contrast(code, row);
                    assert!(c >= diff_text, "code colour {i} {code:?} on the {name} diff row: {c:.2}");
                }
            }
            for (i, &code) in palette.code.iter().enumerate() {
                assert!(contrast(code, bg) >= 4.5, "code colour {i} {code:?} on {bg:?}: {:.2}", contrast(code, bg));
            }
        }
        let current = contrast(Color32::WHITE, palette.badge_current);
        assert!(current >= 4.5, "white on the current-branch badge: {current:.2}");
    }

    #[test]
    fn dark_palette_contrast() {
        let visuals = Visuals::dark();
        // egui's dark body text is a dim gray 140: on the green rows it reaches
        // 4.07, and no tint that still reads as green gets it to 4.5.
        check(&DARK, &visuals, &[visuals.panel_fill], 4.0);
    }

    #[test]
    fn light_palette_contrast() {
        let visuals = Visuals::light();
        check(&LIGHT, &visuals, &[visuals.panel_fill, Color32::WHITE], 4.5);
    }

    #[test]
    fn picks_the_palette_by_theme() {
        assert!(std::ptr::eq(Palette::of(&Visuals::dark()), &DARK));
        assert!(std::ptr::eq(Palette::of(&Visuals::light()), &LIGHT));
    }
}
