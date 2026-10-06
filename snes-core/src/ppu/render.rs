//! The per-scanline renderer: background layers (modes 0-7, offset-per-tile, mosaic, Mode 7
//! with EXTBG), sprites (32-per-line range and 34-sliver time limits), the two windows and the
//! colour window, main/sub screen priority, colour math, hi-res and pseudo-hires, brightness.
//!
//! Each layer is drawn into a line of `Px` (resolved BGR555 colour + priority + opaque flag),
//! at 512 columns for the hi-res BG modes and 256 otherwise; the compositor then picks the
//! front-most pixel per screen from a per-mode depth table (fullsnes "BG Priority").

use super::{MAX_WIDTH, Ppu};

/// A layer pixel: bits 0-14 colour, bits 16-17 priority, bit 20 opaque, bit 21 "colour math
/// allowed" (cleared for sprites using palettes 0-3).
type Px = u32;
const OPAQUE: u32 = 1 << 20;
const MATH_OK: u32 = 1 << 21;

#[inline]
fn px(color: u16, prio: u8, math: bool) -> Px {
    color as u32 | (prio as u32) << 16 | OPAQUE | if math { MATH_OK } else { 0 }
}

#[inline]
fn prio(p: Px) -> u8 {
    ((p >> 16) & 3) as u8
}

const OBJ: usize = 4;
const BACKDROP: usize = 5;

/// Bits per pixel of BG1-4 per mode (0 = layer absent).
const BPP: [[u8; 4]; 8] = [
    [2, 2, 2, 2],
    [4, 4, 2, 0],
    [4, 4, 0, 0],
    [8, 4, 0, 0],
    [8, 2, 0, 0],
    [4, 2, 0, 0],
    [4, 0, 0, 0],
    [8, 0, 0, 0],
];

/// Sprite sizes per OBSEL size field: (small w, h), (large w, h).
const OBJ_SIZES: [[(u32, u32); 2]; 8] = [
    [(8, 8), (16, 16)],
    [(8, 8), (32, 32)],
    [(8, 8), (64, 64)],
    [(16, 16), (32, 32)],
    [(16, 16), (64, 64)],
    [(32, 32), (64, 64)],
    [(16, 32), (32, 64)],
    [(16, 32), (32, 32)],
];

struct Line {
    bg: [[Px; MAX_WIDTH]; 4],
    obj: [Px; 256],
}

impl Ppu {
    /// Draws scanline `v` (1 = the first visible line) into the frame.
    pub fn render_line(&mut self, v: u32) {
        let lines = if self.overscan { 239 } else { 224 };
        if v == 0 || v > lines {
            return;
        }
        let row = if self.interlace() { ((v - 1) * 2 + self.field as u32) as usize } else { (v - 1) as usize };
        if row >= super::MAX_HEIGHT {
            return;
        }
        let base = row * MAX_WIDTH;

        self.raw_row = None;
        if self.forced_blank {
            self.frame[base..base + MAX_WIDTH].fill(0);
            // Sprite evaluation doesn't run in forced blank.
            return;
        }

        let mode = self.bgmode & 7;
        let hires_bg = mode == 5 || mode == 6;
        let pseudo = self.setini & 0x08 != 0;
        let width = if hires_bg { 512 } else { 256 };
        if hires_bg || pseudo {
            self.hires_frame = true;
        }

        // Vertical mosaic: lines in blocks of `size` from the top of the frame.
        let msize = (self.mosaic >> 4) as u32 + 1;

        let mut line = Line { bg: [[0; MAX_WIDTH]; 4], obj: [0; 256] };
        let layers_used = self.tm | self.ts;
        if mode == 7 {
            if layers_used & 1 != 0 {
                self.mode7_line(v, msize, false, &mut line.bg[0]);
            }
            if self.setini & 0x40 != 0 && layers_used & 2 != 0 {
                self.mode7_line(v, msize, true, &mut line.bg[1]);
            }
        } else {
            for (n, out) in line.bg.iter_mut().enumerate() {
                if BPP[mode as usize][n] != 0 && layers_used & (1 << n) != 0 {
                    self.bg_line(n, v, msize, width, out);
                }
            }
        }
        self.obj_line(v, &mut line.obj);

        // Window masks for the six layers (BG1-4, OBJ, colour window) at lo-res columns.
        let mut win = [[false; 256]; 6];
        for (l, w) in win.iter_mut().enumerate() {
            let (sel, log) = self.window_settings(l);
            if sel & 0x0A == 0 {
                continue;
            }
            for (x, m) in w.iter_mut().enumerate() {
                *m = self.window_at(sel, log, x as u8);
            }
        }

        let cg0 = self.cgram[0];
        let bright = self.brightness as u32;
        let out_w = MAX_WIDTH;
        for ox in 0..out_w {
            let x = ox >> 1; // lo-res column
            // Columns of the BG layers to sample for this output pixel.
            let (main_col, sub_col) = if hires_bg { (ox | 1, ox & !1) } else { (x, x) };
            let main = self.compose(&line, mode, main_col, x, self.tm, self.tmw, &win);
            let sub = self.compose(&line, mode, sub_col, x, self.ts, self.tsw, &win);
            let color = if (hires_bg || pseudo) && ox & 1 == 0 {
                // The even half-pixel shows the sub screen.
                let c = if sub.1 == BACKDROP { self.fixed } else { sub.0 };
                self.math(c, sub.1, sub.2, main, x, &win, cg0)
            } else {
                self.math(main.0, main.1, main.2, sub, x, &win, cg0)
            };
            self.raw_line[ox] = color;
            self.frame[base + ox] = apply_brightness(color, bright);
        }
        self.raw_row = Some(row);
    }

