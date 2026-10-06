//! The S-PPU pair (5C77 PPU1 + 5C78 PPU2): registers $2100-$213F, VRAM / OAM / CGRAM, and a
//! per-scanline renderer (`render.rs`).
//!
//! The renderer draws a whole line at once from the register state at the line's start
//! (`timing::RENDER_H`), which covers writes made during the previous H-blank, HDMA included.
//! Everything it needs is read through `&Ppu`, so a per-dot renderer can replace it later
//! without touching the register side.

mod render;
#[cfg(test)]
mod tests;

use crate::cart::Region;

pub const MAX_WIDTH: usize = 512;
pub const MAX_HEIGHT: usize = 478;

#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Bg {
    /// BGnSC: tilemap word address and size (bit 0: 64 wide, bit 1: 64 tall).
    pub map_base: u16,
    pub map_size: u8,
    /// BGnNBA: character data word address.
    pub chr_base: u16,
    pub hofs: u16,
    pub vofs: u16,
}

#[derive(Clone)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Ppu {
    #[cfg_attr(feature = "savestate", serde(with = "serde_big"))]
    pub vram: Vec<u16>,
    pub oam: Vec<u8>,
    pub cgram: Vec<u16>,

    // $2100
    pub forced_blank: bool,
    pub brightness: u8,
    // $2101
    pub obsel: u8,
    // OAM address
    pub oam_addr_reload: u16,
    pub oam_priority: bool,
    pub oam_addr: u16,
    oam_latch: u8,
    // $2105-$2106
    pub bgmode: u8,
    pub mosaic: u8,
    pub bg: [Bg; 4],
    bg_ofs_latch: u8,
    bg_hofs_latch: u8,
    // VRAM port
    pub vmain: u8,
    pub vram_addr: u16,
    vram_prefetch: u16,
    // Mode 7
    pub m7sel: u8,
    pub m7: [i16; 4],
    pub m7x: i16,
    pub m7y: i16,
    pub m7hofs: i16,
    pub m7vofs: i16,
    m7_latch: u8,
    // CGRAM port
    pub cg_addr: u8,
    cg_high: bool,
    cg_latch: u8,
    // Windows
    pub w12sel: u8,
    pub w34sel: u8,
    pub wobjsel: u8,
    pub wh: [u8; 4],
    pub wbglog: u8,
    pub wobjlog: u8,
    pub tm: u8,
    pub ts: u8,
    pub tmw: u8,
    pub tsw: u8,
    // Colour math
    pub cgwsel: u8,
    pub cgadsub: u8,
    /// Fixed colour, BGR555.
    pub fixed: u16,
    pub setini: u8,

    // Status / counters
    pub time_over: bool,
    pub range_over: bool,
    pub field: bool,
    pub counter_latched: bool,
    pub oph: u16,
    pub opv: u16,
    oph_high: bool,
    opv_high: bool,
    ppu1_mdr: u8,
    ppu2_mdr: u8,
    pub region: Region,

    /// Set by the bus: true during V-blank (VRAM/OAM/CGRAM accessible).
    pub in_vblank: bool,

    // Output
    /// The frame being drawn: 512 pixels per row (lo-res pixels doubled), 478 rows.
    #[cfg_attr(feature = "savestate", serde(skip, default = "blank_frame"))]
    pub frame: Vec<u16>,
    /// The row drawn last and its colours before brightness, so an INIDISP write later in the
    /// same line can re-shade the rest of it (`inidisp_mid_line`).
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub(crate) raw_row: Option<usize>,
    #[cfg_attr(feature = "savestate", serde(skip, default = "blank_line"))]
    pub(crate) raw_line: Vec<u16>,
    /// The last finished frame, rows packed at `frame_width`.
    #[cfg_attr(feature = "savestate", serde(skip, default = "blank_frame"))]
    pub out: Vec<u16>,
    /// Width and height of the frame being drawn / last finished frame.
    pub hires_frame: bool,
    pub frame_width: usize,
    pub frame_height: usize,
    /// Mosaic: the line the current vertical mosaic block started on.
    pub(crate) mosaic_start: u32,
    /// The line the frame's overscan setting was sampled on (224 or 239 visible lines).
    pub overscan: bool,
}

fn blank_line() -> Vec<u16> {
    vec![0; MAX_WIDTH]
}

fn blank_frame() -> Vec<u16> {
    vec![0; MAX_WIDTH * MAX_HEIGHT]
}

