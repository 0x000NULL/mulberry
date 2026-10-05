//! Enhancement chips on the cartridge. The cartridge holds one [`Coproc`]; the system bus asks
//! it first for every cartridge access (it may claim registers, or remap ROM/RAM), keeps it
//! level with the master clock (catch-up on each cartridge access and every scanline), and ORs
//! its IRQ into the CPU's.
//!
//! Each chip is a variant here and a module beside this one. SuperFX, SA-1 and S-DD1 are LLE
//! (they have no internal ROM); DSP-n and friends are HLE from documented behaviour - never a
//! firmware dump.

pub mod dsp1;
pub mod sa1;
pub mod sdd1;
pub mod spc7110;
pub mod superfx;

use crate::cart::{Chip, DspKind, Header};

#[derive(Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Coproc {
    #[default]
    None,
    SuperFx(Box<superfx::Gsu>),
    Sa1(Box<sa1::Sa1>),
    Spc7110(Box<spc7110::Spc7110>),
    /// DSP-1 / DSP-1B, HLE (`dsp1`).
    Dsp1(Box<dsp1::Dsp1>),
    /// S-DD1: ROM banking + decompression in the DMA path (`sdd1`).
    Sdd1(Box<sdd1::Sdd1>),
}

impl Coproc {
    /// The chip for a cartridge, from its header.
    pub fn for_header(header: &Header) -> Coproc {
        if header.has_chip(Chip::Sa1) {
            return Coproc::Sa1(Box::default());
        }
        if header.has_chip(Chip::Sdd1) {
            return Coproc::Sdd1(Box::default());
        }
        if header.has_chip(Chip::Spc7110) {
            return Coproc::Spc7110(Box::new(spc7110::Spc7110::new(header.has_chip(Chip::Srtc))));
        }
        if header.has_chip(Chip::SuperFx) {
            return Coproc::SuperFx(Box::default());
        }
        if header.has_chip(Chip::Dsp(DspKind::Dsp1)) {
            return Coproc::Dsp1(Box::new(dsp1::Dsp1::new(header)));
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
            Coproc::Sa1(s) => s.snes_read(addr, rom, sram),
            Coproc::Spc7110(s) => s.read(addr, rom, sram),
            Coproc::Dsp1(d) => d.read(addr),
            Coproc::Sdd1(d) => d.read(addr, rom),
        }
    }

    /// A CPU write to the cartridge. `true` claims it.
    #[inline]
    pub fn write(&mut self, addr: u32, value: u8, rom: &[u8], sram: &mut [u8]) -> bool {
        match self {
            Coproc::None => false,
            Coproc::SuperFx(g) => g.cpu_write(addr, value, rom, sram),
            Coproc::Sa1(s) => s.snes_write(addr, value, rom, sram),
            Coproc::Spc7110(s) => s.write(addr, value, sram),
            Coproc::Dsp1(d) => d.write(addr, value),
            Coproc::Sdd1(d) => d.write(addr, value),
        }
    }

    /// Runs the chip up to master clock `clock`.
    #[inline]
    pub fn sync(&mut self, clock: u64, rom: &[u8], sram: &mut [u8]) {
        match self {
            Coproc::None | Coproc::Dsp1(_) | Coproc::Sdd1(_) => {}
            Coproc::SuperFx(g) => g.sync(clock, rom, sram),
            Coproc::Sa1(s) => s.sync(clock, rom, sram),
            Coproc::Spc7110(s) => s.sync(clock),
        }
    }

    /// The chip's IRQ line to the CPU.
    #[inline]
    pub fn irq(&self) -> bool {
        match self {
            Coproc::None | Coproc::Dsp1(_) | Coproc::Sdd1(_) => false,
            Coproc::SuperFx(g) => g.irq(),
            Coproc::Sa1(s) => s.snes_irq(),
            Coproc::Spc7110(_) => false,
        }
    }

    /// The bus is reading the A-bus byte of general-purpose DMA channel `ch` (`Some`), or has
    /// finished that read (`None`). Only the S-DD1 cares: it decompresses inside DMA.
    #[inline]
    pub fn set_dma(&mut self, channel: Option<u8>) {
        if let Coproc::Sdd1(d) = self {
            d.set_dma(channel);
        }
    }

    /// General-purpose DMA channel `ch` finished (or was cancelled by HDMA).
    #[inline]
    pub fn dma_end(&mut self, ch: u8) {
        if let Coproc::Sdd1(d) = self {
            d.dma_end(ch);
        }
    }

    pub fn reset(&mut self) {
        match self {
            Coproc::None => {}
            Coproc::SuperFx(g) => g.reset(),
            Coproc::Sa1(s) => s.reset(),
            Coproc::Spc7110(s) => s.reset(),
            Coproc::Dsp1(d) => d.reset(),
            Coproc::Sdd1(d) => d.reset(),
        }
    }
}
