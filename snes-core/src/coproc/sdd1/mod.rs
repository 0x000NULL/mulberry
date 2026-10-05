//! S-DD1 (Star Ocean, Street Fighter Alpha 2): ROM banking plus a data decompressor that sits
//! in the DMA path. A DMA from cartridge ROM on a channel enabled in both $4800 and $4801 gets
//! decompressed bytes, streamed from the compressed data at the DMA's start address, instead of
//! the ROM's raw bytes; $4801's bit clears when that DMA ends. LLE (the chip has no program
//! ROM), clean-room from fullsnes "SNES Cart S-DD1" and its "Decompression Algorithm" section.
//!
//! Memory map: $00-$3F/$80-$BF:8000-FFFF the first 2 MiB LoROM-style; $C0-$FF four 1 MiB
//! windows (HiROM-style) banked by $4804-$4807; registers at $4800-$4807. SRAM (Star Ocean's
//! 8 KiB) stays on the board's page table.

#[cfg(test)]
mod tests;

/// The decompressor, as fullsnes specifies it (`decompress_init` / `decompress_byte`).
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Decompressor {
    /// Next compressed byte (a CPU bus address, read through the S-DD1's map).
    src: u32,
    input: u16,
    valid_bits: i32,
    num_planes: u8,
    high_context_bits: u16,
    low_context_bits: u16,
    bit_ctr: [u8; 8],
    prev_bits: [u16; 8],
    context_states: [u8; 32],
    context_mps: [u8; 32],
    plane: u8,
    yloc: u8,
    raw: u8,
}

const EVOLUTION_CODE_SIZE: [u8; 33] = [
    0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, //
    4, 4, 5, 5, 6, 6, 7, 7, 0, 1, 2, 3, 4, 5, 6, 7,
];
const EVOLUTION_MPS_NEXT: [u8; 33] = [
    25, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, //
    18, 19, 20, 21, 22, 23, 24, 24, 26, 27, 28, 29, 30, 31, 32, 24,
];
const EVOLUTION_LPS_NEXT: [u8; 33] = [
    25, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, //
    16, 17, 18, 19, 20, 21, 22, 23, 1, 2, 4, 8, 12, 16, 18, 22,
];
const RUN_TABLE: [u8; 128] = [
    128, 64, 96, 32, 112, 48, 80, 16, 120, 56, 88, 24, 104, 40, 72, 8, //
    124, 60, 92, 28, 108, 44, 76, 12, 116, 52, 84, 20, 100, 36, 68, 4, //
    126, 62, 94, 30, 110, 46, 78, 14, 118, 54, 86, 22, 102, 38, 70, 6, //
    122, 58, 90, 26, 106, 42, 74, 10, 114, 50, 82, 18, 98, 34, 66, 2, //
    127, 63, 95, 31, 111, 47, 79, 15, 119, 55, 87, 23, 103, 39, 71, 7, //
    123, 59, 91, 27, 107, 43, 75, 11, 115, 51, 83, 19, 99, 35, 67, 3, //
    125, 61, 93, 29, 109, 45, 77, 13, 117, 53, 85, 21, 101, 37, 69, 5, //
    121, 57, 89, 25, 105, 41, 73, 9, 113, 49, 81, 17, 97, 33, 65, 1,
];

impl Decompressor {
    /// `decompress_init(src)`. `byte` reads the compressed stream at a bus address.
    pub fn init(&mut self, src: u32, byte: &mut impl FnMut(u32) -> u8) {
        let b0 = byte(src);
        let b1 = byte(src.wrapping_add(1) & 0xFF_FFFF);
        self.src = src.wrapping_add(2) & 0xFF_FFFF;
        self.num_planes = match b0 & 0xC0 {
            0x00 => 2,
            0x40 => 8,
            0x80 => 4,
            _ => 0,
        };
        (self.high_context_bits, self.low_context_bits) = match b0 & 0x30 {
            0x00 => (0x01C0, 0x0001),
            0x10 => (0x0180, 0x0001),
            0x20 => (0x00C0, 0x0001),
            _ => (0x0180, 0x0003),
        };
        // The header's low nibble is data: fullsnes's (b0 SHL 11) OR (b1 SHL 3), 16 bits wide.
        self.input = ((b0 as u16) << 11) | ((b1 as u16) << 3);
        self.valid_bits = 5;
        self.bit_ctr = [0; 8];
        self.prev_bits = [0; 8];
        self.context_states = [0; 32];
        self.context_mps = [0; 32];
        self.plane = 0;
        self.yloc = 0;
        self.raw = 0;
    }

