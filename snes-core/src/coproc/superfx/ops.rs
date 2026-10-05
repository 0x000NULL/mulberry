//! The GSU instruction set (fullsnes "SNES Cart GSU-n CPU MOV / ALU / JMP and Prefix
//! Opcodes"). Prefixes (ALT1/2/3, TO, WITH, FROM) set state for the next opcode; every
//! non-prefix opcode except the Bxx branches resets it. An ALT combination an opcode doesn't
//! have falls back: ALT3 -> ALT1 -> plain, ALT2 -> plain.

use super::{Gsu, sfr};

impl Gsu {
    #[inline]
    fn flag(&self, f: u16) -> bool {
        self.sfr & f != 0
    }

    #[inline]
    fn set_flag(&mut self, f: u16, on: bool) {
        if on {
            self.sfr |= f
        } else {
            self.sfr &= !f
        }
    }

    #[inline]
    fn set_sz(&mut self, v: u16) {
        self.set_flag(sfr::S, v & 0x8000 != 0);
        self.set_flag(sfr::Z, v == 0);
    }

    /// Reads a register as an instruction operand: R15 is the address of the next opcode.
    #[inline]
    fn reg(&self, n: usize) -> u16 {
        if n == 15 { self.r[15].wrapping_sub(1) } else { self.r[n] }
    }

    /// Writes a register from an instruction: R14 reloads the ROM buffer; R15 jumps (the
    /// byte already in the pipeline still executes first).
    #[inline]
    fn set_reg(&mut self, n: usize, v: u16, rom: &[u8]) {
        self.r[n] = v;
        if n == 14 {
            self.reload_rom_buffer(rom);
        }
    }

    /// Consumes the pipelined byte as an operand and refills the pipeline.
    #[inline]
    fn operand(&mut self, rom: &[u8], ram: &[u8], cycles: &mut u64) -> u8 {
        let v = self.pipe;
        let (b, c) = self.fetch(rom, ram);
        self.pipe = b;
        *cycles += c;
        v
    }

    #[inline]
    fn reset_prefix(&mut self) {
        self.sfr &= !(sfr::ALT1 | sfr::ALT2 | sfr::B);
        self.sreg = 0;
        self.dreg = 0;
    }

    fn ram_read(&mut self, ram: &[u8], addr: u16) -> u8 {
        self.ram_addr = addr;
        Gsu::ram_index(ram, self.rambr, addr).map(|i| ram[i]).unwrap_or(0)
    }

    fn ram_write(&mut self, ram: &mut [u8], addr: u16, v: u8) {
        self.ram_addr = addr;
        if let Some(i) = Gsu::ram_index(ram, self.rambr, addr) {
            ram[i] = v;
        }
    }

    /// Words at odd addresses read [addr] and [addr ^ 1] (LSB/MSB swapped).
    fn ram_read_word(&mut self, ram: &[u8], addr: u16) -> u16 {
        let lo = self.ram_read(ram, addr);
        let hi = Gsu::ram_index(ram, self.rambr, addr ^ 1).map(|i| ram[i]).unwrap_or(0);
        self.ram_addr = addr;
        u16::from_le_bytes([lo, hi])
    }

    fn ram_write_word(&mut self, ram: &mut [u8], addr: u16, v: u16) {
        self.ram_write(ram, addr, v as u8);
        if let Some(i) = Gsu::ram_index(ram, self.rambr, addr ^ 1) {
            ram[i] = (v >> 8) as u8;
        }
        self.ram_addr = addr;
    }

    /// COLOR / GETC: the high-nibble and freeze-high options of POR.
    fn set_color(&mut self, v: u8) {
        let v = if self.por & 0x04 != 0 { (v & 0xF0) | (v >> 4) } else { v };
        self.colr = if self.por & 0x08 != 0 { (self.colr & 0xF0) | (v & 0x0F) } else { v };
    }

    /// Bits per pixel of the current screen mode.
    fn bpp(&self) -> u32 {
        match self.scmr & 3 {
            0 => 2,
            1 | 2 => 4,
            _ => 8,
        }
    }

    /// RAM byte address of the plane-0/1 row holding pixel (x, y).
    fn pixel_row_addr(&self, x: u8, y: u8) -> u32 {
        let (x, y) = (x as u32, y as u32);
        let height = ((self.scmr >> 2) & 1) | ((self.scmr >> 4) & 2);
        let tile = if self.por & 0x10 != 0 || height == 3 {
            (y >> 7) * 0x200 + (x >> 7) * 0x100 + ((y >> 3) & 0xF) * 0x10 + ((x >> 3) & 0xF)
        } else {
            let rows = [0x10, 0x14, 0x18][height as usize];
            (x >> 3) * rows + (y >> 3)
        };
        (self.scbr as u32) * 0x400 + tile * self.bpp() * 8 + (y & 7) * 2
    }

