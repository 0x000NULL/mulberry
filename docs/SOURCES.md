# Sources

Mulberry is written from documentation, datasheets and test-ROM sources only. It never copies
emulator source (bsnes / higan / ares, snes9x, Mesen-S, ...), and it embeds no BIOS or firmware.
This file records every known exposure to emulator source and what was done about it.

Most of the code is written by an AI coding agent. The lists below are the rules it worked
under: what it could open and what it could not. They cover what was read while the code was
written. What a model saw in training can't be checked the same way.

## Sources

fullsnes, the SNESdev Wiki, Anomie's documents, the 65816 and SPC700 datasheets, Nintendo's SNES
Development Manual (Book II, for DSP-1), and the test ROMs' own sources and READMEs. The SPC700
boot program (`snes-core/src/apu/ipl.rs`) is Mulberry's own, written from the documented upload
protocol; chips with internal program ROMs (DSP-1-4, ST01x, Cx4) are emulated at a high level or
unsupported, and no dump of their ROMs is used.

## 2026-10-05: DSP-1 reverse-engineered source opened during research

- **What:** the page "DSP1/1A/1B" at users.tpg.com.au/advlink/dsp/dsp1.html, which turned out
  to be the reverse-engineered `dsp1.cpp` that the bsnes / snes9x DSP-1 HLE descends from.
- **When and how:** on 2026-10-05, during a second round of DSP-1 research, while searching for
  documentation of the DSP1/1A command 28h bug (the suspected reason the Pilotwings attract demo
  diverges).
- **Effect on the code: none.** Every line of `snes-core/src/coproc/dsp1/` was written in the
  first round, from Nintendo's SNES Development Manual Book II and fullsnes, and merged into main
  at 8a92726 *before* the exposure. The git history is the evidence: the merge predates the
  second round. After the exposure, that research changed no code, wrote no tests and pinned
  nothing. The downloaded copy was deleted and the exposure was reported straight away.
- **Rule from then on:** the research session that opened the page does not touch DSP-1 again.
  Any later change to the DSP-1 code is made only by someone who confirms they have never seen
  that page. The DSP1 program-version rule (2Fh by board mapping, 2026-10-05) was written without
  access to it.
- **Consequence for compatibility:** DSP1/1A's internal-table rounding (and the 28h bug that
  rides on it) is undocumented outside such sources and the chip's data ROM. Mulberry does not
  reproduce it (docs/COMPAT.md, Pilotwings).

### Later DSP-1 changes

- 2026-10-05, made without access to the advlink page: Attitude axes and signs and the 2I scale
  of Objective / Subjective corrected. Sources: the manual's data-type table (2I = raw word =
  value x 2) and black-box testing, traced through Mulberry's own DSP-1 command log. No emulator
  source was consulted.

## Status (2026-10-06, v0.3.1)

No other exposure is known. Every chip added since (SA-1, S-DD1, SPC7110 + RTC-4513) was written
from fullsnes, the SNESdev Wiki and the test ROMs' own sources and READMEs. One judgement call is
recorded in COMPAT rather than here because it involves no source: the SPC7110 factory
signature for blank SRAM. Uniracers' OAM-during-render behaviour was deliberately left
unmodelled rather than adopting an emulator's special case.
