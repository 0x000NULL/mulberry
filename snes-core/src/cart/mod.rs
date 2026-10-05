//! Cartridge: image loading, header detection and the board's address decoding.
//!
//! The board's decoding is flattened into a page table with 4 KiB pages over the whole 24-bit
//! bus (256 banks x 16 pages). The system bus consults it only for addresses the console itself
//! doesn't claim (WRAM, the B bus, the CPU's own registers). Coprocessor boards add their own
//! register windows on top in later milestones.

pub mod header;

pub use header::{Chip, DspKind, Header, Mapping, Region};

/// One 4 KiB page of the cartridge's address space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    /// Nothing drives the bus: open bus.
    Open,
    /// ROM, at this byte offset (already mirrored into the image).
    Rom(u32),
    /// SRAM, at this byte offset before masking with the SRAM size.
    Sram(u32),
}

#[derive(Debug)]
pub enum LoadError {
    TooSmall,
    NoHeader,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::TooSmall => write!(f, "file is too small to be a SNES cartridge"),
            LoadError::NoHeader => write!(f, "no SNES header found"),
        }
    }
}

impl std::error::Error for LoadError {}

pub struct Cart {
    pub header: Header,
    rom: Vec<u8>,
    pub sram: Vec<u8>,
    /// The enhancement chip, if any (see `coproc`).
    pub coproc: crate::coproc::Coproc,
    pages: Vec<Page>,
    sram_mask: u32,
}

impl Cart {
    /// Loads an image (.sfc / .smc, copier header allowed).
    pub fn load(data: &[u8]) -> Result<Cart, LoadError> {
        let rom = header::strip_copier_header(data);
        if rom.len() < 0x8000 {
            return Err(LoadError::TooSmall);
        }
        let header = header::detect(rom).ok_or(LoadError::NoHeader)?;
        Ok(Cart::with_header(rom.to_vec(), header))
    }

    pub fn with_header(rom: Vec<u8>, header: Header) -> Cart {
        let sram_size = header.sram_size.max(header.expansion_ram_size);
        let sram = vec![0xFFu8; sram_size];
        let sram_mask = if sram_size == 0 { 0 } else { (sram_size as u32).next_power_of_two() - 1 };
        let coproc = crate::coproc::Coproc::for_header(&header);
        let mut cart = Cart { header, rom, sram, coproc, pages: vec![Page::Open; 256 * 16], sram_mask };
        cart.build_pages();
        cart
    }

    /// A placeholder with no ROM, for deserialising a bus whose cartridge is swapped back in.
    pub fn empty() -> Cart {
        let header = Header {
            offset: 0,
            mapping: Mapping::LoRom,
            title: String::new(),
            map_mode: 0,
            cart_type: 0,
            rom_size: 0,
            sram_size: 0,
            expansion_ram_size: 0,
            destination: 0,
            region: Region::Ntsc,
            version: 0,
            checksum: 0,
            complement: 0,
            game_code: None,
            chips: Vec::new(),
            battery: false,
            score: 0,
            reset_vector: 0,
            fast_rom: false,
        };
        Cart {
            header,
            rom: Vec::new(),
            sram: Vec::new(),
            coproc: crate::coproc::Coproc::None,
            pages: vec![Page::Open; 256 * 16],
            sram_mask: 0,
        }
    }

    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    pub fn mapping(&self) -> Mapping {
        self.header.mapping
    }

    fn build_pages(&mut self) {
        let len = self.rom.len() as u32;
        let has_sram = !self.sram.is_empty();
        for bank in 0..256u32 {
            for page in 0..16u32 {
                let addr = page << 12;
                let p = match self.header.mapping {
                    Mapping::LoRom | Mapping::SuperFx | Mapping::Sdd1 | Mapping::Sa1 => {
                        lorom_page(bank, addr, len, has_sram, self.header.mapping)
                    }
                    Mapping::ExLoRom => exlorom_page(bank, addr, len, has_sram),
                    Mapping::HiRom | Mapping::Spc7110 => hirom_page(bank, addr, len, has_sram),
                    Mapping::ExHiRom => exhirom_page(bank, addr, len, has_sram),
                };
                self.pages[(bank * 16 + page) as usize] = p;
            }
        }
    }