    /// INIDISP was written while lo-res pixel `x` of the row drawn last was going out: the rest
    /// of the row shows the new brightness, or black in forced blank (A.S.P. draws its jet's
    /// shadow this way, dimming a few pixels of each line). Turning forced blank off mid-line
    /// isn't modelled: the row was never composed.
    pub fn inidisp_mid_line(&mut self, x: usize) {
        let Some(row) = self.raw_row else { return };
        let base = row * MAX_WIDTH;
        let bright = self.brightness as u32;
        for ox in (x * 2).min(MAX_WIDTH)..MAX_WIDTH {
            self.frame[base + ox] = if self.forced_blank { 0 } else { apply_brightness(self.raw_line[ox], bright) };
        }
    }

    /// The front-most pixel of one screen at a column: (colour, layer, math allowed).
    #[allow(clippy::too_many_arguments)]
    fn compose(
        &self,
        line: &Line,
        mode: u8,
        col: usize,
        x: usize,
        enabled: u8,
        win_enabled: u8,
        win: &[[bool; 256]; 6],
    ) -> (u16, usize, bool) {
        let mut best = (0u8, BACKDROP, 0u32);
        for (l, w) in win.iter().enumerate().take(5) {
            if enabled & (1 << l) == 0 {
                continue;
            }
            if win_enabled & (1 << l) != 0 && w[x] {
                continue;
            }
            let p = if l == OBJ { line.obj[x] } else { line.bg[l][col] };
            if p & OPAQUE == 0 {
                continue;
            }
            let z = depth(mode, self.bgmode & 0x08 != 0, l, prio(p));
            if z > best.0 {
                best = (z, l, p);
            }
        }
        if best.1 == BACKDROP {
            (self.cgram[0], BACKDROP, true)
        } else {
            ((best.2 & 0x7FFF) as u16, best.1, best.2 & MATH_OK != 0)
        }
    }

    /// Colour math for a main-screen pixel against the sub screen / fixed colour.
    #[allow(clippy::too_many_arguments)]
    fn math(
        &self,
        color: u16,
        layer: usize,
        math_ok: bool,
        sub: (u16, usize, bool),
        x: usize,
        win: &[[bool; 256]; 6],
        _cg0: u16,
    ) -> u16 {
        let cw = win[5][x];
        let region = |mode: u8| match mode & 3 {
            0 => false,
            1 => !cw,
            2 => cw,
            _ => true,
        };
        let black = region(self.cgwsel >> 6);
        let prevent = region(self.cgwsel >> 4);
        let color = if black { 0 } else { color };
        let layer_bit = if layer == BACKDROP { 0x20 } else { 1 << layer };
        if prevent || !math_ok || self.cgadsub & layer_bit == 0 {
            return color;
        }
        let use_sub = self.cgwsel & 0x02 != 0;
        let (operand, sub_transparent) = if use_sub && sub.1 != BACKDROP {
            (sub.0, false)
        } else {
            (self.fixed, use_sub)
        };
        let half = self.cgadsub & 0x40 != 0 && !black && !sub_transparent;
        blend(color, operand, self.cgadsub & 0x80 != 0, half)
    }

