//! Pinned output: xxh3-64 hashes of every screen's render, the in-game overlay, the window's
//! blit paths and the slot file bytes, plus the exact text of `settings.toml`. They guard
//! refactors that must not change a single pixel or byte (as Strawberry's and Crabapple's do).
//!
//! Every input is synthetic (no ROM, no `Games/`, no disk paths with a process id) and dates go
//! through [`crate::ui::fmt::test_clock`], so the hashes hold on any host and time zone. A
//! failing pin prints the new hash. Re-pin only after reviewing the PNGs that
//! `MULBERRY_PIN_RECORD=1 cargo test -p snes-frontend pinned -- --nocapture` writes to
//! `target/ui-renders/pinned/`, and say why in the commit.

#![cfg(test)]

use crate::config::{SCREEN_H, SCREEN_W};
use crate::overlay::Overlay;
use crate::ui::Canvas;

/// Unix time "now" for pinned renders: 2026-10-01 12:00:00 UTC.
pub const NOW: i64 = 1_790_856_000;

const PINS: &[(&str, u64)] = &[
    ("desk-controls", 0x61F70190FEC9343E),
    ("desk-controls-960", 0xC7CF194B2321053C),
    ("desk-controls-rebind", 0x5D9490372CC41F3E),
    ("desk-pause", 0x81465F1FC551B85C),
    ("desk-pause-960", 0x0D8E0E61F8E971C2),
    ("desk-pause-options", 0x263EE42C85440F8F),
    ("desk-play", 0x40C331A24E10CC19),
    ("desk-play-960", 0x67CE6D3EB355E129),
    ("library", 0x588D1DDE8634B674),
    ("library-960", 0x63B82684C4BC6986),
    ("library-empty", 0x94A7EA907AE0F30D),
    ("library-empty-nofolder", 0x640BCBF8C743320B),
    ("library-favourites", 0xCFC8A77CB037B046),
    ("library-favourites-none", 0x598F8DDC7B1E2607),
    ("library-chips", 0xAF70981231BA20AE),
    ("library-recent", 0x9F946ADEAB953779),
    ("library-unreadable", 0x05FF5FEFFFC95234),
    ("overlay-resume", 0x9A1A816963737F4B),
    ("overlay-toast", 0x3DA63BB64F47185D),
    ("settings-960-controls", 0xF1E1F7AEB891E46B),
    ("settings-960-system", 0x0A70E071393351B9),
    ("settings-controls", 0xC25F14E6966034B7),
    ("settings-controls-p2", 0xABF96B8AD17B92EE),
    ("settings-rebind", 0xE4CB79E1B3892461),
    ("settings-saves", 0x12E288A92FB52096),
    ("settings-system", 0x81D9E835F071A10C),
    ("slot-file", 0xA77E870416FE5456),
    ("states", 0xB2385D46433155F7),
    ("states-960", 0x045AF70A5FCE1894),
    ("states-dialog", 0xC00E78BCEA44846C),
    ("states-scrolled", 0x25E320CFB4E37679),
    ("window-frame-blend", 0xD337A2B63BBC7F21),
    ("window-hires", 0x7AF18C79F0CB31EA),
    ("window-interlace", 0xF1FC46960A97FAEB),
    ("window-lut", 0x2C580FFAA24B6FE1),
    ("window-scale3", 0xD283093563DBDC47),
    ("window-scanlines", 0xBDB4EF65AA0F5F87),
    ("window-tv-4-3", 0xB55A87B399ADD796),
];

const RECORD: &str = "MULBERRY_PIN_RECORD";

pub fn hash_bytes(b: &[u8]) -> u64 {
    xxhash_rust::xxh3::xxh3_64(b)
}

pub fn canvas_hash(cv: &Canvas) -> u64 {
    hash_bytes(cv.data())
}

/// [`check`] a canvas; in record mode also write it to `target/ui-renders/pinned/<name>.png`.
pub fn check_canvas(name: &str, cv: &Canvas) {
    if std::env::var_os(RECORD).is_some() {
        let d = crate::render_tests::out_dir().join("pinned");
        std::fs::create_dir_all(&d).unwrap();
        cv.save_png(&d.join(format!("{name}.png"))).unwrap();
    }
    check(name, canvas_hash(cv));
}

