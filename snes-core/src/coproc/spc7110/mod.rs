//! SPC7110 (Epson/Seiko data decompressor) and the RTC-4513 it fronts in Tengai Makyou Zero.
//! Clean-room from fullsnes ("SNES Cart SPC7110 ..."). No program ROM: LLE.
//!
//! The image is a 1 MiB program ROM (HiROM, banks $C0-$CF and mirrors) followed by the data
//! ROM. Banks $D0/$E0/$F0 each show a 1 MiB data-ROM fragment chosen by $4831-$4833. The
//! decompressor streams through $4800 and through bank $50. $4810/$481A read the data ROM
//! directly. $4820-$482F are a 16x16 multiply / 32/16 divide unit. SRAM (8 KiB) sits at
//! $00-$3F/$80-$BF:6000-7FFF behind $4830 bit 7.

pub mod decomp;
mod rtc;

use decomp::Decompressor;
use rtc::Rtc;

const PROGRAM_SIZE: usize = 0x10_0000;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Spc7110 {
    // Decompression
    dir_base: u32,
    dir_index: u8,
    target_offset: u16,
    r4807: u8,
    r4808: u8,
    length: u16,
    r480b: u8,
    ready: bool,
    /// $4806 was written: (re)start on the next read, when the ROM is at hand.
    pending_start: bool,
    decomp: Decompressor,
    // Direct data-ROM access
    base: u32,
    offset: u16,
    step: u16,
    mode: u8,
    /// The direct data-ROM port reads 0 until it is set up: fullsnes knows a non-zero $4813
    /// write enables it, plus a "more complex" way. The cartridges' own check program (REG INIT
    /// vs D-PORT ACC) is satisfied when any write to $4811-$4818 enables it.
    direct_active: bool,
    /// A decompression has been started since reset.
    decomp_active: bool,
    wrote_4814: bool,
    wrote_4815: bool,
    // Maths
    dividend: u32,
    multiplier: u16,
    divisor: u16,
    result: u32,
    remainder: u16,
    math_mode: u8,
    // Mapping
    sram_enable: u8,
    banks: [u8; 3],
    r4834: u8,
    // RTC
    has_rtc: bool,
    rtc: Rtc,
    /// SRAM has been looked at once since power-on (see `factory_sram`).
    sram_seen: bool,
}

impl Spc7110 {
    pub fn new(has_rtc: bool) -> Spc7110 {
        Spc7110 {
            dir_base: 0,
            dir_index: 0,
            target_offset: 0,
            r4807: 0,
            r4808: 0,
            length: 0,
            r480b: 0,
            ready: false,
            pending_start: false,
            decomp: Decompressor::default(),
            base: 0,
            offset: 0,
            step: 0,
            mode: 0,
            direct_active: false,
            decomp_active: false,
            wrote_4814: false,
            wrote_4815: false,
            dividend: 0,
            multiplier: 0,
            divisor: 0,
            result: 0,
            remainder: 0,
            math_mode: 0,
            sram_enable: 0,
            banks: [0, 1, 2],
            r4834: 0,
            has_rtc,
            rtc: Rtc::default(),
            sram_seen: false,
        }
    }

    pub fn reset(&mut self) {
        let rtc = std::mem::take(&mut self.rtc);
        *self = Spc7110::new(self.has_rtc);
        self.rtc = rtc;
    }

    fn data(rom: &[u8]) -> &[u8] {
        if rom.len() > PROGRAM_SIZE { &rom[PROGRAM_SIZE..] } else { &[] }
    }

    #[inline]
    fn data_byte(rom: &[u8], at: u32) -> u8 {
        let d = Self::data(rom);
        if d.is_empty() { 0 } else { d[at as usize % d.len()] }
    }

    #[inline]
    fn program_byte(rom: &[u8], at: usize) -> u8 {
        rom[at % PROGRAM_SIZE.min(rom.len())]
    }