#[cfg(feature = "savestate")]
mod serde_big {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    pub fn serialize<S: Serializer>(v: &[u16], s: S) -> Result<S::Ok, S::Error> {
        v.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u16>, D::Error> {
        Vec::<u16>::deserialize(d)
    }
}

impl Ppu {
    pub fn new(region: Region) -> Ppu {
        Ppu {
            vram: vec![0; 0x8000],
            oam: vec![0; 544],
            cgram: vec![0; 256],
            forced_blank: true,
            brightness: 0,
            obsel: 0,
            oam_addr_reload: 0,
            oam_priority: false,
            oam_addr: 0,
            oam_latch: 0,
            bgmode: 0,
            mosaic: 0,
            bg: [Bg::default(); 4],
            bg_ofs_latch: 0,
            bg_hofs_latch: 0,
            vmain: 0x80,
            vram_addr: 0,
            vram_prefetch: 0,
            m7sel: 0,
            m7: [0; 4],
            m7x: 0,
            m7y: 0,
            m7hofs: 0,
            m7vofs: 0,
            m7_latch: 0,
            cg_addr: 0,
            cg_high: false,
            cg_latch: 0,
            w12sel: 0,
            w34sel: 0,
            wobjsel: 0,
            wh: [0; 4],
            wbglog: 0,
            wobjlog: 0,
            tm: 0,
            ts: 0,
            tmw: 0,
            tsw: 0,
            cgwsel: 0,
            cgadsub: 0,
            fixed: 0,
            setini: 0,
            time_over: false,
            range_over: false,
            field: false,
            counter_latched: false,
            oph: 0,
            opv: 0,
            oph_high: false,
            opv_high: false,
            ppu1_mdr: 0,
            ppu2_mdr: 0,
            region,
            in_vblank: false,
            frame: blank_frame(),
            out: blank_frame(),
            hires_frame: false,
            frame_width: 256,
            frame_height: 224,
            mosaic_start: 1,
            overscan: false,
            raw_row: None,
            raw_line: blank_line(),
        }
    }

    pub fn interlace(&self) -> bool {
        self.setini & 0x01 != 0
    }

    pub fn overscan_setting(&self) -> bool {
        self.setini & 0x04 != 0
    }

    /// True while the CPU may not touch VRAM: active display without forced blank.
    fn vram_locked(&self) -> bool {
        !self.forced_blank && !self.in_vblank
    }

    /// VRAM word address after the VMAIN remap.
    fn vram_remapped(&self) -> u16 {
        let a = self.vram_addr;
        let a = match (self.vmain >> 2) & 3 {
            0 => a,
            1 => (a & 0xFF00) | ((a & 0x001F) << 3) | ((a >> 5) & 7),
            2 => (a & 0xFE00) | ((a & 0x003F) << 3) | ((a >> 6) & 7),
            _ => (a & 0xFC00) | ((a & 0x007F) << 3) | ((a >> 7) & 7),
        };
        a & 0x7FFF
    }

    fn vram_step(&self) -> u16 {
        match self.vmain & 3 {
            0 => 1,
            1 => 32,
            _ => 128,
        }
    }

    fn vram_increment(&mut self) {
        self.vram_addr = self.vram_addr.wrapping_add(self.vram_step());
    }

    fn vram_refill(&mut self) {
        self.vram_prefetch = self.vram[self.vram_remapped() as usize];
    }

    /// The V-blank OAM address reload (when not in forced blank).
    pub fn reload_oam_addr(&mut self) {
        self.oam_addr = self.oam_addr_reload << 1;
    }

    /// Latches the H/V counters (the $2137 read or a WRIO bit-7 falling edge).
    pub fn latch_counters(&mut self, dot: u32, v: u32) {
        self.oph = dot as u16;
        self.opv = v as u16;
        self.counter_latched = true;
    }

