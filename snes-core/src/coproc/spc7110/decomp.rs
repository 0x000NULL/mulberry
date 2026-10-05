//! The SPC7110's data decompressor: an adaptive binary arithmetic decoder (53-state probability
//! evolution, 32 contexts) driving three output formats: mode 0 (bytes), mode 1 (2bpp tile
//! rows) and mode 2 (4bpp tile rows), with move-to-front pixel ordering. Implemented from the
//! fullsnes description ("SNES Cart SPC7110 Decompression Algorithm").

const EVOLUTION_PROB: [u8; 53] = [
    90, 37, 17, 8, 3, 1, 90, 63, 44, 32, 23, 17, 12, 9, 7, 5, 4, 3, 2, //
    90, 72, 58, 46, 38, 31, 25, 21, 17, 14, 11, 9, 8, 7, 5, 4, 4, 3, 2, //
    2, 88, 77, 67, 59, 52, 46, 41, 37, 86, 79, 71, 65, 60, 55,
];
const EVOLUTION_NEXT_LPS: [u8; 53] = [
    1, 6, 8, 10, 12, 15, 7, 19, 21, 22, 23, 25, 26, 28, 29, 31, 32, 34, 35, //
    20, 39, 40, 42, 44, 45, 46, 25, 26, 26, 27, 28, 29, 30, 31, 33, 33, 34, 35, //
    36, 39, 47, 48, 49, 50, 51, 44, 45, 47, 47, 48, 49, 50, 51,
];
const EVOLUTION_NEXT_MPS: [u8; 53] = [
    1, 2, 3, 4, 5, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 5, //
    20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, //
    5, 40, 41, 42, 43, 44, 45, 46, 24, 48, 49, 50, 51, 52, 43,
];
/// Only entries 3..14 are used.
const MODE2_CONTEXT: [u8; 15] = [0, 0, 0, 15, 17, 19, 21, 23, 25, 25, 25, 25, 25, 27, 29];

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Decompressor {
    pub mode: u8,
    /// Offset of the next compressed byte in the data ROM.
    src: u32,
    top: u32,
    /// 16-bit decoder window: high byte compared against `top`.
    val: u32,
    in_count: u32,
    out: u32,
    c: u32,
    buf_index: u32,
    pixel_order: [u8; 16],
    ctx_index: [u8; 32],
    ctx_invert: [u8; 32],
    plane1: u8,
    bitplanes: [u8; 16],
}

impl Default for Decompressor {
    fn default() -> Self {
        Decompressor {
            mode: 0,
            src: 0,
            top: 255,
            val: 0,
            in_count: 0,
            out: 0,
            c: 0,
            buf_index: 0,
            pixel_order: std::array::from_fn(|i| i as u8),
            ctx_index: [0; 32],
            ctx_invert: [0; 32],
            plane1: 0,
            bitplanes: [0; 16],
        }
    }
}

impl Decompressor {
    /// Starts a stream of `mode` at data-ROM offset `src`.
    pub fn start(mode: u8, src: u32, data: &[u8]) -> Decompressor {
        let mut d = Decompressor { mode, ..Decompressor::default() };
        d.val = (Self::byte(data, src) as u32) << 8;
        d.src = src.wrapping_add(1);
        d
    }

    #[inline]
    fn byte(data: &[u8], at: u32) -> u8 {
        if data.is_empty() { 0 } else { data[at as usize % data.len()] }
    }

    fn core(&mut self, con: usize, decoded: &mut u32, data: &[u8]) {
        *decoded = (*decoded << 1) ^ self.ctx_invert[con] as u32;
        let evl = self.ctx_index[con] as usize;
        self.top = self.top.wrapping_sub(EVOLUTION_PROB[evl] as u32);
        if (self.val >> 8) > self.top {
            // fullsnes prints "val.msb-(top-1)"; its own test vectors decode only with top+1.
            let msb = (self.val >> 8) - (self.top + 1);
            self.val = (msb << 8) | (self.val & 0xFF);
            self.top = EVOLUTION_PROB[evl] as u32 - 1;
            if self.top > 79 {
                self.ctx_invert[con] ^= 1;
            }
            *decoded ^= 1;
            self.ctx_index[con] = EVOLUTION_NEXT_LPS[evl];
        } else if self.top <= 126 {
            self.ctx_index[con] = EVOLUTION_NEXT_MPS[evl];
        }
        while self.top <= 126 {
            if self.in_count == 0 {
                self.val = (self.val & 0xFF00) | Self::byte(data, self.src) as u32;
                self.src = self.src.wrapping_add(1);
                self.in_count = 8;
            }
            self.top = (self.top << 1) + 1;
            self.val = (self.val << 1) & 0xFFFF;
            self.in_count -= 1;
        }
    }

