//! The user's fonts: `ui_font` and `code_font` from the config, each the name
//! of an installed font or a font file. GPUI knows a font by its family's
//! name only and quietly takes another for one it does not know, so this
//! reads the name in a font file, and checks what GPUI found for each.

use std::borrow::Cow;
use std::path::PathBuf;

use gpui::{SharedString, TextSystem, font, px};

use crate::config::Config;

/// The fonts the config asks for, as written there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    ui: String,
    code: String,
}

/// The families GPUI has for a `Request`; `None` keeps the built-in font.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub ui: Option<SharedString>,
    pub code: Option<SharedString>,
    /// Fonts that were not found or cannot be used, for the problems list.
    pub problems: Vec<String>,
}

impl Request {
    pub fn of(config: &Config) -> Self {
        Self { ui: config.ui_font.clone(), code: config.code_font.clone() }
    }

    /// Read the font files and look up the names, which takes a moment for one that is not exact.
    pub fn find(&self, fonts: &TextSystem) -> Found {
        let mut found = Found::default();
        for (key, spec, slot) in [("ui_font", &self.ui, &mut found.ui), ("code_font", &self.code, &mut found.code)] {
            if spec.is_empty() {
                continue;
            }
            match if is_path(spec) { from_file(spec, fonts) } else { from_installed(spec, fonts) } {
                Ok(family) => *slot = Some(family),
                Err(error) => found.problems.push(format!("{key}: {error}; using the built-in font")),
            }
        }
        found
    }
}

/// A path rather than a font's name: it has a folder or a font file's extension.
fn is_path(spec: &str) -> bool {
    let lower = spec.to_ascii_lowercase();
    spec.contains(['/', '\\']) || [".ttf", ".otf", ".ttc", ".otc"].iter().any(|ext| lower.ends_with(ext))
}

/// `~/…` in the home folder.
fn expand_home(spec: &str) -> PathBuf {
    let home = || std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    match spec.strip_prefix("~/").or_else(|| spec.strip_prefix("~\\")).zip(home()) {
        Some((rest, home)) => home.join(rest),
        None => PathBuf::from(spec),
    }
}

fn from_file(spec: &str, fonts: &TextSystem) -> Result<SharedString, String> {
    let path = expand_home(spec);
    let bytes = std::fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let unreadable = || format!("{} is not a font DoGit can read", path.display());
    let families = families(&bytes).filter(|families| !families.is_empty()).ok_or_else(unreadable)?;
    fonts.add_fonts(vec![Cow::Owned(bytes)]).map_err(|_| unreadable())?;
    // Which of the two names GPUI goes by depends on the system.
    let family = families.into_iter().map(SharedString::from).find(|family| knows(family, fonts));
    let family = family.ok_or_else(|| format!("{} has no Latin letters", path.display()))?;
    if has_letters(&family, fonts) { Ok(family) } else { Err(format!("{} has no Latin letters", path.display())) }
}

fn from_installed(name: &str, fonts: &TextSystem) -> Result<SharedString, String> {
    let mut family = SharedString::from(name.to_owned());
    if !knows(&family, fonts) {
        // Perhaps written in other case. Listing them all is slow, so only now.
        let listed = fonts.all_font_names().into_iter().find(|listed| listed.to_lowercase() == name.to_lowercase());
        family = listed.ok_or_else(|| format!("no installed font is named \"{name}\""))?.into();
    }
    // GPUI does not load a font without an "m".
    if knows(&family, fonts) && has_letters(&family, fonts) { Ok(family) } else { Err(format!("\"{name}\" has no Latin letters")) }
}

/// Whether GPUI has this family, rather than another in its place.
fn knows(family: &SharedString, fonts: &TextSystem) -> bool {
    let id = fonts.resolve_font(&font(family.clone()));
    let instead = fonts.resolve_font(&font("no font has this name"));
    // It can be the one GPUI falls back to itself.
    id != instead || fonts.get_font_for_id(id).is_some_and(|font| font.family == *family)
}

fn has_letters(family: &SharedString, fonts: &TextSystem) -> bool {
    let id = fonts.resolve_font(&font(family.clone()));
    "Aa".chars().all(|letter| fonts.advance(id, px(12.0), letter).is_ok())
}

