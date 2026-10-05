//! The SuperFX (MARIO chip / GSU-1 / GSU-2): a 16-bit RISC CPU on the cartridge with its own
//! instruction cache, ROM read buffer and bitmap PLOT unit. LLE from fullsnes ("SNES Cart
//! GSU-n"); there is no internal ROM.
//!
//! The GSU runs on catch-up: [`Gsu::sync`] executes instructions until the GSU's own clock
//! reaches the master clock the bus asks for. One GSU cycle is one master clock in 21.4 MHz
//! mode (CLSR bit 0) and two in 10.7 MHz mode.
//!
//! Pipeline: the GSU always holds the next opcode byte (`pipe`) and `r[15]` is the address of
//! the byte after it. So after any jump the byte following the jump executes before the
//! target (fullsnes "Jump Notes"), and an instruction reading R15 sees `r[15] - 1`, the
//! address of the next opcode.
//!
//! Simplifications (documented in COMPAT.md): the two pixel caches are written through to RAM
//! (identical results, cache timing not modelled); ROM/RAM bus ownership (RON/RAN) gates only
//! the SNES side; timing is per instruction from the fullsnes cycle table.

mod ops;
#[cfg(test)]
mod tests;

/// SFR bits.
pub mod sfr {
    pub const Z: u16 = 1 << 1;
    pub const CY: u16 = 1 << 2;
    pub const S: u16 = 1 << 3;
    pub const OV: u16 = 1 << 4;
    pub const GO: u16 = 1 << 5;
    pub const R: u16 = 1 << 6;
    pub const ALT1: u16 = 1 << 8;
    pub const ALT2: u16 = 1 << 9;
    pub const B: u16 = 1 << 12;
    pub const IRQ: u16 = 1 << 15;
}

#[derive(Clone)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Gsu {
    /// R0-R15. `r[15]` is the address of the next byte to fetch (see the module doc).
    pub r: [u16; 16],
    pub sfr: u16,
    pub pbr: u8,
    pub rombr: u8,
    pub rambr: u8,
    pub cbr: u16,
    pub scbr: u8,
    pub scmr: u8,
    pub colr: u8,
    pub por: u8,
    pub bramr: u8,
    pub vcr: u8,
    pub cfgr: u8,
    pub clsr: u8,
    /// TO / FROM / WITH selections.
    sreg: usize,
    dreg: usize,
    /// The prefetched opcode byte.
    pipe: u8,
    /// ROM read buffer: [ROMBR:R14], refilled whenever R14 is written.
    rom_buffer: u8,
    /// Last RAM address used by a load/store (for SBK).
    ram_addr: u16,
    /// SNES-side register write latch (even byte of R0-R15).
    latch: u8,
    pub cache: Vec<u8>,
    cache_valid: [bool; 32],
    /// Master clock the GSU has run up to.
    clock: u64,
}

impl Default for Gsu {
    fn default() -> Self {
        Gsu::new()
    }
}

impl Gsu {
    pub fn new() -> Gsu {
        Gsu {
            r: [0; 16],
            sfr: 0,
            pbr: 0,
            rombr: 0,
            rambr: 0,
            cbr: 0,
            scbr: 0,
            scmr: 0,
            colr: 0,
            por: 0,
            bramr: 0,
            vcr: 4,
            cfgr: 0,
            clsr: 0,
            sreg: 0,
            dreg: 0,
            pipe: 0x01,
            rom_buffer: 0,
            ram_addr: 0,
            latch: 0,
            cache: vec![0; 512],
            cache_valid: [false; 32],
            clock: 0,
        }
    }

    pub fn reset(&mut self) {
        let clock = self.clock;
        *self = Gsu::new();
        self.clock = clock;
    }

    #[inline]
    pub fn running(&self) -> bool {
        self.sfr & sfr::GO != 0
    }

    #[inline]
    fn ron(&self) -> bool {
        self.scmr & 0x10 != 0
    }

    #[inline]
    fn ran(&self) -> bool {
        self.scmr & 0x08 != 0
    }

    /// The IRQ line: set by STOP, cleared by reading SFR's high byte; masked by CFGR bit 7.
    pub fn irq(&self) -> bool {
        self.sfr & sfr::IRQ != 0 && self.cfgr & 0x80 == 0
    }

    fn flush_cache(&mut self) {
        self.cache_valid = [false; 32];
    }

    // ---- memory, GSU side ------------------------------------------------------------

