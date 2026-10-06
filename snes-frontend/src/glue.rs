//! How `snes_core` plugs into the generic frontend traits.
//!
//! The core's frame is BGR555 of a variable size (256 or 512 wide; 224, 239, 448 or 478
//! high). The window shows it as it is; everything else (slot pictures, the library, the
//! overlay, thumbnails) works on a fixed 256x224 copy, [`Console::picture`]: hi-res pairs are
//! averaged, interlaced fields take the even lines, and a 239-line frame shows its top 224.

use crate::library::{Art, Platform, RomInfo};
use crate::saves::SaveRam;
use crate::slots::{SlotFormat, Snapshot};
use anyhow::{Context, Result};
use snes_core::cart::{Chip, Region};
use snes_core::Snes;
use std::path::{Path, PathBuf};

/// The fixed picture size of the frontend (slots, library art, overlay).
pub const PIC_W: usize = 256;
pub const PIC_H: usize = 224;

/// Mulberry's slot files: `SNSL`, the core's state version, a 256x224 BGR555 picture.
pub const SNES_SLOTS: SlotFormat = SlotFormat {
    magic: *b"SNSL",
    core_version: snes_core::state::STATE_VERSION,
    emulator: env!("CARGO_PKG_VERSION"),
    frame_w: PIC_W,
    frame_h: PIC_H,
};

/// Where a session that quits mid-game keeps its place (`<rom>.s9.state`): past the eight
/// slots, so the slot lists never show it.
pub const RESUME_SLOT: u8 = 9;

/// The core's audio rate: one stereo sample per 32 SMP cycles.
pub const AUDIO_RATE: u32 = 32_000;

/// Battery saves are `<stem>.srm` beside the game (for a `.zip`, the zip's stem).
pub fn save_path_for(rom: &Path) -> PathBuf {
    rom.with_extension("srm")
}

/// A game in the frontend: the core plus what the frontend keeps about it.
pub struct Console {
    pub snes: Snes,
    picture: Vec<u16>,
    /// CRC-32 of the SRAM as last reported clean (`save_dirty`).
    sram_crc: u32,
    pub region: Region,
    pub chips: Vec<Chip>,
    pub battery: bool,
    pub game_code: Option<String>,
    samples: Vec<i16>,
}

impl Console {
    pub fn new(snes: Snes) -> Console {
        let h = &snes.bus.cart.header;
        let (region, chips, battery, game_code) =
            (h.region, h.chips.clone(), h.battery && !snes.bus.cart.sram.is_empty(), h.game_code.clone());
        let sram_crc = snes_core::crc32::crc32(&snes.bus.cart.sram);
        let mut c = Console { snes, picture: vec![0; PIC_W * PIC_H], sram_crc, region, chips, battery, game_code, samples: Vec::new() };
        c.refresh_picture();
        c
    }

    /// Loads a ROM file (.sfc / .smc, or a .zip holding one) and powers on.
    pub fn open(rom: &Path) -> Result<Console> {
        let data = snes_test::load_rom(rom)?;
        let snes = Snes::from_rom(&data).with_context(|| format!("{}", rom.display()))?;
        Ok(Console::new(snes))
    }

    pub fn run_frame(&mut self) {
        self.snes.run_frame();
        self.refresh_picture();
    }

    pub fn reset(&mut self) {
        self.snes.reset();
    }

    /// Audio produced since the last call, 32 kHz stereo frames appended to `out`.
    pub fn drain_audio(&mut self, out: &mut Vec<[i16; 2]>) {
        self.samples.clear();
        self.snes.drain_audio(&mut self.samples);
        out.extend(self.samples.as_chunks::<2>().0.iter().copied());
    }

    pub fn audio_rate(&self) -> u32 {
        AUDIO_RATE
    }