    fn window_settings(&self, layer: usize) -> (u8, u8) {
        match layer {
            0 => (self.w12sel & 0x0F, self.wbglog & 3),
            1 => (self.w12sel >> 4, (self.wbglog >> 2) & 3),
            2 => (self.w34sel & 0x0F, (self.wbglog >> 4) & 3),
            3 => (self.w34sel >> 4, (self.wbglog >> 6) & 3),
            4 => (self.wobjsel & 0x0F, self.wobjlog & 3),
            _ => (self.wobjsel >> 4, (self.wobjlog >> 2) & 3),
        }
    }

    /// Is column `x` inside the layer's combined window? `sel` bits: 0 W1 invert, 1 W1
    /// enable, 2 W2 invert, 3 W2 enable.
    fn window_at(&self, sel: u8, log: u8, x: u8) -> bool {
        let w1 = (self.wh[0] <= x && x <= self.wh[1]) ^ (sel & 1 != 0);
        let w2 = (self.wh[2] <= x && x <= self.wh[3]) ^ (sel & 4 != 0);
        match (sel & 2 != 0, sel & 8 != 0) {
            (false, false) => false,
            (true, false) => w1,
            (false, true) => w2,
            (true, true) => match log {
                0 => w1 | w2,
                1 => w1 & w2,
                2 => w1 ^ w2,
                _ => !(w1 ^ w2),
            },
        }
    }

    // ---- backgrounds -----------------------------------------------------------------

    fn bg_line(&self, n: usize, v: u32, msize: u32, width: usize, out: &mut [Px; MAX_WIDTH]) {
        let mode = (self.bgmode & 7) as usize;
        let bpp = BPP[mode][n] as u32;
        let bg = &self.bg[n];
        let hires = width == 512;
        let big = self.bgmode & (0x10 << n) != 0;
        // Tile size in pixels: 16 wide always in the hi-res modes.
        let tw: u32 = if big || hires { 16 } else { 8 };
        let th: u32 = if big { 16 } else { 8 };
        let mosaic = self.mosaic & (1 << n) != 0 && msize > 1;
        let y_line = if mosaic { v - (v - self.mosaic_start) % msize } else { v };
        // Interlaced Mode 5/6 doubles the BG's vertical resolution: each field draws every
        // other BG line (PeterLemon InterlaceFont / InterlaceRPG).
        let y_line = if hires && self.interlace() { y_line * 2 + self.field as u32 } else { y_line };
        let opt = matches!(mode, 2 | 4 | 6) && n < 2;
        let direct = self.cgwsel & 1 != 0 && bpp == 8 && matches!(mode, 3 | 4);
        let pal_base: u16 = if mode == 0 { (n as u16) * 32 } else { 0 };
        let hofs_base = bg.hofs as u32;
        let vofs_base = bg.vofs as u32;
        let words_per_tile = bpp * 4;

        let mut cache_key = u32::MAX;
        let mut cache = [0u8; 8];

        for col in 0..width as u32 {
            // Mosaic works in lo-res columns.
            let sx = if mosaic {
                let lo = if hires { col / 2 } else { col };
                let m = lo - lo % msize;
                if hires { m * 2 + (col & 1) } else { m }
            } else {
                col
            };
            let (mut hofs, mut vofs) = (hofs_base, vofs_base);
            if opt && let Some((h, vv)) = self.opt_offsets(n, sx, hires) {
                if let Some(h) = h {
                    hofs = (h & !7) | (hofs_base & 7);
                }
                if let Some(vv) = vv {
                    vofs = vv;
                }
            }
            // Hi-res: HOFS counts lo-res pixels, the map is drawn at 512/1024 columns.
            let x = if hires { (hofs * 2 + sx) & 0x7FF } else { (hofs + sx) & 0x3FF };
            let y = (vofs + y_line) & 0x3FF;
            let (mx, my) = (x / tw, y / th);
            let (fx, fy) = (x % tw, y % th);
            let entry = self.map_entry(bg, mx, my);
            let (hflip, vflip) = (entry & 0x4000 != 0, entry & 0x8000 != 0);
            let tx = if hflip { tw - 1 - fx } else { fx };
            let ty = if vflip { th - 1 - fy } else { fy };
            let mut tile = (entry & 0x3FF) as u32;
            if tx >= 8 {
                tile += 1;
            }
            if ty >= 8 {
                tile += 16;
            }
            let addr = (bg.chr_base as u32 + (tile & 0x3FF) * words_per_tile + (ty & 7)) & 0x7FFF;
            let key = addr << 1 | hflip as u32;
            if key != cache_key {
                // Decoded in display order (reversed when H-flipped).
                self.decode_row(addr, bpp, hflip, &mut cache);
                cache_key = key;
            }
            let c = cache[(fx & 7) as usize];
            out[col as usize] =
                self.bg_pixel(c, (entry >> 10) & 7, entry & 0x2000 != 0, bpp, pal_base, direct);
        }
    }

