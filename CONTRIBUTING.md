# Contributing to Mulberry

Mulberry is a cycle-accurate SNES / Super Famicom emulator in Rust, Fruit Basket No. 8. It's written
from scratch. Its siblings are Strawberry (GBA), Crabapple (NES, the closest template), Olive (Game
Boy), Pomegranate and Grenadine (PS2). `docs/ARCHITECTURE.md` is the design contract.
`docs/COMPAT.md` lists every test ROM and title with its result. Failures also get the cause.
`docs/SOURCES.md` records the sources and every exposure to emulator source.

## Ground rules

- Mulberry's only sources are fullsnes, the SNESdev Wiki, Anomie's docs, the 65816/SPC700
  datasheets and test ROM sources. Never copy bsnes/higan/ares, snes9x or Mesen-S code. I can't
  accept a contribution that's derived from another emulator's code.
- Cartridge images only (`.sfc`, `.smc`, or a `.zip` holding one). No BIOS or firmware dumps.
  The SPC700 IPL is Mulberry's own program (`apu/ipl.rs`). It speaks the documented protocol.
  Chips with internal program ROMs (DSP-1-4, ST01x, Cx4) are HLE'd or unsupported. SuperFX and
  SA-1 are LLE.
- A milestone is done only when its gate passes headless via `cargo test`. Don't weaken, skip or
  special-case a test. Goldens are re-pinned only after reviewing the PNG.
- No per-game hacks without a documented justification in COMPAT.md.
- ROMs are never committed. Paths come from env. `SNES_TESTS_DIR` holds the test ROMs
  (`scripts/fetch-tests.ps1`). `MULBERRY_ROMS` points at your own cartridge dumps. See
  `.env.example`. Never write files beside the dumps.
- Read `docs/branding/README.txt` and `docs/mocks/README.md` and apply them exactly. Do this
  before any UI, README, icon, window title or about screen. The names and marks are not
  MIT-licensed (see `NOTICE`).
- Commits are signed. A change that causes a regression doesn't go in.

## Layout