    /// Buttons of a port (`snes_core::bus::button` bits).
    pub fn set_buttons(&mut self, port: usize, mask: u16) {
        self.snes.set_buttons(port, mask);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn buttons(&self, port: usize) -> u16 {
        self.snes.bus.pads[port]
    }

    /// Frames emulated since power-on (kept in save states).
    pub fn frame_count(&self) -> u64 {
        self.snes.frames()
    }

    pub fn crc32(&self) -> u32 {
        self.snes.rom_crc
    }

    pub fn save_state(&self) -> Vec<u8> {
        self.snes.save_state()
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), snes_core::state::StateError> {
        self.snes.load_state(data)?;
        self.refresh_picture();
        Ok(())
    }

    /// The finished frame as the core made it: BGR555, width, height.
    pub fn frame(&self) -> (&[u16], usize, usize) {
        self.snes.frame()
    }

    /// The frame at the frontend's fixed 256x224 (see the module docs).
    pub fn framebuffer(&self) -> &[u16] {
        &self.picture
    }

    fn refresh_picture(&mut self) {
        let (fb, w, h) = self.snes.frame();
        fit_picture(fb, w, h, &mut self.picture);
    }

    /// The battery SRAM, `None` when the cartridge keeps none.
    pub fn save_data(&self) -> Option<Vec<u8>> {
        self.battery.then(|| self.snes.bus.cart.sram.clone())
    }

    pub fn load_save(&mut self, data: &[u8]) {
        let sram = &mut self.snes.bus.cart.sram;
        let n = sram.len().min(data.len());
        sram[..n].copy_from_slice(&data[..n]);
        self.sram_crc = snes_core::crc32::crc32(sram);
    }

    /// Whether the SRAM changed since the last call (by checksum; the core keeps no flag).
    pub fn save_dirty(&mut self) -> bool {
        if !self.battery {
            return false;
        }
        let crc = snes_core::crc32::crc32(&self.snes.bus.cart.sram);
        let dirty = crc != self.sram_crc;
        self.sram_crc = crc;
        dirty
    }

    /// The pause panel's cartridge line: `[CHIP] · battery save`, `battery save`, `no save`.
    pub fn cartridge_line(&self) -> String {
        cartridge_line(&self.chips, self.battery)
    }
}

/// `SuperFX · battery save`, `battery save`, `DSP-1 · no save`, ...
pub fn cartridge_line(chips: &[Chip], battery: bool) -> String {
    let save = save_name(save_kind(battery));
    match chips.first() {
        Some(c) => format!("{} · {save}", c.name()),
        None => save.to_string(),
    }
}

/// Fits a core frame into the fixed 256x224 picture.
pub fn fit_picture(fb: &[u16], w: usize, h: usize, out: &mut [u16]) {
    let interlaced = h > 300;
    for y in 0..PIC_H {
        let sy = if interlaced { y * 2 } else { y };
        if sy >= h {
            out[y * PIC_W..(y + 1) * PIC_W].fill(0);
            continue;
        }
        let row = &fb[sy * w..(sy + 1) * w];
        let dst = &mut out[y * PIC_W..(y + 1) * PIC_W];
        if w == 512 {
            for (x, d) in dst.iter_mut().enumerate() {
                *d = average(row[x * 2], row[x * 2 + 1]);
            }
        } else {
            dst.copy_from_slice(&row[..PIC_W]);
        }
    }
}

/// Per-channel average of two BGR555 colours.
#[inline]
pub fn average(a: u16, b: u16) -> u16 {
    let ch = |s: u16| ((((a >> s) & 31) + ((b >> s) & 31)) / 2) << s;
    ch(0) | ch(5) | ch(10)
}

/// A running machine as the generic save and slot code sees it.
pub struct Machine<'a>(pub &'a mut Console);

impl Snapshot for Machine<'_> {
    fn save_state(&self) -> Vec<u8> {
        self.0.save_state()
    }
    fn load_state(&mut self, body: &[u8]) -> Result<(), String> {
        self.0.load_state(body).map_err(|e| e.to_string())
    }
    fn frame_count(&self) -> u64 {
        self.0.frame_count()
    }
    fn picture(&self) -> &[u16] {
        self.0.framebuffer()
    }
    /// The slot's `.png` for the Fruit Basket launcher: the picture as the screen shows it.
    fn picture_rgb(&self) -> Option<Vec<u8>> {
        Some(crate::pixels::frame_rgb(self.0.framebuffer()))
    }
}

