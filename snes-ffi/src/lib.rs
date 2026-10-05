//! Mulberry's C ABI for the Fruit Basket iOS app: `fb_snes_*`, as specified by fruit-basket-ios
//! `docs/CORE-ABI.md` (v1.1: all of v1.0, plus X/Y input, the variable picture size and the
//! cartridge chip). This crate is an rlib; the app's one staticlib (`fbcore`) links it next to
//! the other cores and re-exports the symbols.
//!
//! Every function accepts a NULL core and returns an error or zero. No panic crosses the
//! boundary: each body runs under `catch_unwind`, and a panic poisons the core, so every later
//! call returns `FB_ERR_PANIC` or zero until `fb_snes_destroy`.
//!
//! The picture is converted from the core's BGR555 to RGBA8888 here, once per frame, into a
//! buffer allocated once at the largest SNES frame (512 x 478), so the pointer
//! `fb_snes_framebuffer` returns never moves. Rows are packed at the current frame's width
//! (`fb_snes_frame_size`). The core's 32 kHz audio is resampled to 48 kHz here (linear
//! interpolation at an exact 2:3 step, so the output is deterministic).
//!
//! # Safety
//!
//! The functions are `unsafe` because they take raw pointers. Every pointer must be NULL or valid
//! for the documented length for the duration of the call; a core must come from
//! `fb_snes_create`, not yet destroyed, and be used from one thread at a time. A state buffer
//! goes back through `fb_snes_buffer_free` with the length it was returned with.

#![allow(clippy::missing_safety_doc)] // the shared contract above covers every function

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{CStr, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

use snes_core::Snes;
use snes_core::bus::button;
use snes_core::cart::{Cart, Chip, DspKind, Region};
use snes_core::ppu::{MAX_HEIGHT, MAX_WIDTH};

pub const ABI_VERSION: u32 = 1;
pub const ABI_MINOR: u32 = 1;
/// What `fb_snes_audio_read` produces.
pub const SAMPLE_RATE: u32 = 48_000;
/// The S-DSP's own rate.
pub const CORE_RATE: u32 = 32_000;
/// The audio ring keeps at most this many stereo frames (200 ms); older ones are dropped.
pub const AUDIO_CAP: usize = SAMPLE_RATE as usize / 5;
/// The nominal picture.
pub const BASE_WIDTH: u32 = 256;
pub const BASE_HEIGHT_NTSC: u32 = 224;
pub const BASE_HEIGHT_PAL: u32 = 239;
/// A header scored below this is not a SNES cartridge (garbage images still have *some* best
/// candidate). Every real cart in the test sets scores 12 or more: a $2x map mode alone is 6
/// and a reset vector into ROM 2.
pub const MIN_HEADER_SCORE: i32 = 4;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FbStatus {
    Ok = 0,
    ErrArg = 1,
    ErrRom = 2,
    ErrBios = 3,
    ErrState = 4,
    ErrSave = 5,
    ErrPanic = 6,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbInfo {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub sample_rate: u32,
    pub ports: u32,
}

/// CORE-ABI v1.1 `FbDisplayFlags`. cbindgen's ScreamingSnakeCase plus gen-header's `FB_` prefix
/// spell it `FB_DISPLAY_VARIABLE_SIZE`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FbDisplayFlags {
    /// The frame size can change between frames (SNES). Never set for Game Boy.
    DisplayVariableSize = 1 << 0,
}

/// CORE-ABI v1.1 `FbDisplay`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbDisplay {
    pub base_width: u32,
    pub base_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub tv_par_num: u32,
    pub tv_par_den: u32,
    pub flags: u32,
}

/// 32 kHz to 48 kHz: three output frames for every two input frames, linearly interpolated.
/// The phase is counted in thirds of an input frame, so the step is exact.
#[derive(Clone, Default)]
struct Resampler {
    prev: [i16; 2],
    /// Position of the next output past `prev`, in thirds of an input frame (0, 1 or 2).
    phase: u32,
    primed: bool,
}

