//! minifb window: resizable, presents either a window-resolution canvas (menus) or the game
//! frame (fast path: BGR555 texels -> 0RGB through `pixels::lut`, nearest-neighbour upscale)
//! inside the play chrome, and gathers the per-frame input snapshot.
//!
//! The picture is 256 dots by 224 lines (239 when a game turns the overscan on), at a
//! whole-number scale: 8:7 square dots by default, or the 4:3 TV shape, where each line is
//! stretched to 8/7 of its width by repeating whole columns (never smoothed). A hi-res frame
//! (512 dots) or an interlaced one (448 / 478 lines) fills the same rectangle: two hi-res dots
//! or two field lines share one lo-res dot's room.

use crate::ui::input::{actions, KeyMap, PadRepeat, UiInput};
use crate::ui::{Canvas, Rgb};
use anyhow::{anyhow, Result};
use basket_app::pads::PadPoll;
use minifb::{InputCallback, Key, KeyRepeat, MouseButton, MouseMode, Scale, ScaleMode, Window, WindowOptions};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Lo-res dots per line.
pub const DOTS: u32 = 256;

/// How the game picture is shaped on the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Shape {
    /// Stretch lines to the 4:3 TV shape (8:7 dots); off = square dots (8:7 picture).
    pub tv_4_3: bool,
}

/// The base line count of a frame: 239 when the overscan is on (239 or 478 lines), else 224.
pub fn base_lines(frame_h: usize) -> u32 {
    if frame_h == 239 || frame_h == 478 { 239 } else { 224 }
}

impl Shape {
    /// Width of the picture at `scale`.
    pub fn width_at(tv: bool, scale: u32) -> u32 {
        let w = DOTS * scale;
        if tv { (w * 8 + 3) / 7 } else { w }
    }

    /// Size of a picture of `lines` lines at `scale`.
    pub fn size_at(self, lines: u32, scale: u32) -> (u32, u32) {
        (Self::width_at(self.tv_4_3, scale), lines * scale)
    }

    /// Largest whole-number scale at which a `lines`-line picture fits `w` x `h` (at least 1).
    pub fn fit_scale(self, lines: u32, w: u32, h: u32) -> u32 {
        let mut s = (h / lines).max(1);
        while s > 1 && Self::width_at(self.tv_4_3, s) > w {
            s -= 1;
        }
        s
    }
}

/// The primary display's size in pixels.
#[cfg(windows)]
pub fn display_size() -> Option<(usize, usize)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY: GetSystemMetrics takes an index and has no other preconditions.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (w > 0 && h > 0).then_some((w as usize, h as usize))
}

/// The primary display's size: not available through minifb off Windows, so `--fullscreen`
/// falls back to a borderless window of the remembered size there.
#[cfg(not(windows))]
pub fn display_size() -> Option<(usize, usize)> {
    None
}

/// A frame as the core made it.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub px: &'a [u16],
    pub w: usize,
    pub h: usize,
}

/// Nearest-neighbour upscale of `frame` onto a `dw` x `dh` rectangle of `out` (`out_w` wide)
/// whose top-left is (x, y), through `lut`. Rows and columns outside `out` are skipped. Rows
/// that map to the same source line are copied rather than converted again.
#[allow(clippy::too_many_arguments)]
pub fn scale_into_at(frame: Frame, lut: &[u32], dw: usize, dh: usize, out: &mut [u32], out_w: usize, x: i32, y: i32) {
    let out_h = out.len() / out_w.max(1);
    let x0 = x.max(0) as usize;
    let x1 = ((x + dw as i32).min(out_w as i32)).max(0) as usize;
    if x1 <= x0 {
        return;
    }
    // source column of every visible destination column
    let cols: Vec<usize> = (x0..x1).map(|ox| (ox as i32 - x) as usize * frame.w / dw).collect();
    let mut prev: Option<(usize, usize)> = None; // (source line, destination row offset)
    for r in 0..dh {
        let dy = y + r as i32;
        if dy < 0 || dy >= out_h as i32 {
            continue;
        }
        let sy = r * frame.h / dh;
        let row0 = dy as usize * out_w;
        match prev {
            Some((line, src_row)) if line == sy => out.copy_within(src_row + x0..src_row + x1, row0 + x0),
            _ => {
                let src = &frame.px[sy * frame.w..(sy + 1) * frame.w];
                for (i, &sx) in cols.iter().enumerate() {
                    out[row0 + x0 + i] = lut[(src[sx] & 0x7FFF) as usize];
                }
                prev = Some((sy, row0));
            }
        }
    }
}