impl SaveRam for Machine<'_> {
    fn save_dirty(&mut self) -> bool {
        self.0.save_dirty()
    }
    fn save_data(&self) -> Option<Vec<u8>> {
        self.0.save_data()
    }
    fn load_save(&mut self, data: &[u8]) {
        self.0.load_save(data)
    }
}

/// The slots of `rom`.
pub fn scan_slots(rom: &Path) -> crate::slots::SlotSet {
    SNES_SLOTS.scan(rom)
}

/// The game code the library and the title bar show: the four-letter code from the extended
/// header when there is one, else the CRC-32 of the image as 8 hex digits.
pub fn code_of(game_code: Option<&str>, crc32: u32) -> String {
    match game_code {
        Some(c) if c.len() == 4 => c.to_string(),
        _ => format!("{crc32:08X}"),
    }
}

/// The library's save id: `battery` for battery-backed SRAM, else `none`.
pub fn save_kind(battery: bool) -> &'static str {
    if battery { "battery" } else { "none" }
}

/// Save id abbreviation for the cartridge label and the Bench head.
pub fn abbrev_save(save: &str) -> &'static str {
    match save {
        "battery" => "BATT",
        _ => "NONE",
    }
}

/// Longer save name for the library details row.
pub fn save_name(save: &str) -> &'static str {
    match save {
        "battery" => "battery save",
        _ => "no save",
    }
}

/// Frames a title capture runs (10 s of game time: past the logos, before most attract modes).
pub const CAPTURE_FRAMES: u32 = 600;

/// The library's view of the SNES: `.sfc` / `.smc` / `.zip` files, cartridge headers, slot
/// frames, and title captures run headless.
pub struct SnesPlatform;

/// A 256x224 picture as art.
pub fn art_from_picture(pic: &[u16]) -> Art {
    Art::new(PIC_W, PIC_H, crate::pixels::frame_rgb(&pic[..PIC_W * PIC_H]))
}

/// Writes a 256x224 picture as a PNG (temp file + rename).
pub fn write_picture_png(pic: &[u16], out: &Path) -> Result<()> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let png = crate::slots::encode_png(PIC_W, PIC_H, &crate::pixels::frame_rgb(pic))?;
    let tmp = out.with_extension("png.tmp");
    std::fs::write(&tmp, png).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, out).with_context(|| format!("renaming {}", tmp.display()))?;
    Ok(())
}

/// A cartridge's library tab: the enhancement chip on its board that Mulberry emulates
/// (`superfx`, `sa1`, `dsp1`, `sdd1`, `spc7110`), `""` for none or for one it doesn't run.
pub fn chip_tag(h: &snes_core::cart::Header) -> &'static str {
    use snes_core::cart::{Chip, DspKind};
    // In the order the core picks the chip (`Coproc::for_header`).
    for (chip, tag) in [
        (Chip::Sa1, "sa1"),
        (Chip::Sdd1, "sdd1"),
        (Chip::Spc7110, "spc7110"),
        (Chip::SuperFx, "superfx"),
        (Chip::Dsp(DspKind::Dsp1), "dsp1"),
    ] {
        if h.has_chip(chip) {
            return tag;
        }
    }
    ""
}

/// The label a library tab shows for a [`chip_tag`].
pub fn chip_tab_label(tag: &str) -> String {
    match tag {
        "superfx" => "SuperFX".into(),
        "sa1" => "SA-1".into(),
        "dsp1" => "DSP-1".into(),
        "sdd1" => "S-DD1".into(),
        "spc7110" => "SPC7110".into(),
        other => other.to_uppercase(),
    }
}

