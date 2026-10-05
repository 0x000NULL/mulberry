//! Every 65816 opcode, with its exact bus cycles (W65C816S datasheet table 5-7).

use super::{Cpu, CpuBus, Interrupt, RunState, flag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Imm,
    Dp,
    DpX,
    DpY,
    Abs,
    AbsX,
    AbsY,
    Long,
    LongX,
    DpInd,
    DpIndX,
    DpIndY,
    DpIndLong,
    DpIndLongY,
    Sr,
    SrIndY,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Acc {
    Read,
    Write,
    Modify,
}

/// Where the second byte of a 16-bit operand lives relative to the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wrap {
    /// Direct page and stack: the address wraps inside bank 0.
    Bank0,
    /// Everything else: a full 24-bit increment.
    Linear,
}

#[inline]
fn next(addr: u32, wrap: Wrap) -> u32 {
    match wrap {
        Wrap::Bank0 => addr.wrapping_add(1) & 0xFFFF,
        Wrap::Linear => addr.wrapping_add(1) & 0xFF_FFFF,
    }
}

/// The ALU operations of the `aaa` column group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alu {
    Ora,
    And,
    Eor,
    Adc,
    Sta,
    Lda,
    Cmp,
    Sbc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rmw {
    Asl,
    Rol,
    Lsr,
    Ror,
    Inc,
    Dec,
    Tsb,
    Trb,
}

