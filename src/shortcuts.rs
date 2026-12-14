//! How shortcut keys are written in hints and tooltips. egui's
//! `Modifiers::COMMAND` is Cmd on macOS and Ctrl elsewhere, so the labels
//! follow the same rule.

/// `key` with the command modifier: "⌘B" on macOS, "Ctrl+B" elsewhere. The
/// ⌘ is the icon font's glyph: egui's own fonts have no ⌘.
pub fn cmd(key: &str) -> String {
    format_cmd(key, cfg!(target_os = "macos"))
}

fn format_cmd(key: &str, mac: bool) -> String {
    if mac { format!("{}{key}", crate::icons::COMMAND) } else { format!("Ctrl+{key}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_key_per_platform() {
        assert_eq!(format_cmd("B", true), "\u{E1C4}B");
        assert_eq!(format_cmd("Enter", true), "\u{E1C4}Enter");
        assert_eq!(format_cmd("B", false), "Ctrl+B");
        assert_eq!(cmd("O"), format_cmd("O", cfg!(target_os = "macos")));
    }
}
