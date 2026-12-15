//! The user's fonts (step 24): `ui_font` and `code_font` from the config,
//! each an installed font found by its name or a font file, and
//! `code_size`. Builds egui's font definitions with them first and the
//! built-in fonts after them (for characters they lack), plus the icons.
//!
//! egui stops the app on a font it cannot read, so each font is first put
//! through the same two parsers egui uses (skrifa and harfrust); one that
//! fails is reported as a problem in the config and the built-in font is
//! kept. Finding a font by name lists the installed fonts (fontique, which
//! egui's own system-font fallback already uses), which takes a moment, so
//! `Request::find` runs off the UI thread.
//!
//! The icons are characters in Unicode's private-use area, and the UI font
//! comes before them, so a UI font with glyphs of its own there (Inter, Nerd
//! Fonts) would show those instead: such a font is given to egui with that
//! area taken out of its character map (`without_private_use`).
//!
//! List rows have fixed heights, made for the built-in fonts; `row_height`
//! grows them when a font from the config is taller.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{Context, FontData, FontDefinitions, FontFamily, FontId, FontTweak};

use crate::config::{CODE_SIZE, Config};

/// The fonts the config asks for, as written there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub ui: String,
    pub code: String,
}

/// The fonts found for a `Request`; `None` keeps the built-in font.
#[derive(Clone, Default)]
pub struct Found {
    pub ui: Option<FontData>,
    pub code: Option<FontData>,
    /// Fonts that were not found or cannot be used, for the problems list.
    pub problems: Vec<String>,
}

impl Request {
    pub fn of(config: &Config) -> Self {
        Self { ui: config.ui_font.clone(), code: config.code_font.clone() }
    }

    /// Whether `find` lists the installed fonts, which takes a moment.
    pub fn needs_installed(&self) -> bool {
        [&self.ui, &self.code].into_iter().any(|spec| !spec.is_empty() && !is_path(spec))
    }

    /// Read the font files and look up the font names.
    pub fn find(&self) -> Found {
        let mut installed = None;
        let mut found = Found::default();
        for (key, spec, slot) in [("ui_font", &self.ui, &mut found.ui), ("code_font", &self.code, &mut found.code)] {
            if spec.is_empty() {
                continue;
            }
            let mut font = if is_path(spec) { from_file(spec) } else { from_installed(spec, &mut installed) };
            if key == "ui_font"
                && let Ok(ui) = &font
                && let Some(without) = without_private_use(ui)
            {
                font = check(&without).map(|()| without).map_err(|err| format!("\"{spec}\" {err}"));
            }
            match font {
                Ok(font) => *slot = Some(font),
                Err(err) => found.problems.push(format!("{key}: {err}; using the built-in font")),
            }
        }
        found
    }
}

/// Fonts being found off the UI thread, for one request.
pub struct Loading {
    pub request: Request,
    state: LoadingState,
}

enum LoadingState {
    Running(std::sync::mpsc::Receiver<Found>),
    Done(Found),
    Taken,
}

impl Loading {
    /// Start finding the config's fonts: font files at once, names in the background.
    pub fn start(config: &Config) -> Self {
        let request = Request::of(config);
        let state = if request.needs_installed() {
            let (tx, rx) = std::sync::mpsc::channel();
            let work = request.clone();
            std::thread::spawn(move || {
                let _ = tx.send(work.find());
            });
            LoadingState::Running(rx)
        } else {
            LoadingState::Done(request.find())
        };
        Self { request, state }
    }