impl Resampler {
    fn push(&mut self, input: &[i16], out: &mut VecDeque<[i16; 2]>) {
        for pair in input.as_chunks::<2>().0 {
            let cur = [pair[0], pair[1]];
            if !self.primed {
                self.prev = cur;
                self.primed = true;
                continue;
            }
            while self.phase < 3 {
                let f = self.phase as i32;
                let lerp = |a: i16, b: i16| (a as i32 + (b as i32 - a as i32) * f / 3) as i16;
                out.push_back([lerp(self.prev[0], cur[0]), lerp(self.prev[1], cur[1])]);
                self.phase += 2;
            }
            self.phase -= 3;
            self.prev = cur;
        }
    }
}

/// One emulated SNES behind an opaque `FbCore*`.
pub struct FbCore {
    snes: Snes,
    poisoned: Cell<bool>,
    /// RGBA8888, allocated once at 512 x 478; the current frame is packed at its own width.
    rgba: Vec<u8>,
    frame_w: u32,
    frame_h: u32,
    pcm: Vec<i16>,
    resampler: Resampler,
    audio: VecDeque<[i16; 2]>,
    /// The battery save as of the last `sram_read` / `sram_write`, to report `sram_dirty`.
    sram_seen: RefCell<Vec<u8>>,
    sram_dirty: Cell<bool>,
    /// `fb_snes_run_frame` calls since power-on / reset / state load, and the master clock then:
    /// call n leaves the machine at most n frames of master clocks past `clock_base`.
    calls: u64,
    clock_base: u64,
}

/// BGR555 to RGBA8888 by bit replication (the frontends' expansion).
pub fn rgba555(c: u16) -> [u8; 4] {
    let [r, g, b] = snes_core::bgr555_to_rgb(c);
    [r, g, b, 255]
}

impl FbCore {
    fn new(snes: Snes) -> FbCore {
        let sram = if snes.bus.cart.header.battery { snes.bus.cart.sram.clone() } else { Vec::new() };
        let mut core = FbCore {
            snes,
            poisoned: Cell::new(false),
            rgba: vec![0; MAX_WIDTH * MAX_HEIGHT * 4],
            frame_w: 0,
            frame_h: 0,
            pcm: Vec::with_capacity(4096),
            resampler: Resampler::default(),
            audio: VecDeque::with_capacity(AUDIO_CAP),
            sram_seen: RefCell::new(sram),
            sram_dirty: Cell::new(false),
            calls: 0,
            clock_base: 0,
        };
        core.clock_base = core.snes.bus.clock;
        core.convert_frame();
        core
    }

    fn convert_frame(&mut self) {
        let (px, w, h) = self.snes.frame();
        for (dst, &p) in self.rgba.as_chunks_mut::<4>().0.iter_mut().zip(px) {
            *dst = rgba555(p);
        }
        self.frame_w = w as u32;
        self.frame_h = h as u32;
    }

    fn battery(&self) -> Option<&[u8]> {
        let cart = &self.snes.bus.cart;
        (cart.header.battery && !cart.sram.is_empty()).then_some(&cart.sram[..])
    }

    /// Restarts the call / emulated-time accounting (power-on, reset, state load).
    fn rebase(&mut self) {
        self.calls = 0;
        self.clock_base = self.snes.bus.clock;
    }

    /// Master clocks at the end of call `n`: n x (master clock / frame rate), exactly.
    fn clocks_for_calls(&self, n: u64) -> u64 {
        let (fps_num, fps_den) = if self.pal() { (322_445u128, 6_448u128) } else { (39_375_000, 655_171) };
        let (m_num, m_den) = if self.pal() { (21_281_370u128, 1u128) } else { (236_250_000, 11) };
        (n as u128 * m_num * fps_den / (m_den * fps_num)) as u64
    }

    fn run_frame(&mut self) {
        // One call is exactly one video frame of emulated time. A DMA started near V-blank can
        // carry a frame past the next V-blank inside one CPU instruction (boot-time VRAM
        // clears: ~1.5 frames); when the machine is already a whole frame ahead, this call
        // presents the same frame and adds no audio, so audio per call stays exact.
        self.calls += 1;
        let elapsed = self.snes.bus.clock - self.clock_base;
        if elapsed >= self.clocks_for_calls(self.calls) {
            return;
        }
        // A stopped CPU still finishes the frame's time: FB_OK either way.
        self.snes.run_frame();
        self.snes.drain_audio(&mut self.pcm);
        self.resampler.push(&self.pcm, &mut self.audio);
        self.pcm.clear();
        let excess = self.audio.len().saturating_sub(AUDIO_CAP);
        self.audio.drain(..excess);
        if let Some(cur) = self.battery()
            && cur != &self.sram_seen.borrow()[..]
        {
            self.sram_dirty.set(true);
        }
        self.convert_frame();
    }