/// Post-processing on the upscaled picture (never in the core).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    None,
    /// Darkens the last row of every scaled line: the gaps between a CRT's scanlines.
    Scanlines,
    /// Averages with the previous presented picture: softens 30 Hz flicker.
    FrameBlend,
}

/// Scanlines: darken every `scale`-th row of the `fw` x `fh` picture at (x, y).
pub fn scanlines(out: &mut [u32], out_w: usize, x: i32, y: i32, scale: usize, fw: usize, fh: usize) {
    if scale < 2 {
        return;
    }
    let out_h = out.len() / out_w.max(1);
    let darken = |p: u32| -> u32 {
        let r = ((p >> 16) & 0xFF) * 3 / 5;
        let g = ((p >> 8) & 0xFF) * 3 / 5;
        let b = (p & 0xFF) * 3 / 5;
        r << 16 | g << 8 | b
    };
    for row in (scale - 1..fh).step_by(scale) {
        let dy = y + row as i32;
        if dy < 0 || dy >= out_h as i32 {
            continue;
        }
        let base = dy as usize * out_w;
        for col in 0..fw {
            let dx = x + col as i32;
            if dx >= 0 && dx < out_w as i32 {
                out[base + dx as usize] = darken(out[base + dx as usize]);
            }
        }
    }
}

/// Frame blend: `out = (out + prev) / 2` per channel inside `rect`, then `prev = out`.
pub fn frame_blend(out: &mut [u32], prev: &mut Vec<u32>) {
    if prev.len() != out.len() {
        prev.clear();
        prev.extend_from_slice(out);
        return;
    }
    for (o, p) in out.iter_mut().zip(prev.iter_mut()) {
        let cur = *o;
        let a = ((cur ^ *p) & 0x00FE_FEFE) >> 1;
        let b = cur & *p;
        *o = a.wrapping_add(b);
        *p = cur;
    }
}