    /// The program ROM checks for `SPC7110 CHECK OK` at SRAM $1FF0-$1FFF at power-up and runs
    /// the built-in "SPC7110 CHECK PROGRAM" (a self-test that ends with "power-cycle the
    /// console", never writing the signature) when it is missing. Retail cartridges left the
    /// factory with it written, so a blank SRAM (still all $FF, i.e. no save loaded) is given the
    /// signature the first time SRAM is looked at; otherwise the game could never be played.
    fn factory_sram(&mut self, sram: &mut [u8]) {
        if self.sram_seen || sram.len() < 0x2000 {
            return;
        }
        self.sram_seen = true;
        let sig = &mut sram[0x1FF0..0x2000];
        if sig.iter().all(|&b| b == 0xFF) {
            sig.copy_from_slice(b"SPC7110 CHECK OK");
        }
    }

    /// Runs the RTC's clock up to master clock `clock`.
    pub fn sync(&mut self, clock: u64) {
        if self.has_rtc {
            self.rtc.sync(clock);
        }
    }

    pub fn read(&mut self, addr: u32, rom: &[u8], sram: &mut [u8]) -> Option<u8> {
        if self.pending_start {
            self.pending_start = false;
            self.start_decompression(rom);
        }
        let bank = (addr >> 16) as u8;
        let off = (addr & 0xFFFF) as usize;
        if bank & 0x40 == 0 {
            if (0x4800..=0x4842).contains(&off) {
                return Some(self.io_read(off as u16, rom));
            }
            if (0x6000..0x8000).contains(&off) {
                self.factory_sram(sram);
                return (self.sram_enable & 0x80 != 0 && !sram.is_empty())
                    .then(|| sram[(off - 0x6000) % sram.len()])
                    .or(Some(0));
            }
            if off >= 0x8000 {
                // HiROM-style mirror of the program ROM's bank halves.
                return Some(Self::program_byte(rom, ((bank as usize & 0x0F) << 16) | off));
            }
            return None;
        }
        match bank {
            0x50 => Some(self.decomp_read(rom)),
            0xC0..=0xCF | 0x40..=0x4F => Some(Self::program_byte(rom, ((bank as usize & 0x0F) << 16) | off)),
            0xD0..=0xFF => {
                let frag = self.banks[((bank >> 4) - 0xD) as usize] as u32 & 7;
                Some(Self::data_byte(rom, (frag << 20) | ((bank as u32 & 0x0F) << 16) | off as u32))
            }
            _ => None,
        }
    }

    pub fn write(&mut self, addr: u32, v: u8, sram: &mut [u8]) -> bool {
        let bank = (addr >> 16) as u8;
        let off = (addr & 0xFFFF) as usize;
        if bank & 0x40 != 0 {
            return bank == 0x50 || bank >= 0xC0 || (0x40..=0x4F).contains(&bank);
        }
        if (0x4800..=0x4842).contains(&off) {
            self.io_write(off as u16, v);
            return true;
        }
        if (0x6000..0x8000).contains(&off) {
            if self.sram_enable & 0x80 != 0 && !sram.is_empty() {
                let l = sram.len();
                sram[(off - 0x6000) % l] = v;
            }
            return true;
        }
        off >= 0x8000
    }

    // ---- decompression ----------------------------------------------------------------

    fn start_decompression(&mut self, rom: &[u8]) {
        let entry = self.dir_base.wrapping_add(self.dir_index as u32 * 4);
        let mode = Self::data_byte(rom, entry);
        let src = (Self::data_byte(rom, entry + 1) as u32) << 16
            | (Self::data_byte(rom, entry + 2) as u32) << 8
            | Self::data_byte(rom, entry + 3) as u32;
        self.decomp = Decompressor::start(mode, src, Self::data(rom));
        // $4805/6: skip that many decompressed bytes before data shows at $4800.
        for _ in 0..self.target_offset {
            self.decomp.next(Self::data(rom));
        }
        self.ready = true;
        self.decomp_active = true;
    }

    fn decomp_read(&mut self, rom: &[u8]) -> u8 {
        if !self.decomp_active {
            return 0;
        }
        let v = self.decomp.next(Self::data(rom));
        self.length = self.length.wrapping_sub(1);
        v
    }

    // ---- direct data-ROM access ----------------------------------------------------------

    fn sext16(v: u16, sign: bool) -> u32 {
        if sign { v as i16 as i32 as u32 } else { v as u32 }
    }

    fn data_offset(&self) -> u32 {
        Self::sext16(self.offset, self.mode & 0x08 != 0)
    }

