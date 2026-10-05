//! Visual review renders: `cargo test -p snes-frontend --release -- --ignored render_` writes
//! PNGs under `target/ui-renders/` to compare with the mocks (`docs/mocks/`) by eye.
//!
//! Screens that show a game use Super Mario World from `MULBERRY_ROMS` (the All-Stars combo
//! cart, driven by `tests/inputs/smw-yi1.toml` into Yoshi's Island 1) when it is there;
//! otherwise a synthetic test pattern stands in for the frame.

#![cfg(test)]

use crate::config::{SCREEN_H, SCREEN_W};
use crate::glue::Console;
use crate::ui::{Canvas, Fonts};
use crate::window::Frame;
use std::path::PathBuf;

pub fn out_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("target").join("ui-renders");
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Super Mario World `frames` into the YI1 script, if the dump is there.
pub fn sample_console(frames: u32) -> Option<Console> {
    let roms = std::env::var_os("MULBERRY_ROMS")?;
    let rom = PathBuf::from(roms).join("Super Mario All-Stars + Super Mario World (USA).sfc");
    let mut c = Console::open(&rom).ok()?;
    let script = snes_test::InputScript::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/inputs/smw-yi1.toml")).ok()?;
    snes_test::run_with_input(&mut c.snes, &script, frames, |_, _| {}).ok()?;
    c.run_frame();
    Some(c)
}

/// A 256x224 picture to draw over: SMW in YI1, or a test pattern.
pub fn sample_frame(frames: u32) -> Vec<u16> {
    match sample_console(frames) {
        Some(c) => c.framebuffer().to_vec(),
        None => crate::pinned::test_frame(frames % 7),
    }
}

/// Write a 256x224 picture of texels as a PNG at an integer scale (`name` is relative to
/// `out_dir()`).
pub fn write_frame_png(name: &str, fb: &[u16], scale: usize) {
    let (w, h) = (SCREEN_W * scale, SCREEN_H * scale);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            rgb.extend_from_slice(&crate::pixels::rgb(fb[(y / scale) * SCREEN_W + x / scale]));
        }
    }
    write_rgb_png(name, &rgb, w, h);
}

fn write_rgb_png(name: &str, rgb: &[u8], w: usize, h: usize) {
    let path = out_dir().join(name);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    let file = std::fs::File::create(&path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgb).unwrap();
    println!("wrote {}", path.display());
}

/// The window as it plays: the play chrome with the game at 3x in it (1280x800).
#[test]
#[ignore]
fn render_desk() {
    use crate::desk::{ControlsPanel, PauseCtx, PausePanel, PlayInfo};
    use crate::window::{scale_into_at, Shape};
    let fb = sample_frame(5150);
    let frame = Frame { px: &fb, w: SCREEN_W, h: SCREEN_H };
    let mut cv = Canvas::new(1280, 800, Fonts::new());
    let (area, _) = crate::desk::draw_play(&mut cv, &PlayInfo { game: "Super Mario World", status: "60.1 fps · 3× integer · 8:7", note: "mulberry 0.1.0 · .srm written 14:32" });
    let mut buf = Vec::new();
    cv.to_0rgb(&mut buf);
    for (name, shape) in [("desk-playing.png", Shape::default()), ("desk-playing-4-3.png", Shape { tv_4_3: true })] {
        let mut out = buf.clone();
        let (pw, ph) = shape.size_at(224, 3);
        let x = area.x as i32 + (area.w as i32 - pw as i32) / 2;
        let y = area.y as i32 + (area.h as i32 - ph as i32) / 2;
        scale_into_at(frame, crate::pixels::lut(), pw as usize, ph as usize, &mut out, 1280, x, y);
        let rgb: Vec<u8> = out.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        write_rgb_png(name, &rgb, 1280, 800);
    }
    let slots = crate::pinned::test_slots();
    let ctx = PauseCtx {
        game: "Super Mario World",
        frame,
        picture_size: (768, 672),
        slots: &slots,
        slot_cursor: 1,
        fast: false,
        fill: false,
        tv: false,
        scale: 3,
        cartridge: "battery save",
        srm_note: ".srm written 14:32",
        version: env!("CARGO_PKG_VERSION"),
    };
    PausePanel::new().render(&mut cv, &ctx);
    cv.save_png(&out_dir().join("desk-paused.png")).unwrap();
    let (mut k1, mut k2, mut pm) = (crate::input::default_keymap(), crate::input::default_keymap_p2(), crate::input::default_padmap());
    let mut c = ControlsPanel::new();
    let mut inp = crate::ui::input::UiInput { actions: vec![crate::ui::input::Action::Down; 2], ..Default::default() };
    c.update(&inp, [&mut k1, &mut k2], &mut pm);
    inp.actions = vec![crate::ui::input::Action::Confirm];
    c.update(&inp, [&mut k1, &mut k2], &mut pm);
    c.render(&mut cv, "Super Mario World", frame, (768, 672), [&k1, &k2], &pm, env!("CARGO_PKG_VERSION"));
    cv.save_png(&out_dir().join("desk-controls.png")).unwrap();
}