impl Platform for SnesPlatform {
    fn extensions(&self) -> &'static [&'static str] {
        &["sfc", "smc", "zip"]
    }

    fn probe(&self, path: &Path) -> RomInfo {
        self.probe_system(path).0
    }

    /// The library tabs: one per enhancement chip Mulberry runs ([`chip_tag`]), `""` for a plain
    /// cartridge (and one it can't read).
    fn probe_system(&self, path: &Path) -> (RomInfo, String) {
        let rom = match snes_test::load_rom(path) {
            Ok(rom) => rom,
            Err(e) => return (RomInfo { unreadable: Some(format!("{e:#}")), ..RomInfo::default() }, String::new()),
        };
        let rom_len = rom.len() as u64;
        let cart = match snes_core::cart::Cart::load(&rom) {
            Ok(c) => c,
            Err(e) => return (RomInfo { rom_len, unreadable: Some(e.to_string()), ..RomInfo::default() }, String::new()),
        };
        let h = &cart.header;
        let crc = snes_core::crc32::crc32(cart.rom());
        let battery = h.battery && h.sram_size.max(h.expansion_ram_size) > 0;
        let header_title = if h.title.trim().is_empty() {
            path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            h.title.clone()
        };
        let info = RomInfo {
            rom_len,
            code: code_of(h.game_code.as_deref(), crc),
            version: h.version,
            save: save_kind(battery).into(),
            header_title,
            unreadable: None,
        };
        (info, chip_tag(h).to_string())
    }

    fn slot_art(&self, rom: &Path) -> Option<Art> {
        SNES_SLOTS.scan(rom).latest().map(|m| art_from_picture(&m.frame_full[..]))
    }

    /// Run `rom` for [`CAPTURE_FRAMES`] and write the final picture to `out`.
    fn capture_title(&self, rom: &Path, out: &Path) -> Result<Art> {
        let mut c = Console::open(rom)?;
        let mut sink = Vec::new();
        for _ in 0..CAPTURE_FRAMES {
            c.run_frame();
            sink.clear();
            c.drain_audio(&mut sink);
        }
        write_picture_png(c.framebuffer(), out)?;
        Ok(art_from_picture(c.framebuffer()))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::library::capture::read_png;
    use crate::library::scan::scan_collect;
    use crate::saves::SaveManager;
    use crate::slots::slot_path;
    use std::fs;

    /// A minimal LoROM cart (32 KiB) whose program loops forever. `battery` declares 2 KiB of
    /// battery SRAM, and the program then writes $42 to $70:0000 every pass of its loop.
    pub fn test_rom(battery: bool) -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        let code: &[u8] = if battery {
            // SEI; CLC; XCE; LDA #$42; STA $700000; BRA back to the LDA
            &[0x78, 0x18, 0xFB, 0xA9, 0x42, 0x8F, 0x00, 0x00, 0x70, 0x80, 0xF8]
        } else {
            // SEI; BRA -2
            &[0x78, 0x80, 0xFE]
        };
        rom[..code.len()].copy_from_slice(code);
        let h = &mut rom[0x7FC0..0x8000];
        h[..21].fill(b' ');
        h[..9].copy_from_slice(b"LOOP TEST");
        h[0x15] = 0x20;
        h[0x16] = if battery { 0x02 } else { 0x00 };
        h[0x17] = 0x05;
        h[0x18] = if battery { 0x01 } else { 0x00 };
        h[0x19] = 0x01;
        h[0x1C..0x20].copy_from_slice(&[0xFF, 0xFF, 0x00, 0x00]);
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom
    }

    pub fn console(battery: bool) -> Console {
        Console::new(Snes::from_rom(&test_rom(battery)).unwrap())
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mulberry-glue-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn probes_good_tiny_and_broken_roms() {
        let dir = temp_dir("probe");
        fs::write(dir.join("Loop Test (USA).sfc"), test_rom(true)).unwrap();
        fs::write(dir.join("Tiny.sfc"), [0u8; 16]).unwrap();
        fs::write(dir.join("Broken (USA).zip"), b"PK\x03\x04 not really a zip").unwrap();
        fs::write(dir.join("ZZZZ.zip.txt"), b"ignored").unwrap();
        let got = scan_collect(std::slice::from_ref(&dir), &[], &SnesPlatform);
        assert_eq!(got.len(), 3, "{got:?}");
        let good = got.iter().find(|e| e.unreadable.is_none()).expect("the good ROM");
        assert_eq!((good.title.as_str(), good.subtitle.as_str()), ("Loop Test", "USA"));
        assert_eq!((good.rom_len, good.save.as_str()), (0x8000, "battery"));
        assert_eq!(good.code.len(), 8);
        assert!(got.iter().find(|e| e.title == "Tiny.sfc").unwrap().unreadable.is_some());
        assert!(got.iter().find(|e| e.title == "Broken (USA).zip").unwrap().unreadable.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_system_tags_the_enhancement_chip() {
        let dir = temp_dir("chiptag");
        fs::write(dir.join("Loop Test (USA).sfc"), test_rom(true)).unwrap();
        let (info, tag) = SnesPlatform.probe_system(&dir.join("Loop Test (USA).sfc"));
        assert!(info.unreadable.is_none());
        assert_eq!(tag, "", "a plain cartridge has no tab of its own");
        let (_, tag) = SnesPlatform.probe_system(&dir.join("missing.sfc"));
        assert_eq!(tag, "");
        let _ = fs::remove_dir_all(&dir);
        // The commercial dumps, when present: one per chip family.
        let Some(roms) = std::env::var_os("MULBERRY_ROMS") else { return };
        for (file, want) in [
            ("Super Mario All-Stars + Super Mario World (USA).sfc", ""),
            ("Super Mario World 2 - Yoshi's Island (USA) (Rev 1).sfc", "superfx"),
            ("Star Fox (USA) (Rev 2).sfc", "superfx"),
            ("Kirby Super Star (USA).sfc", "sa1"),
            ("Super Mario Kart (USA).sfc", "dsp1"),
            ("Pilotwings (USA).sfc", "dsp1"),
            ("Star Ocean (Japan).sfc", "sdd1"),
            ("Tengai Makyou Zero (Japan).sfc", "spc7110"),
        ] {
            let path = Path::new(&roms).join(file);
            if path.exists() {
                assert_eq!(SnesPlatform.probe_system(&path).1, want, "{file}");
            }
        }
    }

    #[test]
    fn save_round_trip_through_core() {
        let d = temp_dir("srm");
        let srm = d.join("test.srm");
        let mut c = console(true);
        let mut mgr = SaveManager::new(srm.clone());
        assert!(!mgr.load(&mut Machine(&mut c)).unwrap(), "no save yet");
        c.run_frame();
        mgr.poll(&mut Machine(&mut c));
        assert!(mgr.is_pending(), "the program wrote SRAM");
        assert!(mgr.flush(&mut Machine(&mut c)).unwrap());
        let on_disk = fs::read(&srm).unwrap();
        assert_eq!((on_disk.len(), on_disk[0]), (2048, 0x42));
        let mut fresh = console(true);
        assert!(SaveManager::new(srm.clone()).load(&mut Machine(&mut fresh)).unwrap());
        assert!(!fresh.save_dirty(), "loading does not dirty the cart");
        assert_eq!(fresh.save_data().unwrap()[0], 0x42);
        let mut plain = console(false);
        assert!(!SaveManager::new(d.join("none.srm")).force_write(&mut Machine(&mut plain)).unwrap(), "no battery, nothing to write");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn pictures_fit_every_frame_size() {
        let mut out = vec![0u16; PIC_W * PIC_H];
        // hi-res: pairs average
        let fb: Vec<u16> = (0..512 * 224).map(|i| if i % 2 == 0 { 0x001F } else { 0x0000 }).collect();
        fit_picture(&fb, 512, 224, &mut out);
        assert_eq!(out[0], 15);
        // interlace: even lines
        let fb: Vec<u16> = (0..256 * 448).map(|i| if (i / 256) % 2 == 0 { 0x7C00 } else { 0x03E0 }).collect();
        fit_picture(&fb, 256, 448, &mut out);
        assert!(out.iter().all(|&p| p == 0x7C00));
        // 239 lines: the top 224
        let fb: Vec<u16> = (0..256 * 239).map(|i| (i / 256) as u16).collect();
        fit_picture(&fb, 256, 239, &mut out);
        assert_eq!(out[223 * 256], 223);
    }

    #[test]
    fn slots_round_trip_a_real_machine() {
        use crate::slots::SlotError;
        let rom = temp_dir("slots-rt").join("game.sfc");
        let mut c = console(false);
        for _ in 0..3 {
            c.run_frame();
        }
        let frame = c.frame_count();
        let meta = SNES_SLOTS.save(&Machine(&mut c), &rom, 2, 458).unwrap();
        assert_eq!((meta.slot, meta.frame, meta.play_secs), (2, frame, 458));
        assert!(meta.broken.is_none());
        assert_eq!(meta.frame_full, c.framebuffer().to_vec());
        assert_eq!(slot_path(&rom, 2).file_name().unwrap(), "game.s2.state");
        let pic = read_png(&rom.with_file_name("game.s2.png")).expect("slot picture");
        assert_eq!((pic.w, pic.h), (PIC_W, PIC_H));
        for _ in 0..5 {
            c.run_frame();
        }
        let m2 = SNES_SLOTS.load(&mut Machine(&mut c), &rom, 2).unwrap();
        assert_eq!((c.frame_count(), m2.frame), (frame, frame));
        let mut bytes = SNES_SLOTS.encode(10, 0, 1, &vec![0u16; PIC_W * PIC_H], &c.save_state());
        bytes[32..36].copy_from_slice(&(snes_core::state::STATE_VERSION + 1).to_le_bytes());
        fs::write(slot_path(&rom, 3), &bytes).unwrap();
        assert!(SNES_SLOTS.read_meta(&rom, 3).unwrap().broken.unwrap().contains("state format"));
        fs::write(slot_path(&rom, 4), b"nonsense").unwrap();
        assert!(matches!(SNES_SLOTS.load(&mut Machine(&mut c), &rom, 4), Err(SlotError::Corrupt(_))));
    }

    #[test]
    fn codes_and_save_names() {
        assert_eq!(code_of(None, 0x3337_EC46), "3337EC46");
        assert_eq!(code_of(Some("AMKE"), 1), "AMKE");
        assert_eq!((save_kind(true), save_kind(false)), ("battery", "none"));
        assert_eq!((abbrev_save("battery"), abbrev_save("none")), ("BATT", "NONE"));
        assert_eq!(cartridge_line(&[Chip::SuperFx], true), "SuperFX · battery save");
        assert_eq!(cartridge_line(&[], true), "battery save");
        assert_eq!(cartridge_line(&[Chip::Dsp(snes_core::cart::DspKind::Dsp1)], false), "DSP-1 · no save");
    }

    /// A `.zip` launched as `{rom}`: it loads, and the save, the slot files and the slot
    /// picture are all named by the zip's stem.
    #[test]
    fn a_zipped_rom_names_everything_by_its_stem() {
        use std::io::Write;
        let dir = temp_dir("zip-stem");
        let rom = dir.join("Loop Test (USA).zip");
        let mut zw = zip::ZipWriter::new(fs::File::create(&rom).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("Loop Test (USA).sfc", opts).unwrap();
        zw.write_all(&test_rom(true)).unwrap();
        zw.finish().unwrap();
        let mut c = Console::open(&rom).expect("the .sfc inside the zip");
        c.run_frame();
        SNES_SLOTS.save(&Machine(&mut c), &rom, 2, 1).unwrap();
        assert!(dir.join("Loop Test (USA).s2.state").is_file());
        assert!(dir.join("Loop Test (USA).s2.png").is_file());
        assert_eq!(save_path_for(&rom).file_name().unwrap(), "Loop Test (USA).srm");
        let captures = dir.join("cache").join("captures");
        let capture = captures.join("title.png");
        SnesPlatform.capture_title(&rom, &capture).expect("title capture of the zip");
        crate::library::capture::write_cover(&captures, &rom, &capture);
        assert!(crate::library::capture::cover_path(&captures, &rom).is_file(), "the cover");
        let _ = fs::remove_dir_all(&dir);
    }
}
