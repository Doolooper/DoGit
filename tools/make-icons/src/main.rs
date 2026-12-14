//! Renders the icon sources in `assets/icon` into the files the app uses:
//!
//! - `dogit.svg` → `icon-{16,32,48,64,128,256}.png` (window icon) and
//!   `dogit.ico` (Windows .exe, all sizes as PNG entries).
//! - `dogit-mac.svg` → `icon-mac-512.png`: the same icon on Apple's grid
//!   (tile inset with a shadow) for the macOS Dock.
//! - `tray.svg` → `tray-{16,32,64}.png`: black on transparent, used as a
//!   template image on macOS (the menu bar tints it) and for the tray.
//!
//! Small sizes are drawn from `*-small.svg` (solid leaves, thicker lines),
//! which reads better than a plain downscale: the app icon at 16 px and
//! every tray size (the menu bar shows it about 18 pt high).
//!
//! Run from the repository root:
//! `cargo run --release --manifest-path tools/make-icons/Cargo.toml`

use std::path::Path;

use resvg::{tiny_skia, usvg};

const APP_SIZES: [u32; 6] = [16, 32, 48, 64, 128, 256];
const TRAY_SIZES: [u32; 3] = [16, 32, 64];

fn main() {
    let dir = Path::new("assets/icon");
    assert!(dir.is_dir(), "run from the repository root");

    let mut ico_entries = Vec::new();
    for size in APP_SIZES {
        let png = render(dir, "dogit", size, 16);
        std::fs::write(dir.join(format!("icon-{size}.png")), &png).expect("write png");
        ico_entries.push((size, png));
    }
    std::fs::write(dir.join("dogit.ico"), ico(&ico_entries)).expect("write ico");
    std::fs::write(dir.join("icon-mac-512.png"), render(dir, "dogit-mac", 512, 0)).expect("write png");
    for size in TRAY_SIZES {
        std::fs::write(dir.join(format!("tray-{size}.png")), render(dir, "tray", size, 64)).expect("write png");
    }
    println!("wrote {} app sizes, dogit.ico, the macOS icon and {} tray sizes", APP_SIZES.len(), TRAY_SIZES.len());
}

/// `name.svg` (or `name-small.svg` up to `small` px) as a `size`×`size` PNG.
fn render(dir: &Path, name: &str, size: u32, small: u32) -> Vec<u8> {
    let small_svg = dir.join(format!("{name}-small.svg"));
    let source = if size <= small { small_svg } else { dir.join(format!("{name}.svg")) };
    let data = std::fs::read(&source).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default(), &usvg::Resolvers::default()).expect("valid svg");
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("non-zero size");
    let scale = size as f32 / tree.size().width();
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap.encode_png().expect("encode png")
}

/// A .ico file holding each PNG as is (supported since Windows Vista).
fn ico(entries: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len() as u32;
    for (size, png) in entries {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in entries {
        out.extend_from_slice(png);
    }
    out
}