    #[inline]
    fn bg_pixel(&self, c: u8, pal: u16, priority: bool, bpp: u32, pal_base: u16, direct: bool) -> Px {
        if c == 0 {
            return 0;
        }
        let color = if direct {
            direct_color(c, pal as u8)
        } else {
            let idx = match bpp {
                2 => pal_base + pal * 4 + c as u16,
                4 => pal * 16 + c as u16,
                _ => c as u16,
            };
            self.cgram[(idx & 0xFF) as usize]
        };
        px(color, priority as u8, true)
    }

    /// Tilemap entry for map tile (mx, my) of a BG.
    #[inline]
    fn map_entry(&self, bg: &super::Bg, mx: u32, my: u32) -> u16 {
        let mut addr = bg.map_base as u32 + ((my & 31) << 5) + (mx & 31);
        if mx & 32 != 0 && bg.map_size & 1 != 0 {
            addr += 0x400;
        }
        if my & 32 != 0 && bg.map_size & 2 != 0 {
            addr += if bg.map_size & 1 != 0 { 0x800 } else { 0x400 };
        }
        self.vram[(addr & 0x7FFF) as usize]
    }

    /// Decodes one 8-pixel row of a tile at VRAM word `addr` into colour indices, left to
    /// right as stored (the caller applies H-flip by indexing).
    #[inline]
    fn decode_row(&self, addr: u32, bpp: u32, hflip: bool, out: &mut [u8; 8]) {
        let mut planes = [0u8; 8];
        for k in 0..(bpp / 2) {
            let w = self.vram[((addr + k * 8) & 0x7FFF) as usize];
            planes[(k * 2) as usize] = w as u8;
            planes[(k * 2 + 1) as usize] = (w >> 8) as u8;
        }
        for (i, o) in out.iter_mut().enumerate() {
            let bit = 7 - i;
            let mut c = 0u8;
            for (k, p) in planes.iter().enumerate().take(bpp as usize) {
                c |= ((p >> bit) & 1) << k;
            }
            *o = c;
        }
        if hflip {
            out.reverse();
        }
    }

    /// Offset-per-tile (modes 2, 4, 6): the replacement H/V offsets BG3's map row supplies for
    /// the tile column under screen column `sx` of BG `n`. `None` = leave unchanged. The first
    /// (partial) column on screen is never affected.
    fn opt_offsets(&self, n: usize, sx: u32, hires: bool) -> Option<(Option<u32>, Option<u32>)> {
        let mode = self.bgmode & 7;
        let fine = self.bg[n].hofs & 7;
        let lo_x = if hires { sx / 2 } else { sx };
        let col = (lo_x + fine as u32) / 8;
        if col == 0 {
            return None;
        }
        let bg3 = &self.bg[2];
        let enable = 0x2000u16 << n;
        let tx = ((col - 1) * 8 + (bg3.hofs as u32 & !7)) / 8;
        let ty = bg3.vofs as u32 / 8;
        let h_entry = self.map_entry(bg3, tx & 63, ty & 63);
        if mode == 4 {
            // One row: bit 15 selects whether the entry is a V (1) or H (0) offset.
            if h_entry & enable == 0 {
                return None;
            }
            let val = (h_entry & 0x3FF) as u32;
            return Some(if h_entry & 0x8000 != 0 { (None, Some(val)) } else { (Some(val), None) });
        }
        let v_entry = self.map_entry(bg3, tx & 63, (ty + 1) & 63);
        let h = (h_entry & enable != 0).then_some((h_entry & 0x3FF) as u32);
        let v = (v_entry & enable != 0).then_some((v_entry & 0x3FF) as u32);
        Some((h, v))
    }

    // ---- Mode 7 ----------------------------------------------------------------------