    /// A CPU read: the coprocessor first, then the board's page table. `None` = open bus.
    #[inline]
    pub fn cpu_read(&mut self, addr: u32) -> Option<u8> {
        if !self.coproc.is_none()
            && let Some(v) = self.coproc.read(addr, &self.rom, &mut self.sram)
        {
            return Some(v);
        }
        self.read(addr)
    }

    /// A CPU write: the coprocessor first, then the board.
    #[inline]
    pub fn cpu_write(&mut self, addr: u32, value: u8) {
        if !self.coproc.is_none() && self.coproc.write(addr, value, &self.rom, &mut self.sram) {
            return;
        }
        self.write(addr, value);
    }

    /// Brings the coprocessor level with master clock `clock`.
    #[inline]
    pub fn sync(&mut self, clock: u64) {
        if !self.coproc.is_none() {
            self.coproc.sync(clock, &self.rom, &mut self.sram);
        }
    }

    /// Reads the cartridge at a 24-bit address; `None` means open bus.
    #[inline]
    pub fn read(&self, addr: u32) -> Option<u8> {
        match self.pages[(addr >> 12) as usize & 0xFFF] {
            Page::Open => None,
            Page::Rom(base) => Some(self.rom[(base + (addr & 0xFFF)) as usize]),
            Page::Sram(base) => Some(self.sram[((base + (addr & 0xFFF)) & self.sram_mask) as usize % self.sram.len()]),
        }
    }

    #[inline]
    pub fn write(&mut self, addr: u32, value: u8) {
        if let Page::Sram(base) = self.pages[(addr >> 12) as usize & 0xFFF] {
            let i = ((base + (addr & 0xFFF)) & self.sram_mask) as usize % self.sram.len();
            self.sram[i] = value;
        }
    }

    /// True when the address decodes to ROM (used by the bus for FastROM timing checks and
    /// by debuggers).
    pub fn is_rom(&self, addr: u32) -> bool {
        matches!(self.pages[(addr >> 12) as usize & 0xFFF], Page::Rom(_))
    }
}

/// Folds an offset past the end of a non-power-of-two image back into it, the way the boards'
/// address lines do: the image is a power-of-two part followed by a smaller part that repeats
/// to fill the next power of two.
pub fn mirror(mut offset: u32, len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    let mut base = 0u32;
    let mut size = len;
    loop {
        let p2 = size.next_power_of_two();
        offset &= p2 - 1;
        if offset < size {
            return base + offset;
        }
        // In the repeating tail: strip the leading power-of-two block.
        let lead = 1u32 << (31 - size.leading_zeros());
        offset -= lead;
        base += lead;
        size -= lead;
        if size == 0 {
            return base - lead;
        }
    }
}

fn lorom_page(bank: u32, addr: u32, len: u32, has_sram: bool, mapping: Mapping) -> Page {
    let b = bank & 0x7F;
    if (0x7E..=0x7F).contains(&bank) {
        return Page::Open; // WRAM, claimed by the bus
    }
    if addr >= 0x8000 {
        return Page::Rom(mirror((b << 15) | (addr & 0x7FFF), len));
    }
    // $70-$7D / $F0-$FF lower half: SRAM. SuperFX boards put their RAM at $70-$71 too.
    if has_sram && (0x70..=0x7D).contains(&b) && mapping != Mapping::Sa1 {
        return Page::Sram(((b & 0x0F) << 15) | addr);
    }
    // $40-$6F / $C0-$EF lower half mirrors the upper half on most LoROM boards.
    if (0x40..=0x6F).contains(&b) {
        return Page::Rom(mirror((b << 15) | (addr & 0x7FFF), len));
    }
    Page::Open
}

fn exlorom_page(bank: u32, addr: u32, len: u32, has_sram: bool) -> Page {
    if (0x7E..=0x7F).contains(&bank) {
        return Page::Open;
    }
    if addr >= 0x8000 {
        // $80-$FF = first 4 MiB, $00-$7D = the rest.
        let upper = if bank & 0x80 != 0 { 0 } else { 0x40_0000 };
        return Page::Rom(mirror(upper | ((bank & 0x7F) << 15) | (addr & 0x7FFF), len));
    }
    if has_sram && (0x70..=0x7D).contains(&(bank & 0x7F)) {
        return Page::Sram(((bank & 0x0F) << 15) | addr);
    }
    Page::Open
}

