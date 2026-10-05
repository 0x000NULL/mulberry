//! Mulberry's SNES / Super Famicom core. No I/O dependencies: the frontend and the test
//! harness feed it a cartridge image and buttons, and read back frames and audio.

pub mod apu;
pub mod cart;
pub mod cpu;
