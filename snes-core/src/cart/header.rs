//! Cartridge header detection.
//!
//! A SNES image carries a 64-byte header (title, map mode, chipset, sizes, region, checksum,
//! vectors) at one of three places depending on how the board maps the ROM: $7FC0 (LoROM),
//! $FFC0 (HiROM) or $40FFC0 (ExHiROM). Nothing in the file says which, so every candidate is
//! scored on how self-consistent it is and the best one wins (fullsnes "Cartridge Header";
//! SNESdev Wiki "ROM header").

/// How the board decodes the 24-bit address bus onto the ROM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Mapping {
    LoRom,
    HiRom,
    ExHiRom,
    /// SA-1 (map mode $23): the SA-1's own MMC banks the ROM.
    Sa1,
    /// SuperFX / GSU boards: LoROM-like, ROM also visible to the GSU at $40-$5F.
    SuperFx,
    /// S-DD1 (map mode $32): LoROM with bank-switched $C0-$FF and the decompressor.
    Sdd1,
    /// SPC7110 (map mode $3A): HiROM-like program ROM plus a data ROM behind the decompressor.
    Spc7110,
    /// ExLoROM: LoROM larger than 4 MiB (rare, homebrew); treated as LoROM with $80+ = upper half.
    ExLoRom,
}

impl Mapping {
    pub fn name(self) -> &'static str {
        match self {
            Mapping::LoRom => "LoROM",
            Mapping::HiRom => "HiROM",
            Mapping::ExHiRom => "ExHiROM",
            Mapping::Sa1 => "SA-1",
            Mapping::SuperFx => "SuperFX",
            Mapping::Sdd1 => "S-DD1",
            Mapping::Spc7110 => "SPC7110",
            Mapping::ExLoRom => "ExLoROM",
        }
    }
}

