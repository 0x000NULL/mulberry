//! DMA / HDMA channel registers ($43x0-$43xF). The transfer engine is in `bus.rs`, which owns
//! both the A bus and the B bus.

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Channel {
    /// $43x0 DMAP: direction (bit 7), HDMA indirect (6), A-bus step (4-3), transfer mode (2-0).
    pub dmap: u8,
    /// $43x1 BBAD: B-bus address ($21xx).
    pub bbad: u8,
    /// $43x2-4 A1T / A1B: A-bus address (DMA) or HDMA table start.
    pub a1t: u16,
    pub a1b: u8,
    /// $43x5-6 DAS: byte count (DMA) or HDMA indirect address.
    pub das: u16,
    /// $43x7 DASB: HDMA indirect bank.
    pub dasb: u8,
    /// $43x8-9 A2A: HDMA current table address.
    pub a2a: u16,
    /// $43xA NTRL: HDMA line counter (bit 7 = repeat).
    pub ntrl: u8,
    /// $43xB / $43xF: unused, but read/write as plain memory.
    pub unused: u8,
    // HDMA working state
    pub hdma_do_transfer: bool,
    pub hdma_terminated: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Channel {
            dmap: 0xFF,
            bbad: 0xFF,
            a1t: 0xFFFF,
            a1b: 0xFF,
            das: 0xFFFF,
            dasb: 0xFF,
            a2a: 0xFFFF,
            ntrl: 0xFF,
            unused: 0xFF,
            hdma_do_transfer: false,
            hdma_terminated: true,
        }
    }
}

/// B-bus address offsets for each transfer mode, in transfer order.
pub fn pattern(mode: u8) -> &'static [u8] {
    match mode & 7 {
        0 => &[0],
        1 => &[0, 1],
        2 | 6 => &[0, 0],
        3 | 7 => &[0, 0, 1, 1],
        4 => &[0, 1, 2, 3],
        5 => &[0, 1, 0, 1],
        _ => unreachable!(),
    }
}

impl Channel {
    pub fn read(&self, reg: u8) -> Option<u8> {
        Some(match reg {
            0x0 => self.dmap,
            0x1 => self.bbad,
            0x2 => self.a1t as u8,
            0x3 => (self.a1t >> 8) as u8,
            0x4 => self.a1b,
            0x5 => self.das as u8,
            0x6 => (self.das >> 8) as u8,
            0x7 => self.dasb,
            0x8 => self.a2a as u8,
            0x9 => (self.a2a >> 8) as u8,
            0xA => self.ntrl,
            0xB | 0xF => self.unused,
            _ => return None,
        })
    }

    pub fn write(&mut self, reg: u8, v: u8) {
        match reg {
            0x0 => self.dmap = v,
            0x1 => self.bbad = v,
            0x2 => self.a1t = (self.a1t & 0xFF00) | v as u16,
            0x3 => self.a1t = (self.a1t & 0x00FF) | (v as u16) << 8,
            0x4 => self.a1b = v,
            0x5 => self.das = (self.das & 0xFF00) | v as u16,
            0x6 => self.das = (self.das & 0x00FF) | (v as u16) << 8,
            0x7 => self.dasb = v,
            0x8 => self.a2a = (self.a2a & 0xFF00) | v as u16,
            0x9 => self.a2a = (self.a2a & 0x00FF) | (v as u16) << 8,
            0xA => self.ntrl = v,
            0xB | 0xF => self.unused = v,
            _ => {}
        }
    }

    pub fn b_to_a(&self) -> bool {
        self.dmap & 0x80 != 0
    }

    pub fn indirect(&self) -> bool {
        self.dmap & 0x40 != 0
    }

    /// A-bus address step: +1, -1 or 0 (fixed).
    pub fn step(&self) -> i32 {
        match (self.dmap >> 3) & 3 {
            0 => 1,
            2 => -1,
            _ => 0,
        }
    }
}
