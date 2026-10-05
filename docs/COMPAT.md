# Compatibility

Every test ROM in `tests/golden.toml` and `tests/carts.toml`, and every title checked, with
its result. Each failure states its cause. "Screen" means the ROM reports only on screen: the
frame was reviewed and its hash pinned.

**Summary (2026-10-04):** 65816 SingleStepTests 100% (5,120,000, every bus cycle); PeterLemon
CPUTest 23/23; cartridge mapping 164/164.

## CPU

| Test | Result | Notes |
|---|---|---|
| SingleStepTests 65816 v1 | PASS | 256 opcodes × native + emulation × 10,000; registers, memory and every bus cycle (local only: 3.2 GB; CI runs 1000/op... when the runner exists) |
| PeterLemon CPUTest/CPU: ADC AND ASL BIT BRA CMP DEC EOR INC JMP LDR LSR MOV MSC ORA PHL PSR RET ROL ROR SBC STR TRN | PASS | screen; MSC's WAI/STP rows ask for a reset, as on hardware |

## Cartridge

| Test | Result | Notes |
|---|---|---|
| tests/carts.toml (164 PeterLemon carts) | PASS | mapping + title for every cart: 104 LoROM, 2 HiROM, 58 SuperFX |
| Synthetic headers (unit tests) | PASS | ExHiROM, SA-1, S-DD1, DSP-1, GSU-1 RAM, PAL, copier header, non-power-of-two mirroring |

## APU

| Test | Result | Notes |
|---|---|---|
| PeterLemon CPUTest/SPC700 (7 ROMs) | FAIL | the APU is a port-echo stub until the SPC700 lands (M5 work in progress) |

## Titles

None yet: the commercial dumps haven't arrived.
