//! Save states: a state saved mid-run and loaded back reproduces the same frames, and damaged,
//! foreign or other-version states are refused.

use snes_core::state::StateError;

fn check_roundtrip(path: &std::path::Path, warmup: u32, after: u32) {
    let mut snes = snes_test::run_rom(path, warmup).unwrap();
    let state = snes.save_state();
    for _ in 0..after {
        snes.run_frame();
    }
    let want = snes_test::frame_hash(&snes);
    // Scribble over the machine, then restore.
    for _ in 0..37 {
        snes.run_frame();
    }
    snes.load_state(&state).unwrap();
    for _ in 0..after {
        snes.run_frame();
    }
    assert_eq!(snes_test::frame_hash(&snes), want, "{}: replay after load differs", path.display());
}

#[test]
fn roundtrip_and_refusals() {
    let Some(dir) = snes_test::tests_dir() else {
        eprintln!("SNES_TESTS_DIR unset: skipping");
        return;
    };
    let wave = dir.join("PeterLemon/PPU/HDMA/WaveHDMA/WaveHDMA.sfc");
    let rot = dir.join("PeterLemon/PPU/Mode7/RotZoom/RotZoom.sfc");
    check_roundtrip(&wave, 90, 45);
    check_roundtrip(&rot, 60, 30);

    let mut snes = snes_test::run_rom(&wave, 10).unwrap();
    let mut state = snes.save_state();
    let mut other = snes_test::run_rom(&rot, 10).unwrap();
    assert_eq!(other.load_state(&state), Err(StateError::WrongGame));
    let n = state.len();
    state[n / 2] ^= 0x55;
    assert_eq!(snes.load_state(&state), Err(StateError::BadChecksum));
    let mut v = snes.save_state();
    v[4] = 99;
    assert_eq!(snes.load_state(&v), Err(StateError::Version(99)));
    assert_eq!(snes.load_state(b"NOPE...."), Err(StateError::BadMagic));
}

/// Super Mario World mid-level, when the commercial dumps are present (APU and DMA state
/// included: the game talks to the SPC700 every frame).
#[test]
fn roundtrip_smw() {
    let Some(roms) = std::env::var_os("MULBERRY_ROMS") else { return };
    let path = std::path::Path::new(&roms).join("Super Mario All-Stars + Super Mario World (USA).sfc");
    if !path.exists() {
        return;
    }
    let script = snes_test::InputScript::load(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/inputs/smw-yi1.toml"
    )))
    .unwrap();
    let data = snes_test::load_rom(&path).unwrap();
    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
    snes_test::run_with_input(&mut snes, &script, 5150, |_, _| {}).unwrap();
    let state = snes.save_state();
    let mut tail = snes_test::InputScript::default();
    tail.step.push(snes_test::Step { at: 0, buttons: vec!["RIGHT".into()], frames: 60, port: 0 });
    snes_test::run_with_input(&mut snes, &tail, 90, |_, _| {}).unwrap();
    let want = snes_test::frame_hash(&snes);
    snes.load_state(&state).unwrap();
    snes_test::run_with_input(&mut snes, &tail, 90, |_, _| {}).unwrap();
    assert_eq!(snes_test::frame_hash(&snes), want);
}

/// SA-1 state (the second CPU, I-RAM, registers) round-trips: Kirby Super Star mid-tutorial.
#[test]
fn roundtrip_sa1() {
    let Some(roms) = std::env::var_os("MULBERRY_ROMS") else { return };
    let path = std::path::Path::new(&roms).join("Kirby Super Star (USA).sfc");
    if !path.exists() {
        return;
    }
    let script = snes_test::InputScript::load(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/inputs/kss-spring-breeze.toml"
    )))
    .unwrap();
    let data = snes_test::load_rom(&path).unwrap();
    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
    snes_test::run_with_input(&mut snes, &script, 4700, |_, _| {}).unwrap();
    let state = snes.save_state();
    for _ in 0..120 {
        snes.run_frame();
    }
    let want = snes_test::frame_hash(&snes);
    snes.load_state(&state).unwrap();
    for _ in 0..120 {
        snes.run_frame();
    }
    assert_eq!(snes_test::frame_hash(&snes), want);
}