    /// `decompress_byte`: the next output byte.
    pub fn next_byte(&mut self, byte: &mut impl FnMut(u32) -> u8) -> u8 {
        if self.num_planes == 0 {
            for plane in 0..8 {
                self.get_bit(plane, byte);
            }
            return self.raw;
        }
        let p = self.plane;
        if p & 1 == 0 {
            for _ in 0..8 {
                self.get_bit(p, byte);
                self.get_bit(p + 1, byte);
            }
            self.plane = p + 1;
            self.prev_bits[p as usize] as u8
        } else {
            let out = self.prev_bits[p as usize] as u8;
            self.plane = p - 1;
            self.yloc += 1;
            if self.yloc == 8 {
                self.yloc = 0;
                self.plane = (self.plane + 2) & (self.num_planes - 1);
            }
            out
        }
    }

    fn get_bit(&mut self, plane: u8, byte: &mut impl FnMut(u32) -> u8) {
        let prev = self.prev_bits[plane as usize];
        let context = ((plane as u16 & 1) << 4)
            | ((prev & self.high_context_bits) >> 5)
            | (prev & self.low_context_bits);
        let pbit = self.prob_get_bit(context as usize, byte);
        self.prev_bits[plane as usize] = (prev << 1).wrapping_add(pbit as u16);
        if self.num_planes == 0 {
            self.raw = (self.raw >> 1) | (pbit << 7);
        }
    }

    fn prob_get_bit(&mut self, context: usize, byte: &mut impl FnMut(u32) -> u8) -> u8 {
        let state = self.context_states[context] as usize;
        let code_size = EVOLUTION_CODE_SIZE[state] as usize;
        if self.bit_ctr[code_size] & 0x7F == 0 {
            self.bit_ctr[code_size] = self.get_codeword(code_size as u32, byte);
        }
        let mut pbit = self.context_mps[context];
        self.bit_ctr[code_size] = self.bit_ctr[code_size].wrapping_sub(1);
        if self.bit_ctr[code_size] == 0x00 {
            self.context_states[context] = EVOLUTION_LPS_NEXT[state];
            pbit ^= 1;
            if state < 2 {
                self.context_mps[context] = pbit;
            }
        } else if self.bit_ctr[code_size] == 0x80 {
            self.context_states[context] = EVOLUTION_MPS_NEXT[state];
        }
        pbit
    }

