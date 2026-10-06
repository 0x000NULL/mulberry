# Changelog

## v0.3.1 — 2026-10-06

- Library tabs for enhancement-chip games: after All, Recent and Favourites, one tab each for the
  SuperFX, SA-1, DSP-1, S-DD1 and SPC7110 games in your library.
- Built on fruit-basket v0.5.0.

## v0.3.0 — 2026-10-06

- A.S.P. - Air Strike Patrol: the jet's shadow shows. The game draws it by changing the screen
  brightness partway through each line, which Mulberry now follows.
- Uniracers and Mortal Kombat run.
- Chrono Trigger and Final Fantasy III are now checked frame by frame.
- Timing fixes: interrupts taken while code runs from hardware registers, the cost of HDMA setup
  at the start of each frame, and the SA-1's extra cycle on jumps into ROM.
- PAL (50 Hz) timing and audio verified.
- Save states and rewind checked on every enhancement chip. Save states from v0.2.0 still load.

## v0.2.0 — 2026-10-05

Every enhancement chip family Mulberry set out to cover now runs. Like the rest of the
emulator, each is written from documentation, with no firmware dumps.

- DSP-1 (high-level emulation from Nintendo's development manual): Super Mario Kart races,
  and Pilotwings flies; its Light Plane Lesson 1 lands. The chip's version answer (DSP1 or DSP1B)
  comes from the cartridge's board type, not from the game's title.
- SA-1 (a second 65816 at 10.74 MHz with I-RAM, BW-RAM and its bitmap view, the Super MMC,
  maths, timer, DMA, character conversion and bus contention): Super Mario RPG and Kirby Super
  Star. absindx's hardware-verified SA-1 RAM protection test passes (222/222).
- S-DD1 (decompression in the DMA path): Star Ocean.
- SPC7110 with its RTC-4513 real-time clock: Momotarou Dentetsu Happy, Super Power League 4 and
  Tengai Makyou Zero. The carts' built-in check program passes, clock included.
- SuperFX GSU-1: Star Fox, alongside v0.1.0's GSU-2 (Yoshi's Island).
- iOS core (`snes-ffi`): one `fb_snes_run_frame` call is now exactly one video frame of
  emulated time. A large DMA during a game's boot could carry a frame past the next V-blank, so
  the first frames after power-on returned up to ~3% too much audio per call.
- Save states from v0.1.0 still load.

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
