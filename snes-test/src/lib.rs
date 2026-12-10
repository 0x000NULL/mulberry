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
            let name = f.name()?.to_ascii_lowercase();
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

/// An input script: buttons held on a port from frame `at` for `frames` frames.
///
/// ```toml
/// [[step]]
/// at = 300
/// buttons = ["START"]
/// frames = 4
/// ```
#[derive(serde::Deserialize, Default, Clone)]
pub struct InputScript {
    #[serde(default)]
    pub step: Vec<Step>,
}

#[derive(serde::Deserialize, Clone)]
pub struct Step {
    pub at: u32,
    pub buttons: Vec<String>,
    #[serde(default = "one")]
    pub frames: u32,
    #[serde(default)]
    pub port: usize,
}

fn one() -> u32 {
    1
}

impl InputScript {
    pub fn load(path: &Path) -> anyhow::Result<InputScript> {
        Ok(toml::from_str(&std::fs::read_to_string(path)?)?)
    }

    /// The buttons held on `port` during frame `frame`.
    pub fn buttons(&self, port: usize, frame: u32) -> anyhow::Result<u16> {
        let mut held = 0;
        for s in &self.step {
            if s.port == port && frame >= s.at && frame < s.at + s.frames {
                for b in &s.buttons {
                    held |= button_bit(b).ok_or_else(|| anyhow::anyhow!("unknown button {b}"))?;
                }
            }
        }
        Ok(held)
    }

    /// The last frame any step touches.
    pub fn end(&self) -> u32 {
        self.step.iter().map(|s| s.at + s.frames).max().unwrap_or(0)
    }
}

pub fn button_bit(name: &str) -> Option<u16> {
    use snes_core::bus::button::*;
    Some(match name.to_ascii_uppercase().as_str() {
        "B" => B,
        "Y" => Y,
        "SELECT" => SELECT,
        "START" => START,
        "UP" => UP,
        "DOWN" => DOWN,
        "LEFT" => LEFT,
        "RIGHT" => RIGHT,
        "A" => A,
        "X" => X,
        "L" => L,
        "R" => R,
        _ => return None,
    })
}

/// Runs a loaded machine for `frames` frames with an input script.
pub fn run_with_input(snes: &mut Snes, script: &InputScript, frames: u32, mut each: impl FnMut(u32, &mut Snes)) -> anyhow::Result<()> {
    for f in 0..frames {
        for port in 0..2 {
            snes.set_buttons(port, script.buttons(port, f)?);
        }
        snes.run_frame();
        each(f + 1, snes);
    }
    Ok(())
}

/// Writes 32 kHz stereo i16 samples (interleaved L, R) as a WAV file.
pub fn write_wav(path: &Path, samples: &[i16]) -> anyhow::Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let data_len = (samples.len() * 2) as u32;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&2u16.to_le_bytes())?; // stereo
    f.write_all(&32_000u32.to_le_bytes())?;
    f.write_all(&(32_000u32 * 4).to_le_bytes())?;
    f.write_all(&4u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for s in samples {
        f.write_all(&s.to_le_bytes())?;
    }
    Ok(())
}