/// An enhancement chip on the cartridge board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Chip {
    /// NEC uPD77C25 family. Which program (DSP-1/1B/2/3/4) is told apart by title.
    Dsp(DspKind),
    SuperFx,
    Obc1,
    Sa1,
    Sdd1,
    Srtc,
    Spc7110,
    St010,
    St011,
    St018,
    Cx4,
    SuperGameBoy,
    Satellaview,
    /// A coprocessor code the header names but this table does not know.
    Other(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum DspKind {
    Dsp1,
    Dsp2,
    Dsp3,
    Dsp4,
}

impl Chip {
    /// The name the UI shows on the `[CHIP] · battery save` line.
    pub fn name(self) -> &'static str {
        match self {
            Chip::Dsp(DspKind::Dsp1) => "DSP-1",
            Chip::Dsp(DspKind::Dsp2) => "DSP-2",
            Chip::Dsp(DspKind::Dsp3) => "DSP-3",
            Chip::Dsp(DspKind::Dsp4) => "DSP-4",
            Chip::SuperFx => "SuperFX",
            Chip::Obc1 => "OBC-1",
            Chip::Sa1 => "SA-1",
            Chip::Sdd1 => "S-DD1",
            Chip::Srtc => "S-RTC",
            Chip::Spc7110 => "SPC7110",
            Chip::St010 => "ST010",
            Chip::St011 => "ST011",
            Chip::St018 => "ST018",
            Chip::Cx4 => "Cx4",
            Chip::SuperGameBoy => "Super Game Boy",
            Chip::Satellaview => "Satellaview",
            Chip::Other(_) => "Coprocessor",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Region {
    Ntsc,
    Pal,
}

/// Everything the header says, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Header {
    /// File offset of the 64-byte header block ($xxC0), after any copier header is stripped.
    pub offset: usize,
    pub mapping: Mapping,
    /// Title, trimmed, non-printable bytes replaced with '?'.
    pub title: String,
    pub map_mode: u8,
    pub cart_type: u8,
    /// Declared ROM size in bytes (1 KiB << $xxD7). Informational: the image size is used.
    pub rom_size: usize,
    /// Battery/work SRAM size in bytes (0 = none).
    pub sram_size: usize,
    /// SuperFX expansion RAM size (extended header $xxBD), else 0.
    pub expansion_ram_size: usize,
    pub destination: u8,
    pub region: Region,
    pub version: u8,
    pub checksum: u16,
    pub complement: u16,
    /// Four-letter game code from the extended header, if present.
    pub game_code: Option<String>,
    pub chips: Vec<Chip>,
    pub battery: bool,
    /// Header score; useful only to compare candidates.
    pub score: i32,
    /// Emulation-mode reset vector.
    pub reset_vector: u16,
    /// FastROM (map mode bit 4).
    pub fast_rom: bool,
}

impl Header {
    pub fn has_chip(&self, chip: Chip) -> bool {
        self.chips.contains(&chip)
    }
}

/// Removes a 512-byte copier header (SWC/FIG/UFO) when the size says there is one.
pub fn strip_copier_header(data: &[u8]) -> &[u8] {
    if data.len() % 1024 == 512 { &data[512..] } else { data }
}

const CANDIDATES: [(usize, Mapping); 3] = [
    (0x7FC0, Mapping::LoRom),
    (0xFFC0, Mapping::HiRom),
    (0x40FFC0, Mapping::ExHiRom),
];

/// Picks the most plausible header in `rom` (copier header already stripped).
pub fn detect(rom: &[u8]) -> Option<Header> {
    let mut best: Option<Header> = None;
    for &(offset, guess) in &CANDIDATES {
        if offset + 0x40 > rom.len() {
            continue;
        }
        let h = parse(rom, offset, guess);
        if best.as_ref().is_none_or(|b| h.score > b.score) {
            best = Some(h);
        }
    }
    best
}

fn parse(rom: &[u8], offset: usize, guess: Mapping) -> Header {
    let b = &rom[offset..offset + 0x40];
    let map_mode = b[0x15];
    let cart_type = b[0x16];
    let rom_kb = b[0x17];
    let sram_kb = b[0x18];
    let destination = b[0x19];
    let dev_id = b[0x1A];
    let version = b[0x1B];
    let complement = u16::from_le_bytes([b[0x1C], b[0x1D]]);
    let checksum = u16::from_le_bytes([b[0x1E], b[0x1F]]);
    let reset_vector = u16::from_le_bytes([b[0x3C], b[0x3D]]);

    // Extended header ($xxB0-$xxBF) exists when the developer ID is $33, or (older carts) when
    // the subtitle byte at $xxD4 is $00 - in practice only $33 is relied on.
    let ext = (dev_id == 0x33 && offset >= 0x10).then(|| &rom[offset - 0x10..offset]);

    let title: String = b[..21]
        .iter()
        .map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { '?' })
        .collect::<String>()
        .trim_end()
        .to_string();

    let mut score = score_candidate(rom, offset, guess, b);

    let chips = decode_chips(cart_type, map_mode, ext, &title);
    let mapping = refine_mapping(guess, map_mode, &chips, rom.len());
    if mapping != guess && !matches!(mapping, Mapping::ExLoRom) {
        // A chip-specific map mode only means anything at the right location.
        score += 1;
    }

    let has_ram = matches!(cart_type & 0x0F, 1 | 2 | 4 | 5);
    let battery = matches!(cart_type & 0x0F, 2 | 5 | 6) || chips.contains(&Chip::Srtc);
    let sram_size = if has_ram || battery {
        if sram_kb == 0 || sram_kb > 0x0C { 0 } else { 1024usize << sram_kb }
    } else {
        0
    };
    let expansion_ram_size = match ext {
        Some(e) if chips.contains(&Chip::SuperFx) && e[0x0D] != 0 && e[0x0D] <= 0x0C => {
            1024usize << e[0x0D]
        }
        _ if chips.contains(&Chip::SuperFx) => {
            // Early GSU-1 carts (Star Fox) have no extended header: 32 KiB of work RAM.
            if sram_kb != 0 && sram_kb <= 0x0C { 1024usize << sram_kb } else { 32 * 1024 }
        }
        _ => 0,
    };
    let game_code = ext.and_then(|e| {
        let code = &e[2..6];
        code.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b' ')
            .then(|| String::from_utf8_lossy(code).trim().to_string())
            .filter(|s| !s.is_empty())
    });
    let region = match destination {
        0x02..=0x0C | 0x10 | 0x11 => Region::Pal,
        _ => Region::Ntsc,
    };

    Header {
        offset,
        mapping,
        title,
        map_mode,
        cart_type,
        rom_size: if rom_kb > 0 && rom_kb <= 0x0E { 1024usize << rom_kb } else { 0 },
        sram_size,
        expansion_ram_size,
        destination,
        region,
        version,
        checksum,
        complement,
        game_code,
        chips,
        battery,
        score,
        reset_vector,
        fast_rom: map_mode & 0x10 != 0,
    }
}

