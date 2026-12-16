//! The colours of the theme presets for GPUI, and which are shown. The graph,
//! diff, badge and code colours repeat `../../src/palette.rs`, which can't be
//! compiled here while it uses egui's `Color32` (a test compares them); the
//! rest stands in for the egui app's `Visuals`.

use std::collections::HashMap;

use gpui::{App, Global, Hsla, Window, WindowAppearance, rgb, rgba};

use crate::config::{self, Config};
use crate::diff::ChangeKind;
use crate::highlight::Token;
use crate::presets::{Preset, luminance, with_luminance};

#[derive(Clone)]
pub struct Theme {
    pub panel: u32,
    /// Inside text fields.
    pub field: u32,
    pub line: u32,
    pub text: u32,
    pub weak: u32,
    pub hover: u32,
    pub selection: u32,
    pub lanes: [u32; 8],
    pub added: u32,
    pub deleted: u32,
    pub modified: u32,
    pub renamed: u32,
    /// With alpha, as `0xrrggbbaa`.
    pub diff_added_bg: u32,
    pub diff_removed_bg: u32,
    pub diff_hunk_bg: u32,
    pub badge_current: u32,
    pub badge_local: u32,
    pub badge_tag: u32,
    /// Keyword, string, comment, constant, function, type.
    pub code: [u32; 6],
}

