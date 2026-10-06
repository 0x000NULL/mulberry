# Compatibility

Every test ROM in `tests/golden.toml` and `tests/carts.toml`, and every title checked, with
its result. Each failure states its cause. "Screen" means the ROM reports only on screen: the
frame was reviewed and its hash pinned.

**Summary (2026-10-06, v0.3.1):** 65816 SingleStepTests 100% (5,120,000, every bus cycle) plus
the 308 cputest errata; PeterLemon CPUTest 23/23; cartridge mapping 164/164; timing 15/15
backdrop tests (`tests/timing.toml`, test_irqb included) + screen goldens (`tests/golden.toml`,
122); SPC700 SST 100%, blargg spc_dsp6 111/111; PeterLemon GSU 31/31; absindx SA-1 222/222; 21
commercial titles pinned (Titles). Open items: "M7 accuracy pass: exit" below.

## CPU

| Test | Result | Notes |
|---|---|---|
| gilyon cputest | PASS | 649/649, verified on hardware by its author; pins two emulation-mode quirks the SST model gets wrong (below) |
| SingleStepTests 65816 v1 | PASS | 256 opcodes × native + emulation × 10,000; registers, memory and every bus cycle (local only: 3.2 GB; CI runs 1000/op... when the runner exists) |
| PeterLemon CPUTest/CPU: ADC AND ASL BIT BRA CMP DEC EOR INC JMP LDR LSR MOV MSC ORA PHL PSR RET ROL ROR SBC STR TRN | PASS | screen; MSC's WAI/STP rows ask for a reset, as on hardware |

**SST errata (2026-10-05).** 308 of the 5,120,000 SingleStepTests cases contradict gilyon's
cputest (github.com/gilyon/snes-tests; nesdev forum thread t=24940, 2023-11-06), and Mulberry
follows cputest:
1. Emulation-mode (dp,X) reads the pointer's high byte from (low address + 1) wrapped inside
   the low address's page; the suite reads it linearly (cputest tests 0024, 0027). Source:
   gilyon's README / forum post, which report it as a behaviour found with these ROMs that "all
   major emulators had not implemented" - i.e. observed against hardware, though neither text
   states the test setup explicitly. Unconfirmed on hardware by us: a hardware capture of this
   case is what would settle it. (SST 65816 is generated from a software reference model,
   not hardware captures.)
