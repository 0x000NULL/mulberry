//! Master-clock geometry (fullsnes "Timings"; SNESdev Wiki "Timing").
//!
//! The 5A22 and both PPUs run off one master clock: 21.477272 MHz NTSC, 21.281370 MHz PAL.
//! A scanline is 1364 master clocks (341 dots of 4, two of them 6 long), with the exceptions
//! below. The APU runs from its own 24.576 MHz oscillator; the SMP clock is 1/24 of that.

use crate::cart::Region;

pub const LINE_CLOCKS: u32 = 1364;

/// NTSC master clock as a ratio: 236_250_000 / 11 Hz.
pub const NTSC_MASTER_NUM: u64 = 236_250_000;
pub const NTSC_MASTER_DEN: u64 = 11;
/// PAL master clock: 21_281_370 Hz.
pub const PAL_MASTER_HZ: u64 = 21_281_370;
/// SMP clock (24.576 MHz / 24).
pub const SMP_HZ: u64 = 1_024_000;

/// Internal-operation cycle length.
pub const IO_CLOCKS: u32 = 6;

/// H position (master clocks into the line) of the DRAM refresh, and its length.
pub const REFRESH_H: u32 = 536;
pub const REFRESH_CLOCKS: u32 = 40;

/// H position of the per-line HDMA transfer (dot 276).
pub const HDMA_H: u32 = 1104;
/// H position of the frame's HDMA init on line 0.
pub const HDMA_INIT_H: u32 = 12;

/// H position where the per-scanline renderer draws the line (just before the first visible
/// dot, so writes made in the previous H-blank, HDMA included, show on this line).
pub const RENDER_H: u32 = 88;

/// First V-blank line: RDNMI rises at H=2 and the CPU sees the NMI from the same clock.
/// byuu's test_nmi puts the NMI line 4 clocks after the flag; as with TIMEUP, that gap is the
/// CPU's sampling point, which `CpuBus::last_cycle` already models (tests 1-26 pin it).
pub const NMI_H: u32 = 2;

/// Auto-joypad read: starts this many clocks into the first V-blank line and keeps
/// HVBJOY bit 0 set for 4224 clocks.
pub const AUTOJOY_H: u32 = 130;
pub const AUTOJOY_CLOCKS: u64 = 4224;

pub fn lines_per_frame(region: Region, interlace: bool, field: bool) -> u32 {
    match region {
        Region::Ntsc => 262 + (interlace && !field) as u32,
        Region::Pal => 312 + (interlace && !field) as u32,
    }
}

/// Length of line `v` in master clocks. NTSC non-interlace: line 240 of odd fields is 4 clocks
/// short. PAL interlace: line 311 of odd fields is 4 clocks long.
pub fn line_clocks(region: Region, v: u32, interlace: bool, field: bool) -> u32 {
    match region {
        Region::Ntsc if !interlace && field && v == 240 => LINE_CLOCKS - 4,
        Region::Pal if interlace && field && v == 311 => LINE_CLOCKS + 4,
        _ => LINE_CLOCKS,
    }
}

/// The dot (0-339) at master-clock position `h`: dots 323 and 327 are 6 clocks long on
/// normal lines.
pub fn h_to_dot(h: u32, short_line: bool) -> u32 {
    if short_line || h < 323 * 4 {
        return h / 4;
    }
    if h < 323 * 4 + 6 {
        323
    } else if h < 327 * 4 + 2 {
        324 + (h - (323 * 4 + 6)) / 4
    } else if h < 327 * 4 + 8 {
        327
    } else {
        328 + (h - (327 * 4 + 8)) / 4
    }
}

/// The master-clock position at which dot `dot` begins (inverse of [`h_to_dot`]).
pub fn dot_to_h(dot: u32) -> u32 {
    match dot {
        0..=323 => dot * 4,
        324..=327 => dot * 4 + 2,
        _ => dot * 4 + 4,
    }
}

/// Memory access time of a CPU bus cycle at `addr` (fullsnes "CPU Memory Access Speed").
#[inline]
pub fn access_clocks(addr: u32, fastrom: bool) -> u32 {
    let bank = addr >> 16;
    let off = addr & 0xFFFF;
    if bank & 0x40 == 0 {
        if off < 0x2000 {
            8
        } else if off < 0x4000 {
            6
        } else if off < 0x4200 {
            12
        } else if off < 0x6000 {
            6
        } else if off < 0x8000 {
            8
        } else if bank & 0x80 != 0 && fastrom {
            6
        } else {
            8
        }
    } else if bank & 0x80 != 0 && fastrom {
        6
    } else {
        8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots() {
        assert_eq!(h_to_dot(0, false), 0);
        assert_eq!(h_to_dot(1291, false), 322);
        assert_eq!(h_to_dot(1292, false), 323);
        assert_eq!(h_to_dot(1297, false), 323);
        assert_eq!(h_to_dot(1298, false), 324);
        assert_eq!(h_to_dot(1363, false), 339);
        for d in 0..340 {
            assert_eq!(h_to_dot(dot_to_h(d), false), d, "dot {d}");
        }
    }

    #[test]
    fn speeds() {
        assert_eq!(access_clocks(0x00_0000, true), 8);
        assert_eq!(access_clocks(0x00_2100, true), 6);
        assert_eq!(access_clocks(0x00_4016, true), 12);
        assert_eq!(access_clocks(0x00_8000, true), 8);
        assert_eq!(access_clocks(0x80_8000, true), 6);
        assert_eq!(access_clocks(0x80_8000, false), 8);
        assert_eq!(access_clocks(0x7E_0000, true), 8);
        assert_eq!(access_clocks(0xC0_0000, true), 6);
    }
}