fn score_candidate(rom: &[u8], offset: usize, guess: Mapping, b: &[u8]) -> i32 {
    let mut score = 0i32;
    let map_mode = b[0x15];
    let complement = u16::from_le_bytes([b[0x1C], b[0x1D]]);
    let checksum = u16::from_le_bytes([b[0x1E], b[0x1F]]);
    let reset = u16::from_le_bytes([b[0x3C], b[0x3D]]);

    // Map mode byte: $2x with the low nibble naming the layout.
    let mode_lo = map_mode & 0x0F;
    if map_mode & 0xE0 == 0x20 {
        score += 2;
        let fits = match guess {
            Mapping::LoRom => matches!(mode_lo, 0x0 | 0x2 | 0x3 | 0xA),
            Mapping::HiRom => matches!(mode_lo, 0x1 | 0xA),
            Mapping::ExHiRom => mode_lo == 0x5,
            _ => false,
        };
        if fits {
            score += 4;
        } else if guess == Mapping::HiRom && mode_lo == 0x5 {
            // ExHiROM images also carry a valid-looking mirror at $FFC0.
            score += 1;
        }
    } else {
        score -= 2;
    }

    if checksum.wrapping_add(complement) == 0xFFFF {
        score += 4;
        if checksum != 0 && complement != 0 {
            score += 2;
        }
    }

    // The reset vector points into ROM ($8000+) and its first opcode looks like a boot.
    if reset >= 0x8000 {
        score += 2;
        // Where bank $00's reset address lands in the file for this layout.
        let file = match guess {
            Mapping::LoRom => reset as usize & 0x7FFF,
            Mapping::HiRom => reset as usize,
            _ => 0x40_0000 | reset as usize,
        };
        if let Some(&op) = rom.get(file) {
            score += match op {
                0x78 | 0x18 | 0x38 | 0x9C | 0x4C | 0x5C | 0xC2 | 0xE2 | 0xA9 | 0xA2 | 0x20
                | 0x22 | 0xAD | 0x8D | 0xFB => 2,
                0x00 | 0xFF | 0xCB | 0xDB | 0x42 | 0x02 => -4,
                _ => 0,
            };
        }
    } else {
        score -= 4;
    }

    // Title: mostly printable.
    let printable = b[..21].iter().filter(|&&c| (0x20..0x7F).contains(&c)).count();
    if printable >= 18 {
        score += 1;
    }
    if b[0x17] >= 0x07 && b[0x17] <= 0x0E {
        score += 1;
    }
    if b[0x18] <= 0x08 {
        score += 1;
    }
    // A file smaller than the location's bank is a strong no for HiROM/ExHiROM headers that
    // only exist because of mirroring; images under 64 KiB can only be LoROM.
    if guess == Mapping::ExHiRom && rom.len() <= 0x40_0000 {
        score -= 8;
    }
    score
}

fn decode_chips(cart_type: u8, map_mode: u8, ext: Option<&[u8]>, title: &str) -> Vec<Chip> {
    let mut chips = Vec::new();
    if cart_type & 0x0F >= 3 {
        let chip = match cart_type >> 4 {
            0x0 => Chip::Dsp(dsp_kind(title)),
            0x1 => Chip::SuperFx,
            0x2 => Chip::Obc1,
            0x3 => Chip::Sa1,
            0x4 => Chip::Sdd1,
            0x5 => Chip::Srtc,
            0xE => {
                if title.contains("SUPER GAMEBOY") || title.contains("SUPER GAME BOY") {
                    Chip::SuperGameBoy
                } else {
                    Chip::Satellaview
                }
            }
            0xF => match ext.map(|e| e[0x0F]) {
                Some(0x00) => Chip::Spc7110,
                Some(0x01) => {
                    if title.contains("SHOGI") || title.contains("HAYAZASHI") {
                        Chip::St011
                    } else {
                        Chip::St010
                    }
                }
                Some(0x02) => Chip::St018,
                Some(0x10) => Chip::Cx4,
                _ if map_mode & 0x0F == 0xA => Chip::Spc7110,
                Some(code) => Chip::Other(0xF0 | code),
                None => Chip::Other(0xF0),
            },
            n => Chip::Other(n),
        };
        chips.push(chip);
        // SPC7110 boards with the RTC-4513 (Far East of Eden Zero) report $F9.
        if chip == Chip::Spc7110 && cart_type == 0xF9 {
            chips.push(Chip::Srtc);
        }
    }
    chips
}

/// The DSP program can't be read from the header; it follows from the game.
/// fullsnes lists the titles per program.
fn dsp_kind(title: &str) -> DspKind {
    const DSP2: &[&str] = &["DUNGEON MASTER"];
    const DSP3: &[&str] = &["SD\u{20}GUNDAM GX", "SDガンダムGX"];
    const DSP4: &[&str] = &["TOP GEAR 3000", "PLANETS CHAMP TG3000"];
    let t = title.to_ascii_uppercase();
    if DSP2.iter().any(|s| t.contains(s)) {
        DspKind::Dsp2
    } else if DSP3.iter().any(|s| t.contains(s)) || t.starts_with("SD GUNDAM GX") {
        DspKind::Dsp3
    } else if DSP4.iter().any(|s| t.contains(s)) {
        DspKind::Dsp4
    } else {
        DspKind::Dsp1
    }
}

