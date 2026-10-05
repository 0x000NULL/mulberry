//! D Bench: the developer view (Strawberry's `docs/gui/SCREENS.md`, laid out for the SNES).
//! Night palette. The game at 2x with its timing and the 256 colours of CGRAM under it; on the
//! right the PPU's main registers, the eight S-DSP voices' envelope levels, and the 65816
//! (registers, P flags, emulation bit).
//!
//! Everything is read from the live machine with side-effect-free accessors; the core keeps no
//! capture for this screen.

use crate::config::{SCREEN_H, SCREEN_W};
use crate::glue::Console;
use crate::ui::fmt::fmt_frames;
use crate::ui::input::{Action, UiInput};
use crate::ui::text::Style;
use crate::ui::tokens::{font as f, layout as l, Palette, NIGHT};
use crate::ui::{widgets, Canvas};
use snes_core::cart::Region;
use snes_core::cpu::flag;

pub const GAME_SCALE: u32 = 2;
pub const VOICES: usize = 8;
const SEGMENTS: u32 = 32;
const SEG_HOT: u32 = 25;

/// Everything the screen reads that is not in the machine itself.
pub struct BenchCtx<'a> {
    pub console: &'a Console,
    pub code: &'a str,
    /// The library's save id (`battery` / `none`).
    pub save: &'a str,
    /// The region's frame rate.
    pub rate: f64,
    /// Host time spent emulating the last frame, and the wall time between the last two presents.
    pub host_ms: f64,
    pub paced_ms: f64,
    /// Device-side audio underruns (None without audio).
    pub audio_underruns: Option<u64>,
    /// The game is advancing (P) rather than halted on this screen.
    pub running: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchOutcome {
    None,
    /// Kept for the app's loop; the SNES view has nothing to switch.
    MutesChanged,
}

#[derive(Clone, Debug, Default)]
pub struct BenchScreen {
    /// The voice row under the keyboard focus (highlighted).
    pub focus: usize,
}

impl BenchScreen {
    pub fn new() -> Self {
        BenchScreen { focus: 0 }
    }

    pub fn update(&mut self, input: &UiInput) -> BenchOutcome {
        if input.action(Action::Up) {
            self.focus = (self.focus + VOICES - 1) % VOICES;
        }
        if input.action(Action::Down) {
            self.focus = (self.focus + 1) % VOICES;
        }
        BenchOutcome::None
    }

    pub fn render(&mut self, cv: &mut Canvas, ctx: &BenchCtx) {
        let pal = &NIGHT;
        let w = cv.width();
        cv.clear(pal.bg);
        let region = region_name(ctx.console.region);
        let context = format!("Developer view · {} · {} · {region}", ctx.code, crate::glue::abbrev_save(ctx.save));
        widgets::head(cv, "D", "Bench", Some(&context), None, pal);
        self.head_status(cv, ctx, pal);
        widgets::foot(
            cv,
            &[(&["P"], if ctx.running { "Halt" } else { "Run" }), (&["N"], "Step frame"), (&["Tab"], "Fast-forward"), (&["F5", "F7"], "Save · load"), (&["F4"], "Reset"), (&["F10"], "Dump registers")],
            Some(("F12", "Close bench")),
            pal,
        );

        // --- the game at 2x --------------------------------------------------------------
        let gx = l::MARGIN as i32;
        let gy = (l::HEAD_H + 17.0) as i32;
        let gw = SCREEN_W as i32 * GAME_SCALE as i32;
        let gh = SCREEN_H as i32 * GAME_SCALE as i32;
        cv.blit_indexed(ctx.console.framebuffer(), SCREEN_W, SCREEN_H, crate::pixels::lut(), gx, gy, GAME_SCALE as usize);
        let cap = Style::data(f::DATA_SMALL).color(pal.fg2);
        let cy = (gy + gh) as f32 + 8.0;
        let (_, fw, fh) = ctx.console.frame();
        cv.text(gx as f32, cy, &format!("{fw} × {fh} · {}× · nearest", GAME_SCALE), &cap);
        cv.text_right((gx + gw) as f32, cy, &format!("host {:.2} ms / frame · paced {:.2} ms", ctx.host_ms, ctx.paced_ms), &cap);

        // --- CGRAM under the picture -------------------------------------------------------
        self.cgram(cv, ctx, gx as f32, cy + 24.0, gw as f32, pal);

        // --- right column ----------------------------------------------------------------
        let cx = (gx + gw) as f32 + 48.0;
        let cw = w - l::MARGIN - cx;
        let mut y = l::HEAD_H + 17.0;
        y = self.ppu(cv, ctx, cx, y, cw, pal);
        y = self.sound(cv, ctx, cx, y + l::SECTION_GAP, cw, pal);
        self.cpu(cv, ctx, cx, y + l::SECTION_GAP, cw, pal);
    }

