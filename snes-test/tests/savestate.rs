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

/// Every coprocessor's state round-trips (chip registers, caches, RAMs, the RTC): each title
/// is saved mid-game, run 120 frames, loaded and run again; the frames must match.
#[test]
fn roundtrip_every_chip() {
    let Some(roms) = std::env::var_os("MULBERRY_ROMS") else { return };
    let cases: [(&str, Option<&str>, u32); 8] = [
        ("Super Mario World 2 - Yoshi's Island (USA) (Rev 1).sfc", Some("yi-1-1.toml"), 5300), // GSU-2
        ("Star Fox (USA) (Rev 2).sfc", Some("starfox-training.toml"), 4000),                  // GSU-1
        ("Super Mario Kart (USA).sfc", Some("smk-mc1.toml"), 3650),                           // DSP-1
        ("Pilotwings (USA).sfc", Some("pilotwings-lesson1.toml"), 6000),                      // DSP-1
        ("Star Ocean (Japan).sfc", Some("star-ocean-new-game.toml"), 1900),                   // S-DD1
        ("Momotarou Dentetsu Happy (Japan).sfc", None, 2400),                                 // SPC7110
        ("Super Power League 4 (Japan).sfc", Some("spl4-open.toml"), 3700),                   // SPC7110
        ("Tengai Makyou Zero (Japan).sfc", None, 2700),                                       // SPC7110 + RTC
    ];
    for (file, input, at) in cases {
        let path = std::path::Path::new(&roms).join(file);
        if !path.exists() {
            continue;
        }
        let script = match input {
            Some(name) => snes_test::InputScript::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/inputs").join(name)).unwrap(),
            None => snes_test::InputScript::default(),
        };
        let data = snes_test::load_rom(&path).unwrap();
        let mut snes = snes_core::Snes::from_rom(&data).unwrap();
        snes_test::run_with_input(&mut snes, &script, at, |_, _| {}).unwrap();
        let state = snes.save_state();
        for _ in 0..120 {
            snes.run_frame();
        }
        let want = snes_test::frame_hash(&snes);
        snes.load_state(&state).unwrap();
        for _ in 0..120 {
            snes.run_frame();
        }
        assert_eq!(snes_test::frame_hash(&snes), want, "{file}: replay after load differs");
    }
}

/// A 32 KiB LoROM of our own: a valid header, the reset vector at $8000 and `BRA *` there.
fn tiny_lorom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x0000] = 0x80; // BRA -2
    rom[0x0001] = 0xFE;
    rom[0x7FC0..0x7FD5].copy_from_slice(b"MULBERRY STATE LAYOUT");
    rom[0x7FD5] = 0x20; // LoROM
    rom[0x7FD7] = 0x05; // 32 KiB
    rom[0x7FFC] = 0x00; // reset $8000
    rom[0x7FFD] = 0x80;
    let sum = rom.iter().fold(0u16, |s, &b| s.wrapping_add(b as u16));
    let sum = sum.wrapping_add(2 * 0xFF); // the complement/checksum pair counts 0xFF 0xFF 0 0
    rom[0x7FDC..0x7FDE].copy_from_slice(&(!sum).to_le_bytes());
    rom[0x7FDE..0x7FE0].copy_from_slice(&sum.to_le_bytes());
    rom
}

/// The save-state layout fingerprint: the power-on state of `tiny_lorom` (no coprocessor). It
/// changes when a field is added, removed or retyped anywhere in Cpu / Bus / PPU / APU, or when
/// power-on values change. When it fails, decide whether STATE_VERSION must go up (old states
/// would no longer decode: bump it, and the frontend refuses them with its notice), then re-pin.
/// v0.2.0: unchanged from v0.1.0 (a v0.1.0 state of SMW and of Yoshi's Island loads and replays
/// frame-exact); the new Coproc variants come after None and SuperFx, so old indices hold.
#[test]
fn state_layout_fingerprint() {
    let snes = snes_core::Snes::from_rom(&tiny_lorom()).unwrap();
    let st = snes.save_state();
    let body = &st[8..st.len() - 4];
    let h = body.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3));
    assert_eq!(snes_core::state::STATE_VERSION, 1);
    assert_eq!((body.len(), format!("{h:016x}")), (264441, "f72f92a3667a6af7".to_string()), "state layout changed");
}
