//! The SNES picture format for the generic drawing code: a texel is a BGR555 colour, looked up
//! in one 32768-entry table (`Canvas::blit_indexed`, the window's fast path), as in Strawberry.
//! Bit 15 is never a colour bit: the blits treat it as "transparent".
//!
//! The in-game overlay draws into a copy of the frame with BGR555 texels too: the Pixel palette
//! (`ui::tokens::pixel::*_555`, every channel a multiple of 8 so each colour is exact), and
//! dimmed or greyed game colours computed in BGR555.

use crate::ui::mark::{Px, Sprite, SPRITE};
use crate::ui::tokens::pixel as tok;
use std::sync::OnceLock;

pub const CREAM: u16 = tok::CREAM_555;
pub const SHADE: u16 = tok::SHADE_555;
pub const INK: u16 = tok::INK_555;
pub const RED: u16 = tok::RED_555;
pub const DIM: u16 = tok::DIM_555;
pub const EMPTY: u16 = tok::EMPTY_555;

/// BGR555 -> 8-bit RGB (5 bits repeated into the low 3, as the core's harness does).
#[inline]
pub fn to_rgb(c: u16) -> [u8; 3] {
    snes_core::bgr555_to_rgb(c)
}

fn pack(c: [u8; 3]) -> u32 {
    (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}

/// Texel -> 0RGB8888, indexed by `texel & 0x7FFF`. Game colours expand 5 bits to 8 by
/// repeating the top bits (as the core's PNGs do); the six Pixel colours map to their exact
/// token RGB (multiples of 8), so the overlay and the mark match the design system.
pub fn lut() -> &'static [u32] {
    static LUT: OnceLock<Vec<u32>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut v: Vec<u32> = (0..0x8000u16).map(|p| pack(to_rgb(p))).collect();
        for (t, c) in [(CREAM, tok::CREAM), (SHADE, tok::SHADE), (INK, tok::INK), (RED, tok::RED), (DIM, tok::DIM), (EMPTY, tok::EMPTY)] {
            v[t as usize] = pack(c);
        }
        v
    })
}

/// RGB of a texel.
pub fn rgb(texel: u16) -> [u8; 3] {
    let c = lut()[(texel & 0x7FFF) as usize];
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// `I - I*EVY/16` on each 5-bit channel (the GBA's BLDY maths, which the overlay keeps).
pub fn dim(texel: u16) -> u16 {
    let evy = tok::DIM_EVY as u32;
    let ch = |s: u32| {
        let v = (texel as u32 >> s) & 31;
        (v - v * evy / 16) << s
    };
    (ch(0) | ch(5) | ch(10)) as u16
}

/// Rec. 601 luma as grey, in BGR555.
pub fn grey(texel: u16) -> u16 {
    let r = (texel & 31) as u32;
    let g = ((texel >> 5) & 31) as u32;
    let b = ((texel >> 10) & 31) as u32;
    let y = ((r * 299 + g * 587 + b * 114 + 500) / 1000) as u16;
    y | y << 5 | y << 10
}

/// An RGB8 colour as the nearest BGR555 texel.
#[cfg_attr(not(test), allow(dead_code))]
pub fn from_rgb(c: [u8; 3]) -> u16 {
    (c[0] as u16 >> 3) | (c[1] as u16 >> 3) << 5 | (c[2] as u16 >> 3) << 10
}

/// A picture of BGR555 texels as packed RGB8 (library art, PNG files).
pub fn frame_rgb(fb: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(fb.len() * 3);
    for &p in fb {
        out.extend_from_slice(&rgb(p));
    }
    out
}

/// The mark on paper: all four Pixel colours, the rest transparent.
pub fn mark_paper(s: &Sprite) -> [u16; SPRITE * SPRITE] {
    s.bgr555(|p| match p {
        Px::Ink => Some(INK),
        Px::Cream => Some(CREAM),
        Px::Red => Some(RED),
        Px::Shade => Some(SHADE),
        Px::None => None,
    })
}

/// The mark on an ink screen: outline in cream, seeds in red, body transparent.
pub fn mark_night(s: &Sprite) -> [u16; SPRITE * SPRITE] {
    s.bgr555(|p| match p {
        Px::Ink => Some(CREAM),
        Px::Red => Some(RED),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_and_overlay_colours() {
        let l = lut();
        assert_eq!(l.len(), 0x8000);
        assert_eq!(rgb(0x7FFF), [255, 255, 255]);
        assert_eq!(rgb(0x001F), [255, 0, 0], "BGR555: red in the low bits");
        assert_eq!(rgb(0x8000 | 0x7C00), [0, 0, 255], "bit 15 is not a colour bit");
        for (t, c) in [(CREAM, tok::CREAM), (SHADE, tok::SHADE), (INK, tok::INK), (RED, tok::RED), (DIM, tok::DIM), (EMPTY, tok::EMPTY)] {
            assert_eq!(from_rgb(c), t, "the Pixel colours are exact in BGR555");
            assert_eq!(rgb(t), c, "and shown as the token");
        }
    }

    #[test]
    fn dim_and_grey() {
        assert_eq!(dim(0x7FFF), {
            let v = 31 - 31 * 9 / 16;
            v | v << 5 | v << 10
        });
        assert_eq!(dim(0), 0);
        let g = grey(0x001F);
        assert_eq!(g & 31, (g >> 5) & 31);
        assert_eq!(g & 31, (31 * 299 + 500) / 1000);
    }
}