    /// The fonts, once found, waiting up to `wait` for them; `None` while
    /// still looking, or after they were taken.
    pub fn take(&mut self, wait: std::time::Duration) -> Option<Found> {
        if let LoadingState::Running(rx) = &self.state {
            self.state = match rx.recv_timeout(wait) {
                Ok(found) => LoadingState::Done(found),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    LoadingState::Done(Found { problems: vec!["Looking up the fonts stopped unexpectedly".to_string()], ..Found::default() })
                }
            };
        }
        match std::mem::replace(&mut self.state, LoadingState::Taken) {
            LoadingState::Done(found) => Some(found),
            other => {
                self.state = other;
                None
            }
        }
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

fn from_file(spec: &str) -> Result<FontData, String> {
    let path = expand_home(spec);
    let bytes = std::fs::read(&path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let font = FontData::from_owned(bytes);
    check(&font).map_err(|err| format!("{} {err}", path.display()))?;
    Ok(font)
}

/// The installed fonts, listed on first use.
struct Installed {
    collection: fontique::Collection,
    cache: fontique::SourceCache,
}

fn from_installed(name: &str, installed: &mut Option<Installed>) -> Result<FontData, String> {
    let Installed { collection, cache } = installed.get_or_insert_with(|| Installed {
        collection: fontique::Collection::new(fontique::CollectionOptions { shared: false, system_fonts: true }),
        cache: fontique::SourceCache::new(fontique::SourceCacheOptions::default()),
    });
    let family = collection.family_by_name(name).ok_or_else(|| format!("no installed font is named \"{name}\""))?;
    let regular = family.match_font(fontique::FontWidth::NORMAL, fontique::FontStyle::Normal, fontique::FontWeight::NORMAL, false);
    let info = regular.or(family.default_font()).ok_or_else(|| format!("\"{name}\" has no fonts"))?;
    let blob = info.load(Some(cache)).ok_or_else(|| format!("cannot read the font file of \"{name}\""))?;
    let font = FontData::from_blob(blob.into_raw_parts().0, info.index());
    check(&font).map_err(|err| format!("\"{name}\" {err}"))?;
    Ok(font)
}

/// What egui checks when it loads a font (and stops the app if it fails),
/// and that the font has letters, which an icon font does not.
pub fn check(font: &FontData) -> Result<(), String> {
    let bytes: &[u8] = (*font.font).as_ref();
    let face = skrifa::FontRef::from_index(bytes, font.index).map_err(|err| format!("is not a font DoGit can read ({err})"))?;
    if harfrust::Font::new(harfrust::font::Blob::from(Arc::clone(&font.font)), font.index).is_none() {
        return Err("is not a font DoGit can read".to_string());
    }
    use skrifa::MetadataProvider as _;
    if "Aa".chars().any(|c| face.charmap().map(c).is_none()) {
        return Err("has no Latin letters".to_string());
    }
    Ok(())
}

/// Unicode's private-use area (in the first plane), where the icons are.
const PRIVATE_USE: std::ops::RangeInclusive<u32> = 0xE000..=0xF8FF;

/// `font` with no private-use characters in its character map, or `None`
/// when it has none. The tables are copied as they are except `cmap`, which
/// is written anew with the remaining characters; one face of a collection
/// (`.ttc`) becomes a font file of its own.
fn without_private_use(font: &FontData) -> Option<FontData> {
    use skrifa::MetadataProvider as _;
    let face = skrifa::FontRef::from_index((*font.font).as_ref(), font.index).ok()?;
    let mut map: Vec<(u32, u32)> = face.charmap().mappings().map(|(c, glyph)| (c, glyph.to_u32())).collect();
    if !map.iter().any(|(c, _)| PRIVATE_USE.contains(c)) {
        return None;
    }
    map.retain(|(c, _)| !PRIVATE_USE.contains(c));
    let cmap = cmap_table(map);
    let directory = face.table_directory();
    let tables = directory.table_records().iter().filter_map(|record| {
        let tag = record.tag();
        let data = if tag == skrifa::Tag::new(b"cmap") { cmap.as_slice() } else { face.table_data(tag)?.as_bytes() };
        Some((tag.to_be_bytes(), data))
    });
    Some(FontData::from_owned(font_file(directory.sfnt_version(), tables.collect())))
}

/// A `cmap` table with one Unicode subtable (format 12) for `map`, pairs of
/// character and glyph.
fn cmap_table(mut map: Vec<(u32, u32)>) -> Vec<u8> {
    map.sort_unstable();
    map.dedup_by_key(|(c, _)| *c);
    // Runs of characters whose glyphs follow on, as (first, last, first glyph).
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (c, glyph) in map {
        match groups.last_mut() {
            Some((first, last, start)) if c == *last + 1 && glyph == *start + (c - *first) => *last = c,
            _ => groups.push((c, c, glyph)),
        }
    }
    let length = 16 + 12 * groups.len() as u32;
    let mut out = Vec::with_capacity(12 + length as usize);
    // Version 0, one subtable: Windows (3), Unicode full repertoire (10), at offset 12.
    for v in [0u16, 1, 3, 10] {
        out.extend(v.to_be_bytes());
    }
    out.extend(12u32.to_be_bytes());
    // Format 12, reserved, length, language, number of groups.
    out.extend(12u16.to_be_bytes());
    out.extend(0u16.to_be_bytes());
    for v in [length, 0, groups.len() as u32] {
        out.extend(v.to_be_bytes());
    }
    for (first, last, glyph) in groups {
        for v in [first, last, glyph] {
            out.extend(v.to_be_bytes());
        }
    }
    out
}

/// A font file (sfnt) of `tables`, each a tag and its data.
fn font_file(version: u32, mut tables: Vec<([u8; 4], &[u8])>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let selector = if count == 0 { 0 } else { 15 - count.leading_zeros() as u16 };
    let range = (1u16 << selector) * 16;
    let mut out = Vec::new();
    out.extend(version.to_be_bytes());
    for v in [count, range, selector, count * 16 - range] {
        out.extend(v.to_be_bytes());
    }
    let padded = |len: usize| len.div_ceil(4) * 4;
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        let checksum = data.chunks(4).fold(0u32, |sum, word| {
            let mut bytes = [0u8; 4];
            bytes[..word.len()].copy_from_slice(word);
            sum.wrapping_add(u32::from_be_bytes(bytes))
        });
        out.extend(tag);
        for v in [checksum, offset as u32, data.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        offset += padded(data.len());
    }
    for (_, data) in &tables {
        out.extend(*data);
        out.resize(padded(out.len()), 0);
    }
    out
}

/// egui's fonts: the icons, the fonts found first in their families, and
/// the code font (the user's or the built-in Hack) scaled to `code_size`.
pub fn definitions(found: &Found, code_size: f32) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    crate::icons::add_to(&mut fonts);
    if let Some(ui) = &found.ui {
        fonts.font_data.insert("ui".to_string(), Arc::new(ui.clone()));
        // First, ahead of the icons, which must not come before the text font.
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".to_string());
    }
    let code = match (&found.code, fonts.font_data.get("Hack")) {
        (Some(code), _) => code.clone(),
        (None, Some(hack)) => FontData::clone(hack),
        (None, None) => return fonts,
    };
    let scale = code.tweak.scale * code_size / CODE_SIZE;
    let code = FontData { tweak: FontTweak { scale, ..code.tweak.clone() }, ..code };
    fonts.font_data.insert("code".to_string(), Arc::new(code));
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "code".to_string());
    fonts
}