impl Cpu {
    pub(super) fn execute<B: CpuBus>(&mut self, bus: &mut B, op: u8) {
        // The regular ALU block: aaa = op >> 5, mode from the low five bits.
        if let Some(mode) = alu_mode(op) {
            let alu = [Alu::Ora, Alu::And, Alu::Eor, Alu::Adc, Alu::Sta, Alu::Lda, Alu::Cmp, Alu::Sbc]
                [(op >> 5) as usize];
            if alu == Alu::Sta {
                let v = self.a;
                self.store(bus, mode, !self.m8(), v);
            } else {
                let v = self.load(bus, mode, !self.m8());
                self.alu(alu, v);
            }
            return;
        }
        match op {
            // ---- interrupts, jumps, returns ----
            0x00 => self.software_interrupt(bus, Interrupt::Brk),
            0x02 => self.software_interrupt(bus, Interrupt::Cop),
            0x4C => {
                let lo = self.fetch(bus);
                self.last(bus);
                let hi = self.fetch(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x5C => {
                let lo = self.fetch(bus);
                let hi = self.fetch(bus);
                self.last(bus);
                let bank = self.fetch(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
                self.pbr = bank;
            }
            0x6C => {
                let ptr = self.fetch16(bus);
                let lo = bus.read(ptr as u32);
                self.last(bus);
                let hi = bus.read(ptr.wrapping_add(1) as u32);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x7C => {
                let base = self.fetch16(bus);
                bus.idle();
                let ptr = base.wrapping_add(self.x);
                let bank = (self.pbr as u32) << 16;
                let lo = bus.read(bank | ptr as u32);
                self.last(bus);
                let hi = bus.read(bank | ptr.wrapping_add(1) as u32);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0xDC => {
                let ptr = self.fetch16(bus);
                let lo = bus.read(ptr as u32);
                let hi = bus.read(ptr.wrapping_add(1) as u32);
                self.last(bus);
                let bank = bus.read(ptr.wrapping_add(2) as u32);
                self.pc = u16::from_le_bytes([lo, hi]);
                self.pbr = bank;
            }
            0x20 => {
                let lo = self.fetch(bus);
                let hi = self.fetch(bus);
                bus.idle();
                let ret = self.pc.wrapping_sub(1);
                self.push8(bus, (ret >> 8) as u8);
                self.last(bus);
                self.push8(bus, ret as u8);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x22 => {
                let lo = self.fetch(bus);
                let hi = self.fetch(bus);
                self.push8_new(bus, self.pbr);
                bus.idle();
                let bank = self.fetch(bus);
                let ret = self.pc.wrapping_sub(1);
                self.push8_new(bus, (ret >> 8) as u8);
                self.last(bus);
                self.push8_new(bus, ret as u8);
                self.fix_sh();
                self.pc = u16::from_le_bytes([lo, hi]);
                self.pbr = bank;
            }
            0xFC => {
                let lo = self.fetch(bus);
                let ret = self.pc;
                self.push8_new(bus, (ret >> 8) as u8);
                self.push8_new(bus, ret as u8);
                let hi = self.fetch(bus);
                bus.idle();
                let ptr = u16::from_le_bytes([lo, hi]).wrapping_add(self.x);
                let bank = (self.pbr as u32) << 16;
                let plo = bus.read(bank | ptr as u32);
                self.last(bus);
                let phi = bus.read(bank | ptr.wrapping_add(1) as u32);
                self.fix_sh();
                self.pc = u16::from_le_bytes([plo, phi]);
            }
            0x60 => {
                bus.idle();
                bus.idle();
                let lo = self.pull8(bus);
                let hi = self.pull8(bus);
                self.last(bus);
                bus.idle();
                self.pc = u16::from_le_bytes([lo, hi]).wrapping_add(1);
            }
            0x6B => {
                bus.idle();
                bus.idle();
                let lo = self.pull8_new(bus);
                let hi = self.pull8_new(bus);
                self.last(bus);
                let bank = self.pull8_new(bus);
                self.fix_sh();
                self.pc = u16::from_le_bytes([lo, hi]).wrapping_add(1);
                self.pbr = bank;
            }
            0x40 => {
                bus.idle();
                bus.idle();
                let p = self.pull8(bus);
                self.set_p(p);
                let lo = self.pull8(bus);
                if self.e {
                    self.last(bus);
                }
                let hi = self.pull8(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
                if !self.e {
                    self.last(bus);
                    self.pbr = self.pull8(bus);
                }
            }

            // ---- branches ----
            0x10 => self.branch(bus, !self.flag(flag::N)),
            0x30 => self.branch(bus, self.flag(flag::N)),
            0x50 => self.branch(bus, !self.flag(flag::V)),
            0x70 => self.branch(bus, self.flag(flag::V)),
            0x80 => self.branch(bus, true),
            0x90 => self.branch(bus, !self.flag(flag::C)),
            0xB0 => self.branch(bus, self.flag(flag::C)),
            0xD0 => self.branch(bus, !self.flag(flag::Z)),
            0xF0 => self.branch(bus, self.flag(flag::Z)),
            0x82 => {
                let rel = self.fetch16(bus);
                self.last(bus);
                bus.idle();
                self.pc = self.pc.wrapping_add(rel);
            }

            // ---- read-modify-write ----
            0x06 => self.rmw(bus, Mode::Dp, Rmw::Asl),
            0x0E => self.rmw(bus, Mode::Abs, Rmw::Asl),
            0x16 => self.rmw(bus, Mode::DpX, Rmw::Asl),
            0x1E => self.rmw(bus, Mode::AbsX, Rmw::Asl),
            0x26 => self.rmw(bus, Mode::Dp, Rmw::Rol),
            0x2E => self.rmw(bus, Mode::Abs, Rmw::Rol),
            0x36 => self.rmw(bus, Mode::DpX, Rmw::Rol),
            0x3E => self.rmw(bus, Mode::AbsX, Rmw::Rol),
            0x46 => self.rmw(bus, Mode::Dp, Rmw::Lsr),
            0x4E => self.rmw(bus, Mode::Abs, Rmw::Lsr),
            0x56 => self.rmw(bus, Mode::DpX, Rmw::Lsr),
            0x5E => self.rmw(bus, Mode::AbsX, Rmw::Lsr),
            0x66 => self.rmw(bus, Mode::Dp, Rmw::Ror),
            0x6E => self.rmw(bus, Mode::Abs, Rmw::Ror),
            0x76 => self.rmw(bus, Mode::DpX, Rmw::Ror),
            0x7E => self.rmw(bus, Mode::AbsX, Rmw::Ror),
            0xE6 => self.rmw(bus, Mode::Dp, Rmw::Inc),
            0xEE => self.rmw(bus, Mode::Abs, Rmw::Inc),
            0xF6 => self.rmw(bus, Mode::DpX, Rmw::Inc),
            0xFE => self.rmw(bus, Mode::AbsX, Rmw::Inc),
            0xC6 => self.rmw(bus, Mode::Dp, Rmw::Dec),
            0xCE => self.rmw(bus, Mode::Abs, Rmw::Dec),
            0xD6 => self.rmw(bus, Mode::DpX, Rmw::Dec),
            0xDE => self.rmw(bus, Mode::AbsX, Rmw::Dec),
            0x04 => self.rmw(bus, Mode::Dp, Rmw::Tsb),
            0x0C => self.rmw(bus, Mode::Abs, Rmw::Tsb),
            0x14 => self.rmw(bus, Mode::Dp, Rmw::Trb),
            0x1C => self.rmw(bus, Mode::Abs, Rmw::Trb),
            0x0A => self.rmw_a(bus, Rmw::Asl),
            0x2A => self.rmw_a(bus, Rmw::Rol),
            0x4A => self.rmw_a(bus, Rmw::Lsr),
            0x6A => self.rmw_a(bus, Rmw::Ror),
            0x1A => self.rmw_a(bus, Rmw::Inc),
            0x3A => self.rmw_a(bus, Rmw::Dec),

            // ---- BIT ----
            0x89 => {
                let v = self.load(bus, Mode::Imm, !self.m8());
                let z = if self.m8() { v & self.a & 0xFF == 0 } else { v & self.a == 0 };
                self.set_flag(flag::Z, z);
            }
            0x24 => self.bit(bus, Mode::Dp),
            0x2C => self.bit(bus, Mode::Abs),
            0x34 => self.bit(bus, Mode::DpX),
            0x3C => self.bit(bus, Mode::AbsX),

            // ---- index loads, stores, compares ----
            0xA0 => self.ldy(bus, Mode::Imm),
            0xA4 => self.ldy(bus, Mode::Dp),
            0xAC => self.ldy(bus, Mode::Abs),
            0xB4 => self.ldy(bus, Mode::DpX),
            0xBC => self.ldy(bus, Mode::AbsX),
            0xA2 => self.ldx(bus, Mode::Imm),
            0xA6 => self.ldx(bus, Mode::Dp),
            0xAE => self.ldx(bus, Mode::Abs),
            0xB6 => self.ldx(bus, Mode::DpY),
            0xBE => self.ldx(bus, Mode::AbsY),
            0x84 => self.store(bus, Mode::Dp, !self.x8(), self.y),
            0x8C => self.store(bus, Mode::Abs, !self.x8(), self.y),
            0x94 => self.store(bus, Mode::DpX, !self.x8(), self.y),
            0x86 => self.store(bus, Mode::Dp, !self.x8(), self.x),
            0x8E => self.store(bus, Mode::Abs, !self.x8(), self.x),
            0x96 => self.store(bus, Mode::DpY, !self.x8(), self.x),
            0x64 => self.store(bus, Mode::Dp, !self.m8(), 0),
            0x74 => self.store(bus, Mode::DpX, !self.m8(), 0),
            0x9C => self.store(bus, Mode::Abs, !self.m8(), 0),
            0x9E => self.store(bus, Mode::AbsX, !self.m8(), 0),
            0xC0 => self.cpi(bus, Mode::Imm, self.y),
            0xC4 => self.cpi(bus, Mode::Dp, self.y),
            0xCC => self.cpi(bus, Mode::Abs, self.y),
            0xE0 => self.cpi(bus, Mode::Imm, self.x),
            0xE4 => self.cpi(bus, Mode::Dp, self.x),
            0xEC => self.cpi(bus, Mode::Abs, self.x),

            // ---- stack ----
            0x08 => {
                bus.idle();
                self.last(bus);
                self.push8(bus, self.p);
            }
            0x28 => {
                bus.idle();
                bus.idle();
                self.last(bus);
                let p = self.pull8(bus);
                self.set_p(p);
            }
            0x48 => {
                bus.idle();
                self.push_reg(bus, self.a, !self.m8());
            }
            0x68 => {
                bus.idle();
                bus.idle();
                let wide = !self.m8();
                let v = self.pull_reg(bus, wide);
                if wide {
                    self.a = v;
                    self.set_nz16(v);
                } else {
                    self.a = (self.a & 0xFF00) | v;
                    self.set_nz8(v as u8);
                }
            }
            0xDA => {
                bus.idle();
                self.push_reg(bus, self.x, !self.x8());
            }
            0x5A => {
                bus.idle();
                self.push_reg(bus, self.y, !self.x8());
            }
            0xFA => {
                bus.idle();
                bus.idle();
                let v = self.pull_reg(bus, !self.x8());
                self.x = v;
                self.set_nz_x(v);
            }
            0x7A => {
                bus.idle();
                bus.idle();
                let v = self.pull_reg(bus, !self.x8());
                self.y = v;
                self.set_nz_x(v);
            }
            0x8B => {
                bus.idle();
                self.last(bus);
                self.push8(bus, self.dbr);
            }
            0x4B => {
                bus.idle();
                self.last(bus);
                self.push8(bus, self.pbr);
            }
            0xAB => {
                bus.idle();
                bus.idle();
                self.last(bus);
                let v = self.pull8_new(bus);
                self.fix_sh();
                self.dbr = v;
                self.set_nz8(v);
            }
            0x0B => {
                bus.idle();
                self.push8_new(bus, (self.d >> 8) as u8);
                self.last(bus);
                self.push8_new(bus, self.d as u8);
                self.fix_sh();
            }
            0x2B => {
                bus.idle();
                bus.idle();
                let lo = self.pull8_new(bus);
                self.last(bus);
                let hi = self.pull8_new(bus);
                self.fix_sh();
                self.d = u16::from_le_bytes([lo, hi]);
                self.set_nz16(self.d);
            }
            0xF4 => {
                let v = self.fetch16(bus);
                self.push8_new(bus, (v >> 8) as u8);
                self.last(bus);
                self.push8_new(bus, v as u8);
                self.fix_sh();
            }
            0xD4 => {
                let off = self.fetch(bus);
                self.dp_penalty(bus);
                let a = self.d.wrapping_add(off as u16);
                let lo = bus.read(a as u32);
                let hi = bus.read(a.wrapping_add(1) as u32);
                self.push8_new(bus, hi);
                self.last(bus);
                self.push8_new(bus, lo);
                self.fix_sh();
            }
            0x62 => {
                let rel = self.fetch16(bus);
                bus.idle();
                let v = self.pc.wrapping_add(rel);
                self.push8_new(bus, (v >> 8) as u8);
                self.last(bus);
                self.push8_new(bus, v as u8);
                self.fix_sh();
            }

            // ---- block moves ----
            0x54 => self.block_move(bus, 1),
            0x44 => self.block_move(bus, -1),

            // ---- implied: flags ----
            0x18 => self.implied(bus, |c| c.set_flag(flag::C, false)),
            0x38 => self.implied(bus, |c| c.set_flag(flag::C, true)),
            0x58 => self.implied(bus, |c| c.set_flag(flag::I, false)),
            0x78 => self.implied(bus, |c| c.set_flag(flag::I, true)),
            0xB8 => self.implied(bus, |c| c.set_flag(flag::V, false)),
            0xD8 => self.implied(bus, |c| c.set_flag(flag::D, false)),
            0xF8 => self.implied(bus, |c| c.set_flag(flag::D, true)),
            0xC2 => {
                let v = self.fetch(bus);
                self.last(bus);
                bus.idle();
                self.set_p(self.p & !v);
            }
            0xE2 => {
                let v = self.fetch(bus);
                self.last(bus);
                bus.idle();
                self.set_p(self.p | v);
            }
            0xFB => self.implied(bus, |c| {
                let carry = c.flag(flag::C);
                c.set_flag(flag::C, c.e);
                c.set_e(carry);
            }),

            // ---- implied: registers ----
            0xAA => self.implied(bus, |c| {
                c.x = if c.x8() { c.a & 0xFF } else { c.a };
                c.set_nz_x(c.x);
            }),
            0xA8 => self.implied(bus, |c| {
                c.y = if c.x8() { c.a & 0xFF } else { c.a };
                c.set_nz_x(c.y);
            }),
            0x8A => self.implied(bus, |c| c.transfer_to_a(c.x)),
            0x98 => self.implied(bus, |c| c.transfer_to_a(c.y)),
            0x9B => self.implied(bus, |c| {
                c.y = c.x;
                c.set_nz_x(c.y);
            }),
            0xBB => self.implied(bus, |c| {
                c.x = c.y;
                c.set_nz_x(c.x);
            }),
            0xBA => self.implied(bus, |c| {
                c.x = if c.x8() { c.s & 0xFF } else { c.s };
                c.set_nz_x(c.x);
            }),
            0x9A => self.implied(bus, |c| {
                c.s = if c.e { 0x0100 | (c.x & 0xFF) } else { c.x };
            }),
            0x1B => self.implied(bus, |c| {
                c.s = if c.e { 0x0100 | (c.a & 0xFF) } else { c.a };
            }),
            0x3B => self.implied(bus, |c| {
                c.a = c.s;
                c.set_nz16(c.a);
            }),
            0x5B => self.implied(bus, |c| {
                c.d = c.a;
                c.set_nz16(c.d);
            }),
            0x7B => self.implied(bus, |c| {
                c.a = c.d;
                c.set_nz16(c.a);
            }),
            0xEB => {
                bus.idle();
                self.last(bus);
                bus.idle();
                self.a = self.a.rotate_left(8);
                self.set_nz8(self.a as u8);
            }
            0xE8 => self.implied(bus, |c| {
                c.x = c.x.wrapping_add(1) & c.index_mask();
                c.set_nz_x(c.x);
            }),
            0xCA => self.implied(bus, |c| {
                c.x = c.x.wrapping_sub(1) & c.index_mask();
                c.set_nz_x(c.x);
            }),
            0xC8 => self.implied(bus, |c| {
                c.y = c.y.wrapping_add(1) & c.index_mask();
                c.set_nz_x(c.y);
            }),
            0x88 => self.implied(bus, |c| {
                c.y = c.y.wrapping_sub(1) & c.index_mask();
                c.set_nz_x(c.y);
            }),
            0xEA => self.implied(bus, |_| {}),
            0x42 => {
                // WDM: the operand byte is skipped with an internal cycle, not read.
                self.last(bus);
                bus.idle();
                self.pc = self.pc.wrapping_add(1);
            }
            0xCB => {
                bus.idle();
                self.last(bus);
                bus.idle();
                self.state = RunState::Waiting;
            }
            0xDB => {
                bus.idle();
                self.last(bus);
                bus.idle();
                self.state = RunState::Stopped;
            }
            _ => unreachable!("opcode {op:02X} is in the ALU block"),
        }
    }

    // ---- addressing ------------------------------------------------------------------

    /// Computes the effective address for `mode`, spending the mode's address cycles.
    fn ea<B: CpuBus>(&mut self, bus: &mut B, mode: Mode, acc: Acc) -> (u32, Wrap) {
        let dbr = (self.dbr as u32) << 16;
        match mode {
            Mode::Imm => unreachable!("immediate has no address"),
            Mode::Dp => {
                let off = self.fetch(bus);
                self.dp_penalty(bus);
                (self.dp(off, 0), Wrap::Bank0)
            }
            Mode::DpX | Mode::DpY => {
                let off = self.fetch(bus);
                self.dp_penalty(bus);
                bus.idle();
                let i = if mode == Mode::DpX { self.x } else { self.y };
                (self.dp(off, i), Wrap::Bank0)
            }
            Mode::Abs => {
                let a = self.fetch16(bus);
                (dbr | a as u32, Wrap::Linear)
            }
            Mode::AbsX | Mode::AbsY => {
                let a = self.fetch16(bus);
                let i = if mode == Mode::AbsX { self.x } else { self.y };
                let base = dbr | a as u32;
                let addr = base.wrapping_add(i as u32) & 0xFF_FFFF;
                if acc != Acc::Read || !self.x8() || (base ^ addr) & 0xFFFF00 != 0 {
                    bus.idle();
                }
                (addr, Wrap::Linear)
            }
            Mode::Long | Mode::LongX => {
                let lo = self.fetch(bus);
                let hi = self.fetch(bus);
                let bank = self.fetch(bus);
                let mut a = u32::from_le_bytes([lo, hi, bank, 0]);
                if mode == Mode::LongX {
                    a = a.wrapping_add(self.x as u32) & 0xFF_FFFF;
                }
                (a, Wrap::Linear)
            }
            Mode::DpInd => {
                let off = self.fetch(bus);
                self.dp_penalty(bus);
                let ptr = self.read_ptr16(bus, off, 0);
                (dbr | ptr as u32, Wrap::Linear)
            }
            Mode::DpIndX => {
                let off = self.fetch(bus);
                self.dp_penalty(bus);
                bus.idle();
                let ptr = if self.e {
                    // Emulation mode, (dp,X) only: the high byte's +1 wraps inside the page of
                    // the low byte's address (gilyon cputest, hardware-verified: D=$11A, X=$EE,
                    // ($F7,X) reads $2FF then $200).
                    let a = self.dp(off, self.x);
                    let lo = bus.read(a);
                    let hi = bus.read((a & 0xFF00) | ((a + 1) & 0xFF));
                    u16::from_le_bytes([lo, hi])
                } else {
                    self.read_ptr16(bus, off, self.x)
                };
                (dbr | ptr as u32, Wrap::Linear)
            }
            Mode::DpIndY => {
                let off = self.fetch(bus);
                self.dp_penalty(bus);
                let ptr = self.read_ptr16(bus, off, 0);
                let base = dbr | ptr as u32;
                let addr = base.wrapping_add(self.y as u32) & 0xFF_FFFF;
                if acc != Acc::Read || !self.x8() || (base ^ addr) & 0xFFFF00 != 0 {
                    bus.idle();
                }
                (addr, Wrap::Linear)
            }
            Mode::DpIndLong | Mode::DpIndLongY => {
                let off = self.fetch(bus);
                self.dp_penalty(bus);
                let a = self.d.wrapping_add(off as u16);
                let lo = bus.read(a as u32);
                let hi = bus.read(a.wrapping_add(1) as u32);
                let bank = bus.read(a.wrapping_add(2) as u32);
                let mut addr = u32::from_le_bytes([lo, hi, bank, 0]);
                if mode == Mode::DpIndLongY {
                    addr = addr.wrapping_add(self.y as u32) & 0xFF_FFFF;
                }
                (addr, Wrap::Linear)
            }
            Mode::Sr => {
                let off = self.fetch(bus);
                bus.idle();
                (self.s.wrapping_add(off as u16) as u32, Wrap::Bank0)
            }
            Mode::SrIndY => {
                let off = self.fetch(bus);
                bus.idle();
                let a = self.s.wrapping_add(off as u16);
                let lo = bus.read(a as u32);
                let hi = bus.read(a.wrapping_add(1) as u32);
                bus.idle();
                let addr = (dbr | u16::from_le_bytes([lo, hi]) as u32).wrapping_add(self.y as u32)
                    & 0xFF_FFFF;
                (addr, Wrap::Linear)
            }
        }
    }

    /// A 16-bit pointer from the direct page at `off + index`. Only the index addition wraps
    /// in the page (emulation mode, DL = 0); the high byte is the next address in bank 0
    /// (SingleStepTests e1.e #8669: D=$F400, (dp,X) at $F4FF reads its high byte at $F500).
    fn read_ptr16<B: CpuBus>(&mut self, bus: &mut B, off: u8, index: u16) -> u16 {
        let a = self.dp(off, index);
        let lo = bus.read(a);
        let hi = bus.read((a + 1) & 0xFFFF);
        u16::from_le_bytes([lo, hi])
    }

    /// Reads an 8- or 16-bit operand.
    fn load<B: CpuBus>(&mut self, bus: &mut B, mode: Mode, wide: bool) -> u16 {
        if mode == Mode::Imm {
            if wide {
                let lo = self.fetch(bus);
                self.last(bus);
                let hi = self.fetch(bus);
                return u16::from_le_bytes([lo, hi]);
            }
            self.last(bus);
            return self.fetch(bus) as u16;
        }
        let (addr, wrap) = self.ea(bus, mode, Acc::Read);
        if wide {
            let lo = bus.read(addr);
            self.last(bus);
            let hi = bus.read(next(addr, wrap));
            u16::from_le_bytes([lo, hi])
        } else {
            self.last(bus);
            bus.read(addr) as u16
        }
    }

    fn store<B: CpuBus>(&mut self, bus: &mut B, mode: Mode, wide: bool, v: u16) {
        let (addr, wrap) = self.ea(bus, mode, Acc::Write);
        if wide {
            bus.write(addr, v as u8);
            self.last(bus);
            bus.write(next(addr, wrap), (v >> 8) as u8);
        } else {
            self.last(bus);
            bus.write(addr, v as u8);
        }
    }

    fn rmw<B: CpuBus>(&mut self, bus: &mut B, mode: Mode, op: Rmw) {
        let (addr, wrap) = self.ea(bus, mode, Acc::Modify);
        let wide = !self.m8();
        if wide {
            let lo = bus.read(addr);
            let hi = bus.read(next(addr, wrap));
            bus.idle();
            let r = self.modify(op, u16::from_le_bytes([lo, hi]), true);
            bus.write(next(addr, wrap), (r >> 8) as u8);
            self.last(bus);
            bus.write(addr, r as u8);
        } else {
            let v = bus.read(addr);
            if self.e {
                // The 6502 heritage: the unmodified value is written back first.
                bus.write(addr, v);
            } else {
                bus.idle();
            }
            let r = self.modify(op, v as u16, false);
            self.last(bus);
            bus.write(addr, r as u8);
        }
    }

    fn rmw_a<B: CpuBus>(&mut self, bus: &mut B, op: Rmw) {
        self.last(bus);
        bus.idle();
        if self.m8() {
            let r = self.modify(op, self.a & 0xFF, false);
            self.a = (self.a & 0xFF00) | r;
        } else {
            self.a = self.modify(op, self.a, true);
        }
    }

    fn modify(&mut self, op: Rmw, v: u16, wide: bool) -> u16 {
        let (mask, top) = if wide { (0xFFFF, 0x8000) } else { (0xFF, 0x80) };
        let r = match op {
            Rmw::Asl => {
                self.set_flag(flag::C, v & top != 0);
                (v << 1) & mask
            }
            Rmw::Rol => {
                let c = self.flag(flag::C) as u16;
                self.set_flag(flag::C, v & top != 0);
                ((v << 1) | c) & mask
            }
            Rmw::Lsr => {
                self.set_flag(flag::C, v & 1 != 0);
                v >> 1
            }
            Rmw::Ror => {
                let c = if self.flag(flag::C) { top } else { 0 };
                self.set_flag(flag::C, v & 1 != 0);
                (v >> 1) | c
            }
            Rmw::Inc => v.wrapping_add(1) & mask,
            Rmw::Dec => v.wrapping_sub(1) & mask,
            Rmw::Tsb | Rmw::Trb => {
                let a = self.a & mask;
                self.set_flag(flag::Z, v & a == 0);
                return if op == Rmw::Tsb { v | a } else { v & !a & mask };
            }
        };
        self.set_flag(flag::Z, r == 0);
        self.set_flag(flag::N, r & top != 0);
        r
    }

    // ---- operation helpers -------------------------------------------------------------

    fn alu(&mut self, op: Alu, v: u16) {
        let wide = !self.m8();
        let a = if wide { self.a } else { self.a & 0xFF };
        let r = match op {
            Alu::Ora => a | v,
            Alu::And => a & v,
            Alu::Eor => a ^ v,
            Alu::Lda => v,
            Alu::Adc => self.adc(a, v, wide),
            Alu::Sbc => self.sbc(a, v, wide),
            Alu::Cmp => {
                self.compare(a, v, wide);
                return;
            }
            Alu::Sta => unreachable!(),
        };
        if wide {
            self.a = r;
            self.set_nz16(r);
        } else {
            self.a = (self.a & 0xFF00) | (r & 0xFF);
            self.set_nz8(r as u8);
        }
    }

    fn compare(&mut self, reg: u16, v: u16, wide: bool) {
        let r = reg.wrapping_sub(v);
        self.set_flag(flag::C, reg >= v);
        if wide {
            self.set_nz16(r);
        } else {
            self.set_nz8(r as u8);
        }
    }

    fn adc(&mut self, a: u16, v: u16, wide: bool) -> u16 {
        let c = self.flag(flag::C) as i32;
        let (a, v) = (a as i32, v as i32);
        if !self.flag(flag::D) {
            let r = a + v + c;
            let (top, mask) = if wide { (0x8000, 0xFFFF) } else { (0x80, 0xFF) };
            self.set_flag(flag::V, !(a ^ v) & (a ^ r) & top != 0);
            self.set_flag(flag::C, r > mask);
            return (r & mask) as u16;
        }
        let mut r = (a & 0x0F) + (v & 0x0F) + c;
        if r > 0x09 {
            r += 0x06;
        }
        let mut carry = (r > 0x0F) as i32;
        r = (a & 0xF0) + (v & 0xF0) + (carry << 4) + (r & 0x0F);
        if !wide {
            self.set_flag(flag::V, !(a ^ v) & (a ^ r) & 0x80 != 0);
            if r > 0x9F {
                r += 0x60;
            }
            self.set_flag(flag::C, r > 0xFF);
            return (r & 0xFF) as u16;
        }
        if r > 0x9F {
            r += 0x60;
        }
        carry = (r > 0xFF) as i32;
        r = (a & 0xF00) + (v & 0xF00) + (carry << 8) + (r & 0xFF);
        if r > 0x9FF {
            r += 0x600;
        }
        carry = (r > 0xFFF) as i32;
        r = (a & 0xF000) + (v & 0xF000) + (carry << 12) + (r & 0xFFF);
        self.set_flag(flag::V, !(a ^ v) & (a ^ r) & 0x8000 != 0);
        if r > 0x9FFF {
            r += 0x6000;
        }
        self.set_flag(flag::C, r > 0xFFFF);
        (r & 0xFFFF) as u16
    }

    fn sbc(&mut self, a: u16, v: u16, wide: bool) -> u16 {
        let mask = if wide { 0xFFFF } else { 0xFF };
        let v = !v & mask;
        if !self.flag(flag::D) {
            return self.adc(a, v, wide);
        }
        let c = self.flag(flag::C) as i32;
        let (a, v) = (a as i32, v as i32);
        let mut r = (a & 0x0F) + (v & 0x0F) + c;
        if r <= 0x0F {
            r -= 0x06;
        }
        let mut carry = (r > 0x0F) as i32;
        r = (a & 0xF0) + (v & 0xF0) + (carry << 4) + (r & 0x0F);
        if !wide {
            self.set_flag(flag::V, !(a ^ v) & (a ^ r) & 0x80 != 0);
            if r <= 0xFF {
                r -= 0x60;
            }
            self.set_flag(flag::C, r > 0xFF);
            return (r & 0xFF) as u16;
        }
        if r <= 0xFF {
            r -= 0x60;
        }
        carry = (r > 0xFF) as i32;
        r = (a & 0xF00) + (v & 0xF00) + (carry << 8) + (r & 0xFF);
        if r <= 0xFFF {
            r -= 0x600;
        }
        carry = (r > 0xFFF) as i32;
        r = (a & 0xF000) + (v & 0xF000) + (carry << 12) + (r & 0xFFF);
        self.set_flag(flag::V, !(a ^ v) & (a ^ r) & 0x8000 != 0);
        if r <= 0xFFFF {
            r -= 0x6000;
        }
        self.set_flag(flag::C, r > 0xFFFF);
        (r & 0xFFFF) as u16
    }

    fn bit<B: CpuBus>(&mut self, bus: &mut B, mode: Mode) {
        let wide = !self.m8();
        let v = self.load(bus, mode, wide);
        let (a, top) = if wide { (self.a, 0x8000) } else { (self.a & 0xFF, 0x80) };
        self.set_flag(flag::Z, v & a == 0);
        self.set_flag(flag::N, v & top != 0);
        self.set_flag(flag::V, v & (top >> 1) != 0);
    }

    fn ldx<B: CpuBus>(&mut self, bus: &mut B, mode: Mode) {
        let v = self.load(bus, mode, !self.x8());
        self.x = v;
        self.set_nz_x(v);
    }

    fn ldy<B: CpuBus>(&mut self, bus: &mut B, mode: Mode) {
        let v = self.load(bus, mode, !self.x8());
        self.y = v;
        self.set_nz_x(v);
    }

    fn cpi<B: CpuBus>(&mut self, bus: &mut B, mode: Mode, reg: u16) {
        let wide = !self.x8();
        let v = self.load(bus, mode, wide);
        self.compare(reg, v, wide);
    }

    #[inline]
    fn index_mask(&self) -> u16 {
        if self.x8() { 0xFF } else { 0xFFFF }
    }

    fn set_nz_x(&mut self, v: u16) {
        if self.x8() { self.set_nz8(v as u8) } else { self.set_nz16(v) }
    }

    /// TXA / TYA: the accumulator's width decides.
    fn transfer_to_a(&mut self, v: u16) {
        if self.m8() {
            self.a = (self.a & 0xFF00) | (v & 0xFF);
            self.set_nz8(v as u8);
        } else {
            self.a = v;
            self.set_nz16(v);
        }
    }

    fn implied<B: CpuBus>(&mut self, bus: &mut B, f: impl FnOnce(&mut Cpu)) {
        self.last(bus);
        bus.idle_at(self.pc_addr());
        f(self);
    }

    fn push_reg<B: CpuBus>(&mut self, bus: &mut B, v: u16, wide: bool) {
        if wide {
            self.push8(bus, (v >> 8) as u8);
        }
        self.last(bus);
        self.push8(bus, v as u8);
    }

    fn pull_reg<B: CpuBus>(&mut self, bus: &mut B, wide: bool) -> u16 {
        if wide {
            let lo = self.pull8(bus);
            self.last(bus);
            let hi = self.pull8(bus);
            u16::from_le_bytes([lo, hi])
        } else {
            self.last(bus);
            self.pull8(bus) as u16
        }
    }

    fn branch<B: CpuBus>(&mut self, bus: &mut B, taken: bool) {
        if !taken {
            self.last(bus);
            self.fetch(bus);
            return;
        }
        let rel = self.fetch(bus) as i8;
        let target = self.pc.wrapping_add(rel as u16);
        if self.e && (target ^ self.pc) & 0xFF00 != 0 {
            bus.idle();
        }
        self.last(bus);
        bus.idle();
        self.pc = target;
    }

    fn software_interrupt<B: CpuBus>(&mut self, bus: &mut B, kind: Interrupt) {
        // The signature byte is fetched and skipped.
        self.fetch(bus);
        self.enter_vector(bus, kind);
    }

    /// MVN (step = +1) / MVP (step = -1): moves one byte per execution and re-runs itself
    /// (PC -= 3) until A wraps to $FFFF.
    fn block_move<B: CpuBus>(&mut self, bus: &mut B, step: i16) {
        let dst = self.fetch(bus);
        let src = self.fetch(bus);
        self.dbr = dst;
        let v = bus.read((src as u32) << 16 | self.x as u32);
        bus.write((dst as u32) << 16 | self.y as u32, v);
        bus.idle();
        self.last(bus);
        bus.idle();
        let mask = self.index_mask();
        self.x = self.x.wrapping_add(step as u16) & mask;
        self.y = self.y.wrapping_add(step as u16) & mask;
        self.a = self.a.wrapping_sub(1);
        if self.a != 0xFFFF {
            self.pc = self.pc.wrapping_sub(3);
        }
    }
}

/// The addressing mode of an opcode in the regular ALU block, or `None` if it isn't one.
fn alu_mode(op: u8) -> Option<Mode> {
    if op == 0x89 {
        return None; // BIT #, not STA #
    }
    Some(match op & 0x1F {
        0x01 => Mode::DpIndX,
        0x03 => Mode::Sr,
        0x05 => Mode::Dp,
        0x07 => Mode::DpIndLong,
        0x09 => Mode::Imm,
        0x0D => Mode::Abs,
        0x0F => Mode::Long,
        0x11 => Mode::DpIndY,
        0x12 => Mode::DpInd,
        0x13 => Mode::SrIndY,
        0x15 => Mode::DpX,
        0x17 => Mode::DpIndLongY,
        0x19 => Mode::AbsY,
        0x1D => Mode::AbsX,
        0x1F => Mode::LongX,
        _ => return None,
    })
}