    fn plot(&mut self, ram: &mut [u8]) {
        let x = self.r[1] as u8;
        let y = self.r[2] as u8;
        let bpp = self.bpp();
        let mut c = self.colr;
        if self.por & 0x02 != 0 && bpp != 8 && (x ^ y) & 1 != 0 {
            c >>= 4;
        }
        let mask = if bpp == 8 { 0xFF } else { (1u8 << bpp) - 1 };
        c &= mask;
        let opaque_bits = if bpp == 8 && self.por & 0x08 != 0 { c & 0x0F } else { c };
        if self.por & 0x01 != 0 || opaque_bits != 0 {
            let row = self.pixel_row_addr(x, y);
            let bit = 7 - (x & 7);
            for p in 0..bpp {
                let a = row + (p >> 1) * 16 + (p & 1);
                if let Some(i) = pixel_index(ram, a) {
                    if (c >> p) & 1 != 0 {
                        ram[i] |= 1 << bit;
                    } else {
                        ram[i] &= !(1 << bit);
                    }
                }
            }
        }
        self.r[1] = self.r[1].wrapping_add(1);
    }

    fn rpix(&mut self, ram: &[u8]) -> u16 {
        let x = self.r[1] as u8;
        let y = self.r[2] as u8;
        let row = self.pixel_row_addr(x, y);
        let bit = 7 - (x & 7);
        let mut c = 0u16;
        for p in 0..self.bpp() {
            let a = row + (p >> 1) * 16 + (p & 1);
            if let Some(i) = pixel_index(ram, a) {
                c |= (((ram[i] >> bit) & 1) as u16) << p;
            }
        }
        c
    }

