# Changelog

## Unreleased

- SA-1 support (a second 65816 at 10.74 MHz with I-RAM, BW-RAM and its bitmap view, the Super
  MMC, maths, timer, DMA and character conversion): Super Mario RPG and Kirby Super Star run.
  absindx's hardware-verified SA-1 RAM protection test passes (222/222).
- S-DD1 (Star Ocean) and SPC7110 with its real-time clock (Momotarou Dentetsu Happy, Super Power
  League 4, Tengai Makyou Zero).
- DSP-1: Pilotwings flies. Its 3D attitude commands had the pitch and roll axes and a scale
  factor wrong, so the plane rolled off on its own; Light Plane Lesson 1 now lands "LANDING OK".

## v0.1.1 — 2026-10-05

- DSP-1 support (high-level emulation from Nintendo's documentation, no firmware dump):
  Super Mario Kart plays. Pilotwings uses the same chip but hasn't been tested yet.
- iOS core (`snes-ffi`): one `fb_snes_run_frame` call is now exactly one video frame of
  emulated time. A large DMA during a game's boot could carry a frame past the next V-blank,
  so the first frames after power-on returned up to ~3% too much audio per call.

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
