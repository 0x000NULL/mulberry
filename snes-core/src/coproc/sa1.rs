//! SA-1 (Super Accelerator): a second 65C816 at 10.74 MHz on the cartridge, with 2 KiB of
//! I-RAM, the Super MMC (ROM banking), BW-RAM (the cartridge RAM) with a 2/4-bit bitmap view,
//! a signed maths unit, an H/V timer, normal and character-conversion DMA, and a variable-
//! length bit reader. LLE: the SA-1 has no internal program ROM. Clean-room from fullsnes
//! ("SNES Cart SA-1 ...").
//!
//! The SA-1 CPU is the same `Cpu` as the main one, driven through [`Sa1Bus`]. It runs on catch-up
//! in `sync`: every access costs 2 master clocks (ROM, I-RAM, internal) or 4 (BW-RAM).

use crate::cart::mirror;
use crate::cpu::{Cpu, CpuBus};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Snes,
    Sa1,
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Sa1 {
    cpu: Cpu,
    st: State,
}

#[derive(Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct State {
    iram: Vec<u8>,
    /// Master clocks the SA-1 has run.
    clock: u64,
    // SNES-side control
    ccnt: u8,
    sie: u8,
    crv: u16,
    cnv: u16,
    civ: u16,
    // SA-1-side control
    scnt: u8,
    cie: u8,
    snv: u16,
    siv: u16,
    /// SFR bits 7 (IRQ from SA-1) and 5 (char conversion IRQ).
    sfr_irq: u8,
    /// CFR bits 7 (IRQ from SNES), 6 (timer), 5 (DMA), 4 (NMI from SNES).
    cfr_irq: u8,
    sa1_nmi_edge: bool,
    // Timer
    tmc: u8,
    hcnt: u16,
    vcnt: u16,
    timer_h: u16,
    timer_v: u16,
    timer_frac: u64,
    hcr: u16,
    vcr: u16,
    // Memory control
    mmc: [u8; 4],
    bmaps: u8,
    bmap: u8,
    sbwe: u8,
    cbwe: u8,
    bwpa: u8,
    siwp: u8,
    ciwp: u8,
    bbf: u8,
    // DMA
    dcnt: u8,
    cdma: u8,
    sda: u32,
    dda: u32,
    dtc: u16,
    brf: [u8; 16],
    brf_row: u8,
    conv1_active: bool,
    // Maths
    mcnt: u8,
    ma: u16,
    mb: u16,
    mr: u64,
    of: bool,
    // Variable-length bits
    vbd: u8,
    vda: u32,
    vbit: u32,
    /// The SA-1 data bus: unmapped SA-1-side reads return it (absindx IDs 145-162).
    mdr: u8,
    /// The master clock `sync` last ran to, and the device the SNES CPU's access at that time
    /// occupies until `snes_until` (0 = ROM, 1 = BW-RAM, 2 = I-RAM, 255 = none): an SA-1 access
    /// to the same device waits for it (SnesSpeedTest's contention rates).
    last_target: u64,
    snes_dev: u8,
    snes_until: u64,
}

impl Sa1 {
    pub fn new() -> Sa1 {
        let mut s = Sa1 { cpu: Cpu::new(), st: State::default() };
        s.reset();
        s
    }

    pub fn reset(&mut self) {
        let iram = std::mem::take(&mut self.st.iram);
        self.st = State { iram: if iram.len() == 2048 { iram } else { vec![0; 2048] }, ..State::default() };
        // The SA-1 starts held in reset (CCNT bit 5) until the SNES releases it.
        self.st.ccnt = 0x20;
        self.st.snes_dev = 255;
        self.st.mmc = [0, 1, 2, 3];
        self.st.bwpa = 0xFF;
        self.cpu = Cpu::new();
    }

    // ---- SNES side ----------------------------------------------------------------------

