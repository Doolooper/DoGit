//! The colours of the theme presets for GPUI, and which are shown. They are
//! those of `../../src/palette.rs`; the panels and text of Light and Dark
//! stand in for egui's own `Visuals`.

use std::collections::HashMap;

use gpui::{App, Global, Hsla, Window, WindowAppearance, rgb, rgba};

use crate::config::{self, Config};
use crate::diff::ChangeKind;
use crate::highlight::Token;
use crate::palette::{self, Palette, Surfaces};
use crate::presets::{Preset, hex, luminance, with_luminance};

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
    /// The graph, diff, badge and code colours.
    pub palette: Palette,
}

pub static DARK: Theme = Theme {
    panel: 0x1b1b1b,
    field: 0x0a0a0a,
    line: 0x3c3c3c,
    text: 0xc8c8c8,
    weak: 0x8c8c8c,
    hover: 0x2a2a2a,
    selection: 0x1f4a78,
    palette: palette::DARK,
};

pub static LIGHT: Theme = Theme {
    panel: 0xf8f8f8,
    field: 0xffffff,
    line: 0xd0d0d0,
    text: 0x3c3c3c,
    weak: 0x6e6e6e,
    hover: 0xebebeb,
    selection: 0xb5d7ff,
    palette: palette::LIGHT,
};

pub static PAPER: Theme = Theme::new(&palette::PAPER_SURFACES, 0x6e6251, 0xe9e1cf, palette::PAPER);
pub static DIM: Theme = Theme::new(&palette::DIM_SURFACES, 0x8896a4, 0x2d333b, palette::DIM);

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

impl Theme {
    /// `hover` is for rows, where egui's is for buttons.
    const fn new(surfaces: &Surfaces, weak: u32, hover: u32, palette: Palette) -> Theme {
        let &Surfaces { panel, field, line, text, selection, .. } = surfaces;
        Theme { panel, field, line, text, weak, hover, selection, palette }
    }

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
        let like = |old: u32| with_luminance(hex(accent), luminance(old));
        let palette = Palette { badge_current: like(self.palette.badge_current), ..self.palette.clone() };
        Theme { selection: like(self.selection), palette, ..self.clone() }
    }

    pub fn lane(&self, lane: usize) -> Hsla {
        color(self.palette.lane(lane))
    }

    pub fn change(&self, kind: ChangeKind) -> Hsla {
        color(self.palette.change(kind))
    }

    pub fn token(&self, token: Token) -> Hsla {
        color(self.palette.token(token))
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
    use crate::palette::tests::{check, contrast};
    use crate::presets::ACCENTS;

    /// As much contrast as the egui app's presets have (WCAG: 4.5 for text, 3 for shapes).
    #[test]
    fn every_preset_can_be_read() {
        for preset in Preset::ALL {
            let theme = of_preset(preset);
            check(preset.name(), &theme.palette, theme.text, theme.panel, if preset == Preset::Dark { 4.0 } else { 4.5 });
            for (what, fg, bg, least) in [
                ("text", theme.text, theme.panel, 7.0),
                ("text in a field", theme.text, theme.field, 7.0),
                ("text on the selection", theme.text, theme.selection, 4.5),
                ("text under the mouse", theme.text, theme.hover, 4.5),
                ("weak text", theme.weak, theme.panel, 4.5),
            ] {
                let found = contrast(fg, bg);
                assert!(found >= least, "{preset:?}: {what} {fg:06x} on {bg:06x}: {found:.2}, wanted {least}");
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
                assert!(contrast(0xffffff, theme.palette.badge_current) >= 4.5, "{preset:?} {accent:?}");
            }
        }
    }
}
