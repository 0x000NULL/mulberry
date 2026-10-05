# Changelog

## Unreleased

- M0: workspace (snes-core, snes-test, snes-frontend), scored cartridge header detection
  (LoROM, HiROM, ExHiROM, SA-1, SuperFX, S-DD1, SPC7110, copier headers), the memory map and
  master-clock bus, the headless runner (`mulberry --headless --frames N --dump-screen`).
- M1: the 65816, every opcode with exact bus cycles; SingleStepTests 65816 at 100% for
  registers, memory and bus cycles (5,120,000 tests).
