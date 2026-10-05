//! Mulberry's test harness library: ROM loading and frame hashing for the headless runner and
//! the integration tests.

use std::path::{Path, PathBuf};

/// The test-ROM directory from `SNES_TESTS_DIR`, or `None` (tests skip, unless
/// `SNES_TESTS_REQUIRED=1`, which makes a missing directory a failure).
pub fn tests_dir() -> Option<PathBuf> {
    match std::env::var_os("SNES_TESTS_DIR") {
        Some(d) => {
            let p = PathBuf::from(d);
            let p = if p.is_relative() {
                // Relative to the workspace root, not the test binary's cwd.
                Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(p)
            } else {
                p
            };
            Some(p)
        }
        None => {
            if std::env::var("SNES_TESTS_REQUIRED").as_deref() == Ok("1") {
                panic!("SNES_TESTS_DIR is unset and SNES_TESTS_REQUIRED=1");
            }
            None
        }
    }
}

/// Reads a ROM file; a `.zip` yields its first .sfc/.smc member.
pub fn load_rom(path: &Path) -> anyhow::Result<Vec<u8>> {
    let data = std::fs::read(path)?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data))?;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            let name = f.name().to_ascii_lowercase();
            if name.ends_with(".sfc") || name.ends_with(".smc") || name.ends_with(".swc") || name.ends_with(".fig") {
                let mut out = Vec::new();
                std::io::Read::read_to_end(&mut f, &mut out)?;
                return Ok(out);
            }
        }
        anyhow::bail!("{}: no SNES ROM inside the zip", path.display());
    }
    Ok(data)
}

use snes_core::Snes;

/// Loads a ROM and runs it for `frames` frames with no input.
pub fn run_rom(path: &Path, frames: u32) -> anyhow::Result<Snes> {
    let data = load_rom(path)?;
    let mut snes = Snes::from_rom(&data)?;
    for _ in 0..frames {
        snes.run_frame();
    }
    Ok(snes)
}

/// xxh3-64 of the finished frame (dimensions included), the golden-file hash.
pub fn frame_hash(snes: &Snes) -> u64 {
    let (px, w, h) = snes.frame();
    let mut bytes = Vec::with_capacity(px.len() * 2 + 8);
    bytes.extend_from_slice(&(w as u32).to_le_bytes());
    bytes.extend_from_slice(&(h as u32).to_le_bytes());
    for &p in px {
        bytes.extend_from_slice(&p.to_le_bytes());
    }
    xxhash_rust::xxh3::xxh3_64(&bytes)
}

/// The frame as 8-bit RGB rows.
pub fn frame_rgb(snes: &Snes) -> (Vec<u8>, usize, usize) {
    let (px, w, h) = snes.frame();
    let mut rgb = Vec::with_capacity(w * h * 3);
    for &p in px {
        rgb.extend_from_slice(&snes_core::bgr555_to_rgb(p));
    }
    (rgb, w, h)
}

/// Writes the frame as a PNG.
pub fn write_png(snes: &Snes, path: &Path) -> anyhow::Result<()> {
    let (rgb, w, h) = frame_rgb(snes);
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
