//! The in-game overlay: what is drawn over a running game (toasts, the resume prompt) is drawn
//! at the picture's native 256x224 into a copy of it, in the Pixel palette, and scaled with it
//! (Strawberry's `DESIGN.md`, rule 6). The copy holds BGR555 texels (`crate::pixels`): the
//! game's colours, their dimmed twins, and the six Pixel colours. The pause and controls panels
//! are window-resolution chrome instead (`crate::desk`).
//!
//! `font5x5` is the bitmap font (Silkscreen-like caps on an 8 px line); this module holds the
//! drawing primitives (dim, window, text, cursor, thumbnails, toast).

pub mod font5x5;
pub mod resume;

use crate::config::{OVERSCAN, SCREEN_H, SCREEN_W};
use crate::pixels::{CREAM, INK, SHADE};
use crate::ui::tokens::pixel::WINDOW_PADDING;

/// Drawing target: a frame copy. Never the core's own framebuffer.
pub struct Overlay<'a> {
    pub fb: &'a mut [u16],
}

impl<'a> Overlay<'a> {
    pub fn new(fb: &'a mut [u16]) -> Self {
        debug_assert_eq!(fb.len(), SCREEN_W * SCREEN_H);
        Overlay { fb }
    }

    #[inline]
    pub fn px(&mut self, x: i32, y: i32, c: u16) {
        if x >= 0 && y >= 0 && (x as usize) < SCREEN_W && (y as usize) < SCREEN_H {
            self.fb[y as usize * SCREEN_W + x as usize] = c;
        }
    }

