//! The theme presets (step 24) for egui: the colours of `palette.rs` in egui's
//! types. Light and Dark are egui's own `Visuals`; Paper is a warm light theme
//! and Dim a softer dark one. The tests hold all of them to the same contrast
//! rules.
//!
//! Which preset is showing is read back from the panel colour, which is
//! different for every preset, so nothing global is needed: `Palette::of`.
//!
//! The accent colour from the config (step 23) replaces the selection
//! colours and the current-branch badge. It keeps its hue but takes the
//! brightness of the colour it replaces, so any accent keeps the contrast
//! the defaults have.
//!
//! Uses egui's colour and style types only; the names of the presets are in
//! `presets.rs`.

use std::sync::atomic::{AtomicU32, Ordering};

use eframe::egui::{Color32, Stroke, Visuals};

use crate::palette::{self, DIM_SURFACES, PAPER_SURFACES, Surfaces};
use crate::presets;
pub use crate::presets::Preset;

pub type Palette = palette::Palette<Color32>;

static LIGHT: Palette = colours(&palette::LIGHT);
static PAPER: Palette = colours(&palette::PAPER);
static DARK: Palette = colours(&palette::DARK);
static DIM: Palette = colours(&palette::DIM);

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn rgba(hex: u32) -> Color32 {
    let [r, g, b, a] = hex.to_be_bytes();
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

const fn colours(from: &palette::Palette) -> Palette {
    const fn all<const N: usize>(hex: [u32; N]) -> [Color32; N] {
        let mut colours = [Color32::BLACK; N];
        let mut i = 0;
        while i < N {
            colours[i] = rgb(hex[i]);
            i += 1;
        }
        colours
    }
    Palette {
        lanes: all(from.lanes),
        added: rgb(from.added),
        deleted: rgb(from.deleted),
        modified: rgb(from.modified),
        renamed: rgb(from.renamed),
        diff_added_bg: rgba(from.diff_added_bg),
        diff_removed_bg: rgba(from.diff_removed_bg),
        diff_hunk_bg: rgba(from.diff_hunk_bg),
        badge_current: rgb(from.badge_current),
        badge_local: rgb(from.badge_local),
        badge_tag: rgb(from.badge_tag),
        code: all(from.code),
    }
}

impl Palette {
    /// The palette of the preset `visuals` were made from.
    pub fn of(visuals: &Visuals) -> &'static Palette {
        Preset::of(visuals).palette()
    }

    /// Fill of the checked-out branch's badge: the accent if one is set.
    pub fn current_badge(&self) -> Color32 {
        self.badge_with(accent())
    }

    fn badge_with(&self, accent: Option<Color32>) -> Color32 {
        match accent {
            Some(accent) => with_luminance(accent, luminance(self.badge_current)),
            None => self.badge_current,
        }
    }
}

impl Preset {
    /// The preset `visuals` were made from; egui's own theme when none matches.
    pub fn of(visuals: &Visuals) -> Preset {
        Self::of_mode(visuals.dark_mode)
            .find(|p| p.panel() == visuals.panel_fill)
            .unwrap_or(if visuals.dark_mode { Preset::Dark } else { Preset::Light })
    }

    pub fn palette(self) -> &'static Palette {
        match self {
            Preset::Light => &LIGHT,
            Preset::Paper => &PAPER,
            Preset::Dark => &DARK,
            Preset::Dim => &DIM,
        }
    }

    /// The panel colour, which tells the presets apart.
    pub fn panel(self) -> Color32 {
        match self {
            Preset::Light => Color32::from_gray(248),
            Preset::Dark => Color32::from_gray(27),
            Preset::Paper => rgb(PAPER_SURFACES.panel),
            Preset::Dim => rgb(DIM_SURFACES.panel),
        }
    }

    /// egui's visuals for this preset, before any accent colour.
    pub fn visuals(self) -> Visuals {
        match self {
            Preset::Light => Visuals::light(),
            Preset::Dark => Visuals::dark(),
            Preset::Paper => PAPER_SURFACES.visuals(Visuals::light()),
            Preset::Dim => DIM_SURFACES.visuals(Visuals::dark()),
        }
    }
}

