//! M2 gate: every ROM in tests/timing.toml must end with the pass backdrop (blue, $7C00).

use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    rom: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: String,
    #[serde(default = "default_frames")]
    frames: u32,
    #[allow(dead_code)]
    note: Option<String>,
}

fn default_frames() -> u32 {
    900
}

const PASS: u16 = 0x7C00;

#[test]
fn timing_roms() {
    let Some(dir) = snes_test::tests_dir() else {
        eprintln!("SNES_TESTS_DIR unset: skipping");
        return;
    };
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/timing.toml")).unwrap();
    let manifest: Manifest = toml::from_str(&text).unwrap();
    let results: Vec<Option<String>> = std::thread::scope(|s| {
        let handles: Vec<_> = manifest
            .rom
            .iter()
            .map(|e| {
                let dir = &dir;
                s.spawn(move || match snes_test::run_rom(&dir.join(&e.path), e.frames) {
                    Ok(snes) => {
                        let bd = snes.bus.ppu.cgram[0];
                        let code = snes.bus.cart.sram.first().copied().unwrap_or(0);
                        (bd != PASS).then(|| format!("{}: backdrop {bd:04x}, SRAM[0] = {code:02x}", e.path))
                    }
                    Err(err) => Some(format!("{}: {err}", e.path)),
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let failures: Vec<_> = results.into_iter().flatten().collect();
    println!("timing: {} ROMs, {} failures", manifest.rom.len(), failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