    /// CPU write to $21xx (`reg` = low byte).
    pub fn write(&mut self, reg: u8, v: u8) {
        match reg {
            0x00 => {
                if self.forced_blank && v & 0x80 == 0 && self.in_vblank {
                    // Leaving forced blank during V-blank doesn't reload the OAM address.
                }
                self.forced_blank = v & 0x80 != 0;
                self.brightness = v & 0x0F;
            }
            0x01 => self.obsel = v,
            0x02 => {
                self.oam_addr_reload = (self.oam_addr_reload & 0x100) | v as u16;
                self.reload_oam_addr();
            }
            0x03 => {
                self.oam_addr_reload = (self.oam_addr_reload & 0xFF) | ((v as u16 & 1) << 8);
                self.oam_priority = v & 0x80 != 0;
                self.reload_oam_addr();
            }
            0x04 => self.oam_write(v),
            0x05 => self.bgmode = v,
            0x06 => self.mosaic = v,
            0x07..=0x0A => {
                let b = &mut self.bg[(reg - 0x07) as usize];
                b.map_base = ((v as u16) & 0xFC) << 8;
                b.map_size = v & 3;
            }
            0x0B => {
                self.bg[0].chr_base = ((v as u16) & 0x0F) << 12;
                self.bg[1].chr_base = ((v as u16) >> 4) << 12;
            }
            0x0C => {
                self.bg[2].chr_base = ((v as u16) & 0x0F) << 12;
                self.bg[3].chr_base = ((v as u16) >> 4) << 12;
            }
            0x0D | 0x0F | 0x11 | 0x13 => {
                let i = ((reg - 0x0D) / 2) as usize;
                let b = &mut self.bg[i];
                b.hofs = (((v as u16) << 8) | (self.bg_ofs_latch as u16 & !7) | (self.bg_hofs_latch as u16 & 7))
                    & 0x3FF;
                self.bg_ofs_latch = v;
                self.bg_hofs_latch = v;
                if reg == 0x0D {
                    self.m7hofs = sign13(((v as u16) << 8) | self.m7_latch as u16);
                    self.m7_latch = v;
                }
            }
            0x0E | 0x10 | 0x12 | 0x14 => {
                let i = ((reg - 0x0E) / 2) as usize;
                self.bg[i].vofs = (((v as u16) << 8) | self.bg_ofs_latch as u16) & 0x3FF;
                self.bg_ofs_latch = v;
                if reg == 0x0E {
                    self.m7vofs = sign13(((v as u16) << 8) | self.m7_latch as u16);
                    self.m7_latch = v;
                }
            }
            0x15 => self.vmain = v,
            0x16 => {
                self.vram_addr = (self.vram_addr & 0xFF00) | v as u16;
                self.vram_refill();
            }
            0x17 => {
                self.vram_addr = (self.vram_addr & 0x00FF) | (v as u16) << 8;
                self.vram_refill();
            }
            0x18 => {
                if !self.vram_locked() {
                    let a = self.vram_remapped() as usize;
                    self.vram[a] = (self.vram[a] & 0xFF00) | v as u16;
                }
                if self.vmain & 0x80 == 0 {
                    self.vram_increment();
                }
            }
            0x19 => {
                if !self.vram_locked() {
                    let a = self.vram_remapped() as usize;
                    self.vram[a] = (self.vram[a] & 0x00FF) | (v as u16) << 8;
                }
                if self.vmain & 0x80 != 0 {
                    self.vram_increment();
                }
            }
            0x1A => self.m7sel = v,
            0x1B..=0x1E => {
                self.m7[(reg - 0x1B) as usize] = (((v as u16) << 8) | self.m7_latch as u16) as i16;
                self.m7_latch = v;
            }
            0x1F => {
                self.m7x = sign13(((v as u16) << 8) | self.m7_latch as u16);
                self.m7_latch = v;
            }
            0x20 => {
                self.m7y = sign13(((v as u16) << 8) | self.m7_latch as u16);
                self.m7_latch = v;
            }
            0x21 => {
                self.cg_addr = v;
                self.cg_high = false;
            }
            0x22 => {
                if !self.cg_high {
                    self.cg_latch = v;
                } else {
                    self.cgram[self.cg_addr as usize] = (((v as u16) & 0x7F) << 8) | self.cg_latch as u16;
                    self.cg_addr = self.cg_addr.wrapping_add(1);
                }
                self.cg_high = !self.cg_high;
            }
            0x23 => self.w12sel = v,
            0x24 => self.w34sel = v,
            0x25 => self.wobjsel = v,
            0x26..=0x29 => self.wh[(reg - 0x26) as usize] = v,
            0x2A => self.wbglog = v,
            0x2B => self.wobjlog = v,
            0x2C => self.tm = v,
            0x2D => self.ts = v,
            0x2E => self.tmw = v,
            0x2F => self.tsw = v,
            0x30 => self.cgwsel = v,
            0x31 => self.cgadsub = v,
            0x32 => {
                let i = (v & 0x1F) as u16;
                if v & 0x20 != 0 {
                    self.fixed = (self.fixed & !0x001F) | i;
                }
                if v & 0x40 != 0 {
                    self.fixed = (self.fixed & !0x03E0) | (i << 5);
                }
                if v & 0x80 != 0 {
                    self.fixed = (self.fixed & !0x7C00) | (i << 10);
                }
            }
            0x33 => self.setini = v,
            _ => {}
        }
    }

    fn oam_write(&mut self, v: u8) {
        let a = self.oam_addr & 0x3FF;
        if a >= 0x200 {
            self.oam[0x200 | (a as usize & 0x1F)] = v;
        } else if a & 1 == 0 {
            self.oam_latch = v;
        } else {
            self.oam[a as usize - 1] = self.oam_latch;
            self.oam[a as usize] = v;
        }
        self.oam_addr = (self.oam_addr + 1) & 0x3FF;
    }