impl Surfaces {
    /// `base` (egui's light or dark visuals) with these colours; shapes,
    /// spacing and shadows stay as they are.
    fn visuals(&self, mut v: Visuals) -> Visuals {
        v.panel_fill = rgb(self.panel);
        v.window_fill = rgb(self.panel);
        v.window_stroke.color = rgb(self.line);
        v.extreme_bg_color = rgb(self.field);
        v.faint_bg_color = rgb(self.faint);
        v.code.bg_color = rgb(self.code_bg);
        v.hyperlink_color = rgb(self.link);
        v.warn_fg_color = rgb(self.warn);
        v.error_fg_color = rgb(self.error);
        v.selection.bg_fill = rgb(self.selection);
        v.selection.stroke.color = rgb(self.selection_line);
        v.text_cursor.stroke.color = rgb(self.selection_line);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = rgb(self.panel);
        w.noninteractive.weak_bg_fill = rgb(self.panel);
        w.noninteractive.bg_stroke.color = rgb(self.line);
        w.noninteractive.fg_stroke.color = rgb(self.text);
        w.inactive.weak_bg_fill = rgb(self.button);
        w.inactive.bg_fill = rgb(self.check);
        w.inactive.fg_stroke.color = rgb(self.button_text);
        w.hovered.weak_bg_fill = rgb(self.hover);
        w.hovered.bg_fill = rgb(self.hover);
        w.hovered.bg_stroke.color = rgb(self.hover_line);
        w.hovered.fg_stroke.color = rgb(self.hover_text);
        w.active.weak_bg_fill = rgb(self.press);
        w.active.bg_fill = rgb(self.press);
        w.active.bg_stroke = Stroke::new(1.0, rgb(self.press_text));
        w.active.fg_stroke.color = rgb(self.press_text);
        w.open.weak_bg_fill = rgb(self.hover);
        w.open.bg_fill = rgb(self.panel);
        w.open.bg_stroke.color = rgb(self.line);
        w.open.fg_stroke.color = rgb(self.hover_text);
        v
    }
}

/// The accent as `0x1rrggbb`, or 0 for none.
static ACCENT: AtomicU32 = AtomicU32::new(0);

/// Use `accent` (from the config) for the current-branch badge; `None` for the theme's own.
pub fn set_accent(accent: Option<[u8; 3]>) {
    let value = accent.map_or(0, |[r, g, b]| 0x100_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32);
    ACCENT.store(value, Ordering::Relaxed);
}

