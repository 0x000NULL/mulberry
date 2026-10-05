//! SuperFX: save states carry the GSU (registers, cache, pipeline) and its Game Pak RAM, so a
//! state saved while the GSU is drawing replays exactly.

fn replay_matches(snes: &mut snes_core::Snes, script: &snes_test::InputScript, after: u32) {
    let state = snes.save_state();
    snes_test::run_with_input(snes, script, after, |_, _| {}).unwrap();
    let want = snes_test::frame_hash(snes);
    let ram_want = snes.bus.cart.sram.clone();
    for _ in 0..23 {
        snes.run_frame();
    }
    snes.load_state(&state).unwrap();
    snes_test::run_with_input(snes, script, after, |_, _| {}).unwrap();
    assert_eq!(snes_test::frame_hash(snes), want, "frame differs after replay");
    assert!(snes.bus.cart.sram == ram_want, "Game Pak RAM differs after replay");
}

#[test]
fn gsu_demo_state_roundtrip() {
    let Some(dir) = snes_test::tests_dir() else {
        eprintln!("SNES_TESTS_DIR unset: skipping");
        return;
    };
    let rom = dir.join("PeterLemon/CHIP/GSU/8BPP/FillPoly/256x192/GSU8BPP256x192FillPoly.sfc");
    let mut snes = snes_test::run_rom(&rom, 20).unwrap();
    assert!(!snes.bus.cart.coproc.is_none(), "the SuperFX board was detected");
    replay_matches(&mut snes, &snes_test::InputScript::default(), 40);
}

/// Yoshi's Island mid-level, when the commercial dumps are present.
#[test]
fn yoshis_island_state_roundtrip() {
    let Some(roms) = std::env::var_os("MULBERRY_ROMS") else { return };
    let path = std::path::Path::new(&roms).join("Super Mario World 2 - Yoshi's Island (USA) (Rev 1).sfc");
    if !path.exists() {
        return;
    }
    let script = snes_test::InputScript::load(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/inputs/yi-1-1.toml"
    )))
    .unwrap();
    let data = snes_test::load_rom(&path).unwrap();
    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
    snes_test::run_with_input(&mut snes, &script, 5750, |_, _| {}).unwrap();
    let mut tail = snes_test::InputScript::default();
    tail.step.push(snes_test::Step { at: 0, buttons: vec!["RIGHT".into(), "B".into()], frames: 40, port: 0 });
    replay_matches(&mut snes, &tail, 60);
}
