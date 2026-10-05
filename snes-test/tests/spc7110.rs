//! SPC7110: save states carry the chip (decompressor mid-stream, direct port, maths, bank
//! mapping, RTC-4513) and its SRAM, so a state saved while the game streams graphics replays
//! exactly. Needs the commercial dumps (MULBERRY_ROMS); skipped when absent.

use std::path::{Path, PathBuf};

fn rom(name: &str) -> Option<PathBuf> {
    let path = Path::new(&std::env::var_os("MULBERRY_ROMS")?).join(name);
    path.exists().then_some(path)
}

fn replay_matches(snes: &mut snes_core::Snes, script: &snes_test::InputScript, after: u32) {
    let state = snes.save_state();
    snes_test::run_with_input(snes, script, after, |_, _| {}).unwrap();
    let want = snes_test::frame_hash(snes);
    let sram_want = snes.bus.cart.sram.clone();
    for _ in 0..37 {
        snes.run_frame();
    }
    snes.load_state(&state).unwrap();
    snes_test::run_with_input(snes, script, after, |_, _| {}).unwrap();
    assert_eq!(snes_test::frame_hash(snes), want, "frame differs after replay");
    assert!(snes.bus.cart.sram == sram_want, "SRAM differs after replay");
}

/// Tengai Makyou Zero's attract sequence: decompression every scene change, and the RTC.
#[test]
fn tengai_makyou_zero_state_roundtrip() {
    let Some(path) = rom("Tengai Makyou Zero (Japan).sfc") else { return };
    let data = snes_test::load_rom(&path).unwrap();
    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
    assert!(!snes.bus.cart.coproc.is_none(), "the SPC7110 board was detected");
    snes_test::run_with_input(&mut snes, &snes_test::InputScript::default(), 2550, |_, _| {}).unwrap();
    replay_matches(&mut snes, &snes_test::InputScript::default(), 600);
}

/// Super Power League 4 at the first at-bat, swinging.
#[test]
fn super_power_league_4_state_roundtrip() {
    let Some(path) = rom("Super Power League 4 (Japan).sfc") else { return };
    let script = snes_test::InputScript::load(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/inputs/spl4-open.toml"
    )))
    .unwrap();
    let data = snes_test::load_rom(&path).unwrap();
    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
    snes_test::run_with_input(&mut snes, &script, 3600, |_, _| {}).unwrap();
    let mut tail = snes_test::InputScript::default();
    tail.step.push(snes_test::Step { at: 60, buttons: vec!["A".into()], frames: 10, port: 0 });
    replay_matches(&mut snes, &tail, 240);
}