    fn pal(&self) -> bool {
        self.snes.bus.region == Region::Pal
    }

    fn info(&self) -> FbInfo {
        // NTSC: 236_250_000 / 11 Hz over 357_366 clocks (frames alternate 357_368 and 357_364
        // with the short line), reduced. PAL: 21_281_370 Hz over 1364 x 312 clocks, reduced.
        let (fps_num, fps_den) = if self.pal() { (322_445, 6_448) } else { (39_375_000, 655_171) };
        FbInfo {
            width: BASE_WIDTH,
            height: if self.pal() { BASE_HEIGHT_PAL } else { BASE_HEIGHT_NTSC },
            fps_num,
            fps_den,
            sample_rate: SAMPLE_RATE,
            ports: 2,
        }
    }

    fn display(&self) -> FbDisplay {
        FbDisplay {
            base_width: BASE_WIDTH,
            base_height: if self.pal() { BASE_HEIGHT_PAL } else { BASE_HEIGHT_NTSC },
            max_width: MAX_WIDTH as u32,
            max_height: MAX_HEIGHT as u32,
            tv_par_num: 8,
            tv_par_den: 7,
            flags: FbDisplayFlags::DisplayVariableSize as u32,
        }
    }
}

/// CORE-ABI's mask (bit 0 A, 1 B, 2 Select, 3 Start, 4 Right, 5 Left, 6 Up, 7 Down, 8 R, 9 L,
/// 10 X, 11 Y) to the SNES pad's serial bits.
pub fn buttons_from_mask(mask: u32) -> u16 {
    const MAP: [u16; 12] = [
        button::A,
        button::B,
        button::SELECT,
        button::START,
        button::RIGHT,
        button::LEFT,
        button::UP,
        button::DOWN,
        button::R,
        button::L,
        button::X,
        button::Y,
    ];
    MAP.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).fold(0, |b, (_, &bit)| b | bit)
}

/// The NUL-terminated name of a cartridge's enhancement chip, for the `[CHIP] · battery save`
/// line. Matches `Chip::name`; `fb_snes_cart_chip` returns it.
pub fn chip_cstr(chip: Option<Chip>) -> &'static CStr {
    match chip {
        None => c"",
        Some(Chip::Dsp(DspKind::Dsp1)) => c"DSP-1",
        Some(Chip::Dsp(DspKind::Dsp2)) => c"DSP-2",
        Some(Chip::Dsp(DspKind::Dsp3)) => c"DSP-3",
        Some(Chip::Dsp(DspKind::Dsp4)) => c"DSP-4",
        Some(Chip::SuperFx) => c"SuperFX",
        Some(Chip::Obc1) => c"OBC-1",
        Some(Chip::Sa1) => c"SA-1",
        Some(Chip::Sdd1) => c"S-DD1",
        Some(Chip::Srtc) => c"S-RTC",
        Some(Chip::Spc7110) => c"SPC7110",
        Some(Chip::St010) => c"ST010",
        Some(Chip::St011) => c"ST011",
        Some(Chip::St018) => c"ST018",
        Some(Chip::Cx4) => c"Cx4",
        Some(Chip::SuperGameBoy) => c"Super Game Boy",
        Some(Chip::Satellaview) => c"Satellaview",
        Some(Chip::Other(_)) => c"Coprocessor",
    }
}

/// Run `f` on a live core: `dead` for NULL or a poisoned core, and on a panic (which poisons it).
unsafe fn with_ref<T>(core: *const FbCore, dead: T, f: impl FnOnce(&FbCore) -> T) -> T {
    let Some(c) = (unsafe { core.as_ref() }) else { return dead };
    if c.poisoned.get() {
        return dead;
    }
    match catch_unwind(AssertUnwindSafe(|| f(c))) {
        Ok(v) => v,
        Err(_) => {
            c.poisoned.set(true);
            dead
        }
    }
}