    /// The cartridge device an address reaches from a side: 0 ROM, 1 BW-RAM, 2 I-RAM, 255 other.
    fn device(side: Side, addr: u32) -> u8 {
        let bank = (addr >> 16) as u8;
        let off = addr & 0xFFFF;
        if bank & 0x40 == 0 {
            if (side == Side::Sa1 && off < 0x0800) || (0x3000..0x3800).contains(&off) {
                return 2;
            }
            if (0x6000..0x8000).contains(&off) {
                return 1;
            }
            return if off >= 0x8000 { 0 } else { 255 };
        }
        match bank {
            0x40..=0x6F => 1,
            0xC0..=0xFF => 0,
            _ => 255,
        }
    }

    /// The SNES CPU (or its DMA) is using a device for this access.
    fn snes_occupies(&mut self, addr: u32) {
        let dev = Self::device(Side::Snes, addr);
        if dev != 255 {
            // How long the SNES CPU's access holds the device, fitted to SnesSpeedTest's
            // hardware rates (ROM/ROM 5.43, I-RAM/I-RAM 3.74, BW-RAM/BW-RAM 2.68 MHz; we give
            // 5.51, 3.77, 2.75).
            let len = [16, 12, 12][dev as usize];
            self.st.snes_dev = dev;
            self.st.snes_until = self.st.last_target + len;
        }
    }

    pub fn snes_read(&mut self, addr: u32, rom: &[u8], bw: &mut [u8]) -> Option<u8> {
        self.snes_occupies(addr);
        // Optional vector overrides for the SNES CPU (SCNT bits 4 / 6).
        if addr & 0xFF_FFFE == 0x00_FFEA && self.st.scnt & 0x10 != 0 {
            return Some((self.st.snv >> ((addr & 1) * 8)) as u8);
        }
        if addr & 0xFF_FFFE == 0x00_FFEE && self.st.scnt & 0x40 != 0 {
            return Some((self.st.siv >> ((addr & 1) * 8)) as u8);
        }
        if self.st.conv1_active
            && let Some(v) = self.conv1_read(addr, bw)
        {
            return Some(v);
        }
        self.read(Side::Snes, addr, rom, bw)
    }

    pub fn snes_write(&mut self, addr: u32, v: u8, rom: &[u8], bw: &mut [u8]) -> bool {
        self.snes_occupies(addr);
        self.write(Side::Snes, addr, v, rom, bw)
    }

    /// The SA-1's IRQ line to the SNES CPU.
    pub fn snes_irq(&self) -> bool {
        self.st.sfr_irq & self.st.sie & 0xA0 != 0
    }

    /// Runs the SA-1 up to master clock `target`.
    pub fn sync(&mut self, target: u64, rom: &[u8], bw: &mut [u8]) {
        self.st.last_target = target;
        if self.st.clock >= target {
            return;
        }
        if self.st.clock + 1_000_000 < target {
            // Far behind (first sync): don't replay seconds of history.
            self.st.clock = target.saturating_sub(4);
        }
        while self.st.clock < target {
            if self.st.ccnt & 0x60 != 0 {
                // Held in reset or waiting: only the timer runs.
                let n = target - self.st.clock;
                self.st.clock = target;
                self.tick_timer(n);
                break;
            }
            let start = self.st.clock;
            // The CPU steps against the rest of the chip: take it out for the step.
            let mut cpu = std::mem::take(&mut self.cpu);
            let from = (cpu.pbr as u32) << 16 | cpu.pc as u32;
            cpu.step(&mut Sa1Bus { s: self, rom, bw });
            // ROM sits on a 16-bit bus fetched a word at a time: a jump, taken branch or
            // interrupt into ROM costs one more 10.74 MHz cycle (SnesSpeedTest README, note 1:
            // WRAM/ROM measures 10.07, not 10.74 MHz). A block move repeating in place doesn't.
            let to = (cpu.pbr as u32) << 16 | cpu.pc as u32;
            if !(from..=from + 4).contains(&to) && self.rom_offset(to).is_some() {
                self.st.clock += 2;
            }
            self.cpu = cpu;
            let spent = self.st.clock - start;
            self.tick_timer(spent);
        }
    }

    // ---- shared memory map --------------------------------------------------------------