    fn mode7_line(&self, v: u32, msize: u32, extbg: bool, out: &mut [Px; MAX_WIDTH]) {
        let mosaic_bit = if extbg { 2 } else { 1 };
        let mosaic = self.mosaic & mosaic_bit != 0 && msize > 1;
        let yl = if mosaic { v - (v - self.mosaic_start) % msize } else { v } as i32;
        let sy = if self.m7sel & 2 != 0 { 255 - (yl & 0xFF) } else { yl & 0xFF };
        let [a, b, c, d] = self.m7.map(|m| m as i32);
        let (x0, y0) = (self.m7x as i32, self.m7y as i32);
        let clip = |n: i32| if n & 0x2000 != 0 { n | !0x3FF } else { n & 0x3FF };
        let hs = clip(self.m7hofs as i32 - x0);
        let vs = clip(self.m7vofs as i32 - y0);
        let ox = ((a * hs) & !63) + ((b * vs) & !63) + ((b * sy) & !63) + (x0 << 8);
        let oy = ((c * hs) & !63) + ((d * vs) & !63) + ((d * sy) & !63) + (y0 << 8);
        let direct = self.cgwsel & 1 != 0 && !extbg;
        let outside_mode = self.m7sel >> 6;
        for x in 0..256i32 {
            let xm = if mosaic { x - x % msize as i32 } else { x };
            let sx = if self.m7sel & 1 != 0 { 255 - xm } else { xm };
            let px_ = (ox + a * sx) >> 8;
            let py_ = (oy + c * sx) >> 8;
            let outside = !(0..1024).contains(&px_) || !(0..1024).contains(&py_);
            let tile = if outside {
                match outside_mode {
                    2 => {
                        out[x as usize] = 0;
                        continue;
                    }
                    3 => 0u32,
                    _ => self.vram[((((py_ >> 3) & 127) << 7) | ((px_ >> 3) & 127)) as usize] as u32 & 0xFF,
                }
            } else {
                self.vram[((((py_ >> 3) & 127) << 7) | ((px_ >> 3) & 127)) as usize] as u32 & 0xFF
            };
            let ci = (self.vram[((tile << 6) | (((py_ & 7) as u32) << 3) | (px_ & 7) as u32) as usize] >> 8) as u8;
            let p = if extbg {
                let c7 = ci & 0x7F;
                if c7 == 0 { 0 } else { px(self.cgram[c7 as usize], ci >> 7, true) }
            } else if ci == 0 {
                0
            } else {
                let color = if direct { direct_color(ci, 0) } else { self.cgram[ci as usize] };
                px(color, 0, true)
            };
            out[x as usize] = p;
        }
    }

    // ---- sprites ---------------------------------------------------------------------

    fn obj_line(&mut self, v: u32, out: &mut [Px; 256]) {
        if (self.tm | self.ts) & 0x10 == 0 {
            // Evaluation still runs on hardware, but nothing is visible; the flags matter
            // only to games that read STAT77, which we still compute below.
        }
        let sizes = OBJ_SIZES[(self.obsel >> 5) as usize];
        let interlace = self.setini & 0x02 != 0;
        let screen_y = v - 1;
        let first = if self.oam_priority { ((self.oam_addr_reload >> 1) & 0x7F) as usize } else { 0 };

        // Range: up to 32 sprites on this line.
        let mut found = [0u8; 32];
        let mut count = 0usize;
        for i in 0..128 {
            let idx = (first + i) & 127;
            let (x, y, large) = self.obj_pos(idx);
            let (w, h) = sizes[large as usize];
            let h_eff = if interlace { h / 2 } else { h };
            let row = (screen_y as i32 - y as i32) & 0xFF;
            if row as u32 >= h_eff {
                continue;
            }
            if x > -(w as i32) && x < 256 || x == -256 {
                if count == 32 {
                    self.range_over = true;
                    break;
                }
                found[count] = idx as u8;
                count += 1;
            }
        }

        // Time: 34 eight-pixel slivers, fetched from the last-found sprite backwards.
        let mut slivers = 0;
        let mut drawn = [false; 32];
        'outer: for k in (0..count).rev() {
            let idx = found[k] as usize;
            let (x, _, large) = self.obj_pos(idx);
            let (w, _) = sizes[large as usize];
            for t in 0..(w / 8) {
                let tx = x + (t * 8) as i32;
                if tx > -8 && tx < 256 {
                    if slivers == 34 {
                        self.time_over = true;
                        break 'outer;
                    }
                    slivers += 1;
                }
            }
            drawn[k] = true;
        }