unsafe fn with_mut<T>(core: *mut FbCore, dead: T, f: impl FnOnce(&mut FbCore) -> T) -> T {
    let Some(c) = (unsafe { core.as_mut() }) else { return dead };
    if c.poisoned.get() {
        return dead;
    }
    match catch_unwind(AssertUnwindSafe(|| f(&mut *c))) {
        Ok(v) => v,
        Err(_) => {
            c.poisoned.set(true);
            dead
        }
    }
}

/// The status for a call on `core` that cannot run: NULL is a bad argument, poisoned a panic.
unsafe fn dead_status(core: *const FbCore) -> FbStatus {
    if core.is_null() { FbStatus::ErrArg } else { FbStatus::ErrPanic }
}

/// The status for a bad argument: `FB_ERR_ARG`, or `FB_ERR_PANIC` if the core is poisoned.
unsafe fn bad_arg(core: *const FbCore) -> FbStatus {
    match unsafe { core.as_ref() } {
        Some(c) if c.poisoned.get() => FbStatus::ErrPanic,
        _ => FbStatus::ErrArg,
    }
}

unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if ptr.is_null() || len == 0 { None } else { Some(unsafe { std::slice::from_raw_parts(ptr, len) }) }
}

/// Loads a cartridge image, refusing images whose best header candidate is implausible.
fn load_cart(rom: &[u8]) -> Option<Cart> {
    let cart = Cart::load(rom).ok()?;
    (cart.header.score >= MIN_HEADER_SCORE).then_some(cart)
}

#[unsafe(no_mangle)]
pub extern "C" fn fb_snes_abi_version() -> u32 {
    ABI_VERSION
}

/// v1.1.
#[unsafe(no_mangle)]
pub extern "C" fn fb_snes_abi_minor() -> u32 {
    ABI_MINOR
}

/// Create a core from a .sfc/.smc image (a 512-byte copier header is stripped). `bios` is
/// ignored: no BIOS or firmware is used. The region comes from the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_create(
    rom: *const u8,
    rom_len: usize,
    _bios: *const u8,
    _bios_len: usize,
    out: *mut FbStatus,
) -> *mut FbCore {
    let (core, status) = match unsafe { bytes(rom, rom_len) } {
        None => (std::ptr::null_mut(), FbStatus::ErrArg),
        Some(rom) => match catch_unwind(|| load_cart(rom).map(|cart| FbCore::new(Snes::new(cart)))) {
            Ok(Some(core)) => (Box::into_raw(Box::new(core)), FbStatus::Ok),
            Ok(None) => (std::ptr::null_mut(), FbStatus::ErrRom),
            Err(_) => (std::ptr::null_mut(), FbStatus::ErrPanic),
        },
    };
    if let Some(out) = unsafe { out.as_mut() } {
        *out = status;
    }
    core
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_destroy(core: *mut FbCore) {
    if !core.is_null() {
        // Dropping only frees memory; a panic here would be a bug in std.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(core) })));
    }
}

/// Width and height are the base picture (256x224, 239 for PAL); see `fb_snes_frame_size` for
/// the frame actually in the buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_info(core: *const FbCore) -> FbInfo {
    unsafe { with_ref(core, FbInfo::default(), FbCore::info) }
}

/// v1.1. Constant for the core's lifetime: base 256x224 (239 PAL), max 512x478, TV pixel aspect
/// 8/7, variable size.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_display(core: *const FbCore) -> FbDisplay {
    unsafe { with_ref(core, FbDisplay::default(), FbCore::display) }
}

