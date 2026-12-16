//! The colours of the app's Light and Dark themes for GPUI. The graph, diff,
//! badge and code colours repeat `../../src/palette.rs`, which can't be
//! compiled here while it uses egui's `Color32`; the rest stands in for
//! egui's `Visuals`.

use gpui::{App, Hsla, Window, WindowAppearance, rgb, rgba};

use crate::diff::ChangeKind;
use crate::highlight::Token;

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

#[cfg(test)]
thread_local! {
    /// The windows of tests are always light; this draws them dark.
    pub static DRAW_DARK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Theme {
    /// The theme for the system's light or dark mode.
    pub fn of(window: &Window, _: &App) -> &'static Theme {
        #[cfg(test)]
        if DRAW_DARK.get() {
            return &DARK;
        }
        match window.appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => &LIGHT,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => &DARK,
        }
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