/// [`check`] a 256x224 picture of texels; in record mode also write it at 4x as a PNG.
pub fn check_frame(name: &str, fb: &[u16]) {
    if std::env::var_os(RECORD).is_some() {
        crate::render_tests::write_frame_png(&format!("pinned/{name}.png"), fb, 4);
    }
    check(name, frame_hash(fb));
}

fn frame_hash(fb: &[u16]) -> u64 {
    hash_bytes(&fb.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>())
}

fn u32_hash(v: &[u32]) -> u64 {
    hash_bytes(&v.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>())
}

/// Fail unless `got` is the pinned hash for `name`. `MULBERRY_PIN_RECORD=1` prints every hash as
/// a `PINS` row instead (`--nocapture`), for collecting new pins after review.
pub fn check(name: &str, got: u64) {
    let want = PINS.iter().find(|(n, _)| *n == name).map(|p| p.1);
    if std::env::var_os(RECORD).is_some() {
        println!("PIN (\"{name}\", 0x{got:016X}),{}", if want == Some(got) { "" } else { " // changed" });
        return;
    }
    assert!(
        want == Some(got),
        "pin {name}: got 0x{got:016X}, pinned {}. Review the render before re-pinning in src/pinned.rs",
        want.map_or("nothing".to_string(), |w| format!("0x{w:016X}"))
    );
}

/// A deterministic 256x224 BGR555 picture: hue across, brightness down, a 16 px checkerboard of
/// a grey varied by `seed`.
pub fn test_frame(seed: u32) -> Vec<u16> {
    let mut fb = vec![0u16; SCREEN_W * SCREEN_H];
    for y in 0..SCREEN_H {
        for x in 0..SCREEN_W {
            let checker = ((x / 16) + (y / 16) + seed as usize).is_multiple_of(2);
            let r = (x * 32 / SCREEN_W) as u16;
            let g = (y * 32 / SCREEN_H) as u16;
            let b = (31 - r + seed as u16 * 3) & 31;
            let grey = (8 + seed as u16 * 5) & 31;
            fb[y * SCREEN_W + x] = if checker { r | g << 5 | b << 10 } else { grey | grey << 5 | grey << 10 };
        }
    }
    fb
}

/// The slot set the pause panel shows in pins: slots 1-3 full (3 can't load), 4 empty.
pub fn test_slots() -> crate::slots::SlotSet {
    use std::time::{Duration, UNIX_EPOCH};
    let mut set = crate::slots::SlotSet { slots: vec![None; 9] };
    for (n, mins) in [(1u8, 5u64), (2, 60 * 30), (3, 60 * 60 * 30)] {
        set.set(crate::slots::SlotMeta {
            slot: n,
            path: std::path::PathBuf::from(format!("game.s{n}.state")),
            frame: n as u64 * 1000,
            saved_at: UNIX_EPOCH + Duration::from_secs(NOW as u64 - mins * 60),
            play_secs: n as u64 * 300,
            core_ver: snes_core::state::STATE_VERSION,
            emulator: "0.1.0".into(),
            size: 300_000,
            frame_full: test_frame(n as u32),
            broken: if n == 3 { Some("state format 2".into()) } else { None },
        });
    }
    set
}

#[test]
fn pinned_overlay() {
    let mut fb = test_frame(0);
    Overlay::new(&mut fb).toast("SAVED TO SLOT 2");
    check_frame("overlay-toast", &fb);
    let mut fb = test_frame(2);
    let mut o = Overlay::new(&mut fb);
    o.dim();
    crate::overlay::resume::draw(&mut o);
    check_frame("overlay-resume", &fb);
}