    fn read_4810(&mut self, rom: &[u8]) -> u8 {
        if !self.direct_active {
            return 0;
        }
        let at = if self.mode & 0x02 != 0 { self.base.wrapping_add(self.data_offset()) } else { self.base };
        let v = Self::data_byte(rom, at & 0xFF_FFFF);
        let step = if self.mode & 0x01 != 0 { Self::sext16(self.step, self.mode & 0x04 != 0) } else { 1 };
        if self.mode & 0x10 != 0 {
            self.offset = self.offset.wrapping_add(step as u16);
        } else {
            self.base = self.base.wrapping_add(step) & 0xFF_FFFF;
        }
        v
    }

    fn read_481a(&mut self, rom: &[u8]) -> u8 {
        if !self.direct_active {
            return 0;
        }
        let v = Self::data_byte(rom, self.base.wrapping_add(self.data_offset()) & 0xFF_FFFF);
        if (self.mode >> 5) & 3 == 3 {
            self.base = self.base.wrapping_add(self.data_offset()) & 0xFF_FFFF;
        }
        v
    }

    fn offset_written(&mut self) {
        if !(self.wrote_4814 && self.wrote_4815) {
            return;
        }
        self.wrote_4814 = false;
        self.wrote_4815 = false;
        match (self.mode >> 5) & 3 {
            1 => {
                let o = self.offset as u8;
                let add = if self.mode & 0x08 != 0 { o as i8 as i32 as u32 } else { o as u32 };
                self.base = self.base.wrapping_add(add) & 0xFF_FFFF;
            }
            2 => self.base = self.base.wrapping_add(self.data_offset()) & 0xFF_FFFF,
            _ => {}
        }
    }

    // ---- maths ---------------------------------------------------------------------------

    fn multiply(&mut self) {
        self.result = if self.math_mode & 1 != 0 {
            (self.dividend as u16 as i16 as i32).wrapping_mul(self.multiplier as i16 as i32) as u32
        } else {
            (self.dividend & 0xFFFF).wrapping_mul(self.multiplier as u32)
        };
    }

    fn divide(&mut self) {
        if self.divisor == 0 {
            self.result = 0;
            self.remainder = self.dividend as u16;
            return;
        }
        if self.math_mode & 1 != 0 {
            let a = self.dividend as i32 as i64;
            let b = self.divisor as i16 as i64;
            self.result = (a / b) as u32;
            self.remainder = (a % b) as u16;
        } else {
            self.result = self.dividend / self.divisor as u32;
            self.remainder = (self.dividend % self.divisor as u32) as u16;
        }
    }

    // ---- I/O -----------------------------------------------------------------------------

    fn io_read(&mut self, reg: u16, rom: &[u8]) -> u8 {
        match reg {
            0x4800 => self.decomp_read(rom),
            0x4801 => self.dir_base as u8,
            0x4802 => (self.dir_base >> 8) as u8,
            0x4803 => (self.dir_base >> 16) as u8,
            0x4804 => self.dir_index,
            0x4805 => self.target_offset as u8,
            0x4806 => (self.target_offset >> 8) as u8,
            0x4807 => self.r4807,
            0x4808 => self.r4808,
            0x4809 => self.length as u8,
            0x480A => (self.length >> 8) as u8,
            0x480B => self.r480b,
            0x480C => (self.ready as u8) << 7,
            0x4810 => self.read_4810(rom),
            0x4811 => self.base as u8,
            0x4812 => (self.base >> 8) as u8,
            0x4813 => (self.base >> 16) as u8,
            0x4814 => self.offset as u8,
            0x4815 => (self.offset >> 8) as u8,
            0x4816 => self.step as u8,
            0x4817 => (self.step >> 8) as u8,
            0x4818 => self.mode,
            0x481A => self.read_481a(rom),
            0x4820 => self.dividend as u8,
            0x4821 => (self.dividend >> 8) as u8,
            0x4822 => (self.dividend >> 16) as u8,
            0x4823 => (self.dividend >> 24) as u8,
            0x4824 => self.multiplier as u8,
            0x4825 => (self.multiplier >> 8) as u8,
            0x4826 => self.divisor as u8,
            0x4827 => (self.divisor >> 8) as u8,
            0x4828..=0x482B => (self.result >> ((reg - 0x4828) * 8)) as u8,
            0x482C => self.remainder as u8,
            0x482D => (self.remainder >> 8) as u8,
            0x482E => self.math_mode,
            0x482F => 0x00, // never busy
            0x4830 => self.sram_enable,
            0x4831..=0x4833 => self.banks[(reg - 0x4831) as usize],
            0x4834 => self.r4834,
            0x4840..=0x4842 if self.has_rtc => self.rtc.read(reg),
            _ => 0,
        }
    }