pub static DARK: Theme = Theme {
    panel: 0x1b1b1b,
    field: 0x0a0a0a,
    line: 0x3c3c3c,
    text: 0xc8c8c8,
    weak: 0x8c8c8c,
    hover: 0x2a2a2a,
    selection: 0x1f4a78,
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

pub static LIGHT: Theme = Theme {
    panel: 0xf8f8f8,
    field: 0xffffff,
    line: 0xd0d0d0,
    text: 0x3c3c3c,
    weak: 0x6e6e6e,
    hover: 0xebebeb,
    selection: 0xb5d7ff,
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

pub static PAPER: Theme = Theme {
    panel: 0xf4efe4,
    field: 0xfcf9f2,
    line: 0xd6cbb6,
    text: 0x463c2e,
    weak: 0x6e6251,
    hover: 0xe9e1cf,
    selection: 0xe9c46f,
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

pub static DIM: Theme = Theme {
    panel: 0x22272e,
    field: 0x1c2128,
    line: 0x444c56,
    text: 0xadbac7,
    weak: 0x8896a4,
    hover: 0x2d333b,
    selection: 0x24476e,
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

/// The themes the config asks for.
struct Shown {
    light: &'static Theme,
    dark: &'static Theme,
    /// Light or dark whatever the system says.
    is_dark: Option<bool>,
    /// The presets with an accent that were shown. Every view borrows its
    /// theme for good, so each one is made once and kept.
    made: HashMap<([u8; 3], &'static str), &'static Theme>,
}

impl Global for Shown {}

/// Use the theme, its colours and the accent from `config` in every window.
pub fn apply(config: &Config, cx: &mut App) {
    let mut made = if cx.has_global::<Shown>() { cx.remove_global::<Shown>().made } else { HashMap::new() };
    let mut theme = |preset: Preset| match config.accent {
        None => of_preset(preset),
        Some(accent) => *made.entry((accent, preset.key())).or_insert_with(|| Box::leak(Box::new(of_preset(preset).with_accent(accent)))),
    };
    let (light, dark) = (theme(config.light_theme), theme(config.dark_theme));
    let is_dark = match config.theme {
        config::Theme::System => None,
        config::Theme::Light => Some(false),
        config::Theme::Dark => Some(true),
    };
    cx.set_global(Shown { light, dark, is_dark, made });
    // The title bar, on macOS.
    cx.set_window_appearance(is_dark.map(|dark| if dark { WindowAppearance::Dark } else { WindowAppearance::Light }));
    cx.refresh_windows();
}

/// A preset's colours, before any accent.
pub fn of_preset(preset: Preset) -> &'static Theme {
    match preset {
        Preset::Light => &LIGHT,
        Preset::Paper => &PAPER,
        Preset::Dark => &DARK,
        Preset::Dim => &DIM,
    }
}

/// The selection colour without an accent, of the preset `shown` was made from.
pub fn own_selection(config: &Config, shown: &Theme) -> u32 {
    let dark = of_preset(config.dark_theme);
    if shown.panel == dark.panel { dark.selection } else { of_preset(config.light_theme).selection }
}

pub fn hex([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

fn channels(hex: u32) -> [u8; 3] {
    let [_, r, g, b] = hex.to_be_bytes();
    [r, g, b]
}

impl Theme {
    /// The theme of the config, for the system's light or dark mode when it follows that.
    pub fn of(window: &Window, cx: &App) -> &'static Theme {
        let shown = cx.try_global::<Shown>();
        let dark = shown.and_then(|shown| shown.is_dark).unwrap_or(match window.appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => false,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => true,
        });
        match (shown, dark) {
            (Some(shown), false) => shown.light,
            (Some(shown), true) => shown.dark,
            (None, false) => &LIGHT,
            (None, true) => &DARK,
        }
    }

    /// With the accent for what is selected or current, as light or dark as
    /// the colour it replaces, so text on it reads as well.
    fn with_accent(&self, accent: [u8; 3]) -> Theme {
        let like = |old: u32| hex(with_luminance(accent, luminance(channels(old))));
        Theme { selection: like(self.selection), badge_current: like(self.badge_current), ..self.clone() }
    }

    pub fn lane(&self, lane: usize) -> Hsla {
        rgb(self.lanes[lane % self.lanes.len()]).into()
    }

    pub fn change(&self, kind: ChangeKind) -> Hsla {
        rgb(match kind {
            ChangeKind::Added => self.added,
            ChangeKind::Deleted => self.deleted,
            ChangeKind::Modified => self.modified,
            ChangeKind::Renamed | ChangeKind::Copied => self.renamed,
        })
        .into()
    }

    pub fn token(&self, token: Token) -> Hsla {
        rgb(self.code[match token {
            Token::Keyword => 0,
            Token::String => 1,
            Token::Comment => 2,
            Token::Constant => 3,
            Token::Function => 4,
            Token::Type => 5,
        }])
        .into()
    }
}

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn alpha(hex: u32) -> Hsla {
    rgba(hex).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::ACCENTS;

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(channels(a)), luminance(channels(b)));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// `top` (`0xrrggbbaa`) painted over `bottom`.
    fn over(top: u32, bottom: u32) -> u32 {
        let [r, g, b, a] = top.to_be_bytes();
        let mix = |top: u8, bottom: u8| ((top as f32 * a as f32 + bottom as f32 * (255 - a) as f32) / 255.0).round() as u8;
        let [x, y, z] = channels(bottom);
        hex([mix(r, x), mix(g, y), mix(b, z)])
    }

    /// The colours this file repeats are those in the egui app's `palette.rs`, in the same order.
    #[test]
    fn colours_are_those_of_the_egui_app() {
        let source = include_str!("../../src/palette.rs");
        for (name, theme) in [("DARK", &DARK), ("LIGHT", &LIGHT), ("PAPER", &PAPER), ("DIM", &DIM)] {
            let table = source.split_once(&format!("pub const {name}: Palette")).unwrap().1.split_once("};").unwrap().0;
            let mut colours = Vec::new();
            for part in table.split("rgb(0x").flat_map(|part| part.split("from_rgba_unmultiplied_const(")).skip(1) {
                let inside = part.split(')').next().unwrap();
                match inside.split(", ").map(str::parse).collect::<Result<Vec<u8>, _>>() {
                    Ok(parts) if parts.len() == 4 => colours.push(u32::from_be_bytes(parts.try_into().unwrap())),
                    _ => colours.push(u32::from_str_radix(inside, 16).unwrap() << 8 | 0xff),
                }
            }
            let opaque = |hex: u32| hex << 8 | 0xff;
            let mut ours: Vec<u32> = theme.lanes.map(opaque).to_vec();
            ours.extend([theme.added, theme.deleted, theme.modified, theme.renamed].map(opaque));
            ours.extend([theme.diff_added_bg, theme.diff_removed_bg, theme.diff_hunk_bg]);
            ours.extend([theme.badge_current, theme.badge_local, theme.badge_tag].map(opaque));
            ours.extend(theme.code.map(opaque));
            assert_eq!(colours, ours, "{name}");
        }
    }

    /// As much contrast as the egui app's presets have (WCAG: 4.5 for text, 3 for shapes).
    #[test]
    fn every_preset_can_be_read() {
        for preset in Preset::ALL {
            let theme = of_preset(preset);
            let check = |what: &str, fg: u32, bg: u32, least: f64| {
                let found = contrast(fg, bg);
                assert!(found >= least, "{preset:?}: {what} {fg:06x} on {bg:06x}: {found:.2}, wanted {least}");
            };
            check("text", theme.text, theme.panel, 7.0);
            check("text in a field", theme.text, theme.field, 7.0);
            check("text on the selection", theme.text, theme.selection, 4.5);
            check("text under the mouse", theme.text, theme.hover, 4.5);
            check("weak text", theme.weak, theme.panel, 4.5);
            check("white on the badge", 0xffffff, theme.badge_current, 4.5);
            for lane in theme.lanes {
                check("a lane", lane, theme.panel, 3.0);
            }
            for letter in [theme.added, theme.deleted, theme.modified, theme.renamed] {
                check("a change letter", letter, theme.panel, 4.5);
            }
            for row in [theme.diff_added_bg, theme.diff_removed_bg, theme.diff_hunk_bg].map(|row| over(row, theme.panel)) {
                check("text in a diff", theme.text, row, 4.5);
                for code in theme.code {
                    check("code in a diff", code, row, if preset == Preset::Dark { 4.0 } else { 4.5 });
                }
            }
        }
    }

    #[test]
    fn any_accent_can_be_read() {
        let extremes = [[0xff, 0xff, 0], [0xff; 3], [0; 3], [0x80; 3], [0, 0xff, 0], [0, 0, 0xff]];
        for preset in Preset::ALL {
            let old = of_preset(preset);
            for accent in ACCENTS.map(|(_, accent)| accent).into_iter().chain(extremes) {
                let theme = old.with_accent(accent);
                assert!(contrast(theme.text, theme.selection) >= contrast(old.text, old.selection) - 0.05, "{preset:?} {accent:?}");
                assert!(contrast(0xffffff, theme.badge_current) >= 4.5, "{preset:?} {accent:?}");
            }
        }
    }
}
