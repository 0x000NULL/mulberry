//! The console: CPU + system bus (which owns the PPU, APU, DMA and cartridge).

use crate::bus::Bus;
use crate::cart::{Cart, LoadError};
use crate::cpu::Cpu;

pub struct Snes {
    pub cpu: Cpu,
    pub bus: Bus,
    /// CRC-32 of the ROM image (copier header stripped): the game's identity in save states.
    pub rom_crc: u32,
}

impl Snes {
    pub fn new(cart: Cart) -> Snes {
        let rom_crc = crate::crc32::crc32(cart.rom());
        let mut snes = Snes { cpu: Cpu::new(), bus: Bus::new(cart), rom_crc };
        snes.reset();
        snes
    }

    /// Loads a cartridge image (.sfc / .smc, copier header allowed) and powers on.
    pub fn from_rom(data: &[u8]) -> Result<Snes, LoadError> {
        Ok(Snes::new(Cart::load(data)?))
    }

    pub fn reset(&mut self) {
        self.bus.reset();
        self.cpu.reset(&mut self.bus);
    }

    /// Runs until the PPU reaches V-blank (one frame), then brings the APU level.
    pub fn run_frame(&mut self) {
        self.bus.frame_done = false;
        // A hung CPU (STP) still lets frames advance: `step` spends an idle cycle.
        while !self.bus.frame_done {
            self.cpu.step(&mut self.bus);
        }
        self.bus.sync_apu();
    }

    /// Runs one instruction.
    pub fn step(&mut self) {
        self.cpu.step(&mut self.bus);
    }

    /// The last finished frame: BGR555 pixels, width (256 or 512), height (224/239, doubled
    /// when interlaced).
    pub fn frame(&self) -> (&[u16], usize, usize) {
        self.bus.ppu.frame()
    }

    /// Buttons held on a port (0-3), in `bus::button` bits.
    pub fn set_buttons(&mut self, port: usize, buttons: u16) {
        self.bus.pads[port] = buttons;
    }

    /// Takes the audio produced so far: 32 kHz stereo, interleaved L, R.
    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        self.bus.apu.drain_samples(out);
    }

    pub fn frames(&self) -> u64 {
        self.bus.frames
    }
}