fn accent() -> Option<Color32> {
    let value = ACCENT.load(Ordering::Relaxed);
    (value != 0).then(|| Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

/// egui's `visuals` with the accent's selection colours: the row and text
/// selection fill, the selection outline and text, and the text cursor.
pub fn with_accent(mut visuals: Visuals, accent: [u8; 3]) -> Visuals {
    let accent = Color32::from_rgb(accent[0], accent[1], accent[2]);
    let selection = &mut visuals.selection;
    selection.bg_fill = with_luminance(accent, luminance(selection.bg_fill));
    selection.stroke.color = with_luminance(accent, luminance(selection.stroke.color));
    visuals.text_cursor.stroke.color = selection.stroke.color;
    visuals
}

/// WCAG relative luminance of an opaque colour.
fn luminance(c: Color32) -> f64 {
    presets::luminance(plain(c))
}

fn with_luminance(color: Color32, target: f64) -> Color32 {
    rgb(presets::with_luminance(plain(color), target))
}

/// An opaque colour as `0xrrggbb`.
fn plain(c: Color32) -> u32 {
    presets::hex([c.r(), c.g(), c.b()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::tests::{check, contrast};
    use crate::presets::ACCENTS;

    fn ratio(a: Color32, b: Color32) -> f64 {
        contrast(plain(a), plain(b))
    }

    #[test]
    fn keys_names_and_modes() {
        for preset in Preset::ALL {
            assert_eq!(Preset::parse(preset.key()), Some(preset));
            assert_eq!(preset.visuals().dark_mode, preset.is_dark(), "{preset:?}");
        }
        assert_eq!(Preset::parse("Paper"), None);
        assert_eq!(Preset::of_mode(false).collect::<Vec<_>>(), [Preset::Light, Preset::Paper]);
        assert_eq!(Preset::of_mode(true).collect::<Vec<_>>(), [Preset::Dark, Preset::Dim]);
    }

    /// Each preset is found again from its visuals, also with an accent.
    #[test]
    fn found_from_their_visuals() {
        assert_eq!(Preset::Light.panel(), Visuals::light().panel_fill);
        assert_eq!(Preset::Dark.panel(), Visuals::dark().panel_fill);
        for preset in Preset::ALL {
            assert_eq!(Preset::of(&preset.visuals()), preset);
            assert_eq!(Preset::of(&with_accent(preset.visuals(), [0xe0, 0x1b, 0x24])), preset);
            assert!(std::ptr::eq(Palette::of(&preset.visuals()), preset.palette()), "{preset:?}");
        }
    }

    /// Text, buttons and the selection read as well as in egui's own themes.
    #[test]
    fn preset_visuals_contrast() {
        for preset in [Preset::Paper, Preset::Dim] {
            let v = preset.visuals();
            let w = &v.widgets;
            let checks = [
                ("text on the panel", v.text_color(), v.panel_fill, 7.0),
                ("text in a field", v.text_color(), v.extreme_bg_color, 7.0),
                ("button text", w.inactive.fg_stroke.color, w.inactive.weak_bg_fill, 7.0),
                ("hovered button text", w.hovered.fg_stroke.color, w.hovered.weak_bg_fill, 7.0),
                ("pressed button text", w.active.fg_stroke.color, w.active.weak_bg_fill, 7.0),
                ("text on the selection", v.text_color(), v.selection.bg_fill, 4.5),
                ("selected text on the selection", v.selection.stroke.color, v.selection.bg_fill, 4.5),
                ("selection outline on the panel", v.selection.stroke.color, v.panel_fill, 3.0),
                ("link", v.hyperlink_color, v.panel_fill, 4.5),
                ("warning", v.warn_fg_color, v.panel_fill, 4.5),
                ("error", v.error_fg_color, v.panel_fill, 4.5),
                ("hovered button outline", w.hovered.bg_stroke.color, v.panel_fill, 3.0),
            ];
            for (what, fg, bg, least) in checks {
                let c = ratio(fg, bg);
                assert!(c >= least, "{preset:?}: {what} {fg:?} on {bg:?}: {c:.2}, wanted {least}");
            }
            // Buttons and separators show against the panel, a little.
            assert_ne!(w.inactive.weak_bg_fill, v.panel_fill);
            assert!(ratio(w.noninteractive.bg_stroke.color, v.panel_fill) >= 1.3, "{preset:?}: separators");
        }
    }

    /// Every preset's palette on its panel; Light also on white (text fields).
    #[test]
    fn palette_contrast() {
        for (preset, palette) in [(Preset::Light, &palette::LIGHT), (Preset::Paper, &palette::PAPER), (Preset::Dark, &palette::DARK), (Preset::Dim, &palette::DIM)] {
            let visuals = preset.visuals();
            let text = plain(visuals.text_color());
            // egui's dark body text is a dim gray 140: on the green rows it reaches
            // 4.07, and no tint that still reads as green gets it to 4.5.
            let diff_text = if preset == Preset::Dark { 4.0 } else { 4.5 };
            check(preset.name(), palette, text, plain(visuals.panel_fill), diff_text);
            if preset == Preset::Light {
                check("Light on white", palette, text, 0xffffff, diff_text);
            }
        }
    }

    /// Accents of every kind (light, dark, gray, saturated) keep the
    /// contrast of the colours they replace, in both themes.
    #[test]
    fn accents_keep_the_ratio() {
        let extremes = [[0xff, 0xff, 0x00], [0xff, 0xff, 0xff], [0, 0, 0], [0x80, 0x80, 0x80], [0xe0, 0x1b, 0x24], [0x00, 0xff, 0x00], [0x00, 0x00, 0xff], [0xff, 0x00, 0xff]];
        let accents: Vec<[u8; 3]> = ACCENTS.iter().map(|&(_, rgb)| rgb).chain(extremes).collect();
        for preset in Preset::ALL {
            let (base, palette) = (preset.visuals(), preset.palette());
            let bg = base.panel_fill;
            let text = base.text_color();
            let old_text = ratio(base.selection.stroke.color, base.selection.bg_fill);
            for &accent in &accents {
                let visuals = with_accent(base.clone(), accent);
                let fill = visuals.selection.bg_fill;
                let stroke = visuals.selection.stroke.color;
                let name = format!("{accent:02x?} in {preset:?}");
                assert!(ratio(text, fill) >= ratio(text, base.selection.bg_fill) - 0.05, "text on the selection, {name}");
                assert!(ratio(stroke, fill) >= old_text - 0.05, "selected text on the selection, {name}");
                assert!(ratio(stroke, bg) >= 3.0, "selection outline on the panel, {name}: {:.2}", ratio(stroke, bg));
                let badge = palette.badge_with(Some(Color32::from_rgb(accent[0], accent[1], accent[2])));
                assert!(ratio(Color32::WHITE, badge) >= 4.5, "white on the current-branch badge, {name}: {:.2}", ratio(Color32::WHITE, badge));
            }
        }
        // Darkening keeps the hue: a pure red stays a red.
        let red = with_luminance(Color32::from_rgb(255, 0, 0), 0.05);
        assert!(red.r() > 0 && red.g() == 0 && red.b() == 0, "{red:?}");
        // Rounded away from mid-gray: a light target is met or passed upward,
        // a dark one downward.
        for (target, from) in [(0.7, Color32::from_rgb(255, 255, 0)), (0.7, Color32::from_rgb(0, 0, 255)), (0.05, Color32::WHITE), (0.05, Color32::BLACK)] {
            let got = luminance(with_luminance(from, target));
            assert!(if target > 0.18 { got >= target } else { got <= target }, "{from:?} to {target}: {got}");
        }
        assert_eq!(DARK.badge_with(None), DARK.badge_current);
    }

    #[test]
    fn stores_the_accent() {
        // The only test that sets the global accent.
        set_accent(Some([0x12, 0x34, 0x56]));
        assert_eq!(accent(), Some(Color32::from_rgb(0x12, 0x34, 0x56)));
        set_accent(Some([0, 0, 0]));
        assert_eq!(accent(), Some(Color32::BLACK));
        set_accent(None);
        assert_eq!(accent(), None);
    }
}