/// v1.1. The size of the frame `fb_snes_framebuffer` holds: 256 or 512 wide, 224/239 tall,
/// doubled when interlaced. NULL pointers are skipped; a NULL or poisoned core writes 0x0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_frame_size(core: *const FbCore, width: *mut u32, height: *mut u32) {
    let (w, h) = unsafe { with_ref(core, (0, 0), |c| (c.frame_w, c.frame_h)) };
    if let Some(p) = unsafe { width.as_mut() } {
        *p = w;
    }
    if let Some(p) = unsafe { height.as_mut() } {
        *p = h;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_reset(core: *mut FbCore) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    unsafe {
        with_mut(core, dead, |c| {
            c.snes.reset();
            c.rebase();
            c.convert_frame();
            FbStatus::Ok
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_run_frame(core: *mut FbCore) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    unsafe {
        with_mut(core, dead, |c| {
            c.run_frame();
            FbStatus::Ok
        })
    }
}

/// The current frame, RGBA8888, row stride frame width x 4. The pointer is the same for the
/// core's lifetime (the buffer is 512 x 478 x 4 bytes).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_framebuffer(core: *const FbCore) -> *const u8 {
    unsafe { with_ref(core, std::ptr::null(), |c| c.rgba.as_ptr()) }
}

/// Stereo frames at 48 kHz, interleaved L, R.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_audio_read(core: *mut FbCore, out: *mut i16, max_frames: usize) -> usize {
    if out.is_null() || max_frames == 0 {
        return 0;
    }
    unsafe {
        with_mut(core, 0, |c| {
            let n = max_frames.min(c.audio.len());
            let dst = std::slice::from_raw_parts_mut(out.cast::<[i16; 2]>(), n);
            for (d, s) in dst.iter_mut().zip(c.audio.drain(..n)) {
                *d = s;
            }
            n
        })
    }
}

/// Ports 0 and 1; all twelve bits (X = 10, Y = 11). Other ports are ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_set_input(core: *mut FbCore, port: u32, mask: u32) {
    if port > 1 {
        return;
    }
    unsafe { with_mut(core, (), |c| c.snes.set_buttons(port as usize, buttons_from_mask(mask))) }
}

