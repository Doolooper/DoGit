//! Theme presets (step 24): the colours light and dark mode use. Light and
//! Dark are egui's own; Paper is a warm light theme and Dim a softer dark
//! one. Each preset is egui `Visuals` (panels, buttons, text, selection)
//! and one of our `Palette`s (graph, diff, badges, code), and the tests
//! hold both to the same contrast rules.
//!
//! Which preset is showing is read back from the panel colour, which is
//! different for every preset, so nothing global is needed.
//!
//! Uses egui's colour and style types only.

use eframe::egui::{Color32, Stroke, Visuals};

use crate::palette::{self, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Light,
    Paper,
    Dark,
    Dim,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Light, Preset::Paper, Preset::Dark, Preset::Dim];

    /// The name in `config.toml`.
    pub fn key(self) -> &'static str {
        match self {
            Preset::Light => "light",
            Preset::Paper => "paper",
            Preset::Dark => "dark",
            Preset::Dim => "dim",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Preset::Light => "Light",
            Preset::Paper => "Paper",
            Preset::Dark => "Dark",
            Preset::Dim => "Dim",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Preset::Light => "Light gray and white",
            Preset::Paper => "Warm, like paper",
            Preset::Dark => "Dark gray",
            Preset::Dim => "Softer blue-gray, less glare",
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Preset::Dark | Preset::Dim)
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }

    /// The presets of one mode, the default first.
    pub fn of_mode(dark: bool) -> impl Iterator<Item = Preset> {
        Self::ALL.into_iter().filter(move |p| p.is_dark() == dark)
    }

    /// The preset `visuals` were made from; egui's own theme when none matches.
    pub fn of(visuals: &Visuals) -> Preset {
        Self::of_mode(visuals.dark_mode)
            .find(|p| p.panel() == visuals.panel_fill)
            .unwrap_or(if visuals.dark_mode { Preset::Dark } else { Preset::Light })
    }

    pub fn palette(self) -> &'static Palette {
        match self {
            Preset::Light => &palette::LIGHT,
            Preset::Paper => &palette::PAPER,
            Preset::Dark => &palette::DARK,
            Preset::Dim => &palette::DIM,
        }
    }

    /// The panel colour, which tells the presets apart.
    pub fn panel(self) -> Color32 {
        match self {
            Preset::Light => Color32::from_gray(248),
            Preset::Dark => Color32::from_gray(27),
            Preset::Paper => PAPER.panel,
            Preset::Dim => DIM.panel,
        }
    }

    /// egui's visuals for this preset, before any accent colour.
    pub fn visuals(self) -> Visuals {
        match self {
            Preset::Light => Visuals::light(),
            Preset::Dark => Visuals::dark(),
            Preset::Paper => PAPER.visuals(Visuals::light()),
            Preset::Dim => DIM.visuals(Visuals::dark()),
        }
    }
}