    /// GSU ROM space: $00-$3F LoROM (both halves), $40-$5F linear.
    #[inline]
    pub(crate) fn rom_byte(rom: &[u8], bank: u8, addr: u16) -> u8 {
        if rom.is_empty() {
            return 0;
        }
        let off = if bank & 0x7F < 0x40 {
            (((bank & 0x3F) as usize) << 15) | (addr as usize & 0x7FFF)
        } else {
            ((((bank & 0x7F) - 0x40) as usize & 0x1F) << 16) | addr as usize
        };
        rom[off % rom.len()]
    }

    #[inline]
    pub(crate) fn ram_index(ram: &[u8], bank: u8, addr: u16) -> Option<usize> {
        if ram.is_empty() {
            return None;
        }
        Some(((((bank & 1) as usize) << 16) | addr as usize) % ram.len())
    }

    /// A byte from PBR-style space: ROM banks or Game Pak RAM ($70-$71).
    #[inline]
    fn bus_byte(rom: &[u8], ram: &[u8], bank: u8, addr: u16) -> u8 {
        if (0x70..=0x71).contains(&(bank & 0x7F)) {
            Gsu::ram_index(ram, bank, addr).map(|i| ram[i]).unwrap_or(0)
        } else {
            Gsu::rom_byte(rom, bank, addr)
        }
    }

    /// GSU cycles per external (ROM/RAM) byte access.
    #[inline]
    fn mem_cycles(&self) -> u64 {
        if self.clsr & 1 != 0 { 5 } else { 3 }
    }

    /// Fetches the opcode byte at R15 (through the code cache when R15 is inside it) and
    /// advances R15. Returns (byte, GSU cycles).
    fn fetch(&mut self, rom: &[u8], ram: &[u8]) -> (u8, u64) {
        let pc = self.r[15];
        self.r[15] = pc.wrapping_add(1);
        if pc.wrapping_sub(self.cbr) < 0x200 {
            let idx = (pc & 0x1FF) as usize;
            let line = idx >> 4;
            let mut cost = 1;
            if !self.cache_valid[line] {
                let base = pc & 0xFFF0;
                for k in 0..16u16 {
                    self.cache[(line << 4) + k as usize] = Gsu::bus_byte(rom, ram, self.pbr, base.wrapping_add(k));
                }
                self.cache_valid[line] = true;
                cost += 16 * self.mem_cycles();
            }
            return (self.cache[idx], cost);
        }
        (Gsu::bus_byte(rom, ram, self.pbr, pc), self.mem_cycles())
    }

    /// Refills the ROM buffer from [ROMBR:R14] (any write to R14 does this).
    #[inline]
    fn reload_rom_buffer(&mut self, rom: &[u8]) {
        self.rom_buffer = Gsu::rom_byte(rom, self.rombr, self.r[14]);
    }

    // ---- running ---------------------------------------------------------------------

    /// Starts execution at R15 (an SNES write to R15's high byte, or GO set through SFR).
    fn go(&mut self, rom: &[u8], ram: &[u8]) {
        self.sfr |= sfr::GO;
        let (b, _) = self.fetch(rom, ram);
        self.pipe = b;
    }

    /// Runs until the GSU's clock reaches master clock `clock` or it stops.
    pub fn sync(&mut self, clock: u64, rom: &[u8], ram: &mut [u8]) {
        if !self.running() {
            self.clock = clock.max(self.clock);
            return;
        }
        let per = if self.clsr & 1 != 0 { 1 } else { 2 };
        while self.clock < clock && self.running() {
            let cycles = self.step(rom, ram);
            self.clock += cycles * per;
        }
        if !self.running() && self.clock < clock {
            self.clock = clock;
        }
    }

    // ---- SNES side ---------------------------------------------------------------------

    /// SNES read of $3000-$34FF (bank $00-$3F/$80-$BF).
    pub fn reg_read(&mut self, off: u16) -> u8 {
        if (0x3100..0x3300).contains(&off) {
            return self.cache[(off - 0x3100) as usize];
        }
        let reg = off & 0x3F;
        match reg {
            0x00..=0x1F => {
                let v = self.r[(reg >> 1) as usize];
                if reg & 1 == 0 { v as u8 } else { (v >> 8) as u8 }
            }
            _ => match reg | 0x30 {
                0x30 => self.sfr as u8,
                0x31 => {
                    let v = (self.sfr >> 8) as u8;
                    self.sfr &= !sfr::IRQ;
                    v
                }
                0x34 => self.pbr,
                0x36 => self.rombr,
                0x3B => self.vcr,
                0x3C => self.rambr,
                0x3E => self.cbr as u8,
                0x3F => (self.cbr >> 8) as u8,
                _ => 0,
            },
        }
    }

