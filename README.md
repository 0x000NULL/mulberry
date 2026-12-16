<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/branding/logo/png/mulberry-lockup-night@2x.png">
  <img src="docs/branding/logo/png/mulberry-lockup@2x.png" alt="Mulberry">
</picture>

# Mulberry

Mulberry is an SNES and Super Famicom emulator for Windows, macOS and Linux. It's part of Fruit Basket, 15 console emulators and one launcher. No BIOS file needed.

<img src="docs/media/hero.gif" alt="Mulberry running Super Mario World" width="480">

[![Download the Fruit Basket launcher](https://img.shields.io/badge/download-Fruit%20Basket%20launcher-c0392b)](https://projects.ethanaldrich.net/fruit-basket/launcher/) [![Latest release](https://img.shields.io/github/v/release/0x000NULL/mulberry?label=release)](https://github.com/0x000NULL/mulberry/releases/latest) [![GitHub downloads](https://img.shields.io/github/downloads/0x000NULL/mulberry/total?label=GitHub%20downloads)](https://github.com/0x000NULL/mulberry/releases) [![License: MIT](https://img.shields.io/github/license/0x000NULL/mulberry)](LICENSE)

Or download Mulberry alone: https://projects.ethanaldrich.net/fruit-basket/mulberry/

Mulberry is a cycle-accurate SNES / Super Famicom emulator in Rust, Fruit Basket No. 8. It's written from
scratch. (A mulberry is one berry made of dozens of small ones, the way a screen is made of tiles.) It's built
from fullsnes, the SNESdev Wiki and the public test ROMs. It only plays cartridge images. It doesn't need a BIOS
or firmware.

Mulberry v0.3.1 is out. Packages for Windows, Linux and macOS are on the GitHub release page. It runs every
enhancement chip family: SuperFX, SA-1, DSP-1, S-DD1 and SPC7110 with its clock.

`QUICKSTART.md` is how to get going. `docs/COMPAT.md` has what's been tested. `CONTRIBUTING.md` has building,
testing and the project's rules.

## Building

```powershell
cargo build --release -p snes-frontend
target/release/mulberry --headless --frames 600 --dump-screen out.png game.sfc
```

## Usage

```powershell
mulberry                      # the library (point it at a folder of .sfc/.smc/.zip)
mulberry game.sfc             # play; resumes where you left off unless --no-resume
mulberry --slot 3 game.sfc    # start from save state 3 (1-8)
mulberry --fullscreen --exit-on-quit game.sfc
mulberry --bench 1200 game.sfc
```

Player 1 uses the arrows. Z/X/A/S are B/A/Y/X, and Q/W are L/R. Right Shift and Enter are Select and Start.
Gamepads work too. Esc pauses, Tab fast-forwards, Backspace rewinds, and F5/F7 save and load a state. You can change
every binding on the Controls screen.

## How it's built

Most of this code is written by an AI coding agent. I set the rules it works under and the
documents it can use. I write some of the code myself and review the rest. I test the builds by
hand and decide what ships. `docs/SOURCES.md` lists what it's written from, and
`docs/COMPAT.md` lists what was tested.

## Licence

MIT (see `LICENSE`). The Fruit Basket and Mulberry names, marks and icons are not covered by the
MIT License. See `NOTICE`.