    fn head_status(&self, cv: &mut Canvas, ctx: &BenchCtx, pal: &Palette) {
        let word = if ctx.running { "RUNNING" } else { "HALTED" };
        let bus = &ctx.console.snes.bus;
        let text = format!("{word}  FR {}  LINE {} H {}", fmt_frames(bus.frames), bus.v, bus.h);
        let st = Style::data(f::DATA_SMALL + 0.5).color(pal.fg2);
        let tw = cv.measure(&text, &st);
        let x = cv.width() - l::MARGIN - tw;
        let y = (l::HEAD_H - l::HEAD_RULE - st.size * 1.2) / 2.0 + 1.0;
        cv.text(x, y, &text, &st);
        cv.fill_rect(x - 16.0, y + 3.0, 8.0, 8.0, pal.spot);
    }

    fn section(&self, cv: &mut Canvas, x: f32, y: f32, title: &str, context: &str, pal: &Palette) -> f32 {
        let ts = Style::display(18.0).color(pal.fg);
        let tw = cv.text(x, y, title, &ts);
        let cs = Style::label().color(pal.fg2);
        cv.text(x + tw + 10.0, y + 4.0, context, &cs);
        y + 26.0
    }

    /// The 256 colours of CGRAM as swatches, 16 to a row (sprite palettes in the lower half).
    fn cgram(&self, cv: &mut Canvas, ctx: &BenchCtx, x: f32, y: f32, w: f32, pal: &Palette) {
        let y = self.section(cv, x, y, "Palette", &format!("CGRAM · {:.2} FPS · CLOCK {}", ctx.rate, fmt_thousands(ctx.console.snes.bus.clock)), pal);
        let sw = (w / 16.0).floor();
        let sh = 9.0;
        for (i, &c) in ctx.console.snes.bus.ppu.cgram.iter().enumerate() {
            let (col, row) = (i % 16, i / 16);
            cv.fill_rect(x + col as f32 * sw, y + row as f32 * (sh + 2.0), sw - 2.0, sh, crate::pixels::rgb(c));
        }
    }

    fn ppu(&mut self, cv: &mut Canvas, ctx: &BenchCtx, x: f32, y: f32, w: f32, pal: &Palette) -> f32 {
        let p = &ctx.console.snes.bus.ppu;
        let y = self.section(cv, x, y, "Picture", &format!("MODE {} · INIDISP {}{:X}", p.bgmode & 7, if p.forced_blank { "BLANK " } else { "" }, p.brightness), pal);
        let ls = Style::data(f::DATA_SMALL).color(pal.fg2);
        let vs = Style::data(f::DATA_SMALL).color(pal.fg);
        // main and sub screen layers
        let rows: [(&str, u8); 2] = [("MAIN", p.tm), ("SUB", p.ts)];
        for (r, (name, v)) in rows.iter().enumerate() {
            let ry = y + r as f32 * 22.0;
            cv.text(x, ry + 2.0, name, &ls);
            let mut fx = x + 46.0;
            for (i, b) in ["1", "2", "3", "4", "O"].iter().enumerate() {
                flag_box(cv, fx, ry, b, v & (1 << i) != 0, &vs, &ls, pal);
                fx += 20.0;
            }
        }
        let ry = y + 2.0 * 22.0 + 4.0;
        cv.text(x, ry, &format!("CGWSEL {:02X}  CGADSUB {:02X}  SETINI {:02X}", p.cgwsel, p.cgadsub, p.setini), &vs);
        let (_, fw, fh) = ctx.console.frame();
        cv.text_right(x + w, ry, &format!("{fw}×{fh}"), &ls);
        cv.text(x, ry + 18.0, &format!("VRAM {:04X} · OBSEL {:02X} · MOSAIC {:02X}", p.vram_addr, p.obsel, p.mosaic), &ls);
        ry + 18.0 + 18.0
    }

    fn sound(&mut self, cv: &mut Canvas, ctx: &BenchCtx, x: f32, y: f32, w: f32, pal: &Palette) -> f32 {
        let apu = &ctx.console.snes.bus.apu;
        let mut ctxt = format!("32 000 HZ · SMP CYCLE {}", fmt_thousands(apu.cycles()));
        if let Some(u) = ctx.audio_underruns {
            ctxt.push_str(&format!(" · DEVICE UNDERRUNS {u}"));
        }
        let y = self.section(cv, x, y, "Sound", &ctxt, pal);
        let ls = Style::data(f::DATA_SMALL).color(pal.fg);
        let cs = Style::data(f::DATA_SMALL - 1.0).color(pal.fg2);
        let row_h = 20.0;
        let meter_x = x + 70.0;
        let cap_w = 90.0;
        let meter_w = w - 70.0 - cap_w - 8.0;
        let seg_w = (meter_w / SEGMENTS as f32).floor();
        for v in 0..VOICES {
            let ry = y + v as f32 * row_h;
            let st = if v == self.focus { ls.color(pal.spot) } else { ls };
            cv.text(x, ry + 2.0, &format!("VOICE {}", v + 1), &st);
            let (phase, level, _) = apu.voice_debug(v);
            let lit = meter_level(level);
            for s in 0..SEGMENTS {
                let sx = meter_x + s as f32 * seg_w;
                let c = if s >= lit {
                    pal.line
                } else if s >= SEG_HOT {
                    pal.spot
                } else {
                    pal.fg
                };
                cv.fill_rect(sx, ry + 3.0, seg_w - 2.0, 10.0, c);
            }
            let pitch = u16::from_le_bytes([apu.dsp_read((v as u8) << 4 | 2), apu.dsp_read((v as u8) << 4 | 3)]) & 0x3FFF;
            cv.text_right(x + w, ry + 3.0, &format!("{} · P {:04X}", phase_name(phase), pitch), &cs);
        }
        y + VOICES as f32 * row_h
    }

