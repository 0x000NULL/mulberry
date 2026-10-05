//! S-DD1: Star Ocean (MULBERRY_ROMS) decompresses its graphics through the DMA path, and a save
//! state taken mid-game replays exactly.

use std::path::{Path, PathBuf};

fn star_ocean() -> Option<(Vec<u8>, snes_test::InputScript)> {
    let roms = std::env::var_os("MULBERRY_ROMS").map(PathBuf::from)?;
    let path = roms.join("Star Ocean (Japan).sfc");
    if !path.exists() {
        return None;
    }
    let script = snes_test::InputScript::load(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/inputs/star-ocean-new-game.toml"
    )))
    .unwrap();
    Some((snes_test::load_rom(&path).unwrap(), script))
}

/// The decompressor really runs: with DMA decompression enabled the title differs from what the
/// raw compressed bytes would draw, and the game reaches its name-entry screen (pinned in
/// compat.toml); here we check the S-DD1 registers the game leaves behind.
#[test]
fn star_ocean_uses_the_decompressor() {
    let Some((rom, script)) = star_ocean() else { return };
    let mut snes = snes_core::Snes::from_rom(&rom).unwrap();
    assert!(matches!(snes.bus.cart.coproc, snes_core::coproc::Coproc::Sdd1(_)));
    snes_test::run_with_input(&mut snes, &script, 1000, |_, _| {}).unwrap();
    // $4800 (DMA decompression enable) has been set by the game at some point; $4801 is cleared
    // at the end of every decompressing DMA.
    let r = |a: u32, s: &mut snes_core::Snes| {
        let rom = s.bus.cart.rom().to_vec();
        let mut sram = Vec::new();
        s.bus.cart.coproc.read(a, &rom, &mut sram).unwrap()
    };
    assert_eq!(r(0x00_4801, &mut snes), 0, "$4801 clears after each decompressing DMA");
}

#[test]
fn star_ocean_state_round_trip() {
    let Some((rom, script)) = star_ocean() else { return };
    let mut snes = snes_core::Snes::from_rom(&rom).unwrap();
    snes_test::run_with_input(&mut snes, &script, 1850, |_, _| {}).unwrap();
    let state = snes.save_state();
    for _ in 0..90 {
        snes.run_frame();
    }
    let want = snes_test::frame_hash(&snes);
    snes.load_state(&state).unwrap();
    for _ in 0..90 {
        snes.run_frame();
    }
    assert_eq!(snes_test::frame_hash(&snes), want);
}
