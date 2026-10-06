//! PAL timing on a cartridge of our own whose header says Europe: 312 lines of 1364 clocks at
//! 21.28137 MHz (50.007 Hz), the PAL bit in $213F, and 32 kHz audio at the PAL frame rate.

use snes_core::cart::Region;

/// A 32 KiB LoROM: reset at $8000 runs `BRA *`; `dest` is the header's destination code.
fn tiny_lorom(dest: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x0000] = 0x80; // BRA -2
    rom[0x0001] = 0xFE;
    rom[0x7FC0..0x7FD5].copy_from_slice(b"MULBERRY PAL TIMING  ");
    rom[0x7FD5] = 0x20; // LoROM
    rom[0x7FD7] = 0x05; // 32 KiB
    rom[0x7FD9] = dest;
    rom[0x7FFC] = 0x00; // reset $8000
    rom[0x7FFD] = 0x80;
    let sum = rom.iter().fold(0u16, |s, &b| s.wrapping_add(b as u16)).wrapping_add(2 * 0xFF);
    rom[0x7FDC..0x7FDE].copy_from_slice(&(!sum).to_le_bytes());
    rom[0x7FDE..0x7FE0].copy_from_slice(&sum.to_le_bytes());
    rom
}

fn frame_clocks_and_samples(dest: u8) -> (Region, u64, usize) {
    let mut snes = snes_core::Snes::from_rom(&tiny_lorom(dest)).unwrap();
    let mut buf = Vec::new();
    for _ in 0..10 {
        snes.run_frame();
    }
    snes.drain_audio(&mut buf);
    buf.clear();
    let c0 = snes.bus.clock;
    for _ in 0..100 {
        snes.run_frame();
    }
    snes.drain_audio(&mut buf);
    (snes.bus.region, snes.bus.clock - c0, buf.len() / 2)
}

#[test]
fn pal_frame_timing_and_audio() {
    let (region, clocks, samples) = frame_clocks_and_samples(0x02); // Europe
    assert_eq!(region, Region::Pal);
    // run_frame stops at the first instruction edge past the frame end: allow one instruction.
    assert!(clocks.abs_diff(100 * 1364 * 312) < 64, "PAL: 312 lines of 1364 clocks, no short line ({clocks})");
    // 32 kHz over 100 frames at 21281370 / (1364 * 312) Hz: 6399.0 samples.
    let want = 32_000.0 * 100.0 * (1364.0 * 312.0) / 21_281_370.0;
    assert!((samples as f64 - want).abs() <= 2.0, "PAL audio {samples}, want {want:.1}");

    let (region, clocks, samples) = frame_clocks_and_samples(0x01); // USA
    assert_eq!(region, Region::Ntsc);
    assert!(clocks.abs_diff(100 * (1364 * 262 - 2)) < 64, "NTSC: the odd field's short line averages in ({clocks})");
    let want = 32_000.0 * 100.0 * (1364.0 * 262.0 - 2.0) / (236_250_000.0 / 11.0);
    assert!((samples as f64 - want).abs() <= 2.0, "NTSC audio {samples}, want {want:.1}");
}

#[test]
fn pal_bit_and_overscan() {
    let mut snes = snes_core::Snes::from_rom(&tiny_lorom(0x02)).unwrap();
    snes.run_frame();
    assert_eq!(snes.bus.ppu.region, Region::Pal);
    // Overscan on: 239 visible lines.
    snes.bus.ppu.write(0x33, 0x04);
    snes.run_frame();
    snes.run_frame();
    let (_, _, h) = snes.frame();
    assert_eq!(h, 239);
}