    fn cpu(&self, cv: &mut Canvas, ctx: &BenchCtx, x: f32, y: f32, w: f32, pal: &Palette) {
        let c = &ctx.console.snes.cpu;
        let y = self.section(cv, x, y, "CPU", if c.e { "65C816 · EMULATION" } else { "65C816 · NATIVE" }, pal);
        let ls = Style::data(f::DATA_SMALL).color(pal.fg2);
        let vs = Style::data(f::DATA_SMALL).color(pal.fg);
        let col_w = w / 4.0;
        let regs: [(&str, String); 8] = [
            ("A", format!("{:04X}", c.a)),
            ("X", format!("{:04X}", c.x)),
            ("Y", format!("{:04X}", c.y)),
            ("S", format!("{:04X}", c.s)),
            ("D", format!("{:04X}", c.d)),
            ("DB", format!("{:02X}", c.dbr)),
            ("P", format!("{:02X}", c.p)),
            ("PC", format!("{:02X}:{:04X}", c.pbr, c.pc)),
        ];
        for (i, (name, v)) in regs.iter().enumerate() {
            let cx = x + (i % 4) as f32 * col_w;
            let ry = y + (i / 4) as f32 * 20.0;
            cv.text(cx, ry, name, &ls);
            let st = if *name == "PC" { vs.color(pal.spot) } else { vs };
            cv.text(cx + 26.0, ry, v, &st);
        }
        let fy = y + 46.0;
        cv.text(x, fy + 2.0, "P", &ls);
        let flags = [("N", flag::N), ("V", flag::V), ("M", flag::M), ("X", flag::X), ("D", flag::D), ("I", flag::I), ("Z", flag::Z), ("C", flag::C)];
        let mut fx = x + 46.0;
        for (name, bit) in flags {
            flag_box(cv, fx, fy, name, c.p & bit != 0, &vs, &ls, pal);
            fx += 20.0;
        }
        flag_box(cv, fx + 12.0, fy, "E", c.e, &vs, &ls, pal);
    }
}

/// A 16 px flag square: filled when set.
#[allow(clippy::too_many_arguments)]
fn flag_box(cv: &mut Canvas, x: f32, y: f32, name: &str, on: bool, on_st: &Style, off_st: &Style, pal: &Palette) {
    if on {
        cv.fill_rect(x, y, 16.0, 16.0, pal.fg);
        cv.text_center(x + 8.0, y + 2.0, name, &on_st.color(pal.bg));
    } else {
        cv.stroke_rect(x, y, 16.0, 16.0, 1.0, pal.line);
        cv.text_center(x + 8.0, y + 2.0, name, off_st);
    }
}

pub fn region_name(r: Region) -> &'static str {
    match r {
        Region::Ntsc => "NTSC",
        Region::Pal => "PAL",
    }
}

/// The envelope phase number the DSP reports, as a word.
fn phase_name(p: u8) -> &'static str {
    match p {
        0 => "release",
        1 => "attack",
        2 => "decay",
        _ => "sustain",
    }
}

fn fmt_thousands(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Segments lit for an envelope level (0..=0x7FF).
pub fn meter_level(level: i32) -> u32 {
    ((level.clamp(0, 0x7FF) as f32 / 2047.0) * SEGMENTS as f32).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Fonts;

    #[test]
    fn meters_and_numbers() {
        assert_eq!(meter_level(0), 0);
        assert_eq!(meter_level(0x7FF), SEGMENTS);
        assert_eq!(meter_level(-5), 0);
        assert_eq!(fmt_thousands(1234567), "1 234 567");
        assert_eq!(region_name(Region::Pal), "PAL");
    }

    #[test]
    fn renders_a_running_machine() {
        let mut c = crate::glue::tests::console(false);
        for _ in 0..3 {
            c.run_frame();
        }
        let mut cv = Canvas::new(1280, 800, Fonts::new());
        let ctx = BenchCtx { console: &c, code: "00000000", save: "none", rate: 60.1, host_ms: 1.0, paced_ms: 16.6, audio_underruns: Some(0), running: true };
        let mut b = BenchScreen::new();
        b.render(&mut cv, &ctx);
        assert_eq!(cv.pixel(5, 400), NIGHT.bg);
        let mut inp = UiInput::default();
        inp.actions.push(Action::Up);
        b.update(&inp);
        assert_eq!(b.focus, VOICES - 1);
    }
}