```
snes-core/     no deps by default (feature `savestate` = serde + bincode 1.x)
  cart/        header.rs (scored LoROM/HiROM/ExHiROM detection, chips, SRAM, region, copier
               header), mod.rs (Cart: 4 KiB page table over the 24-bit bus, ROM mirroring)
  cpu/         65C816: mod.rs (registers, interrupts, stack/DP helpers, CpuBus trait with
               last_cycle() interrupt sampling), ops.rs (every opcode, exact bus cycles), tests.rs
  bus.rs       memory map, master clock + line events (render, HDMA, refresh, IRQ, NMI,
               auto-joypad), $4200-$421F, mul/div (one bit per CPU cycle), DMA/HDMA engine,
               APU catch-up on $2140-$217F
  dma.rs       channel registers + transfer patterns
  ppu/         mod.rs (registers, VRAM/OAM/CGRAM ports, counters), render.rs (per-scanline:
               modes 0-7, OPT, mosaic, Mode 7 + EXTBG, sprites with range/time over, windows,
               colour math, hi-res, brightness)
  coproc/      Coproc enum on the cartridge (claims, catch-up sync, IRQ, reset, saved in states):
               superfx/ (GSU-1/2 LLE: ops, cache, PLOT), dsp1/ (DSP-1 HLE from the official
               manual: mod.rs protocol + command table + 2Fh version by board mapping, math.rs),
               sa1.rs (SA-1 LLE: second Cpu via Sa1Bus, Super MMC, BW-RAM + bitmap view, I-RAM,
               maths, timer, DMA, char conversion, bus contention, ROM jump cycle), sdd1/
               (S-DD1: banking + decompression in the DMA path), spc7110/ (mod.rs registers +
               banking + maths, decomp.rs, rtc.rs RTC-4513)
  state.rs     save states SNSS v1 (bincode 1.x, ROM CRC-32 identity, trailing CRC-32); the layout
               is unchanged since v0.1.0 and `state_layout_fingerprint` guards it: a change means
               bump STATE_VERSION (old states then start fresh) and re-pin
  timing.rs    master-clock geometry, access speeds, dot <-> H conversion
  snes.rs      Snes: run_frame / step / frame / set_buttons / drain_audio
  apu/         mod.rs (Apu: ports, ARAM, timers, catch-up run_until), smp.rs (SPC700, SmpBus trait),
               dsp.rs (S-DSP: BRR, Gaussian, ADSR/GAIN, noise, pitch mod, echo + FIR), ipl.rs
               (Mulberry's own 64-byte boot program speaking the documented upload protocol; no
               dump), tests.rs
snes-test/     lib: load_rom (.sfc/.smc/.zip), run_rom, run_with_input, InputScript, frame_hash
               (xxh3-64), write_png, write_wav; bin snes-test (--header --frames --png --shots
               --input --sram --ppu --dsp --echo-watch --wav); tests: singlestep.rs (65816 SST +
               the 308 hardware errata), spc700.rs, carts.rs, roms.rs (tests/golden.toml),
               timing.rs (tests/timing.toml, M2), compat.rs (tests/compat.toml via MULBERRY_ROMS),
               savestate.rs (incl. roundtrip_every_chip, state_layout_fingerprint), pal.rs,
               blargg_spc.rs, superfx.rs, dsp1.rs, sdd1.rs, spc7110.rs; examples/framecheck.rs,
               dsptrace.rs (DSP-1 command log over a frame window)
snes-frontend/ bin `mulberry` (port of Crabapple's nes-frontend onto basket-ui/basket-app v0.5.0)
  main.rs      CLI: [ROM] --slot 1-8 --no-resume --fullscreen --exit-on-quit --bench N,
               --headless --frames N --dump-screen (same output as snes-test)
  glue.rs      Console over Snes (variable frame, 32 kHz stereo, SRAM dirty by CRC32),
               fit_picture -> fixed 256x224 UI picture, SNES_SLOTS (SNSL), SnesPlatform
               (probe_system tags each ROM with its chip: superfx/sa1/dsp1/sdd1/spc7110/"")
  app.rs       App/Session: play loop, pacing (NTSC 60.0988 / PAL 50.007), run-ahead,
               rewind, fast-forward, frame step, per-game `<stem>.controls.toml`
  desk.rs      desktop chrome per docs/mocks: play head/foot, pause panel, Controls panel
  window.rs    minifb Video, Shape (8:7 square / 4:3 TV), whole-number scale, filters
  pixels.rs    BGR555 32K LUT (Pixel overlay colours exact)
  input.rs     12 SNES buttons, P1/P2 keyboard + gamepad maps
  screens/     library (tabs All/Recent/Favourites + one per chip tag), settings (incl. Controls
               page), states, bench (debug)
  overlay/     in-picture overlay (resume prompt, toasts, 5x5 font)
  pinned.rs    38 xxh3 render pins (MULBERRY_PIN_RECORD=1 to re-record);
  render_tests.rs  ignored review renders -> target/ui-renders (docs/screenshots/frontend)
snes-ffi/      rlib, the iOS and Android apps' C ABI (CORE-ABI v1.1, `fb_snes_*`): snes-core only
               (savestate); RGBA frames in a stable 512x478 buffer packed at the current width
               (frame_size), 32 -> 48 kHz (exact 2:3 linear), 200 ms ring, X/Y on bits 10/11,
               FbDisplay (256x224/239, max 512x478, tv_par 8/7, variable), cart_chip.
               FbStatus/FbInfo/FbDisplay/FbDisplayFlags are byte-identical to olive-ffi's.
               tests/abi.rs = CORE-ABI v1.0 1-6 + v1.1 1-4 + t3b (audio from power-on within
               0.5%: one fb_snes_run_frame call = one video frame of emulated time). Never add
               frontend deps. An ABI or state-format change affects both apps. Check
               `cargo build -p snes-ffi --target aarch64-apple-ios(-sim)` and
               `cargo check -p snes-ffi --target aarch64-linux-android` (no NDK needed)
tests/carts.toml   cartridge mapping goldens (164 PeterLemon carts)
tests/golden.toml  test-ROM screenshot goldens (reviewed); tests/timing.toml (M2 backdrop tests)
tests/compat.toml  21 commercial titles + input scripts in tests/inputs/ (MULBERRY_ROMS)
scripts/peterlemon-ref.py  score renders vs PeterLemon's reference shots (--gsu); pair.py
scripts/audio-check.py     WAV level/clipping/spectrogram; hdmatiming-diff.py, m2-sweep.sh
scripts/fetch-tests.ps1   PeterLemon, higan snes-test-roms (blargg-spc-6 etc.), SST spc700 (+65816 with -SingleStep)
scripts/contact.py        contact sheet of a directory of PNGs (reviewing sweeps)
scripts/gsu-sweep.py      every PeterLemon GSUTest ROM into a contact sheet
```