fn hirom_page(bank: u32, addr: u32, len: u32, has_sram: bool) -> Page {
    let b = bank & 0x7F;
    if (0x7E..=0x7F).contains(&bank) {
        return Page::Open;
    }
    if b >= 0x40 {
        return Page::Rom(mirror(((b & 0x3F) << 16) | addr, len));
    }
    if addr >= 0x8000 {
        return Page::Rom(mirror(((b & 0x3F) << 16) | addr, len));
    }
    if has_sram && (0x20..=0x3F).contains(&b) && (0x6000..0x8000).contains(&addr) {
        return Page::Sram(((b & 0x1F) << 13) | (addr - 0x6000));
    }
    Page::Open
}

fn exhirom_page(bank: u32, addr: u32, len: u32, has_sram: bool) -> Page {
    if (0x7E..=0x7F).contains(&bank) {
        return Page::Open;
    }
    // $C0-$FF and $80-$BF:8000+ = first 4 MiB; $40-$7D and $00-$3F:8000+ = upper 4 MiB.
    let upper = if bank & 0x80 != 0 { 0 } else { 0x40_0000 };
    let b = bank & 0x7F;
    if b >= 0x40 || addr >= 0x8000 {
        return Page::Rom(mirror(upper | ((b & 0x3F) << 16) | addr, len));
    }
    if has_sram && (0x20..=0x3F).contains(&b) && (0x6000..0x8000).contains(&addr) {
        return Page::Sram(((b & 0x1F) << 13) | (addr - 0x6000));
    }
    Page::Open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_non_power_of_two() {
        // 3 MiB: 2 MiB + 1 MiB that repeats once to fill 4 MiB.
        let len = 0x30_0000;
        assert_eq!(mirror(0x10_0000, len), 0x10_0000);
        assert_eq!(mirror(0x28_0000, len), 0x28_0000);
        assert_eq!(mirror(0x38_0000, len), 0x28_0000);
        // 2.5 MiB: 2 + 0.5 (x4 to fill 2 MiB).
        let len = 0x28_0000;
        assert_eq!(mirror(0x30_0000, len), 0x20_0000);
        assert_eq!(mirror(0x3C_0000, len), 0x24_0000);
        // power of two wraps
        assert_eq!(mirror(0x18_0000, 0x10_0000), 0x08_0000);
    }

    fn cart(len: usize, offset: usize, map_mode: u8, cart_type: u8) -> Cart {
        let mut rom: Vec<u8> = (0..len).map(|i| (i >> 15) as u8).collect();
        let h = &mut rom[offset..offset + 0x40];
        h[..21].fill(b'A');
        h[0x15] = map_mode;
        h[0x16] = cart_type;
        h[0x17] = (len / 1024).trailing_zeros() as u8;
        h[0x18] = 3;
        h[0x1C..0x20].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        Cart::load(&rom).unwrap()
    }

    #[test]
    fn lorom_map() {
        let mut c = cart(0x10_0000, 0x7FC0, 0x20, 0x02);
        assert_eq!(c.mapping(), Mapping::LoRom);
        assert_eq!(c.read(0x00_8000), Some(0));
        assert_eq!(c.read(0x01_8000), Some(1));
        assert_eq!(c.read(0x81_8000), Some(1));
        assert_eq!(c.read(0x1F_8000), Some(0x1F));
        assert_eq!(c.read(0x20_8000), Some(0)); // 1 MiB wraps
        assert_eq!(c.read(0x00_6000), None);
        c.write(0x70_0005, 0x42);
        assert_eq!(c.read(0x70_0005), Some(0x42));
        assert_eq!(c.read(0xF0_2005), Some(0x42)); // 8 KiB mirrors
    }

    #[test]
    fn hirom_map() {
        let mut c = cart(0x10_0000, 0xFFC0, 0x21, 0x02);
        assert_eq!(c.mapping(), Mapping::HiRom);
        assert_eq!(c.read(0xC0_0000), Some(0));
        assert_eq!(c.read(0xC1_0000), Some(2));
        assert_eq!(c.read(0x01_8000), Some(3));
        c.write(0x30_6001, 0x99);
        assert_eq!(c.read(0xB0_6001), Some(0x99));
        assert_eq!(c.read(0x20_6001), Some(0x99));
    }
}
