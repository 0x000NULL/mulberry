//! DSP-1 / DSP-1B (NEC uPD77C25 running Nintendo's DSP1 program), high-level emulation.
//!
//! The chip's program and data ROMs are never used: every command is implemented from its
//! documented behaviour - the SNES Development Manual, Book II, Section 3 ("DSP1"): chapter 2
//! (command summary), 3 (parameter data types), 4 (DR/SR), 5 (each command's parameters and
//! equations) and 6 (math functions) - plus fullsnes ("SNES Cart DSP-n") for the board mapping,
//! the SR bit layout, the test commands and the "DR = 0080h after a command" rule.
//!
//! The math is computed exactly (in `f64`) from the documented equations and rounded to the
//! documented fixed-point formats. The hardware evaluates the same functions with its internal
//! ROM tables and 16-bit arithmetic, so results can differ in the low bits; see `math.rs`.

mod math;
#[cfg(test)]
mod tests;

pub use math::Projection;

/// A traced command: opcode, parameters, results.
pub type TraceEntry = (u8, Vec<i16>, Vec<u16>);

use crate::cart::{Header, Mapping};

/// SR bits as the SNES sees them (the upper byte of the 16-bit status register).
pub mod sr {
    /// Request for master: the DSP is ready for the next DR access.
    pub const RQM: u8 = 0x80;
    /// Byte select within a 16-bit DR transfer: 1 = the next access is the high byte.
    pub const DRS: u8 = 0x10;
    /// DR is in 8-bit mode (waiting for a command byte).
    pub const DRC: u8 = 0x04;
}

/// Where the board decodes DR and SR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Board {
    /// $30-$3F (or $20-$3F with RAM): DR $8000-$BFFF, SR $C000-$FFFF.
    LoRom { first_bank: u8 },
    /// 2 MB LoROM: $60-$6F, DR $0000-$3FFF, SR $4000-$7FFF.
    LoRom2M,
    /// $00-$1F (MAD-2 boards with RAM: $00-$0F and $20-$2F): DR $6000-$6FFF, SR $7000-$7FFF.
    HiRom { with_ram: bool },
}

impl Board {
    pub fn for_header(h: &Header) -> Board {
        match h.mapping {
            Mapping::HiRom | Mapping::ExHiRom => Board::HiRom { with_ram: h.sram_size > 0 },
            _ if h.rom_size > 0x10_0000 && h.sram_size > 0 => Board::LoRom2M,
            _ => Board::LoRom { first_bank: if h.sram_size > 0 { 0x20 } else { 0x30 } },
        }
    }

    /// `Some(true)` for SR, `Some(false)` for DR, `None` if the address isn't the DSP's.
    #[inline]
    fn decode(self, addr: u32) -> Option<bool> {
        let bank = ((addr >> 16) & 0x7F) as u8;
        let off = addr & 0xFFFF;
        match self {
            Board::LoRom { first_bank } => {
                (bank >= first_bank && bank <= 0x3F && off >= 0x8000).then_some(off >= 0xC000)
            }
            Board::LoRom2M => ((0x60..=0x6F).contains(&bank) && off < 0x8000).then_some(off >= 0x4000),
            Board::HiRom { with_ram } => {
                let ok = if with_ram { bank < 0x40 && bank & 0x10 == 0 } else { bank < 0x20 };
                (ok && (0x6000..0x8000).contains(&off)).then_some(off >= 0x7000)
            }
        }
    }
}

/// What the DR port is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
enum Phase {
    /// 8-bit mode: the next DR write is a command.
    Command,
    /// 16-bit mode: collecting the command's parameters.
    Input { op: u8, need: usize },
    /// 16-bit mode: the results are read out.
    Output,
    /// Raster (0Ah/1Ah): A, B, C, D for successive rasters until a word is written.
    Raster { line: i16 },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Dsp1 {
    board: Board,
    phase: Phase,
    params: Vec<i16>,
    out: std::collections::VecDeque<u16>,
    /// DR's 16-bit value and which byte the next 16-bit access hits (false = low).
    dr: u16,
    high_byte: bool,
    /// The last DR access was a write (Raster's 8000h end marker must be written).
    last_was_write: bool,
    /// Attitude matrices A, B, C (row-major, as `f64` exact values scaled by m).
    attitude: [[[f64; 3]; 3]; 3],
    proj: Projection,
    /// What 2Fh reports: 0100h for DSP1/DSP1A, 0101h for DSP1B (`program_version`).
    version: u16,
    /// Debug trace of completed commands (op, params, outputs); off unless enabled.
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub trace: Option<Vec<TraceEntry>>,
}

/// The chip program a board carries, from its mapping (fullsnes "DSP Mapping"): every LoROM DSP
/// board is DSP1/DSP1A, and DSP1B came with the later HiROM MAD-2 boards. Super Mario Kart also
/// shipped on an early DSP1 HiROM board the header can't tell apart; HiROM reports DSP1B.
/// Only 2Fh's answer depends on this: the maths is the same model either way (no table-exact
/// DSP1 behaviour: docs/COMPAT.md, Pilotwings).
fn program_version(header: &Header) -> u16 {
    if header.mapping == crate::cart::Mapping::HiRom { 0x0101 } else { 0x0100 }
}

impl Dsp1 {
    pub fn new(header: &Header) -> Dsp1 {
        Dsp1 {
            version: program_version(header),
            board: Board::for_header(header),
            phase: Phase::Command,
            params: Vec::new(),
            out: Default::default(),
            dr: 0x0080,
            high_byte: false,
            last_was_write: false,
            attitude: [[[0.0; 3]; 3]; 3],
            proj: Projection::default(),
            trace: None,
        }
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Command;
        self.params.clear();
        self.out.clear();
        self.dr = 0x0080;
        self.high_byte = false;
    }