        let base = ((self.obsel & 7) as u32) << 13;
        let name_off = ((((self.obsel >> 3) & 3) as u32) + 1) << 12;
        // Draw lowest priority (last found) first so earlier sprites overwrite.
        for k in (0..count).rev() {
            if !drawn[k] {
                continue;
            }
            let idx = found[k] as usize;
            let (x, y, large) = self.obj_pos(idx);
            let (w, h) = sizes[large as usize];
            let attr = self.oam[idx * 4 + 3];
            let tile = self.oam[idx * 4 + 2] as u32;
            let name = attr & 1 != 0;
            let (hflip, vflip) = (attr & 0x40 != 0, attr & 0x80 != 0);
            let prio_ = (attr >> 4) & 3;
            let pal = ((attr >> 1) & 7) as u16;
            let mut row = ((screen_y as i32 - y as i32) & 0xFF) as u32;
            if interlace {
                row = row * 2 + self.field as u32;
            }
            if vflip {
                row = h - 1 - row;
            }
            let tile_row = row / 8;
            for col in 0..w {
                let sx = x + col as i32;
                if !(0..256).contains(&sx) {
                    continue;
                }
                let c = if hflip { w - 1 - col } else { col };
                let t = (((tile & 0xF0) + (tile_row << 4)) & 0xF0) | ((tile + c / 8) & 0x0F);
                let tbase = if name { base + name_off } else { base };
                let addr = (tbase + t * 16 + (row & 7)) & 0x7FFF;
                let bit = 7 - (c & 7);
                let w0 = self.vram[addr as usize];
                let w1 = self.vram[((addr + 8) & 0x7FFF) as usize];
                let ci = ((w0 >> bit) & 1)
                    | (((w0 >> (bit + 8)) & 1) << 1)
                    | (((w1 >> bit) & 1) << 2)
                    | (((w1 >> (bit + 8)) & 1) << 3);
                if ci == 0 {
                    continue;
                }
                let color = self.cgram[(128 + pal * 16 + ci) as usize];
                out[sx as usize] = px(color, prio_, pal >= 4);
            }
        }
    }

    /// Sprite X (sign-extended 9-bit), Y and the large-size bit.
    #[inline]
    fn obj_pos(&self, idx: usize) -> (i32, u8, bool) {
        let hi = self.oam[0x200 + idx / 4] >> ((idx & 3) * 2);
        let x = self.oam[idx * 4] as i32 | (((hi & 1) as i32) << 8);
        let x = if x >= 256 { x - 512 } else { x };
        (x, self.oam[idx * 4 + 1], hi & 2 != 0)
    }
}

/// Depth of a layer pixel in a mode (higher is in front; 0 = never shown).
/// fullsnes "BG Priority": modes 0-1 interleave sprites with four BG levels, 2-7 with two.
fn depth(mode: u8, bg3_high: bool, layer: usize, p: u8) -> u8 {
    let hi = p as usize & 1;
    match (mode, layer) {
        (0 | 1, OBJ) => [3, 6, 9, 12][p as usize],
        (_, OBJ) => [6, 8, 10, 12][p as usize],
        (0 | 1, 0) => [8, 11][hi],
        (0 | 1, 1) => [7, 10][hi],
        (0, 2) => [2, 5][hi],
        (0, 3) => [1, 4][hi],
        (1, 2) => [2, if bg3_high { 13 } else { 5 }][hi],
        (2..=6, 0) => [7, 11][hi],
        (2..=5, 1) => [5, 9][hi],
        (7, 0) => 7,
        (7, 1) => [5, 9][hi],
        _ => 0,
    }
}

/// Direct colour (modes 3, 4, 7 with CGWSEL bit 0): BBGGGRRR plus the tile's palette bits.
#[inline]
fn direct_color(c: u8, pal: u8) -> u16 {
    let r = ((c & 7) << 2) | ((pal & 1) << 1);
    let g = (((c >> 3) & 7) << 2) | (pal & 2);
    let b = (((c >> 6) & 3) << 3) | (pal & 4);
    r as u16 | (g as u16) << 5 | (b as u16) << 10
}

#[inline]
fn blend(a: u16, b: u16, subtract: bool, half: bool) -> u16 {
    let mut out = 0u16;
    for shift in [0, 5, 10] {
        let x = ((a >> shift) & 31) as i32;
        let y = ((b >> shift) & 31) as i32;
        let mut r = if subtract { (x - y).max(0) } else { x + y };
        if half {
            r >>= 1;
        }
        out |= (r.min(31) as u16) << shift;
    }
    out
}

#[inline]
fn apply_brightness(c: u16, b: u32) -> u16 {
    if b == 15 {
        return c;
    }
    let mut out = 0u16;
    for shift in [0, 5, 10] {
        let x = ((c >> shift) & 31) as u32;
        out |= ((x * (b + 1) / 16) as u16) << shift;
    }
    out
}
