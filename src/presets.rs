//! What the settings offer for colours: the names of the theme presets and
//! the accents, and the arithmetic that keeps any accent readable. The
//! colours of the presets are in `palette.rs`. UI-free.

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
}

/// The accents offered in the settings menu; others can be written in the config file.
pub const ACCENTS: [(&str, [u8; 3]); 8] = [
    ("Blue", [0x2f, 0x6f, 0xd6]),
    ("Purple", [0x8e, 0x44, 0xad]),
    ("Pink", [0xe0, 0x45, 0x7b]),
    ("Red", [0xe0, 0x1b, 0x24]),
    ("Orange", [0xf5, 0x7c, 0x00]),
    ("Yellow", [0xe5, 0xb4, 0x00]),
    ("Green", [0x2e, 0x9e, 0x44]),
    ("Graphite", [0x8c, 0x8c, 0x8c]),
];

/// As `0xrrggbb`.
pub fn hex([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

fn rgb(hex: u32) -> [u8; 3] {
    let [_, r, g, b] = hex.to_be_bytes();
    [r, g, b]
}

/// WCAG relative luminance of an opaque colour, `0xrrggbb`.
pub fn luminance(color: u32) -> f64 {
    let [r, g, b] = rgb(color);
    let channel = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

/// `color` mixed with black (to darken) or white (to lighten) until its
/// luminance is `target`. Darkening keeps the hue exactly; lightening
/// keeps it and lowers the saturation.
///
/// Whole channel steps rarely hit `target` exactly, so the result is the
/// nearest colour on the far side of it from mid-gray (lighter for a light
/// colour, darker for a dark one): whatever is drawn on it or around it
/// keeps at least the contrast `target` gives.
pub fn with_luminance(color: u32, target: f64) -> u32 {
    let darken = luminance(color) > target;
    let toward = if darken { 0.0 } else { 255.0 };
    let mix = |t: f64| {
        let channel = |v: u8| (v as f64 + (toward - v as f64) * t).round() as u8;
        hex(rgb(color).map(channel))
    };
    // Luminance moves one way as `t` grows, so halve the range; 16 rounds is
    // below a channel step. `low` stays on the starting side of `target`.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let mid = (low + high) / 2.0;
        if (luminance(mix(mid)) > target) == darken { low = mid } else { high = mid }
    }
    // Mid-gray: the luminance with equal contrast to black and to white.
    let lighter = target > (1.05f64 * 0.05).sqrt() - 0.05;
    if lighter == darken { mix(low) } else { mix(high) }
}