pub fn pack(c: Rgb) -> u32 {
    (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}

/// The play chrome around the picture: a whole-window 0RGB image (letterbox included) and the
/// rectangle the picture is centred in. The app redraws it only when its text changes.
pub struct Chrome {
    pub buf: Vec<u32>,
    pub w: usize,
    pub h: usize,
    pub area: (i32, i32, u32, u32),
}

struct CharSink(Arc<Mutex<Vec<char>>>);

impl InputCallback for CharSink {
    fn add_char(&mut self, uni_char: u32) {
        if let Some(c) = char::from_u32(uni_char)
            && !c.is_control() {
                self.0.lock().unwrap().push(c);
            }
    }
}

pub struct Video {
    window: Window,
    buf: Vec<u32>,
    chars: Arc<Mutex<Vec<char>>>,
    pad_repeat: PadRepeat,
    mouse_was_down: bool,
    pub filter: Filter,
    pub shape: Shape,
    prev: Vec<u32>,
    /// Player 2's buttons (`UiInput::game_mask` carries player 1's).
    pub p2_mask: u16,
    /// Where the last game picture went: top-left, size.
    pub picture: Option<((i32, i32), (u32, u32))>,
}

impl Video {
    /// Open a resizable window of `w` x `h` client pixels.
    pub fn new(title: &str, w: usize, h: usize) -> Result<Self> {
        Self::open(title, w, h, false)
    }

    /// `--fullscreen`: a borderless window covering the display at its top-left corner (the
    /// display size where the platform reports it, else `w` x `h`).
    pub fn new_fullscreen(title: &str, w: usize, h: usize) -> Result<Self> {
        let (dw, dh) = display_size().unwrap_or((w, h));
        let mut v = Self::open(title, dw, dh, true)?;
        v.window.set_position(0, 0);
        Ok(v)
    }

    fn open(title: &str, w: usize, h: usize, borderless: bool) -> Result<Self> {
        let opts = WindowOptions { resize: !borderless, borderless, title: !borderless, scale: Scale::X1, scale_mode: ScaleMode::Stretch, ..WindowOptions::default() };
        let mut window = Window::new(title, w, h, opts).map_err(|e| anyhow!("creating window: {e}"))?;
        // minifb rate-limits update() to 250 fps by default; pacing is ours.
        window.set_target_fps(0);
        let chars = Arc::new(Mutex::new(Vec::new()));
        window.set_input_callback(Box::new(CharSink(chars.clone())));
        Ok(Video {
            window,
            buf: vec![0; w * h],
            chars,
            pad_repeat: PadRepeat::new(&crate::input::SNES_BUTTONS),
            mouse_was_down: false,
            filter: Filter::None,
            shape: Shape::default(),
            prev: Vec::new(),
            p2_mask: 0,
            picture: None,
        })
    }

    /// The Mulberry icon where the platform allows it (`basket_app::icon`); `cache_dir` holds
    /// the `.ico` Windows loads from disk.
    pub fn set_brand_icon(&mut self, cache_dir: Option<&std::path::Path>) {
        crate::icon::install(&mut self.window, cache_dir, &crate::brand::ICON);
    }

    /// Current client size.
    pub fn size(&self) -> (usize, usize) {
        let (w, h) = self.window.get_size();
        (w.max(1), h.max(1))
    }

    fn ensure_buf(&mut self) -> (usize, usize) {
        let (w, h) = self.size();
        if self.buf.len() != w * h {
            self.buf = vec![0; w * h];
        }
        (w, h)
    }

    /// Present the game frame at `size` (a whole-number `scale`, or the Fill size), centred in
    /// the chrome's picture area (or the whole window on a letterbox of `bg` without chrome).
    pub fn present_game(&mut self, frame: Frame, size: (u32, u32), scale: u32, bg: Rgb, chrome: Option<&Chrome>) -> Result<()> {
        let (w, h) = self.ensure_buf();
        let scale = scale.max(1);
        let (pw, ph) = size;
        let (ax, ay, aw, ah) = match chrome {
            Some(c) if c.w == w && c.h == h => {
                self.buf.copy_from_slice(&c.buf);
                c.area
            }
            _ => {
                self.buf.fill(pack(bg));
                (0, 0, w as u32, h as u32)
            }
        };
        let (x, y) = (ax + (aw as i32 - pw as i32) / 2, ay + (ah as i32 - ph as i32) / 2);
        self.picture = Some(((x, y), (pw, ph)));
        scale_into_at(frame, crate::pixels::lut(), pw as usize, ph as usize, &mut self.buf, w, x, y);
        match self.filter {
            Filter::None => {}
            Filter::Scanlines => scanlines(&mut self.buf, w, x, y, scale as usize, pw as usize, ph as usize),
            Filter::FrameBlend => frame_blend(&mut self.buf, &mut self.prev),
        }
        self.window.update_with_buffer(&self.buf, w, h).map_err(|e| anyhow!("presenting frame: {e}"))
    }

    /// Present a window-resolution canvas (it is resized to the window first by the caller).
    pub fn present_canvas(&mut self, canvas: &Canvas) -> Result<()> {
        self.picture = None;
        let (w, h) = self.ensure_buf();
        canvas.to_0rgb(&mut self.buf);
        if self.buf.len() != w * h {
            // the window changed size between layout and present; draw next frame instead
            self.window.update();
            return Ok(());
        }
        self.window.update_with_buffer(&self.buf, w, h).map_err(|e| anyhow!("presenting canvas: {e}"))
    }

    /// Pump window events without redrawing.
    pub fn poll(&mut self) {
        self.window.update();
    }

    pub fn is_open(&self) -> bool {
        self.window.is_open()
    }

    pub fn set_title(&mut self, title: &str) {
        self.window.set_title(title);
    }

    /// Everything that happened since the last update, as the screens want it. `maps` are the
    /// two players' keyboard layouts and `pads` their gamepads; the menus follow player 1.
    pub fn gather_input(&mut self, maps: [&KeyMap; 2], pads: &[PadPoll], now: Instant) -> UiInput {
        let pressed = self.window.get_keys_pressed(KeyRepeat::No);
        let repeated = self.window.get_keys_pressed(KeyRepeat::Yes);
        let down = self.window.get_keys();
        let chars: Vec<char> = std::mem::take(&mut *self.chars.lock().unwrap());
        let mouse = self.window.get_mouse_pos(MouseMode::Pass).unwrap_or((-1.0, -1.0));
        let mouse_down = self.window.get_mouse_down(MouseButton::Left);
        let clicked = mouse_down && !self.mouse_was_down;
        self.mouse_was_down = mouse_down;
        let wheel = self.window.get_scroll_wheel().map(|(_, y)| y).unwrap_or(0.0);
        let pad = |p: usize| pads.get(p).cloned().unwrap_or_default();
        let (p1, p2) = (pad(0), pad(1));
        let (pad_pressed, pad_repeated) = self.pad_repeat.update(p1.mask, now);
        let acts = actions(maps[0], &pressed, &repeated, pad_pressed, pad_repeated);
        let game_mask = crate::input::sanitize(maps[0].mask(|k| down.contains(&k)) | p1.mask);
        self.p2_mask = crate::input::sanitize(maps[1].mask(|k| down.contains(&k)) | p2.mask);
        // rebinding takes a button from any pad
        let mut pad_buttons = p1.pressed;
        for b in p2.pressed {
            if !pad_buttons.contains(&b) {
                pad_buttons.push(b);
            }
        }
        UiInput { pressed, repeated, down, chars, mouse, mouse_down, clicked, wheel, actions: acts, pad_buttons, game_mask }
    }

    pub fn is_key_down(&self, k: Key) -> bool {
        self.window.is_key_down(k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(c: u16, w: usize, h: usize) -> Vec<u16> {
        vec![c; w * h]
    }

    #[test]
    fn whole_number_scale_replicates_dots() {
        let lut = crate::pixels::lut();
        let mut fb = frame(0x001F, 256, 224);
        fb[0] = 0x7C00;
        fb[256 + 1] = 0x03E0;
        let (w, h) = (768usize, 672usize);
        let mut out = vec![0u32; w * h];
        scale_into_at(Frame { px: &fb, w: 256, h: 224 }, lut, w, h, &mut out, w, 0, 0);
        for y in 0..3 {
            for x in 0..3 {
                assert_eq!(out[y * w + x], lut[0x7C00]);
                assert_eq!(out[(y + 3) * w + x + 3], lut[0x03E0]);
            }
        }
        assert_eq!(out[3], lut[0x001F]);
    }

    #[test]
    fn hires_and_interlace_fill_the_same_rectangle() {
        let lut = crate::pixels::lut();
        // hi-res: alternating columns; at 2x each hi-res dot is one window pixel
        let fb: Vec<u16> = (0..512 * 224).map(|i| if i % 2 == 0 { 0x7C00 } else { 0x001F }).collect();
        let (w, h) = (512usize, 448usize);
        let mut out = vec![0u32; w * h];
        scale_into_at(Frame { px: &fb, w: 512, h: 224 }, lut, w, h, &mut out, w, 0, 0);
        assert_eq!((out[0], out[1], out[2]), (lut[0x7C00], lut[0x001F], lut[0x7C00]));
        // interlace: 448 lines at 2x are one window row each
        let fb: Vec<u16> = (0..256 * 448).map(|i| if (i / 256) % 2 == 0 { 0x7C00 } else { 0x001F }).collect();
        scale_into_at(Frame { px: &fb, w: 256, h: 448 }, lut, w, h, &mut out, w, 0, 0);
        assert_eq!((out[0], out[w], out[2 * w]), (lut[0x7C00], lut[0x001F], lut[0x7C00]));
        assert_eq!(base_lines(448), 224);
        assert_eq!(base_lines(478), 239);
        assert_eq!(base_lines(239), 239);
    }

    #[test]
    fn shapes_and_fit() {
        let sq = Shape::default();
        assert_eq!(sq.size_at(224, 3), (768, 672), "the desktop default: 3x");
        let tv = Shape { tv_4_3: true };
        assert_eq!(tv.size_at(224, 3), (878, 672));
        assert_eq!(sq.fit_scale(224, 1280, 700), 3, "the play area of a 1280x800 window");
        assert_eq!(tv.fit_scale(224, 1280, 1000), 4, "4x is 1170 wide");
        assert_eq!(tv.fit_scale(224, 1100, 1000), 3, "width limits: 4x is 1170 wide");
        // 4:3 at 1x: every 7th column doubled
        let lut = crate::pixels::lut();
        let mut fb = frame(0x001F, 256, 224);
        for y in 0..224 {
            fb[y * 256] = 0x7C00;
        }
        let (pw, ph) = tv.size_at(224, 1);
        let mut out = vec![0u32; (pw * ph) as usize];
        scale_into_at(Frame { px: &fb, w: 256, h: 224 }, lut, pw as usize, ph as usize, &mut out, pw as usize, 0, 0);
        assert_eq!((out[0], out[1], out[2]), (lut[0x7C00], lut[0x7C00], lut[0x001F]), "column 0 shows twice");
    }

    #[test]
    fn filters() {
        let w = 8;
        let mut out = vec![0xFFFFFFu32; w * 8];
        scanlines(&mut out, w, 0, 0, 2, 4, 4);
        assert_eq!(out[0], 0xFFFFFF);
        assert_eq!(out[w], 0x999999);
        assert_eq!(out[w + 5], 0xFFFFFF);
        let mut a = vec![0x000000u32, 0xFFFFFF];
        let mut prev = Vec::new();
        frame_blend(&mut a, &mut prev);
        assert_eq!(a, vec![0x000000, 0xFFFFFF]);
        let mut b = vec![0xFFFFFFu32, 0xFFFFFF];
        frame_blend(&mut b, &mut prev);
        assert_eq!(b[0], 0x7F7F7F);
    }

    #[test]
    fn letterbox_placement_and_clipping() {
        let lut = crate::pixels::lut();
        let mut fb = frame(0x0001, 256, 224);
        fb[256 * 224 - 1] = 0x7C00;
        let (w, h) = (1280usize, 800usize);
        let mut out = vec![0x141414u32; w * h];
        scale_into_at(Frame { px: &fb, w: 256, h: 224 }, lut, 768, 672, &mut out, w, 256, 64);
        assert_eq!(out[63 * w + 256], 0x141414);
        assert_eq!(out[64 * w + 256], lut[1]);
        assert_eq!(out[(64 + 671) * w + 256 + 767], lut[0x7C00]);
        assert_eq!(out[(64 + 672) * w + 256], 0x141414);
        let mut small = vec![0u32; 100 * 100];
        scale_into_at(Frame { px: &fb, w: 256, h: 224 }, lut, 512, 448, &mut small, 100, -50, -30);
        assert_eq!(small[0], lut[1]);
    }
}