    fn rom_offset(&self, addr: u32) -> Option<usize> {
        let bank = (addr >> 16) as u8;
        let off = addr & 0xFFFF;
        if bank >= 0xC0 {
            let reg = self.st.mmc[((bank >> 4) & 3) as usize];
            return Some(((reg as u32 & 7) << 20 | ((bank as u32 & 0x0F) << 16) | off) as usize);
        }
        if bank & 0x40 == 0 && off >= 0x8000 {
            let group = (((bank >> 5) & 1) | ((bank >> 6) & 2)) as usize; // 00-1F, 20-3F, 80-9F, A0-BF
            let reg = self.st.mmc[group];
            let block = if reg & 0x80 != 0 { reg as u32 & 7 } else { group as u32 };
            return Some((block << 20 | ((bank as u32 & 0x1F) << 15) | (off & 0x7FFF)) as usize);
        }
        None
    }

    fn rom_byte(&self, addr: u32, rom: &[u8]) -> Option<u8> {
        self.rom_offset(addr).map(|o| rom[mirror(o as u32, rom.len() as u32) as usize])
    }

    fn bw_offset(&self, side: Side, addr: u32, len: usize) -> Option<BwAccess> {
        if len == 0 {
            return None;
        }
        let bank = (addr >> 16) as u8;
        let off = addr & 0xFFFF;
        let bw_top = if side == Side::Sa1 { 0x5F } else { 0x4F };
        if (0x40..=bw_top).contains(&bank) {
            // BW-RAM: $40-$4F on the SNES side, $40-$5F on the SA-1 side (absindx ID 155-162).
            // The protection compares an 18-bit (256 KiB) address, whatever the board's size.
            let raw = (((bank as usize) & 0x1F) << 16 | off as usize) & 0x3FFFF;
            return Some(BwAccess::Byte(raw % len, raw));
        }
        if side == Side::Sa1 && (0x60..=0x6F).contains(&bank) {
            return Some(BwAccess::Pixel(((bank as usize) & 0x0F) << 16 | off as usize));
        }
        if bank & 0x40 == 0 && (0x6000..0x8000).contains(&off) {
            if side == Side::Sa1 && self.st.bmap & 0x80 != 0 {
                let p = ((self.st.bmap as usize & 0x7F) << 13) | (off as usize - 0x6000);
                return Some(BwAccess::Pixel(p));
            }
            let block = if side == Side::Snes { self.st.bmaps & 0x1F } else { self.st.bmap & 0x7F } as usize;
            let raw = ((block << 13) | (off as usize - 0x6000)) & 0x3FFFF;
            return Some(BwAccess::Byte(raw % len, raw));
        }
        None
    }

    fn bitmap_locate(&self, p: usize, len: usize) -> (usize, u32, u8) {
        if self.st.bbf & 0x80 != 0 {
            ((p >> 2) % len, ((p & 3) * 2) as u32, 0x03)
        } else {
            ((p >> 1) % len, ((p & 1) * 4) as u32, 0x0F)
        }
    }

    fn read(&mut self, side: Side, addr: u32, rom: &[u8], bw: &mut [u8]) -> Option<u8> {
        let bank = (addr >> 16) as u8;
        let off = (addr & 0xFFFF) as usize;
        if bank & 0x40 == 0 {
            if side == Side::Sa1 && off < 0x0800 {
                return Some(self.st.iram[off]);
            }
            if (0x2200..0x2400).contains(&off) {
                return self.io_read(side, off as u16, rom);
            }
            if (0x3000..0x3800).contains(&off) {
                return Some(self.st.iram[off - 0x3000]);
            }
        }
        if let Some(a) = self.bw_offset(side, addr, bw.len()) {
            return Some(match a {
                BwAccess::Byte(o, _) => bw[o],
                BwAccess::Pixel(p) => {
                    let (o, shift, mask) = self.bitmap_locate(p, bw.len());
                    (bw[o] >> shift) & mask
                }
            });
        }
        self.rom_byte(addr, rom)
    }

