//! The icons: glyphs of the Phosphor icon font (regular weight, MIT licence,
//! <https://phosphoricons.com>), as SVG outlines,
//! since GPUI on macOS loads no font without an "m". `parts::icon` paints
//! one as a path: GPUI's own `svg()` adds 596 KB to the binary.
//!
//! And the signs of the modifiers in `shortcuts.rs`'s labels, which
//! the system's fonts have.

pub type Icon = &'static str;

pub const FOLDER: Icon = include_str!("../assets/icons/folder.svg");
/// A file in a file tree.
pub const FILE: Icon = include_str!("../assets/icons/file.svg");
pub const BRANCH: Icon = include_str!("../assets/icons/branch.svg");
pub const FETCH: Icon = include_str!("../assets/icons/fetch.svg");
pub const PUBLISH: Icon = include_str!("../assets/icons/publish.svg");
pub const PULL: Icon = include_str!("../assets/icons/pull.svg");
pub const PUSH: Icon = include_str!("../assets/icons/push.svg");
pub const RELOAD: Icon = include_str!("../assets/icons/reload.svg");
pub const HISTORY: Icon = include_str!("../assets/icons/history.svg");
/// The checked-out branch alone.
pub const LINE: Icon = include_str!("../assets/icons/line.svg");
pub const CHANGES: Icon = include_str!("../assets/icons/changes.svg");
pub const STASHES: Icon = include_str!("../assets/icons/stashes.svg");
pub const SEARCH: Icon = include_str!("../assets/icons/search.svg");
pub const SETTINGS: Icon = include_str!("../assets/icons/settings.svg");
pub const CLOSE: Icon = include_str!("../assets/icons/close.svg");

/// The match above and below.
pub const UP: Icon = include_str!("../assets/icons/up.svg");
pub const DOWN: Icon = include_str!("../assets/icons/down.svg");

/// Of a hunk: stage it, unstage it, discard it (the arrow of `HISTORY`).
pub const PLUS: Icon = include_str!("../assets/icons/plus.svg");
pub const MINUS: Icon = include_str!("../assets/icons/minus.svg");
pub const REVERT: Icon = include_str!("../assets/icons/revert.svg");

/// Over a diff: changes of whitespace left out (a pilcrow), the whole file
/// (a line with arrows away from it), side by side (two columns), long lines
/// wrapped (a line that turns back).
pub const SPACE: Icon = include_str!("../assets/icons/space.svg");
pub const WHOLE: Icon = include_str!("../assets/icons/whole.svg");
pub const SIDES: Icon = include_str!("../assets/icons/sides.svg");
pub const WRAP: Icon = include_str!("../assets/icons/wrap.svg");
/// A pushpin: the way to fetch that Fetch runs.
pub const PIN: Icon = include_str!("../assets/icons/pin.svg");
/// Two sheets: copy.
pub const COPY: Icon = include_str!("../assets/icons/copy.svg");
/// A bin: clear a list.
pub const TRASH: Icon = include_str!("../assets/icons/trash.svg");
/// An arrow out of a box: a docked panel becomes a window.
pub const FLOAT: Icon = include_str!("../assets/icons/float.svg");

pub const CONTROL: &str = "⌃";
pub const OPTION: &str = "⌥";
pub const SHIFT: &str = "⇧";
pub const COMMAND: &str = "⌘";

/// The side of the square the icons are drawn in.
pub const SIDE: f32 = 256.0;

/// A piece of an outline, its points in a square of `SIDE`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece {
    Move([f32; 2]),
    Line([f32; 2]),
    /// The point that bends it, then its end.
    Curve([f32; 2], [f32; 2]),
    Close,
}

/// The outline of an icon. Reads only what our own files have: one path of
/// absolute M, L, Q and Z.
pub fn outline(icon: Icon) -> impl Iterator<Item = Piece> {
    let path = icon.split_once(" d=\"").and_then(|(_, rest)| rest.split_once('"')).map_or("", |(path, _)| path);
    let mut rest = path;
    std::iter::from_fn(move || {
        let kind = rest.chars().next()?;
        let end = rest[1..].find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |at| at + 1);
        let mut numbers = rest[1..end].split(' ').map_while(|n| n.parse().ok());
        let mut point = || Some([numbers.next()?, numbers.next()?]);
        let piece = match kind {
            'M' => Piece::Move(point()?),
            'L' => Piece::Line(point()?),
            'Q' => Piece::Curve(point()?, point()?),
            'Z' => Piece::Close,
            _ => return None,
        };
        rest = &rest[end..];
        Some(piece)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_read_whole() {
        for icon in [FOLDER, FILE, BRANCH, FETCH, PUBLISH, PULL, PUSH, RELOAD, HISTORY, LINE, CHANGES, STASHES, SEARCH, SETTINGS, CLOSE, PLUS, MINUS, REVERT, UP, DOWN, SPACE, WHOLE, SIDES, WRAP, PIN, COPY, TRASH, FLOAT] {
            let path = icon.split('"').find(|part| part.starts_with('M')).unwrap();
            let pieces: Vec<Piece> = outline(icon).collect();
            assert_eq!(pieces.len(), path.chars().filter(char::is_ascii_alphabetic).count(), "{path}");
            assert_eq!(pieces.last(), Some(&Piece::Close));
            let points = pieces.iter().flat_map(|piece| match *piece {
                Piece::Move(a) | Piece::Line(a) => vec![a],
                Piece::Curve(a, b) => vec![a, b],
                Piece::Close => vec![],
            });
            assert!(points.flatten().all(|n| (0.0..=SIDE).contains(&n)), "{path}");
        }
    }
}