    /// SNES write of $3000-$34FF.
    pub fn reg_write(&mut self, off: u16, v: u8, rom: &[u8], ram: &[u8]) {
        if (0x3100..0x3300).contains(&off) {
            let i = (off - 0x3100) as usize;
            self.cache[i] = v;
            if i & 0xF == 0xF {
                self.cache_valid[i >> 4] = true;
            }
            return;
        }
        let reg = off & 0x3F;
        match reg {
            0x00..=0x1F => {
                if reg & 1 == 0 {
                    self.latch = v;
                } else {
                    let n = (reg >> 1) as usize;
                    self.r[n] = u16::from_le_bytes([self.latch, v]);
                    if n == 14 {
                        self.reload_rom_buffer(rom);
                    }
                    if n == 15 {
                        self.go(rom, ram);
                    }
                }
            }
            _ => match reg | 0x30 {
                0x30 => {
                    let was = self.running();
                    // Flags (bits 1-4) are writable; GO=0 aborts the GSU (CBR = 0, cache
                    // emptied); GO=1 (re)starts it at R15 (Dirt Trax FX restarts this way).
                    self.sfr = (self.sfr & 0xFF00) | (v as u16 & 0x1E);
                    if v & 0x20 == 0 {
                        self.cbr = 0;
                        self.flush_cache();
                    } else if !was {
                        self.go(rom, ram);
                    } else {
                        self.sfr |= sfr::GO;
                    }
                }
                0x31 => {}
                0x33 => self.bramr = v & 1,
                0x34 => {
                    self.pbr = v;
                    self.flush_cache();
                }
                0x37 => self.cfgr = v,
                0x38 => self.scbr = v,
                0x39 => self.clsr = v & 1,
                0x3A => self.scmr = v,
                _ => {}
            },
        }
    }

    /// The SNES side of the cartridge: GSU registers, Game Pak RAM and ROM with the GSU's bus
    /// ownership. `None` lets the board's page table answer (LoROM ROM at $8000+).
    pub fn cpu_read(&mut self, addr: u32, rom: &[u8], ram: &[u8]) -> Option<u8> {
        let bank = ((addr >> 16) & 0x7F) as u8;
        let off = addr as u16;
        let rom_owned = self.running() && self.ron();
        let ram_owned = self.running() && self.ran();
        match bank {
            0x00..=0x3F => {
                if (0x3000..0x3500).contains(&off) {
                    return Some(self.reg_read(off));
                }
                if (0x6000..0x8000).contains(&off) {
                    if ram_owned {
                        return Some(0);
                    }
                    return Gsu::ram_index(ram, 0, off & 0x1FFF).map(|i| ram[i]);
                }
                if off >= 0x8000 && rom_owned {
                    return Some(owned_rom_byte(off));
                }
                None
            }
            0x40..=0x5F => {
                if rom_owned {
                    return Some(owned_rom_byte(off));
                }
                Some(Gsu::rom_byte(rom, bank, off))
            }
            0x70..=0x71 => {
                if ram_owned {
                    return Some(0);
                }
                Gsu::ram_index(ram, bank, off).map(|i| ram[i])
            }
            _ => None,
        }
    }

    pub fn cpu_write(&mut self, addr: u32, v: u8, rom: &[u8], ram: &mut [u8]) -> bool {
        let bank = ((addr >> 16) & 0x7F) as u8;
        let off = addr as u16;
        let ram_owned = self.running() && self.ran();
        match bank {
            0x00..=0x3F => {
                if (0x3000..0x3500).contains(&off) {
                    self.reg_write(off, v, rom, ram);
                    return true;
                }
                if (0x6000..0x8000).contains(&off) {
                    if !ram_owned && let Some(i) = Gsu::ram_index(ram, 0, off & 0x1FFF) {
                        ram[i] = v;
                    }
                    return true;
                }
                false
            }
            0x40..=0x5F => true,
            0x70..=0x71 => {
                if !ram_owned && let Some(i) = Gsu::ram_index(ram, bank, off) {
                    ram[i] = v;
                }
                true
            }
            _ => false,
        }
    }
}

/// While the GSU owns the ROM bus, the SNES sees fixed values: the vector table points into
/// $01xx (fullsnes "GSU Interrupt Vectors").
fn owned_rom_byte(off: u16) -> u8 {
    if off & 1 != 0 {
        return 0x01;
    }
    match off & 0xF {
        0x4 => 0x04,
        0xA => 0x08,
        0xE => 0x0C,
        _ => 0x00,
    }
}