/// The kinds of fixed-height list rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    /// History and stash lists: summary, hash and badges.
    History,
    /// Diff and blame lines.
    Code,
    /// The branch and repository windows.
    Picker,
    /// Changed-file trees, with their A/M/D letters; `base` is egui's
    /// height for a clickable row.
    File { base: f32 },
}

impl Row {
    /// The height with the built-in fonts, the fonts in the row, and the
    /// least room around the text: what the built-in fonts get, or a little less.
    fn layout(self) -> (f32, &'static [FontId], f32) {
        static HISTORY: [FontId; 3] = [FontId::proportional(13.0), FontId::monospace(12.0), FontId::proportional(12.5)];
        static CODE: [FontId; 2] = [FontId::monospace(12.5), FontId::proportional(12.0)];
        static PICKER: [FontId; 1] = [FontId::proportional(14.0)];
        // egui's body and monospace text styles.
        static FILE: [FontId; 2] = [FontId::proportional(12.5), FontId::monospace(12.0)];
        match self {
            Row::History => (22.0, &HISTORY, 6.0),
            Row::Code => (18.0, &CODE, 3.0),
            Row::Picker => (24.0, &PICKER, 7.0),
            Row::File { base } => (base, &FILE, 3.0),
        }
    }
}

/// The height of a `row` with the fonts in use: as made for the built-in
/// fonts, or taller for taller fonts.
pub fn row_height(ctx: &Context, row: Row) -> f32 {
    let (base, fonts, room) = row.layout();
    let text = ctx.fonts_mut(|f| fonts.iter().map(|font| f.row_height(font)).fold(0.0, f32::max));
    fit_row(base, text, room)
}