#[test]
fn pinned_desk() {
    use crate::desk::{ControlsPanel, PauseCtx, PausePanel, PlayInfo};
    use crate::ui::input::{Action, UiInput};
    use crate::ui::Fonts;
    use crate::window::Frame;
    crate::ui::fmt::test_clock::freeze(NOW);
    let fb = test_frame(4);
    let frame = Frame { px: &fb, w: SCREEN_W, h: SCREEN_H };
    let slots = test_slots();
    for (w, h, suffix) in [(1280u32, 800u32, ""), (960, 640, "-960")] {
        let mut cv = Canvas::new(w, h, Fonts::new());
        crate::desk::draw_play(&mut cv, &PlayInfo { game: "Super Mario World", status: "60.1 fps · 3× integer · 8:7", note: "mulberry 0.1.0 · .srm written 14:32" });
        check_canvas(&format!("desk-play{suffix}"), &cv);
        let scale = if w == 1280 { 3 } else { 2 };
        let ctx = PauseCtx {
            game: "Super Mario World",
            frame,
            picture_size: (256 * scale, 224 * scale),
            slots: &slots,
            slot_cursor: 1,
            fast: false,
            fill: false,
            tv: false,
            scale,
            cartridge: "SuperFX · battery save",
            srm_note: ".srm written 14:32",
            version: "0.1.0",
        };
        let mut p = PausePanel::new();
        p.render(&mut cv, &ctx);
        check_canvas(&format!("desk-pause{suffix}"), &cv);
        let (mut k1, mut k2, mut pm) = (crate::input::default_keymap(), crate::input::default_keymap_p2(), crate::input::default_padmap());
        let mut c = ControlsPanel::new();
        c.render(&mut cv, "Super Mario World", frame, (256 * scale, 224 * scale), [&k1, &k2], &pm, "0.1.0");
        check_canvas(&format!("desk-controls{suffix}"), &cv);
        if w == 1280 {
            // focus the A row and start rebinding it: "Press a key…" and A ringed, as the mock
            let mut inp = UiInput { actions: vec![Action::Down, Action::Down], ..Default::default() };
            c.update(&inp, [&mut k1, &mut k2], &mut pm);
            inp.actions = vec![Action::Confirm];
            c.update(&inp, [&mut k1, &mut k2], &mut pm);
            c.render(&mut cv, "Super Mario World", frame, (768, 672), [&k1, &k2], &pm, "0.1.0");
            check_canvas("desk-controls-rebind", &cv);
            // the pause panel with fast-forward on, Fill and 4:3 chosen, focus on the states
            let ctx = PauseCtx { fast: true, fill: true, tv: true, slot_cursor: 2, cartridge: "battery save", srm_note: "", ..ctx };
            let mut p = PausePanel::new();
            let inp = UiInput { actions: vec![Action::Down, Action::Down, Action::Down, Action::Right], ..Default::default() };
            p.update(&inp, true, true);
            p.render(&mut cv, &ctx);
            check_canvas("desk-pause-options", &cv);
        }
    }
}

#[test]
fn pinned_window_blits() {
    use crate::window::{frame_blend, scale_into_at, scanlines, Frame, Shape};
    let lut = crate::pixels::lut();
    check("window-lut", u32_hash(lut));
    let fb = test_frame(3);
    let frame = Frame { px: &fb, w: SCREEN_W, h: SCREEN_H };
    let (w, h) = (1280usize, 800usize);
    let mut out = vec![0x141414u32; w * h];
    scale_into_at(frame, lut, 768, 672, &mut out, w, 256, 64);
    check("window-scale3", u32_hash(&out));
    scanlines(&mut out, w, 256, 64, 3, 768, 672);
    check("window-scanlines", u32_hash(&out));
    let mut prev = vec![0x00FF00FFu32; w * h];
    frame_blend(&mut out, &mut prev);
    check("window-frame-blend", u32_hash(&out));
    let tv = Shape { tv_4_3: true };
    let (pw, ph) = tv.size_at(224, 3);
    let mut out = vec![0x141414u32; w * h];
    scale_into_at(frame, lut, pw as usize, ph as usize, &mut out, w, (w as i32 - pw as i32) / 2, (h as i32 - ph as i32) / 2);
    check("window-tv-4-3", u32_hash(&out));
    // a hi-res frame and an interlaced one fill the same 3x rectangle
    let hires: Vec<u16> = (0..512 * 224).map(|i| fb[(i / 512) * 256 + (i % 512) / 2] ^ ((i as u16 & 1) * 0x1F)).collect();
    let mut out = vec![0x141414u32; w * h];
    scale_into_at(Frame { px: &hires, w: 512, h: 224 }, lut, 768, 672, &mut out, w, 256, 64);
    check("window-hires", u32_hash(&out));
    let inter: Vec<u16> = (0..256 * 448).map(|i| fb[(i / 512) * 256 + i % 256] ^ (((i / 256) as u16 & 1) * 0x3E0)).collect();
    let mut out = vec![0x141414u32; w * h];
    scale_into_at(Frame { px: &inter, w: 256, h: 448 }, lut, 768, 672, &mut out, w, 256, 64);
    check("window-interlace", u32_hash(&out));
}

