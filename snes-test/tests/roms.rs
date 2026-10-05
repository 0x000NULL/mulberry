//! Screenshot goldens: every ROM in tests/golden.toml runs headless and its frame hash must
//! match. Hashes were pinned after reviewing each frame.

use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    rom: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: String,
    frames: u32,
    hash: String,
    #[allow(dead_code)]
    note: Option<String>,
}

#[test]
fn golden_frames() {
    let Some(dir) = snes_test::tests_dir() else {
        eprintln!("SNES_TESTS_DIR unset: skipping");
        return;
    };
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/golden.toml")).unwrap();
    let manifest: Manifest = toml::from_str(&text).unwrap();
    let results: Vec<Option<String>> = std::thread::scope(|s| {
        let handles: Vec<_> = manifest
            .rom
            .iter()
            .map(|e| {
                let dir = &dir;
                s.spawn(move || {
                    let path = dir.join(&e.path);
                    match snes_test::run_rom(&path, e.frames) {
                        Ok(snes) => {
                            let got = format!("{:016x}", snes_test::frame_hash(&snes));
                            (got != e.hash).then(|| format!("{}: {got}, want {}", e.path, e.hash))
                        }
                        Err(err) => Some(format!("{}: {err}", e.path)),
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let failures: Vec<_> = results.into_iter().flatten().collect();
    println!("golden: {} ROMs, {} failures", manifest.rom.len(), failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