    fn io_write(&mut self, reg: u16, v: u8) {
        if (0x4811..=0x4818).contains(&reg) {
            self.direct_active = true;
        }
        match reg {
            0x4801 => self.dir_base = (self.dir_base & 0xFFFF00) | v as u32,
            0x4802 => self.dir_base = (self.dir_base & 0xFF00FF) | (v as u32) << 8,
            0x4803 => self.dir_base = (self.dir_base & 0x00FFFF) | (v as u32) << 16,
            0x4804 => self.dir_index = v,
            0x4805 => self.target_offset = (self.target_offset & 0xFF00) | v as u16,
            0x4806 => {
                // Writing the offset's high byte starts the decompression; the status reads
                // busy until it is ready (instantly here), and the ROM is read on demand.
                self.target_offset = (self.target_offset & 0x00FF) | (v as u16) << 8;
                self.ready = false;
                self.pending_start = true;
            }
            0x4807 => self.r4807 = v,
            0x4808 => self.r4808 = v,
            0x4809 => self.length = (self.length & 0xFF00) | v as u16,
            0x480A => self.length = (self.length & 0x00FF) | (v as u16) << 8,
            0x480B => self.r480b = v,
            0x4811 => self.base = (self.base & 0xFFFF00) | v as u32,
            0x4812 => self.base = (self.base & 0xFF00FF) | (v as u32) << 8,
            0x4813 => self.base = (self.base & 0x00FFFF) | (v as u32) << 16,
            0x4814 => {
                self.offset = (self.offset & 0xFF00) | v as u16;
                self.wrote_4814 = true;
                self.offset_written();
            }
            0x4815 => {
                self.offset = (self.offset & 0x00FF) | (v as u16) << 8;
                self.wrote_4815 = true;
                self.offset_written();
            }
            0x4816 => self.step = (self.step & 0xFF00) | v as u16,
            0x4817 => self.step = (self.step & 0x00FF) | (v as u16) << 8,
            0x4818 => self.mode = v,
            0x4820 => self.dividend = (self.dividend & 0xFFFF_FF00) | v as u32,
            0x4821 => self.dividend = (self.dividend & 0xFFFF_00FF) | (v as u32) << 8,
            0x4822 => self.dividend = (self.dividend & 0xFF00_FFFF) | (v as u32) << 16,
            0x4823 => self.dividend = (self.dividend & 0x00FF_FFFF) | (v as u32) << 24,
            0x4824 => self.multiplier = (self.multiplier & 0xFF00) | v as u16,
            0x4825 => {
                self.multiplier = (self.multiplier & 0x00FF) | (v as u16) << 8;
                self.multiply();
            }
            0x4826 => self.divisor = (self.divisor & 0xFF00) | v as u16,
            0x4827 => {
                self.divisor = (self.divisor & 0x00FF) | (v as u16) << 8;
                self.divide();
            }
            0x482E => self.math_mode = v,
            0x4830 => self.sram_enable = v,
            0x4831..=0x4833 => self.banks[(reg - 0x4831) as usize] = v,
            0x4834 => self.r4834 = v,
            0x4840..=0x4842 if self.has_rtc => self.rtc.write(reg, v),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs(chip: &mut Spc7110, writes: &[(u16, u8)]) {
        for &(reg, v) in writes {
            assert!(chip.write(reg as u32, v, &mut []));
        }
    }

    fn result(chip: &mut Spc7110) -> (u32, u16) {
        let mut b = [0u8; 6];
        for (i, r) in (0x4828..=0x482D).enumerate() {
            b[i] = chip.read(r, &[], &mut []).unwrap();
        }
        (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u16::from_le_bytes([b[4], b[5]]))
    }

    #[test]
    fn multiply_unsigned_and_signed() {
        let mut c = Spc7110::new(false);
        // $FFFF * $FFFF, unsigned: the $4825 write starts it.
        regs(&mut c, &[(0x482E, 0), (0x4820, 0xFF), (0x4821, 0xFF), (0x4824, 0xFF), (0x4825, 0xFF)]);
        assert_eq!(result(&mut c).0, 0xFFFE_0001);
        // -1 * -1 and -2 * 3, signed.
        regs(&mut c, &[(0x482E, 1), (0x4824, 0xFF), (0x4825, 0xFF)]);
        assert_eq!(result(&mut c).0, 1);
        regs(&mut c, &[(0x4820, 0xFE), (0x4821, 0xFF), (0x4824, 3), (0x4825, 0)]);
        assert_eq!(result(&mut c).0, (-6i32) as u32);
        assert_eq!(c.read(0x482F, &[], &mut []), Some(0), "never busy");
    }

    #[test]
    fn divide_unsigned_signed_and_by_zero() {
        let mut c = Spc7110::new(false);
        // 1_000_000 / 7, unsigned: the $4827 write starts it.
        let n = 1_000_000u32.to_le_bytes();
        regs(&mut c, &[(0x482E, 0), (0x4820, n[0]), (0x4821, n[1]), (0x4822, n[2]), (0x4823, n[3])]);
        regs(&mut c, &[(0x4826, 7), (0x4827, 0)]);
        assert_eq!(result(&mut c), (142_857, 1));
        // -100 / 7, signed: truncates toward zero, remainder takes the dividend's sign.
        let n = (-100i32 as u32).to_le_bytes();
        regs(&mut c, &[(0x482E, 1), (0x4820, n[0]), (0x4821, n[1]), (0x4822, n[2]), (0x4823, n[3])]);
        regs(&mut c, &[(0x4826, 7), (0x4827, 0)]);
        assert_eq!(result(&mut c), ((-14i32) as u32, (-2i16) as u16));
        // Division by zero: result 0, remainder the dividend's low half.
        regs(&mut c, &[(0x482E, 0), (0x4820, 0x34), (0x4821, 0x12), (0x4826, 0), (0x4827, 0)]);
        assert_eq!(result(&mut c), (0, 0x1234));
    }

    #[test]
    fn decompression_through_the_directory() {
        // A 1 MiB program ROM, then data ROM: a directory entry (mode 0, pointer $000010) at $0,
        // the fullsnes mode 0 example stream at $10.
        let mut rom = vec![0u8; PROGRAM_SIZE + 0x100];
        rom[PROGRAM_SIZE..PROGRAM_SIZE + 4].copy_from_slice(&[0, 0, 0, 0x10]);
        let stream = decomp::tests::MODE0;
        rom[PROGRAM_SIZE + 0x10..PROGRAM_SIZE + 0x10 + stream.len()].copy_from_slice(stream);
        let mut c = Spc7110::new(false);
        assert_eq!(c.read(0x4800, &rom, &mut []), Some(0), "idle decompressor reads 0");
        // Skip 4 bytes with $4805/6; the $4806 write starts it.
        regs(&mut c, &[(0x4801, 0), (0x4802, 0), (0x4803, 0), (0x4804, 0), (0x4805, 4), (0x4806, 0)]);
        let got: Vec<u8> = (0..8).map(|_| c.read(0x4800, &rom, &mut []).unwrap()).collect();
        assert_eq!(&got, &decomp::tests::PLAIN[4..12]);
        assert_eq!(c.read(0x480C, &rom, &mut []), Some(0x80));
        // Bank $50 reads the same stream.
        assert_eq!(c.read(0x50_0000, &rom, &mut []), Some(decomp::tests::PLAIN[12]));
    }

    #[test]
    fn blank_sram_gets_the_factory_signature() {
        let mut c = Spc7110::new(false);
        let mut sram = vec![0xFFu8; 0x2000];
        regs(&mut c, &[(0x4830, 0x80)]);
        assert_eq!(c.read(0x7FF0, &[], &mut sram), Some(b'S'));
        assert_eq!(&sram[0x1FF0..], b"SPC7110 CHECK OK");
        // A loaded save is left alone.
        let mut c = Spc7110::new(false);
        let mut sram = vec![0x11u8; 0x2000];
        regs(&mut c, &[(0x4830, 0x80)]);
        assert_eq!(c.read(0x7FF0, &[], &mut sram), Some(0x11));
    }
}
