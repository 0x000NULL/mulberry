# Mulberry: quick start

Mulberry is a cycle-accurate SNES / Super Famicom emulator, Fruit Basket No. 8. It has its own
library, a pause panel and save-state slots. It also has rewind, fast-forward and resume where
you left off. It plays cartridge images (`.sfc`, `.smc`, or a `.zip` holding one). No BIOS is involved.

## Run it

- Windows: unzip, then double-click `mulberry.exe` or run it from a terminal.
- macOS (x64 and arm64): run `tar xzf mulberry-*.tar.gz`, then `./mulberry`.
  - The binary isn't notarised, so the first launch may need *System Settings › Privacy &
    Security › Open Anyway*.
- Linux: run `tar xzf mulberry-*.tar.gz`, then `./mulberry`. It needs ALSA (`libasound2`) and an
  X11 or XWayland display.

Run it with no arguments and the library opens. Add your game folder in *Settings › System*,
or give it on the command line:

```
mulberry --library "D:\Games\SNES"
mulberry "D:\Games\SNES\Some Game (USA).sfc"   # play straight away (.sfc/.smc, or a .zip)
mulberry --scale 3 "Some Game.sfc"             # a fixed 3x picture in a window that size
mulberry --slot 2 "Some Game.sfc"              # start from save-state slot 2 (1-8)
mulberry --no-resume "Some Game.sfc"           # start fresh, without the resume point
mulberry --fullscreen --exit-on-quit "Some Game.sfc"   # for launchers and the couch
```

`--fullscreen` is for that run only (nothing is saved). With `--exit-on-quit`, Quit in the pause
panel closes the program. Without it, Quit opens the library.

## Keys (defaults, rebindable on the Controls screen, saved per game)

| SNES | Player 1 | Player 2 | Gamepad |
|---|---|---|---|
| D-pad | arrows | I J K L | D-pad |
| B / A / Y / X | Z / X / A / S | V / B / F / G | South / East / West / North |
| L / R | Q / W | R / T | LB / RB |
| Select / Start | Right Shift / Enter | 1 / 2 | Select / Start |

- Esc or P: pause
- Tab: fast-forward
- Backspace (held): rewind
- N: frame step (paused)
- F5: save state
- F7: load state
- F2: the states screen
- F6: write the `.srm`
- F4: reset
- F11: screenshot

## Files

Battery saves are `<game>.srm` beside the game. Save states are `<game>.s<N>.state` with a
picture next to each. Slot 9 is the resume point.

## The library

The tabs across the top are All, Recent and Favourites. Then there's one tab per enhancement chip among
your games (SuperFX, SA-1, DSP-1, S-DD1, SPC7110). F4 / Shift+F4 or a gamepad's shoulder buttons
switch tabs. F5 or the gamepad's Y stars a game. Type to search.

## What runs

Plain cartridges and every enhancement chip family run:

- SuperFX (Star Fox, Yoshi's Island)
- SA-1 (Super Mario RPG, Kirby Super Star)
- DSP-1 (Super Mario Kart, Pilotwings)
- S-DD1 (Star Ocean)
- SPC7110 with its clock

Not supported: DSP-2/3/4, Cx4, ST010/011/018 and OBC1 games, and MSU-1. PAL games run at 50 Hz.
`docs/COMPAT.md` lists every game and test checked.
