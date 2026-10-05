//! The resume prompt: over the picture of where the last session quit, a window with the
//! question and its two answers (A RESUME, B START OVER), clear of the overscan.

use super::{font5x5, Overlay};
use crate::config::{OVERSCAN, SCREEN_H, SCREEN_W};
use crate::pixels::{INK, RED};

/// Window geometry in native pixels: (x, y, w, h), centred on the picture.
pub const WINDOW: (i32, i32, i32, i32) = (32, (SCREEN_H as i32 - 34) / 2, SCREEN_W as i32 - 64, 34);

pub fn draw(o: &mut Overlay) {
    let (x, y) = o.window(WINDOW.0, WINDOW.1, WINDOW.2, WINDOW.3);
    o.text(x, y, "RESUME WHERE YOU LEFT OFF?", INK);
    let right = WINDOW.0 + WINDOW.2 - 7;
    let ty = y + 12;
    let all = "A RESUME  B START OVER";
    o.text(right - font5x5::width(all), ty, "A RESUME", RED);
    o.text_right(right, ty, "B START OVER", INK);
    debug_assert!(WINDOW.1 + WINDOW.3 < (SCREEN_H - OVERSCAN) as i32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_inside_the_safe_area() {
        let (x, y, w, h) = WINDOW;
        assert!(x >= 8 && y >= 16 && x + w <= SCREEN_W as i32 - 8 && y + h <= (SCREEN_H - OVERSCAN) as i32 - 8);
        assert!(font5x5::width("RESUME WHERE YOU LEFT OFF?") <= w - 14);
        let mut fb = vec![0x30u16; SCREEN_W * SCREEN_H];
        draw(&mut Overlay::new(&mut fb));
        assert!(fb.contains(&RED));
    }
}
