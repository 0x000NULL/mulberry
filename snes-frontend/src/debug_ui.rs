//! Hotkeys and the debug actions behind them (register dump, screenshot, title bar text).

use anyhow::Result;
use minifb::Key;
use crate::glue::Console;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Esc or P: open/close the pause menu (pauses the game)
    Pause,
    /// N (while paused)
    FrameStep,
    /// F10
    DumpIo,
    /// F11
    Screenshot,
    /// F6: write the battery save (.srm) now
    SaveNow,
    /// F5: save the current slot
    SaveState,
    /// F7: load the current slot
    LoadState,
    /// F12: developer bench view
    Bench,
    /// F2: the save states screen
    SaveStates,
    /// F4: press the console's reset button
    Reset,
    /// Backspace, held: play backwards through the last seconds (Settings › Rewind)
    Rewind,
}

/// Default hotkeys; `HotkeyMap` carries the live (rebindable) copy.
pub const HOTKEYS: &[(Key, Hotkey)] = &[
    (Key::Escape, Hotkey::Pause),
    (Key::P, Hotkey::Pause),
    (Key::N, Hotkey::FrameStep),
    (Key::F10, Hotkey::DumpIo),
    (Key::F11, Hotkey::Screenshot),
    (Key::F6, Hotkey::SaveNow),
    (Key::F5, Hotkey::SaveState),
    (Key::F7, Hotkey::LoadState),
    (Key::F12, Hotkey::Bench),
    (Key::F2, Hotkey::SaveStates),
    (Key::F4, Hotkey::Reset),
    (Key::Backspace, Hotkey::Rewind),
];

/// Live hotkey bindings (Settings can change them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyMap {
    pub keys: Vec<(Key, Hotkey)>,
    /// Held key for fast-forward.
    pub fast_forward: Key,
}

impl Default for HotkeyMap {
    fn default() -> Self {
        HotkeyMap { keys: HOTKEYS.to_vec(), fast_forward: Key::Tab }
    }
}

impl HotkeyMap {
    /// Hotkeys among this frame's edge-triggered key presses.
    pub fn pressed(&self, input: &crate::ui::input::UiInput) -> Vec<Hotkey> {
        let mut out: Vec<Hotkey> = Vec::new();
        for (k, h) in &self.keys {
            if input.pressed(*k) && !out.contains(h) {
                out.push(*h);
            }
        }
        out
    }

    /// The first key bound to `h` (for keycaps).
    pub fn key_for(&self, h: Hotkey) -> Option<Key> {
        self.keys.iter().find(|(_, x)| *x == h).map(|(k, _)| *k)
    }
}

/// F10: print the CPU state, the PPU registers and the line position.
pub fn dump_io(c: &Console) {
    let (cpu, bus) = (&c.snes.cpu, &c.snes.bus);
    let p = &bus.ppu;
    println!("--- frame {} V {} H {} ---", bus.frames, bus.v, bus.h);
    println!(
        "PC {:02X}:{:04X} A {:04X} X {:04X} Y {:04X} S {:04X} D {:04X} DB {:02X} P {:02X} E {}",
        cpu.pbr, cpu.pc, cpu.a, cpu.x, cpu.y, cpu.s, cpu.d, cpu.dbr, cpu.p, cpu.e as u8
    );
    println!(
        "INIDISP {}{:X} BGMODE {:02X} TM {:02X} TS {:02X} CGWSEL {:02X} CGADSUB {:02X} SETINI {:02X} VRAM {:04X}",
        if p.forced_blank { "blank " } else { "" },
        p.brightness,
        p.bgmode,
        p.tm,
        p.ts,
        p.cgwsel,
        p.cgadsub,
        p.setini,
        p.vram_addr
    );
}

/// `<rom stem>-<frame>.png` beside the ROM.
pub fn screenshot_path(rom: &Path, frame: u64) -> PathBuf {
    let stem = rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "snes".into());
    rom.with_file_name(format!("{stem}-{frame}.png"))
}

/// F11: write the current frame, at the size the core made it, as PNG. Returns the path.
pub fn screenshot(c: &Console, rom: &Path) -> Result<PathBuf> {
    let path = screenshot_path(rom, c.frame_count());
    snes_test::write_png(&c.snes, &path)?;
    Ok(path)
}

/// Everything the title bar shows.
pub struct TitleInfo<'a> {
    pub game: &'a str,
    pub code: &'a str,
    pub fps: f64,
    pub paused: bool,
    pub fast_forward: bool,
    /// `Some((device_rate, underruns))` when audio is on.
    pub audio: Option<(u32, u64)>,
}

pub fn format_title(t: &TitleInfo) -> String {
    let mut s = format!("{} [{}] - {:.1} fps", t.game, t.code, t.fps);
    if t.paused {
        s.push_str(" [PAUSED]");
    }
    if t.fast_forward {
        s.push_str(" [FF]");
    }
    match t.audio {
        Some((rate, underruns)) => s.push_str(&format!(" - audio {} Hz, underruns {}", rate, underruns)),
        None => s.push_str(" - no audio"),
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_path_beside_rom() {
        let p = screenshot_path(Path::new("C:/Games/Super Mario World (USA).zip"), 1234);
        assert_eq!(p, PathBuf::from("C:/Games/Super Mario World (USA)-1234.png"));
        let p = screenshot_path(Path::new("rom.sfc"), 0);
        assert_eq!(p, PathBuf::from("rom-0.png"));
    }

    #[test]
    fn title_text() {
        let t = TitleInfo { game: "Super Mario World", code: "MW  ", fps: 60.1, paused: false, fast_forward: false, audio: Some((48000, 2)) };
        assert_eq!(format_title(&t), "Super Mario World [MW  ] - 60.1 fps - audio 48000 Hz, underruns 2");
        let t = TitleInfo { game: "X", code: "00000000", fps: 0.0, paused: true, fast_forward: true, audio: None };
        assert_eq!(format_title(&t), "X [00000000] - 0.0 fps [PAUSED] [FF] - no audio");
    }

    #[test]
    fn every_hotkey_has_a_default_key() {
        let hk = HotkeyMap::default();
        for h in crate::settings::ALL_HOTKEYS {
            assert!(hk.key_for(h).is_some(), "{h:?}");
        }
        assert_eq!(hk.key_for(Hotkey::Reset), Some(Key::F4));
    }
}