/// The battery save's size: the cartridge's SRAM when the header says it has a battery, else 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_sram_size(core: *const FbCore) -> usize {
    unsafe { with_ref(core, 0, |c| c.battery().map_or(0, |d| d.len())) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_sram_read(core: *const FbCore, out: *mut u8, cap: usize) -> usize {
    if out.is_null() || cap == 0 {
        return 0;
    }
    unsafe {
        with_ref(core, 0, |c| {
            let Some(data) = c.battery() else { return 0 };
            let n = cap.min(data.len());
            std::slice::from_raw_parts_mut(out, n).copy_from_slice(&data[..n]);
            *c.sram_seen.borrow_mut() = data.to_vec();
            c.sram_dirty.set(false);
            n
        })
    }
}

/// `len` must be the cartridge's save size exactly (`fb_snes_sram_size`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_sram_write(core: *mut FbCore, data: *const u8, len: usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    let Some(data) = (unsafe { bytes(data, len) }) else {
        return unsafe { bad_arg(core) };
    };
    unsafe {
        with_mut(core, dead, |c| match c.battery() {
            Some(cur) if cur.len() == data.len() => {
                c.snes.bus.cart.sram.copy_from_slice(data);
                *c.sram_seen.borrow_mut() = data.to_vec();
                c.sram_dirty.set(false);
                FbStatus::Ok
            }
            _ => FbStatus::ErrSave,
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_sram_dirty(core: *const FbCore) -> bool {
    unsafe { with_ref(core, false, |c| c.sram_dirty.get()) }
}

/// Mulberry's own versioned state (`SNSS`, CRC-checked, bincode), without the ROM. Free it with
/// `fb_snes_buffer_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_state_save(core: *mut FbCore, out: *mut *mut u8, out_len: *mut usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    if out.is_null() || out_len.is_null() {
        return unsafe { bad_arg(core) };
    }
    unsafe {
        with_mut(core, dead, |c| {
            let buf = c.snes.save_state().into_boxed_slice();
            *out_len = buf.len();
            *out = Box::into_raw(buf).cast::<u8>();
            FbStatus::Ok
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_state_load(core: *mut FbCore, data: *const u8, len: usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    let Some(data) = (unsafe { bytes(data, len) }) else {
        return unsafe { bad_arg(core) };
    };
    unsafe {
        with_mut(core, dead, |c| match c.snes.load_state(data) {
            Ok(()) => {
                // Audio queued before the load belongs to the old timeline.
                c.audio.clear();
                c.resampler = Resampler::default();
                c.rebase();
                c.convert_frame();
                FbStatus::Ok
            }
            Err(_) => FbStatus::ErrState,
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_buffer_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}

/// v1.1. The cartridge's enhancement chip ("SuperFX", "SA-1", "DSP-1", ...), or "" for none
/// (and for a NULL or poisoned core). Static; never freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_snes_cart_chip(core: *const FbCore) -> *const c_char {
    unsafe { with_ref(core, c"".as_ptr(), |c| chip_cstr(c.snes.bus.cart.header.chips.first().copied()).as_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_maps_every_bit_including_x_and_y() {
        assert_eq!(buttons_from_mask(1 << 0), button::A);
        assert_eq!(buttons_from_mask(1 << 1), button::B);
        assert_eq!(buttons_from_mask(1 << 10), button::X);
        assert_eq!(buttons_from_mask(1 << 11), button::Y);
        assert_eq!(buttons_from_mask(1 << 8), button::R);
        assert_eq!(buttons_from_mask(1 << 9), button::L);
        assert_eq!(buttons_from_mask(0xFFF).count_ones(), 12);
        assert_eq!(buttons_from_mask(0xF000), 0, "bits above 11 are ignored");
    }

    #[test]
    fn chip_names_match_the_core() {
        for chip in [Chip::SuperFx, Chip::Sa1, Chip::Dsp(DspKind::Dsp1), Chip::Sdd1, Chip::Cx4, Chip::Spc7110] {
            assert_eq!(chip_cstr(Some(chip)).to_str().unwrap(), chip.name());
        }
        assert_eq!(chip_cstr(None).to_bytes(), b"");
    }

    #[test]
    fn resampler_is_three_for_two() {
        let mut r = Resampler::default();
        let mut out = VecDeque::new();
        let input: Vec<i16> = (0..2000).flat_map(|i| [i as i16 * 3, -(i as i16)]).collect();
        r.push(&input, &mut out);
        // 1999 input intervals -> 1.5 outputs each.
        assert!((out.len() as i64 - 2998).abs() <= 1, "{}", out.len());
        assert_eq!(out[0], [0, 0]);
        assert_eq!(out[1], [2, 0], "2/3 of the way from 0 to 3");
        assert_eq!(out[3], [6, -2]);
    }

    #[test]
    fn layouts_match_core_abi() {
        use std::mem::{align_of, offset_of, size_of};
        assert_eq!((size_of::<FbInfo>(), align_of::<FbInfo>()), (24, 4));
        assert_eq!((size_of::<FbDisplay>(), align_of::<FbDisplay>()), (28, 4));
        assert_eq!(size_of::<FbStatus>(), 4);
        assert_eq!(size_of::<FbDisplayFlags>(), 4);
        assert_eq!(FbDisplayFlags::DisplayVariableSize as u32, 1);
        assert_eq!(
            [
                offset_of!(FbDisplay, base_width),
                offset_of!(FbDisplay, base_height),
                offset_of!(FbDisplay, max_width),
                offset_of!(FbDisplay, max_height),
                offset_of!(FbDisplay, tv_par_num),
                offset_of!(FbDisplay, tv_par_den),
                offset_of!(FbDisplay, flags),
            ],
            [0, 4, 8, 12, 16, 20, 24]
        );
        assert_eq!(
            [
                offset_of!(FbInfo, width),
                offset_of!(FbInfo, height),
                offset_of!(FbInfo, fps_num),
                offset_of!(FbInfo, fps_den),
                offset_of!(FbInfo, sample_rate),
                offset_of!(FbInfo, ports),
            ],
            [0, 4, 8, 12, 16, 20]
        );
        for (s, v) in [
            (FbStatus::Ok, 0),
            (FbStatus::ErrArg, 1),
            (FbStatus::ErrRom, 2),
            (FbStatus::ErrBios, 3),
            (FbStatus::ErrState, 4),
            (FbStatus::ErrSave, 5),
            (FbStatus::ErrPanic, 6),
        ] {
            assert_eq!(s as u32, v);
        }
    }

    #[test]
    fn fps_rationals_are_the_reduced_clocks_over_frames() {
        // NTSC: (236_250_000 / 11) / 357_366
        assert_eq!(39_375_000u128 * 11 * 357_366, 655_171u128 * 236_250_000);
        // PAL: 21_281_370 / (1364 * 312)
        assert_eq!(322_445u128 * 1364 * 312, 6_448u128 * 21_281_370);
    }
}