    /// The BLDY-style brightness decrease on the whole frame: every game texel becomes its
    /// dimmed twin (`I - I*EVY/16` per channel, EVY 9; see `pixels`).
    pub fn dim(&mut self) {
        for p in self.fb.iter_mut() {
            *p = crate::pixels::dim(*p);
        }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.px(xx, yy, c);
            }
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        self.fill(x, y, w, 1, c);
        self.fill(x, y + h - 1, w, 1, c);
        self.fill(x, y, 1, h, c);
        self.fill(x + w - 1, y, 1, h, c);
    }

    /// Pixel window: 1 px ink, 1 px cream, 1 px shade border, cream fill. Returns the inner
    /// content origin (after the 3 px border and 4 px padding).
    pub fn window(&mut self, x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
        self.rect(x, y, w, h, INK);
        self.rect(x + 1, y + 1, w - 2, h - 2, CREAM);
        self.rect(x + 2, y + 2, w - 4, h - 4, SHADE);
        self.fill(x + 3, y + 3, w - 6, h - 6, CREAM);
        (x + 3 + WINDOW_PADDING, y + 3 + WINDOW_PADDING)
    }

    /// One line of 5x5 text; returns the width drawn.
    pub fn text(&mut self, x: i32, y: i32, text: &str, c: u16) -> i32 {
        self.text_scaled(x, y, text, c, 1)
    }

    /// One line of 5x5 text with every glyph pixel a `scale` x `scale` block (whole numbers
    /// only, so the text stays on the 8 px grid); returns the width drawn.
    pub fn text_scaled(&mut self, x: i32, y: i32, text: &str, c: u16, scale: i32) -> i32 {
        let mut cx = x;
        for ch in text.chars() {
            let g = font5x5::glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..font5x5::GLYPH_W {
                    if bits & (0b10000 >> col) != 0 {
                        self.fill(cx + col as i32 * scale, y + row as i32 * scale, scale, scale, c);
                    }
                }
            }
            cx += font5x5::ADVANCE * scale;
        }
        cx - x - if text.is_empty() { 0 } else { scale }
    }

    pub fn text_center_scaled(&mut self, cx: i32, y: i32, text: &str, c: u16, scale: i32) {
        let w = font5x5::width(text) * scale - (scale - 1);
        self.text_scaled(cx - w / 2, y, text, c, scale);
    }

    /// Nearest-neighbour blit of a `w` x `h` texture at an integer scale; bit 15 set =
    /// transparent.
    pub fn sprite(&mut self, x: i32, y: i32, tex: &[u16], w: usize, h: usize, scale: i32) {
        for ty in 0..h {
            for tx in 0..w {
                let t = tex[ty * w + tx];
                if t & 0x8000 == 0 {
                    self.fill(x + tx as i32 * scale, y + ty as i32 * scale, scale, scale, t);
                }
            }
        }
    }

    pub fn text_right(&mut self, x_right: i32, y: i32, text: &str, c: u16) {
        let w = font5x5::width(text);
        self.text(x_right - w, y, text, c);
    }

    pub fn text_center(&mut self, cx: i32, y: i32, text: &str, c: u16) {
        let w = font5x5::width(text);
        self.text(cx - w / 2, y, text, c);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    /// 4x8 right-pointing triangle cursor with its left edge at x and vertical centre at cy.
    pub fn cursor(&mut self, x: i32, cy: i32, c: u16) {
        for i in 0..4 {
            let half = 4 - i;
            for dy in -half + 1..half {
                self.px(x + i, cy + dy, c);
            }
        }
    }

    /// Single-line toast window at the bottom of the frame, above the overscan.
    pub fn toast(&mut self, line: &str) {
        let line = font5x5::truncate(line);
        let w = font5x5::width(&line) + 2 * (3 + WINDOW_PADDING);
        let h = font5x5::GLYPH_H as i32 + 2 * (3 + WINDOW_PADDING);
        let x = (SCREEN_W as i32 - w) / 2;
        let y = SCREEN_H as i32 - OVERSCAN as i32 - h - 8;
        let (cx, cy) = self.window(x, y, w, h);
        self.text(cx, cy, &line, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::RED;

    fn blank() -> Vec<u16> {
        vec![0u16; SCREEN_W * SCREEN_H]
    }

    #[test]
    fn dim_darkens_every_texel() {
        let mut fb = vec![0x7FFFu16, 0x001F, 0];
        fb.resize(SCREEN_W * SCREEN_H, 0x0F);
        Overlay::new(&mut fb).dim();
        assert_eq!(&fb[..3], &[crate::pixels::dim(0x7FFF), crate::pixels::dim(0x001F), 0]);
    }

    #[test]
    fn window_border_and_padding() {
        let mut fb = vec![0x0421u16; SCREEN_W * SCREEN_H];
        let mut o = Overlay::new(&mut fb);
        let (cx, cy) = o.window(16, 16, 88, 120);
        assert_eq!((cx, cy), (16 + 3 + 4, 16 + 3 + 4));
        let at = |x: usize, y: usize| fb[y * SCREEN_W + x];
        assert_eq!(at(16, 16), INK);
        assert_eq!(at(17, 17), CREAM);
        assert_eq!(at(18, 18), SHADE);
        assert_eq!(at(19, 19), CREAM);
        assert_eq!(at(16 + 87, 16 + 119), INK);
        assert_eq!(at(15, 15), 0x0421);
        assert_eq!(at(16 + 88, 16), 0x0421);
    }

    #[test]
    fn scaled_text_and_sprite_blit() {
        let mut fb = blank();
        let mut o = Overlay::new(&mut fb);
        let w = o.text_scaled(0, 0, "AB", RED, 2);
        assert_eq!(w, 2 * font5x5::ADVANCE * 2 - 2);
        let tex = crate::pixels::mark_night(crate::brand::mark());
        o.sprite(100, 100, &tex, 16, 16, 3);
        let at = |x: usize, y: usize| fb[y * SCREEN_W + x];
        // row 0 of 'A' is .###. so column 1 is lit, and at 2x it is a 2x2 block
        assert_eq!(at(2, 0), RED);
        assert_eq!(at(3, 1), RED);
        assert_eq!(at(0, 0), 0);
        let ink = (0..256).find(|&i| tex[i] == CREAM).unwrap();
        let (cx, cy) = (ink % 16, ink / 16);
        assert_eq!(at(100 + cx * 3, 100 + cy * 3), CREAM, "outline at 3x");
        assert_eq!(at(100 + cx * 3 + 2, 100 + cy * 3 + 2), CREAM);
        let t = (0..256).find(|&i| tex[i] & 0x8000 != 0).unwrap();
        assert_eq!(at(100 + (t % 16) * 3, 100 + (t / 16) * 3), 0, "transparent cell untouched");
        let red = (0..256).find(|&i| tex[i] == RED).unwrap();
        assert_eq!(at(100 + (red % 16) * 3, 100 + (red / 16) * 3), RED, "a seed");
    }

    #[test]
    fn text_cursor_and_toast_draw_in_palette() {
        let mut fb = blank();
        let mut o = Overlay::new(&mut fb);
        let w = o.text(10, 10, "RESUME", RED);
        assert_eq!(w, font5x5::width("RESUME"));
        o.cursor(2, 12, RED);
        o.toast("SAVED TO SLOT 2");
        let red = fb.iter().filter(|p| **p == RED).count();
        assert!(red > 20);
        let cream = fb.iter().filter(|p| **p == CREAM).count();
        assert!(cream > 100, "toast fill");
        // cursor: 4 columns, 7,5,3,1 pixels tall
        let col = |x: usize| (0..SCREEN_H).filter(|y| fb[y * SCREEN_W + x] == RED).count();
        assert_eq!((col(2), col(3), col(4), col(5)), (7, 5, 3, 1));
        // the toast stays above the cropped overscan
        let last_ink = (0..SCREEN_H).rev().find(|y| fb[y * SCREEN_W + SCREEN_W / 2] == INK).unwrap();
        assert!(last_ink < SCREEN_H - OVERSCAN, "{last_ink}");
    }
}