    fn get_con(a: u32, b: u32, c: u32) -> u32 {
        if a == b && b == c {
            0
        } else if a == b {
            1
        } else if b == c {
            2
        } else if a == c {
            3
        } else {
            4
        }
    }

    fn pixel_order(&mut self, a: u32, b: u32, shift: u32, decoded: u32) {
        mtf(&mut self.pixel_order, a as u8);
        let mut real = self.pixel_order;
        mtf(&mut real, self.c as u8);
        mtf(&mut real, b as u8);
        mtf(&mut real, a as u8);
        self.out = (self.out << shift).wrapping_add(real[decoded as usize] as u32);
        self.c = b;
    }

    /// The next decompressed byte.
    pub fn next(&mut self, data: &[u8]) -> u8 {
        match self.mode {
            0 => self.next_mode0(data),
            1 => self.next_mode1(data),
            _ => self.next_mode2(data),
        }
    }

    fn next_mode0(&mut self, data: &[u8]) -> u8 {
        for base in [0usize, 15] {
            let mut decoded = 0u32;
            self.core(base, &mut decoded, data);
            let con = base + 1 + decoded as usize;
            self.core(con, &mut decoded, data);
            let con = base + 3 + decoded as usize;
            self.core(con, &mut decoded, data);
            let con = base + 7 + decoded as usize;
            self.core(con, &mut decoded, data);
            self.out = (self.out << 4) ^ (((self.out >> 12) ^ decoded) & 0xF);
        }
        self.out as u8
    }

    fn next_mode1(&mut self, data: &[u8]) -> u8 {
        let v = if self.buf_index & 1 == 0 {
            for _ in 0..8 {
                let a = (self.out >> 2) & 3;
                let b = (self.out >> 14) & 3;
                let mut decoded = 0u32;
                let mut con = Self::get_con(a, b, self.c) as usize;
                self.core(con, &mut decoded, data);
                con = con * 2 + 5 + decoded as usize;
                self.core(con, &mut decoded, data);
                self.pixel_order(a, b, 2, decoded);
            }
            let o = self.out;
            let mut p0 = 0u8;
            let mut p1 = 0u8;
            for i in 0..8 {
                p0 |= (((o >> (15 - 2 * i)) & 1) as u8) << (7 - i);
                p1 |= (((o >> (14 - 2 * i)) & 1) as u8) << (7 - i);
            }
            self.plane1 = p1;
            p0
        } else {
            self.plane1
        };
        self.buf_index = self.buf_index.wrapping_add(1);
        v
    }

    fn next_mode2(&mut self, data: &[u8]) -> u8 {
        let v = if self.buf_index & 0x11 == 0 {
            for _ in 0..8 {
                let a = self.out & 0xF;
                let b = (self.out >> 28) & 0xF;
                let mut decoded = 0u32;
                self.core(0, &mut decoded, data);
                let con = decoded as usize + 1;
                self.core(con, &mut decoded, data);
                let con = if con == 2 {
                    decoded as usize + 11
                } else {
                    Self::get_con(a, b, self.c) as usize + 3 + decoded as usize * 5
                };
                self.core(con, &mut decoded, data);
                let con = MODE2_CONTEXT[con] as usize + (decoded & 1) as usize;
                self.core(con, &mut decoded, data);
                self.pixel_order(a, b, 4, decoded);
            }
            let o = self.out;
            let mut p = [0u8; 4];
            for i in 0..8 {
                for (k, pk) in p.iter_mut().enumerate() {
                    *pk |= (((o >> (31 - 4 * i - k as u32)) & 1) as u8) << (7 - i);
                }
            }
            let bi = (self.buf_index & 0xF) as usize;
            self.bitplanes[bi] = p[2];
            self.bitplanes[(bi + 1) & 0xF] = p[3];
            self.plane1 = p[1];
            p[0]
        } else if self.buf_index & 0x10 == 0 {
            self.plane1
        } else {
            self.bitplanes[(self.buf_index & 0xF) as usize]
        };
        self.buf_index = self.buf_index.wrapping_add(1);
        v
    }
}