    /// CPU read from $21xx. `mdr` is the CPU's open bus, returned for write-only registers.
    pub fn read(&mut self, reg: u8, mdr: u8) -> u8 {
        match reg {
            0x34..=0x36 => {
                let product = self.m7[0] as i32 * ((self.m7[1] >> 8) as i32);
                let v = (product >> ((reg - 0x34) * 8)) as u8;
                self.ppu1_mdr = v;
                v
            }
            0x38 => {
                let a = self.oam_addr & 0x3FF;
                let v = if a >= 0x200 { self.oam[0x200 | (a as usize & 0x1F)] } else { self.oam[a as usize] };
                self.oam_addr = (self.oam_addr + 1) & 0x3FF;
                self.ppu1_mdr = v;
                v
            }
            0x39 => {
                let v = self.vram_prefetch as u8;
                if self.vmain & 0x80 == 0 {
                    self.vram_refill();
                    self.vram_increment();
                }
                self.ppu1_mdr = v;
                v
            }
            0x3A => {
                let v = (self.vram_prefetch >> 8) as u8;
                if self.vmain & 0x80 != 0 {
                    self.vram_refill();
                    self.vram_increment();
                }
                self.ppu1_mdr = v;
                v
            }
            0x3B => {
                let w = self.cgram[self.cg_addr as usize];
                let v = if !self.cg_high {
                    w as u8
                } else {
                    self.cg_addr = self.cg_addr.wrapping_add(1);
                    ((w >> 8) as u8 & 0x7F) | (self.ppu2_mdr & 0x80)
                };
                self.cg_high = !self.cg_high;
                self.ppu2_mdr = v;
                v
            }
            0x3C => {
                let v = if self.oph_high {
                    ((self.oph >> 8) as u8 & 1) | (self.ppu2_mdr & 0xFE)
                } else {
                    self.oph as u8
                };
                self.oph_high = !self.oph_high;
                self.ppu2_mdr = v;
                v
            }
            0x3D => {
                let v = if self.opv_high {
                    ((self.opv >> 8) as u8 & 1) | (self.ppu2_mdr & 0xFE)
                } else {
                    self.opv as u8
                };
                self.opv_high = !self.opv_high;
                self.ppu2_mdr = v;
                v
            }
            0x3E => {
                let v = (self.time_over as u8) << 7 | (self.range_over as u8) << 6 | (self.ppu1_mdr & 0x10) | 0x01;
                self.ppu1_mdr = v;
                v
            }
            0x3F => {
                let v = (self.field as u8) << 7
                    | (self.counter_latched as u8) << 6
                    | (self.ppu2_mdr & 0x20)
                    | ((self.region == Region::Pal) as u8) << 4
                    | 0x03;
                self.counter_latched = false;
                self.oph_high = false;
                self.opv_high = false;
                self.ppu2_mdr = v;
                v
            }
            // $2137 is handled by the bus (it needs the counters); the rest of $2100-$2133
            // and $2104-$2106 etc. are write-only: PPU1 open bus.
            0x04..=0x06 | 0x08..=0x0A | 0x14..=0x16 | 0x18..=0x1A | 0x24..=0x26 | 0x28..=0x2A => {
                self.ppu1_mdr
            }
            _ => mdr,
        }
    }

    /// Start of a frame (V = 0): sample interlace / overscan for this frame.
    pub fn frame_start(&mut self) {
        self.overscan = self.overscan_setting();
        self.hires_frame = false;
        self.time_over = false;
        self.range_over = false;
        self.mosaic_start = 1;
    }

    /// End of the visible area: fix the frame geometry for the frontend.
    pub fn frame_end(&mut self) {
        let lines = if self.overscan { 239 } else { 224 };
        let interlace = self.interlace();
        self.frame_height = if interlace { lines * 2 } else { lines };
        self.frame_width = if self.hires_frame { 512 } else { 256 };
        let (w, rows) = (self.frame_width, self.frame_height);
        for y in 0..rows {
            let src = &self.frame[y * MAX_WIDTH..(y + 1) * MAX_WIDTH];
            let dst = &mut self.out[y * w..(y + 1) * w];
            if w == 512 {
                dst.copy_from_slice(src);
            } else {
                // Lo-res rows were drawn doubled; take every other pixel.
                for (x, d) in dst.iter_mut().enumerate() {
                    *d = src[x * 2];
                }
            }
        }
    }

    /// The finished frame: BGR555 pixels, `frame_width` x `frame_height`, rows packed.
    pub fn frame(&self) -> (&[u16], usize, usize) {
        let n = self.frame_width * self.frame_height;
        (&self.out[..n], self.frame_width, self.frame_height)
    }
}

/// Sign-extends a 13-bit Mode 7 value.
fn sign13(v: u16) -> i16 {
    ((v << 3) as i16) >> 3
}
