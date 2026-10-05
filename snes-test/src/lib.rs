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
