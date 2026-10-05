# Changelog

## v0.1.0 — 2026-10-05

The first release of Mulberry, Fruit Basket No. 8: a cycle-accurate SNES / Super Famicom
emulator. Cartridge images only, no BIOS.

- The 65816 with every bus cycle (SingleStepTests 65816 and gilyon's cputest pass), the bus,
  DMA/HDMA and IRQ/NMI timing (byuu's DMA, IRQ and NMI tests pass), the multiplier/divider.
- The S-PPU: modes 0-7 incl. Mode 7 and EXTBG, offset-per-tile, mosaic, windows, colour math,
  hi-res and pseudo-hires, interlace.
- The SPC700 and S-DSP with echo (blargg's DSP, SMP and timer tests pass); no IPL dump: a
  clean-room boot program speaks the upload protocol.
- Enhancement chips: SuperFX (GSU-1 / GSU-2), e.g. Yoshi's Island. Coming next: DSP-1 (Super
  Mario Kart, Pilotwings) and SA-1 (Super Mario RPG, Kirby Super Star).
- The player: library, pause panel, Controls screen with key mapping for players 1 and 2,
  8:7 or 4:3, whole-number scaling, save states, rewind, fast-forward, resume where you left
  off, `.srm` battery saves.
- Command line for the Fruit Basket launcher: `--slot N` (1-8), `--no-resume`, `--fullscreen`,
  `--exit-on-quit`; `.zip` archives open directly.
- Builds for Windows x64, Linux x64 and macOS x64 / arm64.