    fn write(&mut self, side: Side, addr: u32, v: u8, rom: &[u8], bw: &mut [u8]) -> bool {
        let bank = (addr >> 16) as u8;
        let off = (addr & 0xFFFF) as usize;
        if bank & 0x40 == 0 {
            if side == Side::Sa1 && off < 0x0800 {
                self.iram_write(side, off, v);
                return true;
            }
            if (0x2200..0x2400).contains(&off) {
                self.io_write(side, off as u16, v, rom, bw);
                return true;
            }
            if (0x3000..0x3800).contains(&off) {
                self.iram_write(side, off - 0x3000, v);
                return true;
            }
        }
        if let Some(a) = self.bw_offset(side, addr, bw.len()) {
            match a {
                BwAccess::Byte(o, raw) => {
                    // The area is compared against the unmirrored address: on a 128 KiB board a
                    // write to $420000 is outside a $41FFFF area and lands on $400000 (ID 50).
                    // Protection applies only while BOTH sides have write-enable off, to both
                    // sides, and BWPA's area tops out at $0A (256 KiB) (absindx
                    // SA1RamProtectionTest IDs 35/38, 52-56, 93-144).
                    let enabled = (self.st.sbwe | self.st.cbwe) & 0x80 != 0;
                    let protected = 256usize << (self.st.bwpa & 0x0F).min(0x0A);
                    if enabled || raw >= protected {
                        bw[o] = v;
                    }
                }
                BwAccess::Pixel(p) => {
                    let (o, shift, mask) = self.bitmap_locate(p, bw.len());
                    bw[o] = (bw[o] & !(mask << shift)) | ((v & mask) << shift);
                }
            }
            return true;
        }
        // ROM (and anything else in the SA-1's domain) ignores writes but is still claimed.
        self.rom_offset(addr).is_some()
    }

    fn iram_write(&mut self, side: Side, off: usize, v: u8) {
        let wp = if side == Side::Snes { self.st.siwp } else { self.st.ciwp };
        if wp & (1 << (off >> 8)) != 0 {
            self.st.iram[off & 0x7FF] = v;
        }
    }

    // ---- I/O -----------------------------------------------------------------------------

    fn io_read(&mut self, side: Side, reg: u16, rom: &[u8]) -> Option<u8> {
        let st = &mut self.st;
        Some(match (side, reg) {
            (Side::Snes, 0x2300) => {
                (st.scnt & 0x5F) | (st.sfr_irq & 0xA0)
            }
            (Side::Snes, 0x230E) => 0x23,
            (Side::Sa1, 0x2301) => (st.ccnt & 0x0F) | (st.cfr_irq & 0xF0),
            (Side::Sa1, 0x2302) => {
                st.hcr = st.timer_h;
                st.vcr = st.timer_v;
                st.hcr as u8
            }
            (Side::Sa1, 0x2303) => (st.hcr >> 8) as u8,
            (Side::Sa1, 0x2304) => st.vcr as u8,
            (Side::Sa1, 0x2305) => (st.vcr >> 8) as u8,
            (Side::Sa1, 0x2306..=0x230A) => (st.mr >> ((reg - 0x2306) * 8)) as u8,
            (Side::Sa1, 0x230B) => (st.of as u8) << 7,
            (Side::Sa1, 0x230C) => self.vbits(rom) as u8,
            (Side::Sa1, 0x230D) => {
                let v = (self.vbits(rom) >> 8) as u8;
                if self.st.vbd & 0x80 != 0 {
                    self.vbits_advance();
                }
                v
            }
            _ => return None,
        })
    }