/// Move-to-front: `x` goes to slot 0 and the entries before its old slot shift down by one.
fn mtf(order: &mut [u8; 16], x: u8) {
    let mut carry = x;
    for slot in order.iter_mut() {
        std::mem::swap(&mut carry, slot);
        if carry == x {
            break;
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::coproc::spc7110) const PLAIN: &[u8; 64] = b"Test123.ABCDABCDAAAAAAAAaaaabbbbccccdddd7654321076543210.Test123";

    /// The fullsnes mode 0 example.
    pub(in crate::coproc::spc7110) const MODE0: &[u8] = &[
        0x68, 0x91, 0x36, 0x15, 0xF8, 0xBF, 0x42, 0x35, 0x2F, 0x67, 0x3D, 0xB7, 0xAA, 0x05, 0xB4, 0xF7, 0x70,
        0x7A, 0x26, 0x20, 0xEA, 0x58, 0x2C, 0x09, 0x61, 0x00, 0xC5, 0x00, 0x8C, 0x6F, 0xFF, 0xD1, 0x42, 0x9D,
        0xEE, 0x7F, 0x72, 0x87, 0xDF, 0xD6, 0x5F, 0x92, 0x65, 0x00, 0x00,
    ];

    fn run(mode: u8, comp: &[u8]) -> Vec<u8> {
        let mut d = Decompressor::start(mode, 0, comp);
        (0..64).map(|_| d.next(comp)).collect()
    }

    #[test]
    fn fullsnes_vectors() {
        let m0 = MODE0;
        let m1 = [
            0x4B, 0xF6, 0x80, 0x1E, 0x3A, 0x4C, 0x42, 0x6C, 0xDA, 0x16, 0x0F, 0xC6, 0x44, 0xED, 0x64, 0x10, 0x77,
            0xAF, 0x50, 0x00, 0x05, 0xC0, 0x01, 0x27, 0x22, 0xB0, 0x83, 0x51, 0x05, 0x32, 0x4A, 0x1E, 0x74, 0x93,
            0x08, 0x76, 0x07, 0xE5, 0x32, 0x12, 0xB4, 0x99, 0x9E, 0x55, 0xA3, 0xF8, 0x00,
        ];
        let m2 = [
            0x13, 0xB3, 0x27, 0xA6, 0xF4, 0x5C, 0xD8, 0xED, 0x6C, 0x6D, 0xF8, 0x76, 0x80, 0xA7, 0x87, 0x20, 0x39,
            0x4B, 0x37, 0x1A, 0xCC, 0x3F, 0xE4, 0x3D, 0xBE, 0x65, 0x2D, 0x89, 0x7E, 0x0B, 0x0A, 0xD3, 0x46, 0xD5,
            0x0C, 0x1F, 0xD3, 0x81, 0xF3, 0xAD, 0xDD, 0xE8, 0x5C, 0xC0, 0xBD, 0x62, 0xAA, 0xCB, 0xF8, 0xB5, 0x38,
            0x00,
        ];
        assert_eq!(String::from_utf8_lossy(&run(0, m0)), String::from_utf8_lossy(PLAIN), "mode 0");
        assert_eq!(String::from_utf8_lossy(&run(1, &m1)), String::from_utf8_lossy(PLAIN), "mode 1");
        assert_eq!(String::from_utf8_lossy(&run(2, &m2)), String::from_utf8_lossy(PLAIN), "mode 2");
    }
}