fn refine_mapping(guess: Mapping, map_mode: u8, chips: &[Chip], len: usize) -> Mapping {
    if chips.contains(&Chip::Sa1) {
        return Mapping::Sa1;
    }
    if chips.contains(&Chip::SuperFx) {
        return Mapping::SuperFx;
    }
    if chips.contains(&Chip::Sdd1) {
        return Mapping::Sdd1;
    }
    if chips.contains(&Chip::Spc7110) {
        return Mapping::Spc7110;
    }
    if guess == Mapping::LoRom && len > 0x40_0000 && map_mode & 0x0F == 0x2 {
        return Mapping::ExLoRom;
    }
    guess
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a blank image with a header at `offset`.
    pub(crate) fn image(len: usize, offset: usize, map_mode: u8, cart_type: u8, title: &str) -> Vec<u8> {
        let mut rom = vec![0xEAu8; len];
        let h = &mut rom[offset..offset + 0x40];
        h[..21].fill(b' ');
        h[..title.len()].copy_from_slice(title.as_bytes());
        h[0x15] = map_mode;
        h[0x16] = cart_type;
        h[0x17] = (len / 1024).trailing_zeros() as u8;
        h[0x18] = if cart_type & 0x0F >= 1 { 3 } else { 0 };
        h[0x19] = 1;
        h[0x1A] = 0x01;
        // Checksum over the image (header fields included as written).
        let sum = 0x1234u16;
        h[0x1C..0x1E].copy_from_slice(&(!sum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&sum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        // Reset opcode: SEI.
        let reset_file = match offset {
            0x7FC0 => 0x0000,
            0xFFC0 => 0x8000,
            _ => 0x408000,
        };
        rom[reset_file] = 0x78;
        rom
    }

    #[test]
    fn lorom_and_hirom() {
        let lo = image(0x10_0000, 0x7FC0, 0x20, 0x00, "LO TEST");
        let h = detect(&lo).unwrap();
        assert_eq!((h.mapping, h.title.as_str()), (Mapping::LoRom, "LO TEST"));
        let hi = image(0x10_0000, 0xFFC0, 0x31, 0x02, "HI TEST");
        let h = detect(&hi).unwrap();
        assert_eq!(h.mapping, Mapping::HiRom);
        assert!(h.fast_rom && h.battery);
        assert_eq!(h.sram_size, 8 * 1024);
    }

    #[test]
    fn exhirom() {
        let rom = image(0x60_0000, 0x40FFC0, 0x35, 0x02, "EXHI TEST");
        assert_eq!(detect(&rom).unwrap().mapping, Mapping::ExHiRom);
    }

    #[test]
    fn chips() {
        let sa1 = image(0x20_0000, 0x7FC0, 0x23, 0x35, "SA1 TEST");
        let h = detect(&sa1).unwrap();
        assert_eq!(h.mapping, Mapping::Sa1);
        assert_eq!(h.chips, vec![Chip::Sa1]);
        let mut gsu = image(0x10_0000, 0x7FC0, 0x20, 0x13, "STAR FOX");
        gsu[0x7FC0 + 0x18] = 0; // GSU-1 carts declare no SRAM; the work RAM is implied
        let h = detect(&gsu).unwrap();
        assert_eq!(h.mapping, Mapping::SuperFx);
        assert_eq!(h.expansion_ram_size, 32 * 1024);
        let dsp = image(0x10_0000, 0x7FC0, 0x20, 0x05, "PILOTWINGS");
        assert_eq!(detect(&dsp).unwrap().chips, vec![Chip::Dsp(DspKind::Dsp1)]);
        let sdd1 = image(0x40_0000, 0x7FC0, 0x32, 0x43, "STAR OCEAN");
        assert_eq!(detect(&sdd1).unwrap().mapping, Mapping::Sdd1);
    }

    #[test]
    fn copier_header() {
        let mut rom = vec![0u8; 512];
        rom.extend(image(0x8_0000, 0x7FC0, 0x20, 0, "COPIER"));
        let stripped = strip_copier_header(&rom);
        assert_eq!(stripped.len(), 0x8_0000);
        assert_eq!(detect(stripped).unwrap().title, "COPIER");
    }

    #[test]
    fn pal_region() {
        let mut rom = image(0x8_0000, 0x7FC0, 0x20, 0, "PAL");
        rom[0x7FC0 + 0x19] = 0x02;
        assert_eq!(detect(&rom).unwrap().region, Region::Pal);
    }
}