/// The colours a preset changes in egui's light or dark visuals.
struct Colors {
    /// Panels, windows and menus.
    panel: Color32,
    /// Text fields and the scroll area behind lists.
    field: Color32,
    /// Striped rows and other barely-there fills.
    faint: Color32,
    /// Separators, window and menu outlines.
    line: Color32,
    text: Color32,
    /// Buttons at rest: fill and text.
    button: Color32,
    button_text: Color32,
    /// Checkbox and radio fill at rest.
    check: Color32,
    /// Hovered buttons: fill, outline and text.
    hover: Color32,
    hover_line: Color32,
    hover_text: Color32,
    /// Pressed buttons: fill and text (also the outline).
    press: Color32,
    press_text: Color32,
    selection: Color32,
    /// Selected text and the outline of selected and focused things.
    selection_line: Color32,
    link: Color32,
    warn: Color32,
    error: Color32,
    code_bg: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const PAPER: Colors = Colors {
    panel: rgb(0xf4efe4),
    field: rgb(0xfcf9f2),
    faint: rgb(0xede6d7),
    line: rgb(0xd6cbb6),
    text: rgb(0x463c2e),
    button: rgb(0xe6ddca),
    button_text: rgb(0x3b3125),
    check: rgb(0xe6ddca),
    hover: rgb(0xdcd1ba),
    hover_line: rgb(0x8f7f61),
    hover_text: rgb(0x1f1a12),
    press: rgb(0xc8b999),
    press_text: rgb(0x1f1a12),
    selection: rgb(0xe9c46f),
    selection_line: rgb(0x6b4700),
    link: rgb(0x1d5fa6),
    warn: rgb(0xa65000),
    error: rgb(0xb8222c),
    code_bg: rgb(0xe8dfcc),
};

const DIM: Colors = Colors {
    panel: rgb(0x22272e),
    field: rgb(0x1c2128),
    faint: rgb(0x262c34),
    line: rgb(0x444c56),
    text: rgb(0xadbac7),
    button: rgb(0x373e47),
    button_text: rgb(0xcdd9e5),
    check: rgb(0x444c56),
    hover: rgb(0x444c56),
    hover_line: rgb(0x768390),
    hover_text: rgb(0xe6edf3),
    press: rgb(0x2d333b),
    press_text: rgb(0xe6edf3),
    selection: rgb(0x24476e),
    selection_line: rgb(0xb4d4ff),
    link: rgb(0x6cb6ff),
    warn: rgb(0xdaaa3f),
    error: rgb(0xf47067),
    code_bg: rgb(0x2d333b),
};

impl Colors {
    /// `base` (egui's light or dark visuals) with these colours; shapes,
    /// spacing and shadows stay as they are.
    fn visuals(&self, mut v: Visuals) -> Visuals {
        v.panel_fill = self.panel;
        v.window_fill = self.panel;
        v.window_stroke.color = self.line;
        v.extreme_bg_color = self.field;
        v.faint_bg_color = self.faint;
        v.code.bg_color = self.code_bg;
        v.hyperlink_color = self.link;
        v.warn_fg_color = self.warn;
        v.error_fg_color = self.error;
        v.selection.bg_fill = self.selection;
        v.selection.stroke.color = self.selection_line;
        v.text_cursor.stroke.color = self.selection_line;

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.panel;
        w.noninteractive.weak_bg_fill = self.panel;
        w.noninteractive.bg_stroke.color = self.line;
        w.noninteractive.fg_stroke.color = self.text;
        w.inactive.weak_bg_fill = self.button;
        w.inactive.bg_fill = self.check;
        w.inactive.fg_stroke.color = self.button_text;
        w.hovered.weak_bg_fill = self.hover;
        w.hovered.bg_fill = self.hover;
        w.hovered.bg_stroke.color = self.hover_line;
        w.hovered.fg_stroke.color = self.hover_text;
        w.active.weak_bg_fill = self.press;
        w.active.bg_fill = self.press;
        w.active.bg_stroke = Stroke::new(1.0, self.press_text);
        w.active.fg_stroke.color = self.press_text;
        w.open.weak_bg_fill = self.hover;
        w.open.bg_fill = self.panel;
        w.open.bg_stroke.color = self.line;
        w.open.fg_stroke.color = self.hover_text;
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::tests::contrast;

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
            assert_eq!(Preset::of(&palette::with_accent(preset.visuals(), [0xe0, 0x1b, 0x24])), preset);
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
                let c = contrast(fg, bg);
                assert!(c >= least, "{preset:?}: {what} {fg:?} on {bg:?}: {c:.2}, wanted {least}");
            }
            // Buttons and separators show against the panel, a little.
            assert_ne!(w.inactive.weak_bg_fill, v.panel_fill);
            assert!(contrast(w.noninteractive.bg_stroke.color, v.panel_fill) >= 1.3, "{preset:?}: separators");
        }
    }
}