    fn io_write(&mut self, side: Side, reg: u16, v: u8, rom: &[u8], bw: &mut [u8]) {
        let st = &mut self.st;
        let lo = |w: &mut u16, v: u8| *w = (*w & 0xFF00) | v as u16;
        let hi = |w: &mut u16, v: u8| *w = (*w & 0x00FF) | (v as u16) << 8;
        match (side, reg) {
            (Side::Snes, 0x2200) => {
                let old = st.ccnt;
                st.ccnt = v;
                if v & 0x80 != 0 {
                    st.cfr_irq |= 0x80;
                }
                if v & 0x10 != 0 && st.cfr_irq & 0x10 == 0 {
                    st.cfr_irq |= 0x10;
                    st.sa1_nmi_edge = true;
                }
                if v & 0x20 != 0 {
                    // Holding the SA-1 in reset clears its I-RAM write enables (absindx ID 221).
                    st.ciwp = 0;
                }
                if old & 0x20 != 0 && v & 0x20 == 0 {
                    // Released from reset: start at CRV.
                    let mut cpu = Cpu::new();
                    cpu.reset(&mut Sa1Bus { s: self, rom, bw });
                    self.cpu = cpu;
                }
            }
            (Side::Snes, 0x2201) => st.sie = v,
            (Side::Snes, 0x2202) => st.sfr_irq &= !(v & 0xA0),
            (Side::Snes, 0x2203) => lo(&mut st.crv, v),
            (Side::Snes, 0x2204) => hi(&mut st.crv, v),
            (Side::Snes, 0x2205) => lo(&mut st.cnv, v),
            (Side::Snes, 0x2206) => hi(&mut st.cnv, v),
            (Side::Snes, 0x2207) => lo(&mut st.civ, v),
            (Side::Snes, 0x2208) => hi(&mut st.civ, v),
            (Side::Sa1, 0x2209) => {
                st.scnt = v;
                if v & 0x80 != 0 {
                    st.sfr_irq |= 0x80;
                }
            }
            (Side::Sa1, 0x220A) => st.cie = v,
            (Side::Sa1, 0x220B) => st.cfr_irq &= !(v & 0xF0),
            (Side::Sa1, 0x220C) => lo(&mut st.snv, v),
            (Side::Sa1, 0x220D) => hi(&mut st.snv, v),
            (Side::Sa1, 0x220E) => lo(&mut st.siv, v),
            (Side::Sa1, 0x220F) => hi(&mut st.siv, v),
            (Side::Sa1, 0x2210) => st.tmc = v,
            (Side::Sa1, 0x2211) => {
                st.timer_h = 0;
                st.timer_v = 0;
            }
            (Side::Sa1, 0x2212) => lo(&mut st.hcnt, v),
            (Side::Sa1, 0x2213) => hi(&mut st.hcnt, v & 1),
            (Side::Sa1, 0x2214) => lo(&mut st.vcnt, v),
            (Side::Sa1, 0x2215) => hi(&mut st.vcnt, v & 1),
            (Side::Snes, 0x2220..=0x2223) => st.mmc[(reg - 0x2220) as usize] = v,
            (Side::Snes, 0x2224) => st.bmaps = v,
            (Side::Sa1, 0x2225) => st.bmap = v,
            (Side::Snes, 0x2226) => st.sbwe = v,
            (Side::Sa1, 0x2227) => st.cbwe = v,
            (Side::Snes, 0x2228) => st.bwpa = v,
            (Side::Snes, 0x2229) => st.siwp = v,
            (Side::Sa1, 0x222A) => st.ciwp = v,
            (Side::Sa1, 0x2230) => {
                st.dcnt = v;
                st.brf_row = 0;
            }
            (_, 0x2231) => {
                st.cdma = v;
                if v & 0x80 != 0 {
                    st.conv1_active = false;
                }
            }
            (_, 0x2232) => st.sda = (st.sda & 0xFFFF00) | v as u32,
            (_, 0x2233) => st.sda = (st.sda & 0xFF00FF) | (v as u32) << 8,
            (_, 0x2234) => st.sda = (st.sda & 0x00FFFF) | (v as u32) << 16,
            (_, 0x2235) => st.dda = (st.dda & 0xFFFF00) | v as u32,
            (_, 0x2236) => {
                st.dda = (st.dda & 0xFF00FF) | (v as u32) << 8;
                self.dma_kick(false, rom, bw);
            }
            (_, 0x2237) => {
                st.dda = (st.dda & 0x00FFFF) | (v as u32) << 16;
                self.dma_kick(true, rom, bw);
            }
            (Side::Sa1, 0x2238) => lo(&mut st.dtc, v),
            (Side::Sa1, 0x2239) => hi(&mut st.dtc, v),
            (Side::Sa1, 0x223F) => st.bbf = v,
            (Side::Sa1, 0x2240..=0x224F) => {
                st.brf[(reg - 0x2240) as usize] = v;
                if reg & 7 == 7 {
                    self.conv2_row();
                }
            }
            (Side::Sa1, 0x2250) => {
                st.mcnt = v;
                if v & 2 != 0 {
                    st.mr = 0;
                    st.of = false;
                }
            }
            (Side::Sa1, 0x2251) => lo(&mut st.ma, v),
            (Side::Sa1, 0x2252) => hi(&mut st.ma, v),
            (Side::Sa1, 0x2253) => lo(&mut st.mb, v),
            (Side::Sa1, 0x2254) => {
                hi(&mut st.mb, v);
                self.maths();
            }
            (Side::Sa1, 0x2258) => {
                st.vbd = v;
                if v & 0x80 == 0 {
                    self.vbits_advance();
                }
            }
            (Side::Sa1, 0x2259) => st.vda = (st.vda & 0xFFFF00) | v as u32,
            (Side::Sa1, 0x225A) => st.vda = (st.vda & 0xFF00FF) | (v as u32) << 8,
            (Side::Sa1, 0x225B) => {
                st.vda = (st.vda & 0x00FFFF) | (v as u32) << 16;
                st.vbit = 0;
            }
            _ => {}
        }
    }