    fn status(&self) -> u8 {
        let mut s = sr::RQM;
        if self.phase == Phase::Command {
            s |= sr::DRC;
        } else if self.high_byte {
            s |= sr::DRS;
        }
        s
    }

    pub fn read(&mut self, addr: u32) -> Option<u8> {
        let is_sr = self.board.decode(addr)?;
        if is_sr {
            return Some(self.status());
        }
        Some(self.read_dr())
    }

    pub fn write(&mut self, addr: u32, value: u8) -> bool {
        match self.board.decode(addr) {
            None => false,
            Some(true) => true, // SR is read-only
            Some(false) => {
                self.write_dr(value);
                true
            }
        }
    }

    fn read_dr(&mut self) -> u8 {
        self.last_was_write = false;
        self.read_dr_inner()
    }

    /// DR handshake model (uPD77C25: one RQM flag, cleared by any DR access of the current
    /// width, read or write). In 8-bit mode each access is a handshake and the DSP takes DR's
    /// low byte as the command. In 16-bit mode a handshake completes on the second (high) byte
    /// of an access pair, whichever direction it went: a read while the DSP waits for a
    /// parameter hands it whatever DR holds; a write where a result was due moves on to the
    /// next result. Super Mario Kart relies on this (its resync writes $80 bytes through every
    /// state, and Raster's end is a write in place of reading D).
    fn read_dr_inner(&mut self) -> u8 {
        if self.phase == Phase::Command {
            let v = self.dr as u8;
            self.command(v);
            return v;
        }
        let v = if self.high_byte { (self.dr >> 8) as u8 } else { self.dr as u8 };
        self.byte_done();
        v
    }

    fn write_dr(&mut self, value: u8) {
        self.last_was_write = true;
        self.write_dr_inner(value);
    }

    fn write_dr_inner(&mut self, value: u8) {
        if self.phase == Phase::Command {
            self.dr = (self.dr & 0xFF00) | value as u16;
            self.command(value);
            return;
        }
        if self.high_byte {
            self.dr = (self.dr & 0x00FF) | (value as u16) << 8;
        } else {
            self.dr = (self.dr & 0xFF00) | value as u16;
        }
        self.byte_done();
    }

    /// One byte of a 16-bit transfer done; on the high byte, the handshake.
    fn byte_done(&mut self) {
        if !self.high_byte {
            self.high_byte = true;
            return;
        }
        self.high_byte = false;
        match self.phase {
            Phase::Input { op, need } => {
                self.params.push(self.dr as i16);
                if self.params.len() == need {
                    self.execute(op);
                }
            }
            Phase::Output => self.next_output(),
            Phase::Raster { line } => {
                if self.out.is_empty() {
                    // The handshake for D. The manual: the command ends when 8000h is written
                    // instead of reading D; otherwise on to the next raster.
                    if self.dr == 0x8000 && self.last_was_write {
                        self.finish();
                        return;
                    }
                    let next = line.wrapping_add(1);
                    self.out.extend(self.proj.raster(next).iter().map(|&v| v as u16));
                    self.phase = Phase::Raster { line: next };
                }
                self.dr = self.out.pop_front().unwrap_or(0x8000);
            }
            Phase::Command => {}
        }
    }

    /// A command byte in 8-bit mode. Bytes with bit 7 set start nothing: games resynchronise
    /// by writing $80 until the DSP is waiting for a command (Super Mario Kart does at boot),
    /// and DR reads 0080h between commands. Of the rest, codes the DSP1 program doesn't decode
    /// also leave it waiting.
    fn command(&mut self, op: u8) {
        if op & 0x80 != 0 {
            return;
        }
        let op = op & 0x3F;
        let need = match math::param_count(op) {
            Some(n) => n,
            None => return,
        };
        self.params.clear();
        self.high_byte = false;
        if need == 0 {
            self.execute(op);
        } else {
            self.phase = Phase::Input { op, need };
        }
    }

    fn next_output(&mut self) {
        match self.out.pop_front() {
            Some(v) => self.dr = v,
            None => self.finish(),
        }
    }

    /// Back to command mode with DR = 0080h (fullsnes: so reading past the end of a result
    /// can't start a command).
    fn finish(&mut self) {
        self.phase = Phase::Command;
        self.out.clear();
        self.high_byte = false;
        self.dr = 0x0080;
    }

    fn execute(&mut self, op: u8) {
        let p = std::mem::take(&mut self.params);
        let mut out = math::run(op, &p, &mut self.attitude, &mut self.proj);
        if op == 0x2F {
            out = vec![self.version];
        }
        if let Some(t) = self.trace.as_mut() {
            t.push((op, p.clone(), out.clone()));
        }
        if op & 0x0F == 0x0A {
            // Raster: outputs stream until the CPU writes a word.
            let line = p[0];
            self.out = out.into();
            self.phase = Phase::Raster { line };
            self.high_byte = false;
            self.dr = self.out.pop_front().unwrap_or(0x8000);
            return;
        }
        self.out = out.into();
        self.high_byte = false;
        if self.out.is_empty() {
            self.finish();
        } else {
            self.phase = Phase::Output;
            self.dr = self.out.pop_front().unwrap();
        }
    }
}