2. Emulation-mode JSR (a,x) with S = $0100 pushes linearly ($0100, $00FF) and forces SH back
   after; the suite wraps the pushes inside page 1 (cputest 0277). cputest treats this as
   documented behaviour (it isn't in its list of undocumented ones): JSR (a,x) is one of the
   65816-only instructions that address the stack outside page 1 in emulation mode.
`snes-test/tests/singlestep.rs` classifies exactly those cases (`sst_erratum`), asserts the
hardware behaviour on each from the recorded bus cycles (pointer reads at the page-wrapped
address and the operand access at DBR:pointer; the two linear pushes, S = $01FE, PC = the
pointer), requires the count to be exactly 308 on a full run, and requires 100% registers,
memory and bus cycles on the other 5,119,692. A mutation test (reverting rule 1) fails it.
cputest: 649/649. spctest: 527/527.

## Bus, DMA / HDMA, IRQ / NMI timing (M2)

Paths are under `snes-test-roms/` (higan's collection). byuu's tests pass with a blue backdrop.

| Test | Result | Notes |
|---|---|---|
| byuu snestest_082506 test_dma | PASS | 4/4: HDMA kills a same-channel DMA |
| byuu snestest_082506 test_irq | PASS | 10/10: TIMEUP at the comparator clock, 4-clock read hold |
| byuu snestest_082506 test_nmi | PASS | 27/27: RDNMI + NMI at H=2, $4200 enable edge one cycle late |
| byuu snestest_082506 test_vram, test_opt | PASS | |
| test_irq4200 (KungFuFurby) | PASS | V-IRQ compares V for the whole line on $4200 writes |
| test_irq4209, demo_nmitest | PASS | |
| demo_irqtest / demo_irq | PASS | 6/6, incl. HTIME=339 spilling into the next line except after the short line and the last line |
| test_dmavalid | PASS | WRAM <-> $2180 DMA does nothing on the $2180 side; matches the hardware .srm |
| test_mdrhdma (both), test_hdmadisable | PASS | |
| Sour dma_irq_test | PASS | 19/19 rows; DMA starts one CPU cycle after the $420B write; CLI/SEI act one instruction late |
| muldiv_tests div/mul behavior + timing | PASS | the hardware algorithm one bit per CPU cycle, one-cycle start delay |
| byuu snestest_082506 test_hdma | FAIL (#1, last check) | HDMA init now charges each channel 8 clocks (as the transfer phase does): the first OPHCT latch reads $38 like hardware, and DAS/A2A/NTRL match. The last latch (after a NOP flips the half-dot phase) reads $BA, hardware $BB: the 482 CPU clocks + 40 refresh between the two latches come out 2-5 clocks short. A 2-clock SLHV latch lag passes it but breaks test_irq / test_nmi. Open: where hardware spends the extra 2+ clocks in that window (refresh alignment?) |
| byuu test_hdmatiming | FAIL | 5/12 rows exact (2026-10-06, after the init charge) (transfer and indirect costs), the rest within ±1-2 dots, "position 2" 14 dots: HDMA runs mid-CPU-cycle; running it at the cycle edge with 8-clock alignment + CPU resync was tried and was worse. Open: the CPU/HDMA sync points |
| test_irqb | PASS | 5/5 (in tests/timing.toml). #5 runs code from $217F: an implied instruction's internal cycle drives PBR:PC on the bus, and when that is a B-bus address the read strobe fires (WMDATA increments, SLHV latches), at the internal cycle's 6 clocks. Inferred from this test (not in fullsnes); a real read on the interrupt entry's second cycle was tried first and breaks #1 |
| test_hdmasync, test_dot_timing, test_vram_timing, test_oam | not scored | menu programs with no pass/fail screen |
| Sour timing_test, op_timing_test | not scored | print measured values; no hardware reference |
| SnesSpeedTest | close | scored against the hardware capture: see its row under Titles |
| KungFuFurby irq.smc, nmi.smc | not scored | unknown protocol, no source |

## Cartridge

| Test | Result | Notes |
|---|---|---|
| tests/carts.toml (164 PeterLemon carts) | PASS | mapping + title for every cart: 104 LoROM, 2 HiROM, 58 SuperFX |
| Synthetic headers (unit tests) | PASS | ExHiROM, SA-1, S-DD1, DSP-1, GSU-1 RAM, PAL, copier header, non-power-of-two mirroring |

## APU

| Test | Result | Notes |
|---|---|---|
| PeterLemon CPUTest/SPC700 (7 ROMs) | PASS | through the real CPU -> IPL -> SMP path |
| SingleStepTests SPC700 | PASS | 256,000 tests, registers, memory and bus cycles |
| blargg spc_timer, spc_mem_access_times | PASS | |
| blargg spc_smp | all but "verify IPL ROM" | that sub-test CRCs Nintendo's IPL dump; our clean-room IPL can't pass it by design |
| blargg spc_dsp6 | PASS | 111/111 (M5) |

## Coprocessors (M8)

| Chip | Titles | Result | Notes |
|---|---|---|---|
| SuperFX GSU-1 / GSU-2 | Star Fox (Rev 2), Yoshi's Island (Rev 1) | PASS | PeterLemon GSU 31/31; caches' timing approximate. The three 256x192 PlotPixel demos match their references at 99.11%: lines 17-18 stay blanked where hardware shows them lit. Not the GSU: each frame the demo starts DMA on channels 0 and 1 together ($420B = 3) at line 205, and channel 1 is also its HDMA channel (INIDISP table, 19 lines off first). Channel 0's 12 KiB VRAM DMA runs ~72 lines, past the next frame's HDMA init. We cancel the queued channel-1 DMA at init and get the table's 19 blank lines. Letting it run (cancelling only a channel that is mid-transfer) streams table bytes into INIDISP and walks A1T1, 16% match. So hardware lets channel 1 do a little: open, what exactly (a byte or two before the cancel, and what A1T1/DAS1 hold after) |
| SA-1 | Kirby Super Star, Super Mario RPG | PASS | absindx RAM protection 222/222; bus contention fitted to SnesSpeedTest; a jump, taken branch or interrupt into ROM costs the SA-1 one more cycle (its 16-bit ROM bus; SnesSpeedTest README note 1) |
| DSP-1 (HLE) | Super Mario Kart, Pilotwings | PASS | exact maths instead of the chip's tables (low bits can differ). Attitude axes: theta yaw about U, psi pitch about L (+ = nose up), phi roll about F; the manual's figure was read the other way first. The psi/phi assignment follows Pilotwings' flight model (pitch feedback), the theta/phi signs are the only stable pair of four; 2I = raw word / 2 per the manual's data types. Polar (1Ch) keeps the manual's printed axes: no game seen using it |
| S-DD1 | Star Ocean | PASS | decompressor per fullsnes; Street Fighter Alpha 2 untested (no dump) |
| SPC7110 + RTC-4513 | Momotarou Dentetsu Happy, Super Power League 4, Tengai Makyou Zero | PASS | the carts' built-in "SPC7110 CHECK PROGRAM" passes (RTC included). Factory signature: retail carts shipped with "SPC7110 CHECK OK" in SRAM $1FF0-$1FFF, and the games run the self-test without it; blank SRAM (all $FF, no save loaded) gets the signature on first access - a property of every SPC7110 board, not a per-game hack. Inferred (not in fullsnes): any $4811-$4818 write arms the direct port; $4800 reads 0 until a decompression starts. Decompression / maths / RTC are instant (no busy time). Tengai's own title menu wasn't reached (its checkpoints are attract scenes) |

## PPU (M6)

`scripts/peterlemon-ref.py` renders every PeterLemon ROM that ships a reference screenshot and
scores it pixel by pixel. 58/85 match (>= 99.9%); those are pinned in `tests/golden.toml`.
The others, with their cause:

| ROM | Match | Cause |
|---|---|---|
| ControllerLatency, MonsterFarmJump, XBandKeyboard, MosaicMode3, MosaicMode5 | — | interactive: the reference was taken after input (mosaic verified with an R-button script) |
| WaveHDMA, RotZoom, StarWars, Rings*, InterlaceScroll, InterlaceFont, WindowMultiHDMA | — | animated: the reference is another frame of the animation |
| SPC700 ADC..SBC, CPUMSC | 99.2-99.8% | the reference shows a later stage of the same passing screen (MSC: after the reset STP asks for) |
| HiColor1241DLair | 82% | the reference is 225 rows: a one-row capture offset |
| HiColor64PerTileRowPseudoHiRes, mandrill/lenna/RGB-chart 64PerTileRowHiRes | 79-98% | references are 512x448 captures of a 224-line picture from an unknown emulator; half-pixel order and the sub-pixel colour-math variants were both tried and scored worse. Open: needs a hardware capture |
| InterlaceMoogle, InterlaceSimpsonsHDMA | 97-98% | edge-only differences (InterlaceRPG and InterlaceMystHDMA match 100% with the same rule) |

Interlaced Mode 5/6 doubles the BG's vertical resolution (Y = 2*line + field).

## M7 accuracy pass: exit (2026-10-06)

Closed under the brief's stuck rule: each item below was worked for 3 or more iterations, and
its hypothesis and evidence are in the rows above.

| Item | Status | Cause / next evidence needed |
|---|---|---|
| test_irqb | FIXED, 5/5 | implied instructions' internal cycle strobes a B-bus read (CPU section) |
| test_hdma #1 | first latch FIXED; last latch 1 dot early | HDMA init's per-channel 8 clocks fixed the first. The second needs 2+ more CPU clocks between two latches that only a refresh-alignment rule could supply, and a constant latch lag breaks test_irq/test_nmi. Needs: a refresh-phase capture on hardware |
| test_hdmatiming | 5/12 exact, rest within 1-2 dots ("position 2" 14) | the CPU/HDMA hand-over point mid-cycle; running HDMA at the cycle edge was worse |
| GSU 256x192 demos | 99.11% (lines 17-18) | same-channel DMA queued behind a long DMA at HDMA init: neither "always cancelled" nor "cancelled only mid-transfer" matches (SuperFX row). Needs: what A1T1/DAS1 hold after the frame on hardware |
| Hi-res references (64PerTileRow) | 79-98% | the reference PNGs come from an unknown emulator, not hardware (PPU section). Needs: a hardware capture |
| SnesSpeedTest | close | uncontended rows exact after the SA-1 jump cycle; contended ROM/ROM and DMA ROM/ROM 5-8% fast (row in Titles) |
| Air Strike Patrol, Uniracers, Mortal Kombat | PASS (addendum 2026-10-06) | see Titles: ASP needed mid-line INIDISP (its jet shadow); Uniracers' mid-frame OAM write is noted; MK clean |

## M9 polish (2026-10-06)

| Area | Result | Notes |
|---|---|---|
| Save states | PASS | SNSS v1, unchanged since v0.1.0 (`state_layout_fingerprint`). Round trips are frame-exact for PeterLemon ROMs, SMW, KSS (SA-1), and `roundtrip_every_chip`: Yoshi's Island and Star Fox (GSU-2/1), Super Mario Kart and Pilotwings (DSP-1), Star Ocean (S-DD1), Momotarou Dentetsu Happy, Super Power League 4 and Tengai Makyou Zero (SPC7110, RTC). Rewind is built on the same states (frontend) |
| PAL | PASS | `tests/pal.rs` on a Europe-header cartridge of our own: 312 x 1364 clocks per frame at 21.28137 MHz (50.007 Hz), 32 kHz audio at that rate, the PAL bit in $213F, 239-line overscan. No PAL commercial dump on hand |
| MSU-1 | not implemented | optional in the brief; no MSU-1 content on hand |
| Per-game entries | PASS | every dump in MULBERRY_ROMS (21 titles) is pinned in tests/compat.toml and has a row below |

## Titles

`tests/compat.toml`: commercial dumps from `MULBERRY_ROMS`, input scripts in `tests/inputs/`,
reviewed checkpoints (screenshots in `docs/screenshots/m3`, `m6`).

| Title | Result | Checked |
|---|---|---|
| Super Mario World (All-Stars + World cart) | PASS | title demo, message box, overworld, Yoshi's Island 1 gameplay (M3) |
| F-Zero | PASS | attract race: Mode 1 sky/HUD over the Mode 7 track (M6) |
| Super Metroid | PASS | Crateria landing: rain layer, colour-math fog (M6) |
| A Link to the Past | PASS | iris window, lightning flash, rain + night darkening outside Link's house (M6) |
| Trials of Mana (SD3) | PASS | character select in Mode 5 hi-res (M6) |
| Tetris Attack | PASS | tutorial board in Mode 2, offset-per-tile (M6) |
| A.S.P. - Air Strike Patrol | PASS | attract: city, title menu, desert mission, base (M7). The jet's shadow is drawn by writing INIDISP mid-line (brightness 15 -> 7 for ~36 clocks, back to 15) on each line under the jet, every other frame; the PPU now re-shades the rest of a line from the pixel a mid-line INIDISP write lands on. Turning forced blank OFF mid-line isn't modelled (no game seen doing it) |
| Uniracers | PASS | attract: menu, split-screen start, two-player race (M7). The game writes OAMDATA once per frame at line 112 (the split) in H-blank during active display; on hardware an OAM write while the PPU is rendering goes wherever the PPU's own OAM access points (fullsnes), which we don't model: the write goes to OAMADD. The race renders correctly; any sprite glitch near the split would trace back here |
| Mortal Kombat (Rev 1) | PASS | attract: credits, Goro, title menu, high scores, Johnny Cage's bio (M7) |
| Chrono Trigger | PASS | attract intro: title, floating island, the Epoch, battle in space, forest (M9); intro music with echo, no clipping (M5) |
| Final Fantasy III (VI) | PASS | opening: Square card, title over the storm clouds (Mode 7), Narshe cliffs (M9); intro music with echo (EON $FF, FIR feedback), no clipping (M5) |
| Yoshi's Island | PASS | SuperFX (GSU-2): title, cutscene, 1-1 (M8) |
| Super Mario Kart | PASS | DSP-1 HLE: title, cup select, Mario Circuit 1 start grid, map, first corner (M8) |
| Pilotwings | PASS (lesson), demo differs | DSP-1. Light Plane Lesson 1 flown with live input (tests/inputs/pilotwings-lesson1.toml): the plane follows the glide path hands-off, turns where it banks, and lands - "LANDING OK", Angle 20/20 - pinned in compat.toml. Until 2026-10-05 the DSP-1 Attitude / Objective / Subjective model had psi and phi on swapped axes and the 2I scale inverted, and the plane pitched up and rolled into circles with no input; that, not table rounding, was most of the attract-demo divergence. The attract DEMO FLIGHT may still drift: it replays recorded inputs, so any low-bit difference from the chip's internal sin/cos, 1/x and sqrt tables (undocumented outside its data ROM, not reproduced: docs/CLEAN-ROOM.md) compounds. Other lessons (rocketbelt, skydiving, hang glider) not yet flown |
| DSP-1 program version (2Fh) | rule | 0100h (DSP1/1A) on LoROM boards, 0101h (DSP1B) on HiROM boards, derived from the header's mapping per fullsnes "DSP Mapping" (no title check). Exception: Super Mario Kart also shipped on an early DSP1 HiROM board the header can't tell apart; it reports DSP1B |
| Kirby Super Star | PASS | SA-1: Spring Breeze card, story cutscene, copy-ability tutorial (M8) |
| Super Mario RPG | PASS | SA-1: the opening (garden, HELP!, Mario on the path to Bowser's Keep) (M8) |
| absindx SA1RamProtectionTest | PASS | 222/222 (hardware-verified by its author); BW-RAM protection needs BOTH sides' write-enable off, compares an 18-bit address, BWPA caps at $0A; BW-RAM is $40-$4F on the SNES side, $40-$5F on the SA-1 side; an SA-1 reset clears CIWP |
| SnesSpeedTest (VitorVilela7) v5.1 | close | vs the hardware capture (img/hardware/v51-1L8B-10), MHz ours / hardware. Exact or within 0.2%: all six S-CPU rows; WRAM/ROM 10.067/10.068; WRAM/I-RAM, ROM/I-RAM 10.737/10.738; WRAM/BW-RAM, ROM/BW-RAM 5.369/5.369; HDMA WRAM/ROM 10.068/10.054. Within 1-5%: I-RAM/I-RAM 3.773/3.722, BW-RAM/BW-RAM 2.745/2.690, HDMA ROM/ROM 8.805/8.550, DMA ROM/I-RAM 10.885/10.631. 5-8% fast: ROM/ROM 5.321/5.043, DMA ROM/ROM 5.487/5.075. The open rows are all both CPUs (or DMA) on the same device: the contention windows (ROM 16, BW-RAM/I-RAM 12 clocks) are a fit, and the README itself gives ~5.43 / ~5.37 for ROM/ROM / DMA ROM from other captures, so the cart's exact arbitration is unknown. Closed for M7 (stuck rule) |
