# Mulberry: quick start

Mulberry is a cycle-accurate SNES / Super Famicom emulator, Fruit Basket No. 8. It has its own
library, a pause panel, save-state slots, rewind, fast-forward and resume where you left off.
It plays cartridge images (`.sfc`, `.smc`, or a `.zip` holding one). No BIOS is involved.

## Run it

- **Windows**: unzip, then double-click `mulberry.exe` or run it from a terminal.
- **macOS** (x64 and arm64): run `tar xzf mulberry-*.tar.gz`, then `./mulberry`.
  - The binary isn't notarised, so the first launch may need *System Settings › Privacy &
    Security › Open Anyway*.
- **Linux**: run `tar xzf mulberry-*.tar.gz`, then `./mulberry`. It needs ALSA (`libasound2`)
  and an X11 or XWayland display.

With no arguments the **library** opens. Add your game folder in *Settings › System*, or give it
on the command line:

```
mulberry --library "D:\Games\SNES"
mulberry "D:\Games\SNES\Some Game (USA).sfc"   # play straight away (.sfc/.smc, or a .zip)
mulberry --scale 3 "Some Game.sfc"             # a fixed 3x picture in a window that size
mulberry --slot 2 "Some Game.sfc"              # start from save-state slot 2 (1-8)
mulberry --no-resume "Some Game.sfc"           # start fresh, without the resume point
mulberry --fullscreen --exit-on-quit "Some Game.sfc"   # for launchers and the couch
```

`--fullscreen` is for that run only (nothing is saved). `--exit-on-quit` makes Quit in the pause
panel close the program instead of opening the library.

## Keys (defaults, rebindable on the Controls screen, saved per game)

| SNES | Player 1 | Player 2 | Gamepad |
|---|---|---|---|
| D-pad | arrows | I J K L | D-pad |
| B / A / Y / X | Z / X / A / S | V / B / F / G | South / East / West / North |
| L / R | Q / W | R / T | LB / RB |
| Select / Start | Right Shift / Enter | 1 / 2 | Select / Start |

Esc or P pause, Tab fast-forward, Backspace (held) rewind, N frame step (paused), F5 save
state, F7 load state, F2 the states screen, F6 write the `.srm`, F4 reset, F11 screenshot.

## Files

Battery saves are `<game>.srm` beside the game. Save states are `<game>.s<N>.state` with a
picture beside each; slot 9 is the resume point.

## Not yet

DSP-1 (Super Mario Kart, Pilotwings) and SA-1 (Super Mario RPG, Kirby Super Star) games don't
run yet; they come in a later release. PAL titles run at 50 Hz.
