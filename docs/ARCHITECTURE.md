# Architecture

The design contract. Code layout is in CONTRIBUTING.md; this says how time and data move.

## Time

- One master clock (21.477272 MHz NTSC, 21.28137 MHz PAL), counted in `Bus::clock`, with the
  position in the line in `Bus::h` (0..1364, 1360 on the short NTSC line, 1368 on the long PAL
  interlace line) and the line in `Bus::v`.
- **The CPU drives time.** `Cpu::step` runs one instruction and calls `CpuBus::read/write/idle`
  for every bus cycle in order. The bus adds that cycle's length (6/8/12 by address and
  MEMSEL; 6 for internal cycles) and runs whatever was scheduled on the way: per-line events
  at fixed H positions (HDMA init H=12 on line 0, render H=88, DRAM refresh H=536 +40 clocks,
  HDMA H=1104, auto-joypad H=130 on the first V-blank line, the H/V IRQ comparator) and line /
  frame boundaries (V-blank, NMI, field). `advance` compares against one precomputed
  `next_event` so a cycle with nothing scheduled costs a compare.
- An internal (idle) cycle of an implied instruction still drives PBR:PC on the address bus;
  when that is a B-bus address the read strobe fires (`CpuBus::idle_at`; test_irqb #5).
- **Interrupts** are sampled where the 65816 samples them: every instruction calls
  `CpuBus::last_cycle` right before its final bus cycle; the bus latches the NMI edge and the
  IRQ level then, and `step` checks the latch before the next fetch.
- **DMA** runs when the CPU next touches the bus after $420B is written (aligned to 8 clocks,
  8 clocks overhead, 8 per channel, 8 per byte); the CPU is halted. HDMA preempts it at H=1104;
  HDMA init (line 0) costs 18 + 8 per channel (+16 per indirect address load), and an HDMA init
  or transfer kills a DMA on the same channel.
- **The APU** (24.576 MHz oscillator, SMP = /24) runs on catch-up: `Bus::sync_apu` converts the
  master clock to an SMP cycle with an exact rational and runs the APU to it, whenever the CPU
  touches $2140-$217F and at the end of every frame.
- **Coprocessors** sit on the cartridge (`Cart::coproc`, the `Coproc` enum). The bus asks the chip
  first for every cartridge access (it may claim registers or remap ROM/RAM) and keeps it level
  with the master clock on each cartridge access and every scanline. LLE chips run their own
  clock: the SA-1 steps a second `Cpu` through `Sa1Bus` (10.74 MHz, contention with the S-CPU on
  ROM / BW-RAM / I-RAM, one extra cycle for a jump into ROM), the GSU runs its own pipeline.
  DSP-1 is HLE (instant answers through its DR/SR handshake); the S-DD1 decompresses inside the
  DMA path; the SPC7110's decompression, maths and RTC-4513 are instant.

## Video

- Per-scanline renderer: at H=88 of lines 1..224/239 the PPU draws the whole line from its
  current registers, so writes in the previous H-blank (HDMA included) apply to the line.
  It renders through `&Ppu` only, so a per-dot renderer can replace it for the raster-effect
  titles without touching the register side. One mid-line effect is handled already: an
  INIDISP write while a visible line goes out re-shades the rest of that line from the pixel
  under the beam (brightness, or black for forced blank; A.S.P.'s jet shadow).
- Layers are drawn into lines of resolved pixels (BGR555 + priority + opaque + math flag);
  BG modes 5/6 at 512 columns. The compositor picks the front-most pixel per screen from a
  per-mode depth table, applies windows, colour math and brightness, and writes BGR555 into a
  512-wide working frame (lo-res pixels doubled). At V-blank the frame is packed to 256 or 512
  wide (any hi-res line makes it 512) and 224/239 tall (doubled when interlaced).

## Saves

- Battery SRAM in the cartridge (`Cart::sram`), written to `<stem>.srm` by the frontend.
- Save states: magic `SNSS`, `STATE_VERSION` 1, bincode 1.x of the CPU, bus (PPU, APU, DMA),
  SRAM and coprocessor behind the `savestate` feature, with the ROM's CRC-32 as identity and a
  trailing CRC-32. Frame buffers and per-line scratch are `serde(skip)`. The layout has not
  changed since v0.1.0; `state_layout_fingerprint` fails on any change, which then needs a
  version bump (old states start fresh). The frontend's slot files use the magic `SNSL`, slot 9
  is the resume point, and rewind is built on the same states. snes-ffi exposes the same state
  format to the iOS and Android apps (fruit-basket-ios, fruit-basket-android at v0.3.1), so a
  layout change also invalidates their saved states.