/// The names of the family in a font file (the first one of a collection),
/// the most general first; `None` if it is no font file.
fn families(file: &[u8]) -> Option<Vec<String>> {
    let long = |at: usize| Some(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    let short = |at: usize| Some(usize::from(u16::from_be_bytes(file.get(at..at + 2)?.try_into().ok()?)));
    let start = if file.starts_with(b"ttcf") { long(12)? } else { 0 };
    if !matches!(file.get(start..start.checked_add(4)?)?, [0, 1, 0, 0] | b"OTTO" | b"true") {
        return None;
    }
    let mut tables = (0..short(start + 4)?).map(|i| start + 12 + 16 * i);
    let name = long(tables.find(|&at| file.get(at..at + 4) == Some(b"name".as_slice()))? + 8)?;
    let text = name + short(name + 4)?;
    // Each with how much it is wanted: the family of all weights (16) before
    // that of four styles (1), and English before other languages.
    let mut names: Vec<(bool, bool, String)> = Vec::new();
    for at in (0..short(name + 2)?).map(|i| name + 6 + 12 * i) {
        let (platform, language, kind) = (short(at)?, short(at + 4)?, short(at + 6)?);
        if kind != 16 && kind != 1 {
            continue;
        }
        let from = text + short(at + 10)?;
        let Some(bytes) = file.get(from..from + short(at + 8)?) else { continue };
        let family = if platform == 1 {
            // Mac Roman, which is ASCII for nearly every name.
            if language != 0 || !bytes.is_ascii() {
                continue;
            }
            String::from_utf8_lossy(bytes).into_owned()
        } else {
            let units: Vec<u16> = bytes.as_chunks().0.iter().map(|&two| u16::from_be_bytes(two)).collect();
            String::from_utf16_lossy(&units)
        };
        names.push((kind == 1, platform == 3 && language != 0x409, family));
    }
    names.sort();
    let mut families: Vec<String> = Vec::new();
    for (_, _, family) in names {
        if !family.is_empty() && !families.contains(&family) {
            families.push(family);
        }
    }
    Some(families)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font file with only a `name` table of these (platform, language, kind, text).
    fn font_file(names: &[(u16, u16, u16, &str)]) -> Vec<u8> {
        let mut records = Vec::new();
        let mut texts = Vec::new();
        for (platform, language, kind, text) in names {
            let bytes: Vec<u8> = if *platform == 1 { text.bytes().collect() } else { text.encode_utf16().flat_map(u16::to_be_bytes).collect() };
            for value in [*platform, 1, *language, *kind, bytes.len() as u16, texts.len() as u16] {
                records.extend(value.to_be_bytes());
            }
            texts.extend(bytes);
        }
        let mut file = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        file.extend(b"name");
        for value in [0u32, 28, (6 + records.len() + texts.len()) as u32] {
            file.extend(value.to_be_bytes());
        }
        for value in [0u16, names.len() as u16, 6 + records.len() as u16] {
            file.extend(value.to_be_bytes());
        }
        file.extend(records);
        file.extend(texts);
        file
    }

    #[test]
    fn reads_the_family_of_a_font_file() {
        let file = font_file(&[(1, 0, 1, "Inter Light"), (3, 0x407, 1, "Inter Leicht"), (3, 0x409, 1, "Inter Light"), (3, 0x409, 2, "Regular"), (3, 0x409, 16, "Inter")]);
        assert_eq!(families(&file).unwrap(), ["Inter", "Inter Light", "Inter Leicht"]);
        // The first font of a collection: its offsets are from the start of the file.
        let mut collection = b"ttcf\0\x01\0\0\0\0\0\x01\0\0\0\x10".to_vec();
        let mut font = font_file(&[(3, 0x409, 1, "Menlo")]);
        font[20..24].copy_from_slice(&(28u32 + 16).to_be_bytes());
        collection.extend(font);
        assert_eq!(families(&collection).unwrap(), ["Menlo"]);
    }

    #[test]
    fn other_and_broken_files_have_no_family() {
        assert_eq!(families(b""), None);
        assert_eq!(families(b"hello, this is no font"), None);
        let file = font_file(&[(3, 0x409, 1, "Inter")]);
        for end in 0..file.len() {
            // Cut short, it may find no name, but must not panic.
            assert!(families(&file[..end]).is_none_or(|names| names.is_empty()), "{end}");
        }
    }

    #[test]
    fn tells_files_from_names() {
        assert!(is_path("~/Library/Fonts/Inter.ttf") && is_path("Inter.OTF") && is_path("C:\\fonts\\x"));
        assert!(!is_path("JetBrains Mono") && !is_path("ttf"));
        assert_eq!(expand_home("/a/b.ttf"), PathBuf::from("/a/b.ttf"));
    }

    /// With the fonts every Mac has, as GPUI finds them.
    #[cfg(target_os = "macos")]
    #[test]
    fn finds_fonts_by_name_and_by_file() {
        let fonts = TextSystem::new(std::sync::Arc::new(gpui_platform_apple::AppleTextSystem::new()));
        let find = |ui: &str, code: &str| Request { ui: ui.into(), code: code.into() }.find(&fonts);
        assert_eq!(find("", ""), Found::default());
        let found = find("Georgia", "menlo");
        assert_eq!((found.ui.as_deref(), found.code.as_deref().map(str::to_lowercase), found.problems.len()), (Some("Georgia"), Some("menlo".into()), 0), "{found:?}");
        // The one GPUI takes for a font it does not know.
        assert_eq!(find("Helvetica", "").ui.as_deref(), Some("Helvetica"));
        let found = find("/System/Library/Fonts/Menlo.ttc", "/System/Library/Fonts/Monaco.ttf");
        assert_eq!((found.ui.as_deref(), found.code.as_deref()), (Some("Menlo"), Some("Monaco")), "{found:?}");

        let here = concat!(env!("CARGO_MANIFEST_DIR"), "/src/fonts.rs");
        let problems = |ui: &str| find(ui, "").problems.join("\n");
        assert!(problems("No Such Font").contains("ui_font: no installed font is named \"No Such Font\"; using the built-in font"));
        assert!(problems("/no/such.ttf").contains("cannot read /no/such.ttf"));
        assert!(problems(here).contains("is not a font DoGit can read"));
        assert!(problems("Webdings").contains("has no Latin letters") || problems("Webdings").is_empty(), "{}", problems("Webdings"));
        assert!(problems("Apple Braille").contains("has no Latin letters"), "{}", problems("Apple Braille"));
    }
}