    // ---- maths -----------------------------------------------------------------------------

    fn maths(&mut self) {
        let st = &mut self.st;
        let a = st.ma as i16 as i64;
        match st.mcnt & 3 {
            0 => st.mr = (a * st.mb as i16 as i64) as u64 & 0xFFFF_FFFF,
            1 => {
                let b = st.mb as i64;
                if b == 0 {
                    st.mr = 0;
                } else {
                    // Signed dividend, unsigned divisor; the remainder is unsigned (floored).
                    let q = a.div_euclid(b);
                    let r = a.rem_euclid(b);
                    st.mr = ((r as u64 & 0xFFFF) << 16) | (q as u64 & 0xFFFF);
                }
            }
            _ => {
                let p = a * st.mb as i16 as i64;
                let sum = (st.mr as i64) << 24 >> 24; // sign-extend the 40-bit accumulator
                let s = sum + p;
                st.of |= !(-(1i64 << 39)..(1i64 << 39)).contains(&s);
                st.mr = s as u64 & 0xFF_FFFF_FFFF;
            }
        }
        st.mb = 0;
    }

    // ---- variable-length bits ------------------------------------------------------------

    fn vbits(&self, rom: &[u8]) -> u16 {
        let byte = self.st.vda + (self.st.vbit >> 3);
        let b = |i: u32| self.rom_byte((byte + i) & 0xFF_FFFF, rom).unwrap_or(0) as u32;
        let raw = b(0) | b(1) << 8 | b(2) << 16;
        (raw >> (self.st.vbit & 7)) as u16
    }

    fn vbits_advance(&mut self) {
        let len = match self.st.vbd & 0x0F {
            0 => 16,
            n => n as u32,
        };
        self.st.vbit += len;
    }

    // ---- DMA -----------------------------------------------------------------------------

    fn dma_kick(&mut self, wrote_msb: bool, rom: &[u8], bw: &mut [u8]) {
        let st = &mut self.st;
        if st.dcnt & 0x80 == 0 {
            return;
        }
        if st.dcnt & 0x20 != 0 {
            // Character conversion type 1 starts when the SNES sets DDA; the SNES then reads the
            // converted tiles through BW-RAM.
            if st.dcnt & 0x10 != 0 {
                st.conv1_active = true;
                st.sfr_irq |= 0x20;
            }
            return;
        }
        let to_bw = st.dcnt & 0x04 != 0;
        if to_bw != wrote_msb {
            return; // I-RAM destinations start on the $2236 write, BW-RAM on $2237
        }
        let (src_dev, n) = (st.dcnt & 3, st.dtc as u32);
        let (mut src, mut dst) = (st.sda, st.dda);
        for _ in 0..n {
            let v = match src_dev {
                0 => self.rom_byte(src, rom).unwrap_or(0),
                1 => {
                    if bw.is_empty() { 0 } else { bw[(src as usize & 0x3FFFF) % bw.len()] }
                }
                _ => self.st.iram[src as usize & 0x7FF],
            };
            if to_bw {
                if !bw.is_empty() {
                    let l = bw.len();
                    bw[(dst as usize & 0x3FFFF) % l] = v;
                }
            } else {
                self.st.iram[dst as usize & 0x7FF] = v;
            }
            src = src.wrapping_add(1);
            dst = dst.wrapping_add(1);
        }
        // Rough cost: a byte every 2 or 4 master clocks.
        self.st.clock += n as u64 * if src_dev == 0 && !to_bw { 2 } else { 4 };
        self.st.cfr_irq |= 0x20;
    }

