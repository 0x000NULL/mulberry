//! Commercial ROM goldens (tests/compat.toml): each title runs its input script and its frame
//! hashes must match at every checkpoint. Skipped when MULBERRY_ROMS or the dump is absent.

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    title: Vec<Title>,
}

#[derive(Deserialize)]
struct Title {
    name: String,
    path: String,
    input: Option<String>,
    checkpoints: Vec<(u32, String)>,
}

#[test]
fn compat_titles() {
    let Some(roms) = std::env::var_os("MULBERRY_ROMS").map(PathBuf::from) else {
        eprintln!("MULBERRY_ROMS unset: skipping");
        return;
    };
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    let text = std::fs::read_to_string(root.join("tests/compat.toml")).unwrap();
    let manifest: Manifest = toml::from_str(&text).unwrap();
    let results: Vec<Vec<String>> = std::thread::scope(|s| {
        let handles: Vec<_> = manifest
            .title
            .iter()
            .map(|t| {
                let (roms, root) = (&roms, &root);
                s.spawn(move || {
                    let path = roms.join(&t.path);
                    if !path.exists() {
                        eprintln!("{}: dump absent, skipping", t.name);
                        return Vec::new();
                    }
                    let script = match &t.input {
                        Some(i) => snes_test::InputScript::load(&root.join("tests/inputs").join(i)).unwrap(),
                        None => snes_test::InputScript::default(),
                    };
                    let data = snes_test::load_rom(&path).unwrap();
                    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
                    let last = t.checkpoints.iter().map(|c| c.0).max().unwrap_or(0);
                    let mut fails = Vec::new();
                    snes_test::run_with_input(&mut snes, &script, last, |f, s| {
                        for (frame, want) in &t.checkpoints {
                            if *frame == f {
                                let got = format!("{:016x}", snes_test::frame_hash(s));
                                if &got != want {
                                    fails.push(format!("{} @{f}: {got}, want {want}", t.name));
                                }
                            }
                        }
                    })
                    .unwrap();
                    fails
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let failures: Vec<String> = results.into_iter().flatten().collect();
    println!("compat: {} titles, {} failures", manifest.title.len(), failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