    fn get_codeword(&mut self, code_size: u32, byte: &mut impl FnMut(u32) -> u8) -> u8 {
        if self.valid_bits == 0 {
            self.input |= byte(self.src) as u16;
            self.src = self.src.wrapping_add(1) & 0xFF_FFFF;
            self.valid_bits = 8;
        }
        self.input <<= 1;
        self.valid_bits -= 1;
        if self.input & 0x8000 == 0 {
            // 8-bit register: code_size 7 wraps to 0x00, a 128-symbol MPS run like 0x100 would be.
            return 0x80u8.wrapping_add(1u8 << code_size);
        }
        let tmp = ((self.input >> 8) & 0x7F) | (0x7F >> code_size);
        self.input = self.input.wrapping_shl(code_size);
        self.valid_bits -= code_size as i32;
        if self.valid_bits < 0 {
            self.input |= (byte(self.src) as u16) << (-self.valid_bits);
            self.src = self.src.wrapping_add(1) & 0xFF_FFFF;
            self.valid_bits += 8;
        }
        RUN_TABLE[tmp as usize]
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Sdd1 {
    /// $4800: channels allowed to decompress (unchanged after DMA).
    dma_enable1: u8,
    /// $4801: channels that decompress their next DMA (cleared when it ends).
    dma_enable2: u8,
    /// $4802/$4803: written by Star Ocean (0), meaning unknown.
    unknown: [u8; 2],
    /// $4804-$4807: 1 MiB ROM bank for $C0-$CF .. $F0-$FF.
    banks: [u8; 4],
    /// The general-purpose DMA channel whose A-bus read is in progress (set by the bus).
    dma_channel: Option<u8>,
    /// A decompression stream is running for the current DMA.
    streaming: bool,
    dec: Decompressor,
}

impl Default for Sdd1 {
    fn default() -> Self {
        Sdd1::new()
    }
}

impl Sdd1 {
    pub fn new() -> Sdd1 {
        Sdd1 {
            dma_enable1: 0,
            dma_enable2: 0,
            unknown: [0; 2],
            banks: [0, 1, 2, 3],
            dma_channel: None,
            streaming: false,
            dec: Decompressor::default(),
        }
    }

    pub fn reset(&mut self) {
        *self = Sdd1::new();
    }

    /// The ROM offset of a CPU address under the S-DD1's map, if it maps ROM.
    fn rom_offset(&self, addr: u32) -> Option<usize> {
        let bank = (addr >> 16) as u8;
        let off = addr & 0xFFFF;
        if bank >= 0xC0 {
            let b = self.banks[((bank >> 4) & 3) as usize] as u32 & 0x0F;
            return Some((b << 20 | ((bank as u32 & 0x0F) << 16) | off) as usize);
        }
        if bank & 0x40 == 0 && off >= 0x8000 {
            return Some((((bank as u32 & 0x3F) << 15) | (off & 0x7FFF)) as usize);
        }
        None
    }

    fn rom_byte(&self, addr: u32, rom: &[u8]) -> u8 {
        match self.rom_offset(addr) {
            Some(o) if !rom.is_empty() => rom[crate::cart::mirror(o as u32, rom.len() as u32) as usize],
            _ => 0,
        }
    }

    fn is_reg(addr: u32) -> Option<u16> {
        let bank = (addr >> 16) as u8;
        let off = (addr & 0xFFFF) as u16;
        (bank & 0x40 == 0 && (0x4800..=0x4807).contains(&off)).then_some(off)
    }

    pub fn read(&mut self, addr: u32, rom: &[u8]) -> Option<u8> {
        if let Some(reg) = Self::is_reg(addr) {
            return Some(match reg {
                0x4800 => self.dma_enable1,
                0x4801 => self.dma_enable2,
                0x4802 | 0x4803 => self.unknown[(reg - 0x4802) as usize],
                _ => self.banks[(reg - 0x4804) as usize],
            });
        }
        if let Some(ch) = self.dma_channel
            && (self.dma_enable1 & self.dma_enable2) & (1 << ch) != 0
            && self.rom_offset(addr).is_some()
        {
            // The DMA reads decompressed data, starting from the stream at its first address.
            let mut dec = std::mem::take(&mut self.dec);
            let v = {
                let this = &*self;
                let mut fetch = |a: u32| this.rom_byte(a, rom);
                if !this.streaming {
                    dec.init(addr, &mut fetch);
                }
                dec.next_byte(&mut fetch)
            };
            self.dec = dec;
            self.streaming = true;
            return Some(v);
        }
        self.rom_offset(addr).map(|_| self.rom_byte(addr, rom))
    }

    pub fn write(&mut self, addr: u32, value: u8) -> bool {
        let Some(reg) = Self::is_reg(addr) else {
            return false;
        };
        match reg {
            0x4800 => self.dma_enable1 = value,
            0x4801 => self.dma_enable2 = value,
            0x4802 | 0x4803 => self.unknown[(reg - 0x4802) as usize] = value,
            _ => self.banks[(reg - 0x4804) as usize] = value,
        }
        true
    }

    /// The bus is about to read (`Some(ch)`) or has finished reading (`None`) a byte for
    /// general-purpose DMA channel `ch`.
    pub fn set_dma(&mut self, channel: Option<u8>) {
        self.dma_channel = channel;
    }

    /// A general-purpose DMA on channel `ch` ended: its $4801 enable clears and the stream stops.
    pub fn dma_end(&mut self, ch: u8) {
        self.dma_enable2 &= !(1 << ch);
        self.streaming = false;
        self.dma_channel = None;
    }
}
