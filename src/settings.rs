//! User settings, stored as `settings.txt` next to `repos.txt`: one
//! `key<TAB>value` line per setting. Unknown keys and broken lines are
//! ignored, so older and newer versions can share the file. UI-free.

use std::path::PathBuf;

use crate::repos::settings_dir;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    /// Follow the operating system's light or dark setting.
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn name(self) -> &'static str {
        match self {
            Theme::System => "System",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == value)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Settings {
    pub theme: Theme,
    /// Where to save; `None` keeps the settings in memory only.
    file: Option<PathBuf>,
}

impl Settings {
    /// Load from the user's settings folder. A missing or unreadable file gives the defaults.
    pub fn load() -> Self {
        let file = settings_dir().map(|dir| dir.join("settings.txt"));
        Self::load_from(file)
    }

    fn load_from(file: Option<PathBuf>) -> Self {
        let mut settings = file.as_deref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Self::parse(&t)).unwrap_or_default();
        settings.file = file;
        settings
    }

    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('\t') else {
                continue;
            };
            let value = value.trim_end_matches('\r');
            if key == "theme"
                && let Some(theme) = Theme::parse(value)
            {
                settings.theme = theme;
            }
        }
        settings
    }

    pub fn to_text(&self) -> String {
        format!("theme\t{}\n", self.theme.key())
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.save();
        }
    }

    /// Write to a temporary file, then rename, so a crash never leaves half a file.
    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = file.with_extension("txt.tmp");
        if std::fs::write(&tmp, self.to_text()).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_broken_lines() {
        assert_eq!(Settings::parse("").theme, Theme::System);
        assert_eq!(Settings::parse("theme\tlight\r\n").theme, Theme::Light);
        assert_eq!(Settings::parse("theme\tpurple\nnonsense\nfont\t14\n").theme, Theme::System);
    }

    #[test]
    fn round_trip_through_the_file() {
        let tmp = crate::worktree::tests_support::temp_dir();
        let file = tmp.0.join("settings").join("settings.txt");
        let mut settings = Settings::load_from(Some(file.clone()));
        assert_eq!(settings.theme, Theme::System);
        settings.set_theme(Theme::Dark);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theme\tdark\n");
        assert_eq!(Settings::load_from(Some(file)).theme, Theme::Dark);
    }
}