    /// Executes the pipelined opcode; returns the GSU cycles it took.
    pub(super) fn step(&mut self, rom: &[u8], ram: &mut [u8]) -> u64 {
        let op = self.pipe;
        let (b, mut cycles) = self.fetch(rom, ram);
        self.pipe = b;
        let alt1 = self.flag(sfr::ALT1);
        let alt2 = self.flag(sfr::ALT2);
        let alt = (alt1 as u8) | ((alt2 as u8) << 1);
        let (s, d) = (self.sreg, self.dreg);
        let n = (op & 0x0F) as usize;
        let mem = self.mem_cycles();

        match op {
            // ---- prefixes ----
            0x3D => {
                self.sfr = (self.sfr & !sfr::ALT2) | sfr::ALT1;
                return cycles;
            }
            0x3E => {
                self.sfr = (self.sfr & !sfr::ALT1) | sfr::ALT2;
                return cycles;
            }
            0x3F => {
                self.sfr |= sfr::ALT1 | sfr::ALT2;
                return cycles;
            }
            0x10..=0x1F if !self.flag(sfr::B) => {
                self.dreg = n;
                return cycles;
            }
            0x20..=0x2F => {
                self.sreg = n;
                self.dreg = n;
                self.sfr |= sfr::B;
                return cycles;
            }
            0xB0..=0xBF if !self.flag(sfr::B) => {
                self.sreg = n;
                return cycles;
            }
            // ---- branches keep the prefixes ----
            0x05..=0x0F => {
                let rel = self.operand(rom, ram, &mut cycles) as i8;
                let take = match op {
                    0x05 => true,
                    0x06 => self.flag(sfr::S) == self.flag(sfr::OV),
                    0x07 => self.flag(sfr::S) != self.flag(sfr::OV),
                    0x08 => !self.flag(sfr::Z),
                    0x09 => self.flag(sfr::Z),
                    0x0A => !self.flag(sfr::S),
                    0x0B => self.flag(sfr::S),
                    0x0C => !self.flag(sfr::CY),
                    0x0D => self.flag(sfr::CY),
                    0x0E => !self.flag(sfr::OV),
                    _ => self.flag(sfr::OV),
                };
                if take {
                    let next = self.reg(15);
                    self.r[15] = next.wrapping_add(rel as u16);
                }
                return cycles;
            }
            _ => {}
        }

        // Every other opcode resets the prefixes once it's done.
        match op {
            0x00 => {
                // STOP: R15 already points two past the STOP (the pipeline fetched one).
                self.sfr &= !sfr::GO;
                self.sfr |= sfr::IRQ;
            }
            0x01 => {}
            0x02 => {
                let next = self.reg(15) & 0xFFF0;
                if self.cbr != next {
                    self.cbr = next;
                    self.cache_valid = [false; 32];
                }
            }
            0x03 => {
                let v = self.reg(s);
                let r = v >> 1;
                self.set_flag(sfr::CY, v & 1 != 0);
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x04 => {
                let v = self.reg(s);
                let r = (v << 1) | self.flag(sfr::CY) as u16;
                self.set_flag(sfr::CY, v & 0x8000 != 0);
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x10..=0x1F => {
                // MOVE Rn, Rs (after WITH Rs)
                let v = self.reg(s);
                self.set_reg(n, v, rom);
            }
            0xB0..=0xBF => {
                // MOVES Rd, Rn (after WITH Rd): flags, OV = bit 7
                let v = self.reg(n);
                self.set_sz(v);
                self.set_flag(sfr::OV, v & 0x80 != 0);
                self.set_reg(d, v, rom);
            }
            0x30..=0x3B => {
                let addr = self.reg(n);
                let v = self.reg(s);
                if alt1 {
                    self.ram_write(ram, addr, v as u8);
                    cycles += mem;
                } else {
                    self.ram_write_word(ram, addr, v);
                    cycles += 2 * mem;
                }
            }
            0x3C => {
                let v = self.r[12].wrapping_sub(1);
                self.r[12] = v;
                self.set_sz(v);
                if v != 0 {
                    self.r[15] = self.r[13];
                }
            }
            0x40..=0x4B => {
                let addr = self.reg(n);
                let v = if alt1 {
                    cycles += mem;
                    self.ram_read(ram, addr) as u16
                } else {
                    cycles += 2 * mem;
                    self.ram_read_word(ram, addr)
                };
                self.set_reg(d, v, rom);
            }
            0x4C => {
                if alt1 {
                    let v = self.rpix(ram);
                    self.set_sz(v);
                    self.set_reg(d, v, rom);
                    cycles += 20;
                } else {
                    self.plot(ram);
                }
            }
            0x4D => {
                let r = self.reg(s).rotate_left(8);
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x4E => {
                let v = self.reg(s);
                if alt1 {
                    self.por = v as u8 & 0x1F;
                } else {
                    self.set_color(v as u8);
                }
            }
            0x4F => {
                let r = !self.reg(s);
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x50..=0x5F => {
                let a = self.reg(s);
                let b = if alt2 { n as u16 } else { self.reg(n) };
                let c = if alt1 { self.flag(sfr::CY) as u32 } else { 0 };
                let r32 = a as u32 + b as u32 + c;
                let r = r32 as u16;
                self.set_flag(sfr::OV, !(a ^ b) & (a ^ r) & 0x8000 != 0);
                self.set_flag(sfr::CY, r32 > 0xFFFF);
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x60..=0x6F => {
                let a = self.reg(s);
                let (b, borrow, store) = match alt {
                    0 => (self.reg(n), 0, true),
                    1 => (self.reg(n), !self.flag(sfr::CY) as i32, true),
                    2 => (n as u16, 0, true),
                    _ => (self.reg(n), 0, false), // CMP
                };
                let r32 = a as i32 - b as i32 - borrow;
                let r = r32 as u16;
                self.set_flag(sfr::OV, (a ^ b) & (a ^ r) & 0x8000 != 0);
                self.set_flag(sfr::CY, r32 >= 0);
                self.set_sz(r);
                if store {
                    self.set_reg(d, r, rom);
                }
            }
            0x70 => {
                let r = (self.r[7] & 0xFF00) | (self.r[8] >> 8);
                self.set_flag(sfr::S, r & 0x8080 != 0);
                self.set_flag(sfr::OV, r & 0xC0C0 != 0);
                self.set_flag(sfr::CY, r & 0xE0E0 != 0);
                self.set_flag(sfr::Z, r & 0xF0F0 != 0);
                self.set_reg(d, r, rom);
            }
            0x71..=0x7F => {
                let a = self.reg(s);
                let b = if alt2 { n as u16 } else { self.reg(n) };
                let r = if alt1 { a & !b } else { a & b };
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x80..=0x8F => {
                let a = self.reg(s) as u8;
                let b = if alt2 { n as u8 } else { self.reg(n) as u8 };
                let r = if alt1 {
                    (a as u16) * (b as u16)
                } else {
                    ((a as i8 as i16) * (b as i8 as i16)) as u16
                };
                self.set_sz(r);
                self.set_reg(d, r, rom);
                cycles += if self.cfgr & 0x20 != 0 || self.clsr & 1 != 0 { 0 } else { 1 };
            }
            0x90 => {
                let v = self.reg(s);
                let addr = self.ram_addr;
                self.ram_write_word(ram, addr, v);
                cycles += 2 * mem;
            }
            0x91..=0x94 => {
                let v = self.reg(15).wrapping_add(n as u16);
                self.r[11] = v;
            }
            0x95 => {
                let r = self.reg(s) as u8 as i8 as i16 as u16;
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x96 => {
                let v = self.reg(s);
                let r = if alt1 && v == 0xFFFF { 0 } else { ((v as i16) >> 1) as u16 };
                self.set_flag(sfr::CY, v & 1 != 0);
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x97 => {
                let v = self.reg(s);
                let r = (v >> 1) | ((self.flag(sfr::CY) as u16) << 15);
                self.set_flag(sfr::CY, v & 1 != 0);
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0x98..=0x9D => {
                if alt1 {
                    // LJMP Rn: PBR = Rn, R15 = Rs, CBR = R15 & FFF0, cache emptied.
                    self.pbr = self.reg(n) as u8 & 0x7F;
                    self.r[15] = self.reg(s);
                    self.cbr = self.r[15] & 0xFFF0;
                    self.cache_valid = [false; 32];
                } else {
                    self.r[15] = self.reg(n);
                }
            }
            0x9E => {
                let r = self.reg(s) & 0xFF;
                self.set_flag(sfr::S, r & 0x80 != 0);
                self.set_flag(sfr::Z, r == 0);
                self.set_reg(d, r, rom);
            }
            0x9F => {
                let p = (self.reg(s) as i16 as i32) * (self.r[6] as i16 as i32);
                if alt1 {
                    // LMULT: Dreg:R4 = Rs * R6 (R4 written first, so Dreg = R4 keeps the MSB).
                    self.r[4] = p as u16;
                    self.set_reg(d, (p >> 16) as u16, rom);
                } else {
                    self.set_reg(d, (p >> 16) as u16, rom);
                }
                let hi = (p >> 16) as u16;
                self.set_flag(sfr::CY, p & 0x8000 != 0);
                self.set_sz(hi);
                cycles += if self.cfgr & 0x20 != 0 || self.clsr & 1 != 0 { 3 } else { 7 };
            }
            0xA0..=0xAF => {
                let k = self.operand(rom, ram, &mut cycles);
                match alt {
                    0 => self.set_reg(n, k as i8 as i16 as u16, rom),
                    2 => {
                        let v = self.reg(n);
                        self.ram_write_word(ram, (k as u16) << 1, v);
                        cycles += 2 * mem;
                    }
                    _ => {
                        let v = self.ram_read_word(ram, (k as u16) << 1);
                        self.set_reg(n, v, rom);
                        cycles += 2 * mem;
                    }
                }
            }
            0xC0 => {
                let r = self.reg(s) >> 8;
                self.set_flag(sfr::S, r & 0x80 != 0);
                self.set_flag(sfr::Z, r == 0);
                self.set_reg(d, r, rom);
            }
            0xC1..=0xCF => {
                let a = self.reg(s);
                let b = if alt2 { n as u16 } else { self.reg(n) };
                let r = if alt1 { a ^ b } else { a | b };
                self.set_sz(r);
                self.set_reg(d, r, rom);
            }
            0xD0..=0xDE => {
                let r = self.reg(n).wrapping_add(1);
                self.set_sz(r);
                self.set_reg(n, r, rom);
            }
            0xDF => match alt {
                2 => self.rambr = self.reg(s) as u8 & 1,
                3 => self.rombr = self.reg(s) as u8,
                _ => {
                    let v = self.rom_buffer;
                    self.set_color(v);
                }
            },
            0xE0..=0xEE => {
                let r = self.reg(n).wrapping_sub(1);
                self.set_sz(r);
                self.set_reg(n, r, rom);
            }
            0xEF => {
                let v = self.rom_buffer as u16;
                let src = self.reg(s);
                let r = match alt {
                    0 => v,
                    1 => (v << 8) | (src & 0xFF),
                    2 => (src & 0xFF00) | v,
                    _ => v as u8 as i8 as i16 as u16,
                };
                self.set_reg(d, r, rom);
            }
            0xF0..=0xFF => {
                let lo = self.operand(rom, ram, &mut cycles);
                let hi = self.operand(rom, ram, &mut cycles);
                let w = u16::from_le_bytes([lo, hi]);
                match alt {
                    0 => self.set_reg(n, w, rom),
                    2 => {
                        let v = self.reg(n);
                        self.ram_write_word(ram, w, v);
                        cycles += 2 * mem;
                    }
                    _ => {
                        let v = self.ram_read_word(ram, w);
                        self.set_reg(n, v, rom);
                        cycles += 2 * mem;
                    }
                }
            }
            _ => unreachable!("prefix and branch opcodes return early: {op:02X}"),
        }
        self.reset_prefix();
        cycles
    }
}

/// Game Pak RAM index of a bitmap byte (the bitmap can run past 64 KiB into bank $71).
#[inline]
fn pixel_index(ram: &[u8], addr: u32) -> Option<usize> {
    (!ram.is_empty()).then(|| addr as usize % ram.len())
}