    fn bpp(&self) -> usize {
        match self.st.cdma & 3 {
            0 => 8,
            1 => 4,
            _ => 2,
        }
    }

    /// Character conversion type 2: a row of 8 pixels in BRF becomes a bitplane row of the
    /// current tile in the I-RAM buffer at DDA (two tiles, alternating).
    fn conv2_row(&mut self) {
        let st = &self.st;
        if st.dcnt & 0xB0 != 0xA0 {
            return;
        }
        let bpp = self.bpp();
        let tile_bytes = bpp * 8;
        let row = self.st.brf_row as usize;
        let half = (row >> 3) & 1;
        let y = row & 7;
        let pixels: [u8; 8] = std::array::from_fn(|x| self.st.brf[(row & 1) * 8 + x]);
        let base = (self.st.dda as usize & 0x7FF) + half * tile_bytes;
        for plane in 0..bpp {
            let mut byte = 0u8;
            for (x, p) in pixels.iter().enumerate() {
                byte |= ((p >> plane) & 1) << (7 - x);
            }
            let o = base + (plane / 2) * 16 + y * 2 + (plane & 1);
            self.st.iram[o & 0x7FF] = byte;
        }
        self.st.brf_row = (self.st.brf_row + 1) & 15;
    }

    /// Character conversion type 1: SNES reads in the BW-RAM window return bitplane tiles
    /// converted on the fly from the packed bitmap at SDA.
    fn conv1_read(&self, addr: u32, bw: &[u8]) -> Option<u8> {
        let bank = (addr >> 16) as u8;
        if !(0x40..=0x5F).contains(&bank) || bw.is_empty() {
            return None;
        }
        let a = ((bank as u32 & 0x0F) << 16 | (addr & 0xFFFF)) as usize;
        let sda = self.st.sda as usize & 0x3FFFF;
        if a < sda {
            return None;
        }
        let bpp = self.bpp();
        let tile_bytes = bpp * 8;
        let chars_per_line = 1usize << ((self.st.cdma >> 2) & 7).min(5);
        let idx = a - sda;
        let tile = idx / tile_bytes;
        let in_tile = idx % tile_bytes;
        let (pair, rest) = (in_tile / 16, in_tile % 16);
        let (y, odd) = (rest / 2, rest & 1);
        let plane = pair * 2 + odd;
        let (cx, cy) = (tile % chars_per_line, tile / chars_per_line);
        let line_bytes = chars_per_line * 8 * bpp / 8;
        let row_start = sda + (cy * 8 + y) * line_bytes + cx * bpp;
        let mut byte = 0u8;
        for x in 0..8 {
            let bit = x * bpp;
            let b = bw[(row_start + bit / 8) % bw.len()];
            let px = (b >> (bit % 8)) & ((1u16 << bpp) - 1) as u8;
            byte |= ((px >> plane) & 1) << (7 - x);
        }
        Some(byte)
    }

    // ---- timer -----------------------------------------------------------------------------

