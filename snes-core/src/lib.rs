//! Mulberry's SNES / Super Famicom core. No I/O dependencies: the frontend and the test
//! harness feed it a cartridge image and buttons, and read back frames and audio.

pub mod apu;
pub mod bus;
pub mod cart;
pub mod coproc;
pub mod cpu;
pub mod crc32;
pub mod dma;
pub mod ppu;
pub mod snes;
pub mod state;
pub mod timing;

pub use snes::Snes;

/// BGR555 to 8-bit RGB, the way the frontends expand colours (5 bits repeated into the low 3).
#[inline]
pub fn bgr555_to_rgb(c: u16) -> [u8; 3] {
    let e = |v: u16| {
        let v = (v & 31) as u8;
        (v << 3) | (v >> 2)
    };
    [e(c), e(c >> 5), e(c >> 10)]
}