#[test]
fn pinned_slot_file() {
    let fb = test_frame(5);
    let bytes = crate::glue::SNES_SLOTS.encode(27_400, 1_790_000_000, 458, &fb, b"core state body");
    assert_eq!(&bytes[..4], b"SNSL");
    // The emulator version string sits at byte 38 and moves header_len (bytes 8..12) with its
    // length; both follow the release, so they are checked here and left out of the hash.
    let name = env!("CARGO_PKG_VERSION").as_bytes();
    assert_eq!(&bytes[36..38], &(name.len() as u16).to_le_bytes());
    assert_eq!(&bytes[38..38 + name.len()], name);
    let header_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    assert_eq!(header_len, 38 + name.len() + SCREEN_W * SCREEN_H * 2);
    let mut stable = bytes[..8].to_vec();
    stable.extend_from_slice(&bytes[12..36]);
    stable.extend_from_slice(&bytes[38 + name.len()..]);
    check("slot-file", hash_bytes(&stable));
}

#[test]
fn pinned_settings_file() {
    use crate::settings::Settings;
    use std::path::PathBuf;
    let dir = std::env::temp_dir().join(format!("mulberry-pin-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("in.toml");
    // an unknown key and table survive; a bad value falls back to its default
    std::fs::write(&src, "volume = 99\nfilter = \"scanlines\"\nfuture_key = \"kept\"\n\n[future_table]\nx = 1\n").unwrap();
    let mut s = Settings::load(&src);
    s.library_folders = vec![PathBuf::from("C:/Games"), PathBuf::from("D:/Emulation/SNES")];
    s.audio_device = Some("Speakers (Realtek Audio)".into());
    s.window = Some((1280, 800));
    let out = dir.join("settings.toml");
    s.save(&out).unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    if std::env::var_os(RECORD).is_some() {
        std::fs::write(crate::render_tests::out_dir().join("settings.toml"), &text).unwrap();
        return;
    }
    assert_eq!(text, SETTINGS_TOML, "settings.toml changed:\n{text}");
}

const SETTINGS_TOML: &str = r#"# Mulberry settings. Edited by the Settings screen; unknown keys are kept.
audio = "on"
audio_device = "Speakers (Realtek Audio)"
autosave_frames = 60
ff_limit = "x4"
filter = "scanlines"
future_key = "kept"
library_folders = [
    "C:/Games",
    "D:/Emulation/SNES",
]
library_tab = "all"
pacing = "audio_clocked"
picture = "largest"
pixel_aspect = "square"
resume = "ask"
rewind_seconds = 10
run_ahead = 0
volume = 10
window = [
    1280,
    800,
]

[future_table]
x = 1

[gamepad]
A = "East"
B = "South"
DOWN = "D↓"
L = "LB"
LEFT = "D←"
R = "RB"
RIGHT = "D→"
SELECT = "Select"
START = "Start"
UP = "D↑"
X = "North"
Y = "West"

[hotkeys]
fast_forward = "Tab"

[hotkeys.keys]
bench = "F12"
dump_io = "F10"
frame_step = "N"
load_state = "F7"
pause = "P"
reset = "F4"
rewind = "Bksp"
save_now = "F6"
save_state = "F5"
save_states = "F2"
screenshot = "F11"

[keymap]
A = "X"
B = "Z"
DOWN = "↓"
L = "Q"
LEFT = "←"
R = "W"
RIGHT = "→"
SELECT = "R Shift"
START = "Enter"
UP = "↑"
X = "S"
Y = "A"

[keymap_p2]
A = "B"
B = "V"
DOWN = "K"
L = "R"
LEFT = "J"
R = "T"
RIGHT = "L"
SELECT = "1"
START = "2"
UP = "I"
X = "G"
Y = "F"
"#;
