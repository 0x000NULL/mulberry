//! Enhancement chips on the cartridge. The cartridge holds one [`Coproc`]; the system bus asks
//! it first for every cartridge access (it may claim registers, or remap ROM/RAM), keeps it
//! level with the master clock (catch-up on each cartridge access and every scanline), and ORs
//! its IRQ into the CPU's.
//!
//! Each chip is a variant here and a module beside this one. SuperFX and SA-1 are LLE (they
//! have no internal ROM); DSP-n and friends are HLE from documented behaviour - never a
//! firmware dump.

pub mod superfx;

use crate::cart::{Chip, Header};

#[derive(Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Coproc {
    #[default]
    None,
    SuperFx(Box<superfx::Gsu>),
}

impl Coproc {
    /// The chip for a cartridge, from its header.
    pub fn for_header(header: &Header) -> Coproc {
        if header.has_chip(Chip::SuperFx) {
            return Coproc::SuperFx(Box::default());
        }
        Coproc::None
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Coproc::None)
    }

    /// A CPU read of the cartridge. `Some` claims the access; `None` falls through to the
    /// board's ROM/SRAM page table.
    #[inline]
    pub fn read(&mut self, addr: u32, rom: &[u8], sram: &mut [u8]) -> Option<u8> {
        match self {
            Coproc::None => None,
            Coproc::SuperFx(g) => g.cpu_read(addr, rom, sram),
        }
    }

    /// A CPU write to the cartridge. `true` claims it.
    #[inline]
    pub fn write(&mut self, addr: u32, value: u8, rom: &[u8], sram: &mut [u8]) -> bool {
        match self {
            Coproc::None => false,
            Coproc::SuperFx(g) => g.cpu_write(addr, value, rom, sram),
        }
    }

    /// Runs the chip up to master clock `clock`.
    #[inline]
    pub fn sync(&mut self, clock: u64, rom: &[u8], sram: &mut [u8]) {
        match self {
            Coproc::None => {}
            Coproc::SuperFx(g) => g.sync(clock, rom, sram),
        }
    }

    /// The chip's IRQ line to the CPU.
    #[inline]
    pub fn irq(&self) -> bool {
        match self {
            Coproc::None => false,
            Coproc::SuperFx(g) => g.irq(),
        }
    }

    pub fn reset(&mut self) {
        match self {
            Coproc::None => {}
            Coproc::SuperFx(g) => g.reset(),
        }
    }
}
