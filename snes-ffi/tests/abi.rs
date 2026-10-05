//! CORE-ABI tests (fruit-basket-ios docs/CORE-ABI.md): v1.0 tests 1-6 and the v1.1 tests that
//! apply to a SNES core (1, 2, 3 and 4), through the C functions, on free test ROMs under
//! `SNES_TESTS_DIR` (PeterLemon's suite and higan's snes-test-roms). Skips when it is unset,
//! unless `SNES_TESTS_REQUIRED=1`. Test 7 (the iOS builds) is CI.

use std::ffi::CStr;
use std::path::{Path, PathBuf};

use snes_ffi::*;

fn tests_dir() -> Option<PathBuf> {
    let Some(d) = std::env::var_os("SNES_TESTS_DIR").filter(|p| !p.is_empty()).map(PathBuf::from) else {
        let msg = "skipped: SNES_TESTS_DIR not set (run scripts/fetch-tests.ps1)";
        if std::env::var("SNES_TESTS_REQUIRED").is_ok_and(|v| v == "1") {
            panic!("{msg}");
        }
        eprintln!("{msg}");
        return None;
    };
    Some(if d.is_relative() { Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(d) } else { d })
}

fn load_rom(rel: &str) -> Option<Vec<u8>> {
    let path = tests_dir()?.join(rel);
    Some(std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// LoROM, draws a full-screen picture and scrolls it with HDMA every frame.
const WAVE: &str = "PeterLemon/PPU/HDMA/WaveHDMA/WaveHDMA.sfc";
/// A static text screen.
const HELLO: &str = "PeterLemon/HelloWorld/HelloWorld.sfc";
/// Pseudo hi-res (SETINI bit 3): 512-wide frames.
const PSEUDO_HIRES: &str = "PeterLemon/PPU/HDMA/HiColor64PerTileRowPseudoHiRes/HiColor64PerTileRowPseudoHiRes.sfc";
/// BG mode 5 (hi-res) with interlace (SETINI bit 0): 512 x 448 frames.
const INTERLACE: &str = "PeterLemon/PPU/Interlace/InterlaceFont/InterlaceFont.sfc";
/// ROM + RAM + battery (type $02, 32 KiB): byuu's test writes its results to SRAM.
const BATTERY: &str = "snes-test-roms/jonasquinn-test-roms/snestest_082506/test_irq.smc";

struct Core(*mut FbCore);

impl Core {
    fn new(rom: &[u8]) -> Core {
        let mut st = FbStatus::ErrPanic;
        let p = unsafe { fb_snes_create(rom.as_ptr(), rom.len(), std::ptr::null(), 0, &mut st) };
        assert_eq!(st, FbStatus::Ok);
        assert!(!p.is_null());
        Core(p)
    }

    fn frames(&self, n: usize) {
        for _ in 0..n {
            assert_eq!(unsafe { fb_snes_run_frame(self.0) }, FbStatus::Ok);
        }
    }

    fn size(&self) -> (u32, u32) {
        let (mut w, mut h) = (0u32, 0u32);
        unsafe { fb_snes_frame_size(self.0, &mut w, &mut h) };
        (w, h)
    }

    fn frame(&self) -> &[u8] {
        let p = unsafe { fb_snes_framebuffer(self.0) };
        assert!(!p.is_null());
        let (w, h) = self.size();
        unsafe { std::slice::from_raw_parts(p, (w * h * 4) as usize) }
    }

    fn hash(&self) -> u64 {
        // FNV-1a: enough to tell frames apart.
        self.frame().iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
    }

    fn save(&self) -> Vec<u8> {
        let (mut p, mut n) = (std::ptr::null_mut(), 0usize);
        assert_eq!(unsafe { fb_snes_state_save(self.0, &mut p, &mut n) }, FbStatus::Ok);
        let v = unsafe { std::slice::from_raw_parts(p, n) }.to_vec();
        unsafe { fb_snes_buffer_free(p, n) };
        v
    }

    fn sram(&self) -> Vec<u8> {
        let n = unsafe { fb_snes_sram_size(self.0) };
        let mut v = vec![0u8; n];
        assert_eq!(unsafe { fb_snes_sram_read(self.0, v.as_mut_ptr(), n) }, n);
        v
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        unsafe { fb_snes_destroy(self.0) };
    }
}

#[test]
fn t1_null_safety() {
    let n = std::ptr::null_mut::<FbCore>();
    let mut st = FbStatus::Ok;
    unsafe {
        assert_eq!(fb_snes_abi_version(), 1);
        assert!(fb_snes_create(std::ptr::null(), 0, std::ptr::null(), 0, &mut st).is_null());
        assert_eq!(st, FbStatus::ErrArg);
        assert!(fb_snes_create(std::ptr::null(), 0, std::ptr::null(), 0, std::ptr::null_mut()).is_null());
        fb_snes_destroy(n);
        assert_eq!(fb_snes_info(n), FbInfo::default());
        assert_eq!(fb_snes_display(n), FbDisplay::default());
        let (mut w, mut h) = (7u32, 7u32);
        fb_snes_frame_size(n, &mut w, &mut h);
        assert_eq!((w, h), (0, 0));
        fb_snes_frame_size(n, std::ptr::null_mut(), std::ptr::null_mut());
        assert_eq!(fb_snes_reset(n), FbStatus::ErrArg);
        assert_eq!(fb_snes_run_frame(n), FbStatus::ErrArg);
        assert!(fb_snes_framebuffer(n).is_null());
        let mut pcm = [0i16; 8];
        assert_eq!(fb_snes_audio_read(n, pcm.as_mut_ptr(), 4), 0);
        assert_eq!(fb_snes_audio_read(n, std::ptr::null_mut(), 4), 0);
        fb_snes_set_input(n, 0, 0xFFF);
        assert_eq!(fb_snes_sram_size(n), 0);
        let mut buf = [0u8; 16];
        assert_eq!(fb_snes_sram_read(n, buf.as_mut_ptr(), buf.len()), 0);
        assert_eq!(fb_snes_sram_write(n, buf.as_ptr(), buf.len()), FbStatus::ErrArg);
        assert!(!fb_snes_sram_dirty(n));
        let (mut p, mut len) = (std::ptr::null_mut(), 0usize);
        assert_eq!(fb_snes_state_save(n, &mut p, &mut len), FbStatus::ErrArg);
        assert_eq!(fb_snes_state_load(n, buf.as_ptr(), buf.len()), FbStatus::ErrArg);
        fb_snes_buffer_free(std::ptr::null_mut(), 0);
        assert_eq!(CStr::from_ptr(fb_snes_cart_chip(n)).to_bytes(), b"");
    }
    // NULL arguments on a live core.
    let Some(rom) = load_rom(HELLO) else { return };
    let c = Core::new(&rom);
    unsafe {
        assert_eq!(fb_snes_sram_write(c.0, std::ptr::null(), 0), FbStatus::ErrArg);
        assert_eq!(fb_snes_state_save(c.0, std::ptr::null_mut(), std::ptr::null_mut()), FbStatus::ErrArg);
        assert_eq!(fb_snes_state_load(c.0, std::ptr::null(), 0), FbStatus::ErrArg);
        assert_eq!(fb_snes_audio_read(c.0, std::ptr::null_mut(), 100), 0);
        assert_eq!(fb_snes_sram_read(c.0, std::ptr::null_mut(), 100), 0);
        fb_snes_frame_size(c.0, std::ptr::null_mut(), std::ptr::null_mut());
        fb_snes_set_input(c.0, 7, 0xFFF);
    }
}

#[test]
fn t2_create_and_run_120_frames() {
    let Some(rom) = load_rom(WAVE) else { return };
    let c = Core::new(&rom);
    let info = unsafe { fb_snes_info(c.0) };
    assert_eq!(
        info,
        FbInfo { width: 256, height: 224, fps_num: 39_375_000, fps_den: 655_171, sample_rate: 48_000, ports: 2 }
    );
    c.frames(120);
    assert_eq!(c.size(), (256, 224));
    let f = c.frame();
    assert_eq!(f.len(), 256 * 224 * 4);
    assert!(f.chunks(4).all(|p| p[3] == 255), "alpha is 255 everywhere");
    assert!(f.chunks(4).any(|p| p != &f[..4]), "not all one colour");
    assert_eq!(unsafe { CStr::from_ptr(fb_snes_cart_chip(c.0)) }.to_bytes(), b"", "no enhancement chip");
}

#[test]
fn t3_audio_rate() {
    let Some(rom) = load_rom(WAVE) else { return };
    let c = Core::new(&rom);
    // Drain as the app does: after every frame.
    let mut pcm = vec![0i16; 4096 * 2];
    let mut total = 0usize;
    for _ in 0..60 {
        c.frames(1);
        total += unsafe { fb_snes_audio_read(c.0, pcm.as_mut_ptr(), 4096) };
    }
    let secs = 60.0 * 655_171.0 / 39_375_000.0;
    let rate = total as f64 / secs;
    assert!((rate - 48_000.0).abs() / 48_000.0 < 0.02, "{rate} frames/s");
}

/// Audio per call measured from power-on over a short window: one call must be exactly one
/// video frame of emulated time even while a boot-time DMA spans a V-blank (v0.1.1; the iOS
/// tour measured 49,404 frames/s from boot against 48,000 before the fix).
fn audio_rate_from_power_on(rom: &[u8], calls: usize) -> f64 {
    let c = Core::new(rom);
    let mut pcm = vec![0i16; 4096 * 2];
    let mut total = 0usize;
    for _ in 0..calls {
        c.frames(1);
        total += unsafe { fb_snes_audio_read(c.0, pcm.as_mut_ptr(), 4096) };
    }
    total as f64 / (calls as f64 * 655_171.0 / 39_375_000.0)
}

#[test]
fn t3b_audio_rate_from_power_on() {
    let Some(rom) = load_rom(WAVE) else { return };
    let mut roms = vec![("WaveHDMA", rom)];
    if let Some(dir) = std::env::var_os("MULBERRY_ROMS") {
        let smw = std::path::Path::new(&dir).join("Super Mario All-Stars + Super Mario World (USA).sfc");
        if let Ok(d) = std::fs::read(smw) {
            roms.push(("SMAS+SMW", d));
        }
    }
    for (name, rom) in &roms {
        for calls in [60, 120] {
            let rate = audio_rate_from_power_on(rom, calls);
            println!("{name}: {calls} calls from power-on: {rate:.1} frames/s");
            assert!((rate - 48_000.0).abs() / 48_000.0 < 0.005, "{name}, {calls} calls: {rate} frames/s");
        }
    }
}

#[test]
fn t4_state_round_trip() {
    let Some(rom) = load_rom(WAVE) else { return };
    let c = Core::new(&rom);
    c.frames(60);
    let state = c.save();
    c.frames(60);
    let want = c.hash();
    assert_eq!(unsafe { fb_snes_state_load(c.0, state.as_ptr(), state.len()) }, FbStatus::Ok);
    c.frames(60);
    assert_eq!(c.hash(), want);
}

#[test]
fn t5_sram_round_trip() {
    let Some(rom) = load_rom(BATTERY) else { return };
    let c = Core::new(&rom);
    assert_eq!(unsafe { fb_snes_sram_size(c.0) }, 32 * 1024);
    assert!(!unsafe { fb_snes_sram_dirty(c.0) });
    // The test writes its test number and results to SRAM.
    c.frames(300);
    assert!(unsafe { fb_snes_sram_dirty(c.0) }, "the ROM wrote its SRAM");
    let data = c.sram();
    assert!(!unsafe { fb_snes_sram_dirty(c.0) }, "reading clears dirty");
    let d = Core::new(&rom);
    assert_eq!(unsafe { fb_snes_sram_write(d.0, data.as_ptr(), data.len()) }, FbStatus::Ok);
    assert_eq!(d.sram(), data);
    assert_eq!(unsafe { fb_snes_sram_write(d.0, data.as_ptr(), data.len() - 1) }, FbStatus::ErrSave);
    // A cart without a battery has no save.
    let Some(hello) = load_rom(HELLO) else { return };
    let e = Core::new(&hello);
    assert_eq!(unsafe { fb_snes_sram_size(e.0) }, 0);
    assert_eq!(unsafe { fb_snes_sram_write(e.0, data.as_ptr(), data.len()) }, FbStatus::ErrSave);
}

#[test]
fn t6_bad_rom_and_bad_state() {
    let garbage = vec![0x5Au8; 0x8000];
    let mut st = FbStatus::Ok;
    let p = unsafe { fb_snes_create(garbage.as_ptr(), garbage.len(), std::ptr::null(), 0, &mut st) };
    assert!(p.is_null());
    assert_eq!(st, FbStatus::ErrRom);
    let short = [0u8; 100];
    assert!(unsafe { fb_snes_create(short.as_ptr(), short.len(), std::ptr::null(), 0, &mut st) }.is_null());
    assert_eq!(st, FbStatus::ErrRom);

    let Some(rom) = load_rom(WAVE) else { return };
    let Some(other) = load_rom(HELLO) else { return };
    let c = Core::new(&rom);
    let o = Core::new(&other);
    let theirs = o.save();
    assert_eq!(unsafe { fb_snes_state_load(c.0, theirs.as_ptr(), theirs.len()) }, FbStatus::ErrState, "another game");
    let random: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    assert_eq!(unsafe { fb_snes_state_load(c.0, random.as_ptr(), random.len()) }, FbStatus::ErrState);
    let mut damaged = c.save();
    let mid = damaged.len() / 2;
    damaged[mid] ^= 0xFF;
    assert_eq!(unsafe { fb_snes_state_load(c.0, damaged.as_ptr(), damaged.len()) }, FbStatus::ErrState, "CRC");
    // Still alive afterwards.
    c.frames(1);
}

#[test]
fn v11_t1_versions() {
    assert_eq!(fb_snes_abi_version(), 1);
    assert_eq!(fb_snes_abi_minor(), 1);
}

#[test]
fn v11_t2_display() {
    let Some(rom) = load_rom(HELLO) else { return };
    let c = Core::new(&rom);
    let d = unsafe { fb_snes_display(c.0) };
    assert_eq!(
        d,
        FbDisplay {
            base_width: 256,
            base_height: 224,
            max_width: 512,
            max_height: 478,
            tv_par_num: 8,
            tv_par_den: 7,
            flags: FbDisplayFlags::DisplayVariableSize as u32,
        }
    );
    let info = unsafe { fb_snes_info(c.0) };
    assert_eq!((info.width, info.height), (d.base_width, d.base_height), "FbInfo reports the base size");
}

#[test]
fn v11_t3_frame_size_follows_hires_and_interlace() {
    for (rom, want) in [(PSEUDO_HIRES, (512, 224)), (INTERLACE, (512, 448))] {
        let Some(data) = load_rom(rom) else { return };
        let c = Core::new(&data);
        let ptr = unsafe { fb_snes_framebuffer(c.0) };
        c.frames(120);
        assert_eq!(c.size(), want, "{rom}");
        assert_eq!(unsafe { fb_snes_framebuffer(c.0) }, ptr, "{rom}: the framebuffer pointer is stable");
        let f = c.frame();
        assert_eq!(f.len(), (want.0 * want.1 * 4) as usize);
        assert!(f.chunks(4).all(|p| p[3] == 255));
        // Back to the base size after a reset (forced blank, no hi-res).
        assert_eq!(unsafe { fb_snes_reset(c.0) }, FbStatus::Ok);
        c.frames(1);
        let (w, h) = c.size();
        assert!(w <= 512 && h <= 478);
        assert_eq!(unsafe { fb_snes_framebuffer(c.0) }, ptr, "{rom}: stable across reset");
    }
}

#[test]
fn v11_t4_x_and_y_reach_the_pad() {
    let Some(rom) = load_rom(HELLO) else { return };
    let run = |mask: u32| {
        let c = Core::new(&rom);
        unsafe { fb_snes_set_input(c.0, 0, mask) };
        c.frames(5);
        c.save()
    };
    let none = run(0);
    let x = run(1 << 10);
    let y = run(1 << 11);
    let a = run(1 << 0);
    assert_ne!(x, none, "X changes the pad state");
    assert_ne!(y, none, "Y changes the pad state");
    assert_ne!(x, y, "X and Y are distinct buttons");
    assert_ne!(x, a, "X is not A");
    assert_eq!(run(1 << 12), none, "bits above Y are ignored");
}
