//! Monochrome icons: a compile-time subset of the Phosphor icon font (regular
//! weight). Each icon is a character that takes the text colour, so it can go
//! straight into any label or button: `format!("{FOLDER} {name}")`.
//!
//! To use another icon, add it to the `use` line below (names as in
//! `egui_phosphor::regular`, browsable at <https://phosphoricons.com>).

egui_phosphor::subset! {
    /// The only Phosphor glyphs embedded in the binary.
    pub mod phosphor {
        use regular::{
            ARROW_FAT_UP, ARROWS_CLOCKWISE, CHECK, CLOCK_COUNTER_CLOCKWISE, CLOUD_ARROW_DOWN, CLOUD_ARROW_UP, COMMAND, CONTROL,
            DOWNLOAD_SIMPLE, FOLDER_SIMPLE, GEAR_SIX, GIT_BRANCH, KEYBOARD, MAGNIFYING_GLASS, OPTION, PENCIL_SIMPLE, PUSH_PIN, STACK,
            UPLOAD_SIMPLE, X,
        };
    }
}

pub use phosphor::regular::{
    ARROW_FAT_UP as SHIFT, ARROWS_CLOCKWISE as RELOAD, CHECK, CLOCK_COUNTER_CLOCKWISE as HISTORY, CLOUD_ARROW_DOWN as FETCH,
    CLOUD_ARROW_UP as PUBLISH, COMMAND, CONTROL, DOWNLOAD_SIMPLE as PULL, FOLDER_SIMPLE as FOLDER, GEAR_SIX as SETTINGS,
    GIT_BRANCH as BRANCH, KEYBOARD, MAGNIFYING_GLASS as SEARCH, OPTION, PENCIL_SIMPLE as CHANGES, PUSH_PIN as PIN, STACK as STASHES,
    UPLOAD_SIMPLE as PUSH, X as CLOSE,
};

/// Make the icons a fallback of the normal text font (`fonts.rs` builds the rest).
pub fn add_to(fonts: &mut eframe::egui::FontDefinitions) {
    phosphor::regular::add_to_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Context, FontId, RawInput};

    #[test]
    fn icons_and_shortcut_signs_have_glyphs() {
        let ctx = Context::default();
        let mut fonts = eframe::egui::FontDefinitions::default();
        super::add_to(&mut fonts);
        ctx.set_fonts(fonts);
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        let all = [
            super::HISTORY,
            super::CHANGES,
            super::STASHES,
            super::FETCH,
            super::PULL,
            super::PUSH,
            super::PUBLISH,
            super::RELOAD,
            super::CHECK,
            super::COMMAND,
            super::FOLDER,
            super::BRANCH,
            super::SEARCH,
            super::PIN,
            super::SETTINGS,
            super::SHIFT,
            super::CONTROL,
            super::OPTION,
            super::KEYBOARD,
            super::CLOSE,
        ];
        ctx.fonts_mut(|fonts| {
            for icon in all {
                assert!(fonts.has_glyphs(&FontId::proportional(14.0), icon), "no glyph for {:?}", icon.chars().next());
            }
        });
    }

    #[test]
    fn subset_is_small() {
        let len = super::phosphor::regular::FONT.len();
        assert!(len < 20_000, "the icon subset grew to {len} bytes");
    }
}