/// `base`, or the text's height and `room` when that is more, in whole points.
fn fit_row(base: f32, text: f32, room: f32) -> f32 {
    base.max((text + room).ceil())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::RawInput;

    fn context(found: &Found, code_size: f32) -> Context {
        let ctx = Context::default();
        ctx.set_fonts(definitions(found, code_size));
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        ctx
    }

    /// The built-in Hack font, as a user's font file would be.
    fn hack() -> FontData {
        FontData::clone(&FontDefinitions::default().font_data["Hack"])
    }

    #[test]
    fn tells_paths_from_names() {
        for path in ["~/fonts/Inter.ttf", "C:\\Windows\\Fonts\\consola.ttf", "/usr/share/fonts/x", "Iosevka.TTC", "a.otf"] {
            assert!(is_path(path), "{path}");
        }
        for name in ["Inter", "JetBrains Mono", "Fira Code Retina"] {
            assert!(!is_path(name), "{name}");
        }
        let request = |ui: &str, code: &str| Request { ui: ui.to_string(), code: code.to_string() };
        assert!(!request("", "").needs_installed());
        assert!(!request("~/a.ttf", "").needs_installed());
        assert!(request("", "Menlo").needs_installed());
    }

    #[test]
    fn reads_font_files_and_reports_bad_ones() {
        let tmp = crate::worktree::tests_support::temp_dir();
        let good = tmp.0.join("Mono.ttf");
        std::fs::write(&good, (*hack().font).as_ref()).unwrap();
        let bad = tmp.0.join("broken.ttf");
        std::fs::write(&bad, b"not a font at all").unwrap();
        let icons = tmp.0.join("icons.ttf");
        std::fs::write(&icons, crate::icons::phosphor::regular::FONT).unwrap();

        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let found = Request { ui: path(&good), code: String::new() }.find();
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        assert!(found.ui.is_some() && found.code.is_none());

        for (file, why) in [(&bad, "is not a font"), (&icons, "has no Latin letters"), (&tmp.0.join("missing.ttf"), "cannot read")] {
            let found = Request { ui: String::new(), code: path(file) }.find();
            assert!(found.code.is_none());
            assert_eq!(found.problems.len(), 1);
            let problem = &found.problems[0];
            assert!(problem.starts_with("code_font: ") && problem.contains(why) && problem.ends_with("using the built-in font"), "{problem}");
        }
    }

    /// Hack has Powerline symbols in the private-use area, as Inter and Nerd
    /// Fonts have glyphs there: taken out of a UI font, the icons show.
    #[test]
    fn private_use_glyphs_of_a_ui_font_do_not_hide_the_icons() {
        use skrifa::MetadataProvider as _;
        let hack = hack();
        let face = |font: &FontData| skrifa::FontRef::from_index((*font.font).as_ref(), font.index).unwrap().charmap().mappings().collect::<Vec<_>>();
        let before = face(&hack);
        assert!(before.iter().any(|(c, _)| PRIVATE_USE.contains(c)), "the test needs private-use glyphs");
        let without = without_private_use(&hack).expect("has private-use glyphs");
        check(&without).unwrap();
        let after = face(&without);
        let expected: Vec<_> = before.into_iter().filter(|(c, _)| !PRIVATE_USE.contains(c)).collect();
        assert_eq!(after, expected);
        assert!(without_private_use(&without).is_none(), "nothing left to take out");

        // Through `find`, from a file: the icons come from the icon font, letters from the user's.
        let tmp = crate::worktree::tests_support::temp_dir();
        let file = tmp.0.join("Hack.ttf");
        std::fs::write(&file, (*hack.font).as_ref()).unwrap();
        let found = Request { ui: file.to_string_lossy().into_owned(), code: String::new() }.find();
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        let ctx = context(&found, CODE_SIZE);
        ctx.fonts_mut(|f| {
            let chars = f.characters(&FontFamily::Proportional).clone();
            for icon in [crate::icons::SETTINGS, crate::icons::FOLDER, crate::icons::BRANCH] {
                let faces = &chars[&icon.chars().next().unwrap()];
                assert!(!faces.contains(&"ui".to_string()), "{faces:?}");
            }
            assert_eq!(chars[&'a'][0], "ui");
        });
    }

    /// How long finding an installed font by name takes (listing the fonts):
    /// `DOGIT_TEST_FONT=Inter cargo test --release installed_font -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn finds_an_installed_font() {
        let name = std::env::var("DOGIT_TEST_FONT").unwrap_or_else(|_| "Inter".to_string());
        let start = std::time::Instant::now();
        let found = Request { ui: name.clone(), code: String::new() }.find();
        println!("{name}: {:?} in {:.0?}", found.problems, start.elapsed());
        assert!(found.ui.is_some(), "{:?}", found.problems);
    }

    #[test]
    fn writes_a_cmap_in_runs() {
        let cmap = cmap_table(vec![(0x62, 11), (0x61, 10), (0x63, 12), (0x65, 20), (0x61, 10)]);
        // Header, subtable header, then two groups: a–c to 10–12 and e to 20.
        assert_eq!(cmap.len(), 12 + 16 + 2 * 12);
        let word = |at: usize| u32::from_be_bytes(cmap[at..at + 4].try_into().unwrap());
        assert_eq!((word(12 + 12), word(28), word(32), word(36)), (2, 0x61, 0x63, 10));
        assert_eq!((word(40), word(44), word(48)), (0x65, 0x65, 20));
    }

    #[test]
    fn user_fonts_come_first_and_icons_stay() {
        let found = Found { ui: Some(hack()), code: Some(hack()), problems: Vec::new() };
        let fonts = definitions(&found, CODE_SIZE);
        let proportional = &fonts.families[&FontFamily::Proportional];
        let monospace = &fonts.families[&FontFamily::Monospace];
        assert_eq!(proportional[0], "ui");
        assert_eq!(monospace[0], "code");
        // The built-in fonts stay behind them, for characters they lack.
        assert!(proportional.contains(&"Ubuntu-Light".to_string()) && monospace.contains(&"Hack".to_string()));
        let ctx = context(&found, CODE_SIZE);
        ctx.fonts_mut(|f| {
            assert!(f.has_glyphs(&FontId::proportional(14.0), crate::icons::SETTINGS));
            assert!(f.has_glyphs(&FontId::proportional(14.0), "√ abc"));
        });
        // No fonts from the config: the code font is Hack, at its own size.
        let fonts = definitions(&Found::default(), CODE_SIZE);
        assert!(!fonts.families[&FontFamily::Proportional].contains(&"ui".to_string()));
        assert_eq!(fonts.font_data["code"].tweak.scale, 1.0);
        assert_eq!(definitions(&Found::default(), 25.0).font_data["code"].tweak.scale, 2.0);
    }

    /// The built-in fonts keep every row at the height it was made with;
    /// bigger code grows the code rows and the history (hashes), not the pickers.
    #[test]
    fn rows_fit_their_fonts() {
        let ctx = context(&Found::default(), CODE_SIZE);
        for (row, base) in [(Row::History, 22.0), (Row::Code, 18.0), (Row::Picker, 24.0), (Row::File { base: 18.0 }, 18.0)] {
            assert_eq!(row_height(&ctx, row), base, "{row:?}");
        }
        let big = context(&Found::default(), 20.0);
        assert!(row_height(&big, Row::Code) > 18.0);
        assert!(row_height(&big, Row::History) > 22.0);
        assert!(row_height(&big, Row::File { base: 18.0 }) > 18.0);
        assert_eq!(row_height(&big, Row::Picker), 24.0);
        let small = context(&Found::default(), 8.0);
        assert_eq!(row_height(&small, Row::Code), 18.0);
        assert_eq!(fit_row(18.0, 20.2, 3.0), 24.0);
    }
}