## Commands

```powershell
scripts/fetch-tests.ps1 -SingleStep          # once; then:
$env:SNES_TESTS_DIR = "$PWD\tools\tests"
cargo test --workspace                       # unit + carts + SST (1000/op)
$env:SNES_SST_FULL = "1"; cargo test --release -p snes-test --test singlestep   # all 5,120,000
cargo run --release -p snes-test -- <rom> --frames 120 --png out.png
cargo run --release -p snes-frontend -- --headless --frames 600 --dump-screen out.png <rom>
cargo run --release -p snes-frontend -- --bench 1200 <rom>
$env:MULBERRY_ROMS = "C:\path\to\your\snes\carts"   # SMW for the review renders
cargo test -p snes-frontend --release -- --ignored render_desk
$env:MULBERRY_PIN_RECORD = "1"; cargo test -p snes-frontend pinned -- --nocapture --test-threads=1
```

`SNES_TESTS_REQUIRED=1` turns the "SNES_TESTS_DIR unset" skip into a failure (CI sets it). Linux
builds need the ALSA and udev headers (`libasound2-dev libudev-dev`).

### Frontend keys (defaults; rebindable on the Controls screen, saved per game)

| SNES | P1 keyboard | P2 keyboard | Pad |
|---|---|---|---|
| D-pad | arrows | I J K L | D-pad |
| B / A / Y / X | Z / X / A / S | V / B / F / G | South / East / West / North |
| L / R | Q / W | R / T | LB / RB |
| Select / Start | Right Shift / Enter | 1 / 2 | Select / Start |

Hotkeys: Esc or P pause, N frame step (paused), Tab fast-forward, Backspace rewind. F5 save
state, F7 load state, F2 states, F6 write .srm, F4 reset. F11 screenshot, F10 I/O dump, F12 bench
screen. Menus: X/A confirm, Z/B back, L/R pages.

## Shared docs

Read the fruit-basket repository's `docs/` before a re-pin, a release or a new launcher flag.
Those are ECOSYSTEM, LAUNCHER-CONTRACT, RELEASING and DEPS. The frontend uses basket-ui/basket-app/
basket-build at git tag v0.5.0. They're never edited from here. Mulberry's settings for it:

- slot magic `SNSL`
- app dir `mulberry`
- battery saves `.srm`
- the resume state in slot 9 (`--slot` takes 1-8)

snes-ffi follows the fruit-basket-ios repository's `docs/CORE-ABI.md` v1.1 (`fb_snes_*`). The
shared FbDisplay type is byte-identical.

## CI

`.github/workflows/ci.yml` runs on GitHub-hosted runners on every push to main and every pull
request. It:

- clones the test ROMs (PeterLemon, higan snes-test-roms, SST spc700; cached between runs)
- runs `cargo test --workspace` with `SNES_TESTS_REQUIRED=1`. There are no commercial dumps
  there, so compat and the dump-based round trips skip.
- builds snes-ffi for aarch64-apple-ios(-sim) and checks it for aarch64-linux-android

`release.yml` runs on `v*` tags, or on a manual dispatch, which uploads artifacts only. It
publishes `mulberry-<tag>-<platform>.zip/.tar.gz` for Windows, Linux and macOS (x64 and arm64).
Each comes with a `.sha256`.

## Releasing

1. Before pushing, run these:
   - `SNES_TESTS_REQUIRED=1 SNES_TESTS_DIR=tools/tests cargo test --workspace` in debug. It
     catches overflow panics CI would hit.
   - the release suite with `MULBERRY_ROMS` set (compat, round trips)
   - `cargo clippy --workspace --all-targets` (0 warnings)
2. `CHANGELOG.md`: a short, user-facing `## vX.Y.Z — <date>` section, UTF-8 only. Bump `version`
   in the workspace `Cargo.toml` and the README line.
3. If the save-state layout changed: bump `STATE_VERSION`, re-pin the fingerprint, and say so.
4. Commit, push and wait for CI to go green. Then a signed `v*` tag makes release.yml publish the
   packages.
