//! DSP-1 integration: Super Mario Kart (MULBERRY_ROMS) builds its perspective tables through
//! the DSP at boot, and a save state taken mid-race (DSP projection state included) replays
//! exactly. Skipped when the dump is absent.

use snes_core::coproc::Coproc;
use std::path::{Path, PathBuf};

fn smk() -> Option<(Vec<u8>, snes_test::InputScript)> {
    let roms = PathBuf::from(std::env::var_os("MULBERRY_ROMS")?);
    let path = roms.join("Super Mario Kart (USA).sfc");
    if !path.exists() {
        eprintln!("Super Mario Kart absent: skipping");
        return None;
    }
    let script = snes_test::InputScript::load(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/inputs/smk-mc1.toml"
    )))
    .unwrap();
    Some((snes_test::load_rom(&path).unwrap(), script))
}

#[test]
fn smk_boot_tables_come_from_the_dsp() {
    let Some((rom, _)) = smk() else { return };
    let mut snes = snes_core::Snes::from_rom(&rom).unwrap();
    assert!(matches!(snes.bus.cart.coproc, Coproc::Dsp1(_)), "the header selects the DSP-1");
    for _ in 0..120 {
        snes.run_frame();
    }
    // The driver-view M7A table at $7E:4000 (indirect HDMA source) is filled from Raster
    // output; an idle DSP would have left $80 bytes (DR between commands).
    let table = &snes.bus.wram[0x4000..0x4100];
    let idle = table.iter().filter(|&&b| b == 0x80).count();
    assert!(idle < 64, "perspective table still idle: {:02x?}", &table[..32]);
}

#[test]
fn smk_state_round_trip_mid_race() {
    let Some((rom, script)) = smk() else { return };
    let mut snes = snes_core::Snes::from_rom(&rom).unwrap();
    snes_test::run_with_input(&mut snes, &script, 3600, |_, _| {}).unwrap();
    let state = snes.save_state();
    let mut tail = snes_test::InputScript::default();
    tail.step.push(snes_test::Step { at: 0, buttons: vec!["B".into(), "LEFT".into()], frames: 60, port: 0 });
    snes_test::run_with_input(&mut snes, &tail, 90, |_, _| {}).unwrap();
    let want = snes_test::frame_hash(&snes);
    snes.load_state(&state).unwrap();
    snes_test::run_with_input(&mut snes, &tail, 90, |_, _| {}).unwrap();
    assert_eq!(snes_test::frame_hash(&snes), want);
}
