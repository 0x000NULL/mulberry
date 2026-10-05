//! Enhancement chips on the cartridge. The cartridge holds one [`Coproc`]; the system bus asks
//! it first for every cartridge access (it may claim registers, or remap ROM/RAM), keeps it
//! level with the master clock (catch-up on each cartridge access and every scanline), and ORs
//! its IRQ into the CPU's.
//!
//! Each chip is a variant here and a module beside this one. SuperFX and SA-1 are LLE (they
//! have no internal ROM); DSP-n and friends are HLE from documented behaviour - never a
//! firmware dump.

use crate::cart::Header;

#[derive(Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Coproc {
    #[default]
    None,
}

impl Coproc {
    /// The chip for a cartridge, from its header.
    pub fn for_header(_header: &Header) -> Coproc {
        Coproc::None
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Coproc::None)
    }

    /// A CPU read of the cartridge. `Some` claims the access; `None` falls through to the
    /// board's ROM/SRAM page table.
    #[inline]
    pub fn read(&mut self, _addr: u32, _rom: &[u8], _sram: &mut [u8]) -> Option<u8> {
        match self {
            Coproc::None => None,
        }
    }

    /// A CPU write to the cartridge. `true` claims it.
    #[inline]
    pub fn write(&mut self, _addr: u32, _value: u8, _rom: &[u8], _sram: &mut [u8]) -> bool {
        match self {
            Coproc::None => false,
        }
    }

    /// Runs the chip up to master clock `clock`.
    #[inline]
    pub fn sync(&mut self, _clock: u64, _rom: &[u8], _sram: &mut [u8]) {
        match self {
            Coproc::None => {}
        }
    }

    /// The chip's IRQ line to the CPU.
    #[inline]
    pub fn irq(&self) -> bool {
        match self {
            Coproc::None => false,
        }
    }

    pub fn reset(&mut self) {
        match self {
            Coproc::None => {}
        }
    }
}
