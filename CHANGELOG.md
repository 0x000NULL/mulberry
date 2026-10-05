# Changelog

## Unreleased

- M0: workspace (snes-core, snes-test, snes-frontend), scored cartridge header detection
  (LoROM, HiROM, ExHiROM, SA-1, SuperFX, S-DD1, SPC7110, copier headers), the memory map and
  master-clock bus, the headless runner (`mulberry --headless --frames N --dump-screen`).
- M1: the 65816, every opcode with exact bus cycles; SingleStepTests 65816 at 100% for
  registers, memory and bus cycles (5,120,000 tests).
- M4 frontend: the `mulberry` window, ported from Crabapple onto basket-ui/basket-app v0.4.0.
  Library, settings, states and a desktop chrome (play, pause panel, Controls) per the mocks;
  8:7 square pixels by default or 4:3 TV, whole-number 3x, Fill, hi-res and interlace;
  32 kHz audio with dynamic rate control; two players on keyboard or gamepad with per-game
  bindings; `.srm` battery saves, `SNSL` save states (resume in slot 9), rewind,
  fast-forward and frame step; NTSC 60.0988 / PAL 50.007 Hz pacing; `--bench N`.
  37 pinned render tests.