    fn tick_timer(&mut self, clocks: u64) {
        let st = &mut self.st;
        st.timer_frac += clocks;
        let dots = st.timer_frac / 4;
        st.timer_frac %= 4;
        if st.tmc & 3 == 0 {
            // Counting still matters for HCR/VCR reads; keep it cheap.
            let (hmax, vmax) = if st.tmc & 0x80 != 0 { (512, 512) } else { (341, 262) };
            let total = st.timer_h as u64 + dots;
            st.timer_v = ((st.timer_v as u64 + total / hmax) % vmax) as u16;
            st.timer_h = (total % hmax) as u16;
            return;
        }
        for _ in 0..dots {
            let (hmax, vmax) = if st.tmc & 0x80 != 0 { (512, 512) } else { (341, 262) };
            st.timer_h += 1;
            if st.timer_h >= hmax {
                st.timer_h = 0;
                st.timer_v += 1;
                if st.timer_v >= vmax {
                    st.timer_v = 0;
                }
            }
            let hit = match st.tmc & 3 {
                1 => st.timer_h == st.hcnt,
                2 => st.timer_v == st.vcnt && st.timer_h == 0,
                _ => st.timer_h == st.hcnt && st.timer_v == st.vcnt,
            };
            if hit {
                st.cfr_irq |= 0x40;
            }
        }
    }
}

impl Default for Sa1 {
    fn default() -> Self {
        Sa1::new()
    }
}

enum BwAccess {
    /// (offset into BW-RAM after mirroring, the unmirrored offset the protection compares)
    Byte(usize, usize),
    Pixel(usize),
}

/// The SA-1 CPU's view of the cartridge (the CPU itself is taken out of `s` while it steps).
struct Sa1Bus<'a> {
    s: &'a mut Sa1,
    rom: &'a [u8],
    bw: &'a mut [u8],
}

impl CpuBus for Sa1Bus<'_> {
    fn read(&mut self, addr: u32) -> u8 {
        let st = &mut self.s.st;
        // Vectors come from the SA-1's own registers.
        let v = match addr & 0xFF_FFFF {
            0xFFFC | 0xFFFD => Some((st.crv >> ((addr & 1) * 8)) as u8),
            0xFFEA | 0xFFEB | 0xFFFA | 0xFFFB => Some((st.cnv >> ((addr & 1) * 8)) as u8),
            0xFFEE | 0xFFEF | 0xFFFE | 0xFFFF => Some((st.civ >> ((addr & 1) * 8)) as u8),
            _ => None,
        };
        let bank = (addr >> 16) as u8;
        let off = addr & 0xFFFF;
        let bwram = (0x40..=0x5F).contains(&bank) || (0x60..=0x6F).contains(&bank) || (bank & 0x40 == 0 && (0x6000..0x8000).contains(&off));
        let dev = Sa1::device(Side::Sa1, addr);
        let contended = dev == st.snes_dev && st.clock < st.snes_until;
        if contended && dev != 0 {
            // I-RAM / BW-RAM: wait for the SNES CPU's access to finish.
            st.clock = st.snes_until;
        }
        // ROM is shared by time-slicing: while the SNES CPU reads it, an SA-1 ROM access takes
        // a whole 5.37 MHz cycle (SnesSpeedTest README, note 2).
        st.clock += if bwram || contended { 4 } else { 2 };
        if let Some(v) = v {
            st.mdr = v;
            return v;
        }
        let v = self.s.read(Side::Sa1, addr, self.rom, self.bw).unwrap_or(self.s.st.mdr);
        self.s.st.mdr = v;
        v
    }

    fn write(&mut self, addr: u32, value: u8) {
        let st = &mut self.s.st;
        let dev = Sa1::device(Side::Sa1, addr);
        if dev == st.snes_dev && st.clock < st.snes_until {
            st.clock = st.snes_until;
        }
        st.clock += 2;
        st.mdr = value;
        self.s.write(Side::Sa1, addr, value, self.rom, self.bw);
    }

    fn idle(&mut self) {
        self.s.st.clock += 2;
    }

    fn last_cycle(&mut self) {}

    fn take_nmi(&mut self) -> bool {
        let st = &mut self.s.st;
        if st.sa1_nmi_edge && st.cie & 0x10 != 0 {
            st.sa1_nmi_edge = false;
            return true;
        }
        false
    }

    fn irq_pending(&mut self) -> bool {
        self.s.st.cfr_irq & self.s.st.cie & 0xE0 != 0
    }
}

