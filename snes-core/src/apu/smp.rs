//! The S-SMP's CPU: a Sony SPC700.
//!
//! One call to [`Smp::step`] runs one instruction and issues every bus cycle in order through
//! [`SmpBus`]: reads, writes and internal cycles (`idle`). Each call is one SMP cycle
//! (1.024 MHz); the bus runs the timers and the DSP alongside.
//!
//! References: fullsnes "SNES APU SPC700 CPU" (opcode table, flags, DIV/DAA behaviour),
//! Anomie's SPC700 doc, and the SingleStepTests spc700 suite (which pins the cycle order,
//! including the dummy reads of the byte after the opcode).

/// What the SPC700 needs from the APU bus. Every call is one SMP cycle.
pub trait SmpBus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, value: u8);
    /// An internal cycle with no bus access.
    fn idle(&mut self);
}

/// PSW bits.
pub mod psw {
    pub const C: u8 = 0x01;
    pub const Z: u8 = 0x02;
    pub const I: u8 = 0x04;
    pub const H: u8 = 0x08;
    pub const B: u8 = 0x10;
    pub const P: u8 = 0x20;
    pub const V: u8 = 0x40;
    pub const N: u8 = 0x80;
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Smp {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    pub psw: u8,
    /// SLEEP or STOP executed: the core idles until reset.
    pub halted: bool,
}

impl Default for Smp {
    fn default() -> Self {
        Smp::new()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alu {
    Or,
    And,
    Eor,
    Cmp,
    Adc,
    Sbc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rmw {
    Asl,
    Rol,
    Lsr,
    Ror,
    Dec,
    Inc,
}

impl Smp {
    pub fn new() -> Smp {
        Smp { a: 0, x: 0, y: 0, sp: 0, pc: 0, psw: 0, halted: false }
    }

    /// Reset: PC from the vector at $FFFE (the IPL ROM's entry point).
    pub fn reset<B: SmpBus>(&mut self, bus: &mut B) {
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.sp = 0xEF;
        self.psw = 0x02;
        self.halted = false;
        let lo = bus.read(0xFFFE);
        let hi = bus.read(0xFFFF);
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    #[inline]
    fn flag(&self, f: u8) -> bool {
        self.psw & f != 0
    }

    #[inline]
    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.psw |= f
        } else {
            self.psw &= !f
        }
    }

    #[inline]
    fn set_nz(&mut self, v: u8) {
        self.set_flag(psw::Z, v == 0);
        self.set_flag(psw::N, v & 0x80 != 0);
    }

    #[inline]
    fn set_nz16(&mut self, v: u16) {
        self.set_flag(psw::Z, v == 0);
        self.set_flag(psw::N, v & 0x8000 != 0);
    }

    #[inline]
    pub fn ya(&self) -> u16 {
        u16::from_le_bytes([self.a, self.y])
    }

    #[inline]
    fn set_ya(&mut self, v: u16) {
        self.a = v as u8;
        self.y = (v >> 8) as u8;
    }

    #[inline]
    fn fetch<B: SmpBus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline]
    fn fetch16<B: SmpBus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        u16::from_le_bytes([lo, hi])
    }

    /// The dummy read of the byte after the opcode that one-byte instructions do.
    #[inline]
    fn dummy<B: SmpBus>(&mut self, bus: &mut B) {
        bus.read(self.pc);
    }

    /// Direct-page address: page 0 or 1 by the P flag.
    #[inline]
    fn dp(&self, off: u8) -> u16 {
        if self.flag(psw::P) { 0x100 | off as u16 } else { off as u16 }
    }

    #[inline]
    fn push<B: SmpBus>(&mut self, bus: &mut B, v: u8) {
        bus.write(0x100 | self.sp as u16, v);
        self.sp = self.sp.wrapping_sub(1);
    }

    #[inline]
    fn pop<B: SmpBus>(&mut self, bus: &mut B) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.read(0x100 | self.sp as u16)
    }

    /// A 16-bit word in the direct page; the high byte's address wraps inside the page.
    fn read_dp16<B: SmpBus>(&mut self, bus: &mut B, off: u8) -> u16 {
        let lo = bus.read(self.dp(off));
        let hi = bus.read(self.dp(off.wrapping_add(1)));
        u16::from_le_bytes([lo, hi])
    }

    /// Runs one instruction. While halted (SLEEP/STOP) spends two cycles and returns false.
    pub fn step<B: SmpBus>(&mut self, bus: &mut B) -> bool {
        if self.halted {
            bus.idle();
            bus.read(self.pc);
            return false;
        }
        let op = self.fetch(bus);
        self.execute(bus, op);
        true
    }

    fn execute<B: SmpBus>(&mut self, bus: &mut B, op: u8) {
        // The ALU block: OR AND EOR CMP ADC SBC, columns 4-9 of rows 0-B.
        if op < 0xC0 && matches!(op & 0x1F, 0x04..=0x09 | 0x14..=0x19) {
            let alu = [Alu::Or, Alu::And, Alu::Eor, Alu::Cmp, Alu::Adc, Alu::Sbc][(op >> 5) as usize];
            self.alu_op(bus, op & 0x1F, alu);
            return;
        }
        match op {
            0x00 => self.dummy(bus),
            0xEF | 0xFF => {
                // SLEEP / STOP: the core stops; only reset resumes it.
                self.dummy(bus);
                self.halted = true;
            }

            // ---- branches ----
            0x10 => self.branch(bus, !self.flag(psw::N)),
            0x30 => self.branch(bus, self.flag(psw::N)),
            0x50 => self.branch(bus, !self.flag(psw::V)),
            0x70 => self.branch(bus, self.flag(psw::V)),
            0x90 => self.branch(bus, !self.flag(psw::C)),
            0xB0 => self.branch(bus, self.flag(psw::C)),
            0xD0 => self.branch(bus, !self.flag(psw::Z)),
            0xF0 => self.branch(bus, self.flag(psw::Z)),
            0x2F => self.branch(bus, true),
            // BBS / BBC dp.bit, rel
            op if op & 0x0F == 0x03 => {
                let off = self.fetch(bus);
                let v = bus.read(self.dp(off));
                bus.idle();
                let bit = v & (1 << (op >> 5)) != 0;
                let set = op & 0x10 == 0;
                self.branch(bus, bit == set);
            }
            0x2E => {
                // CBNE dp, rel
                let off = self.fetch(bus);
                let v = bus.read(self.dp(off));
                bus.idle();
                self.branch(bus, self.a != v);
            }
            0xDE => {
                // CBNE dp+X, rel
                let off = self.fetch(bus);
                bus.idle();
                let v = bus.read(self.dp(off.wrapping_add(self.x)));
                bus.idle();
                self.branch(bus, self.a != v);
            }
            0x6E => {
                // DBNZ dp, rel
                let off = self.fetch(bus);
                let a = self.dp(off);
                let v = bus.read(a).wrapping_sub(1);
                bus.write(a, v);
                self.branch(bus, v != 0);
            }
            0xFE => {
                // DBNZ Y, rel
                self.dummy(bus);
                bus.idle();
                self.y = self.y.wrapping_sub(1);
                self.branch(bus, self.y != 0);
            }

            // ---- jumps, calls, returns ----
            0x5F => self.pc = self.fetch16(bus),
            0x1F => {
                let base = self.fetch16(bus);
                bus.idle();
                let ptr = base.wrapping_add(self.x as u16);
                let lo = bus.read(ptr);
                let hi = bus.read(ptr.wrapping_add(1));
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x3F => {
                let target = self.fetch16(bus);
                bus.idle();
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                bus.idle();
                bus.idle();
                self.pc = target;
            }
            0x4F => {
                let up = self.fetch(bus);
                bus.idle();
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                bus.idle();
                self.pc = 0xFF00 | up as u16;
            }
            op if op & 0x0F == 0x01 => {
                // TCALL n
                let n = (op >> 4) as u16;
                self.dummy(bus);
                bus.idle();
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                bus.idle();
                let v = 0xFFDE - 2 * n;
                let lo = bus.read(v);
                let hi = bus.read(v + 1);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x0F => {
                // BRK
                self.dummy(bus);
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                self.push(bus, self.psw);
                bus.idle();
                let lo = bus.read(0xFFDE);
                let hi = bus.read(0xFFDF);
                self.pc = u16::from_le_bytes([lo, hi]);
                self.set_flag(psw::B, true);
                self.set_flag(psw::I, false);
            }
            0x6F => {
                self.dummy(bus);
                bus.idle();
                let lo = self.pop(bus);
                let hi = self.pop(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x7F => {
                self.dummy(bus);
                bus.idle();
                self.psw = self.pop(bus);
                let lo = self.pop(bus);
                let hi = self.pop(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }

            // ---- stack ----
            0x0D | 0x2D | 0x4D | 0x6D => {
                let v = match op {
                    0x0D => self.psw,
                    0x2D => self.a,
                    0x4D => self.x,
                    _ => self.y,
                };
                self.dummy(bus);
                self.push(bus, v);
                bus.idle();
            }
            0x8E | 0xAE | 0xCE | 0xEE => {
                self.dummy(bus);
                bus.idle();
                let v = self.pop(bus);
                match op {
                    0x8E => self.psw = v,
                    0xAE => self.a = v,
                    0xCE => self.x = v,
                    _ => self.y = v,
                }
            }

            // ---- bit operations ----
            op if op & 0x0F == 0x02 => {
                // SET1 / CLR1 dp.bit
                let off = self.fetch(bus);
                let a = self.dp(off);
                let v = bus.read(a);
                let mask = 1 << (op >> 5);
                let r = if op & 0x10 == 0 { v | mask } else { v & !mask };
                bus.write(a, r);
            }
            0x0E | 0x4E => {
                // TSET1 / TCLR1 abs
                let addr = self.fetch16(bus);
                let v = bus.read(addr);
                bus.read(addr);
                self.set_nz(self.a.wrapping_sub(v));
                let r = if op == 0x0E { v | self.a } else { v & !self.a };
                bus.write(addr, r);
            }
            0x0A | 0x2A | 0x4A | 0x6A | 0x8A | 0xAA => {
                let (addr, bit) = self.mem_bit(bus);
                let b = bus.read(addr) & (1 << bit) != 0;
                let c = self.flag(psw::C);
                let r = match op {
                    0x0A => c | b,
                    0x2A => c | !b,
                    0x4A => c & b,
                    0x6A => c & !b,
                    0x8A => c ^ b,
                    _ => b,
                };
                if matches!(op, 0x0A | 0x2A | 0x8A) {
                    bus.idle();
                }
                self.set_flag(psw::C, r);
            }
            0xCA => {
                // MOV1 mem.bit, C
                let (addr, bit) = self.mem_bit(bus);
                let v = bus.read(addr);
                bus.idle();
                let r = if self.flag(psw::C) { v | (1 << bit) } else { v & !(1 << bit) };
                bus.write(addr, r);
            }
            0xEA => {
                // NOT1 mem.bit
                let (addr, bit) = self.mem_bit(bus);
                let v = bus.read(addr);
                bus.write(addr, v ^ (1 << bit));
            }

            // ---- read-modify-write ----
            0x0B | 0x2B | 0x4B | 0x6B | 0x8B | 0xAB => {
                let off = self.fetch(bus);
                let a = self.dp(off);
                self.rmw_mem(bus, a, rmw_kind(op));
            }
            0x0C | 0x2C | 0x4C | 0x6C | 0x8C | 0xAC => {
                let a = self.fetch16(bus);
                self.rmw_mem(bus, a, rmw_kind(op));
            }
            0x1B | 0x3B | 0x5B | 0x7B | 0x9B | 0xBB => {
                let off = self.fetch(bus);
                bus.idle();
                let a = self.dp(off.wrapping_add(self.x));
                self.rmw_mem(bus, a, rmw_kind(op));
            }
            0x1C | 0x3C | 0x5C | 0x7C | 0x9C | 0xBC => {
                self.dummy(bus);
                self.a = self.modify(rmw_kind(op), self.a);
            }
            0x1D => {
                self.dummy(bus);
                self.x = self.x.wrapping_sub(1);
                self.set_nz(self.x);
            }
            0x3D => {
                self.dummy(bus);
                self.x = self.x.wrapping_add(1);
                self.set_nz(self.x);
            }
            0xDC => {
                self.dummy(bus);
                self.y = self.y.wrapping_sub(1);
                self.set_nz(self.y);
            }
            0xFC => {
                self.dummy(bus);
                self.y = self.y.wrapping_add(1);
                self.set_nz(self.y);
            }

            // ---- 16-bit ----
            0x1A | 0x3A => {
                // DECW / INCW dp
                let off = self.fetch(bus);
                let lo_a = self.dp(off);
                let hi_a = self.dp(off.wrapping_add(1));
                let lo = bus.read(lo_a);
                let delta: u16 = if op == 0x3A { 1 } else { 0xFFFF };
                let r_lo = (lo as u16).wrapping_add(delta);
                bus.write(lo_a, r_lo as u8);
                let hi = bus.read(hi_a);
                let r = u16::from_le_bytes([lo, hi]).wrapping_add(delta);
                bus.write(hi_a, (r >> 8) as u8);
                self.set_nz16(r);
            }
            0x5A => {
                // CMPW YA, dp
                let off = self.fetch(bus);
                let v = self.read_dp16(bus, off);
                let ya = self.ya();
                let r = ya.wrapping_sub(v);
                self.set_flag(psw::C, ya >= v);
                self.set_nz16(r);
            }
            0x7A | 0x9A => {
                // ADDW / SUBW YA, dp
                let off = self.fetch(bus);
                let lo = bus.read(self.dp(off));
                bus.idle();
                let hi = bus.read(self.dp(off.wrapping_add(1)));
                let v = u16::from_le_bytes([lo, hi]);
                let ya = self.ya();
                let r = if op == 0x7A { self.add16(ya, v, false) } else { self.add16(ya, !v, true) };
                self.set_ya(r);
            }
            0xBA => {
                // MOVW YA, dp
                let off = self.fetch(bus);
                let lo = bus.read(self.dp(off));
                bus.idle();
                let hi = bus.read(self.dp(off.wrapping_add(1)));
                self.set_ya(u16::from_le_bytes([lo, hi]));
                self.set_nz16(self.ya());
            }
            0xDA => {
                // MOVW dp, YA (the low byte is read first, then both written)
                let off = self.fetch(bus);
                bus.read(self.dp(off));
                bus.write(self.dp(off), self.a);
                bus.write(self.dp(off.wrapping_add(1)), self.y);
            }
            0xCF => {
                // MUL YA
                self.dummy(bus);
                for _ in 0..7 {
                    bus.idle();
                }
                let r = self.y as u16 * self.a as u16;
                self.set_ya(r);
                self.set_nz(self.y);
            }
            0x9E => {
                // DIV YA, X
                self.dummy(bus);
                for _ in 0..10 {
                    bus.idle();
                }
                self.div();
            }

            // ---- decimal and misc ----
            0xDF => {
                self.dummy(bus);
                bus.idle();
                if self.flag(psw::C) || self.a > 0x99 {
                    self.a = self.a.wrapping_add(0x60);
                    self.set_flag(psw::C, true);
                }
                if self.flag(psw::H) || self.a & 0x0F > 0x09 {
                    self.a = self.a.wrapping_add(0x06);
                }
                self.set_nz(self.a);
            }
            0xBE => {
                self.dummy(bus);
                bus.idle();
                if !self.flag(psw::C) || self.a > 0x99 {
                    self.a = self.a.wrapping_sub(0x60);
                    self.set_flag(psw::C, false);
                }
                if !self.flag(psw::H) || self.a & 0x0F > 0x09 {
                    self.a = self.a.wrapping_sub(0x06);
                }
                self.set_nz(self.a);
            }
            0x9F => {
                self.dummy(bus);
                bus.idle();
                bus.idle();
                bus.idle();
                self.a = self.a.rotate_left(4);
                self.set_nz(self.a);
            }
            0x20 => self.flag_op(bus, |s| s.set_flag(psw::P, false)),
            0x40 => self.flag_op(bus, |s| s.set_flag(psw::P, true)),
            0x60 => self.flag_op(bus, |s| s.set_flag(psw::C, false)),
            0x80 => self.flag_op(bus, |s| s.set_flag(psw::C, true)),
            0xE0 => self.flag_op(bus, |s| {
                s.set_flag(psw::V, false);
                s.set_flag(psw::H, false);
            }),
            0xA0 | 0xC0 | 0xED => {
                self.dummy(bus);
                bus.idle();
                match op {
                    0xA0 => self.set_flag(psw::I, true),
                    0xC0 => self.set_flag(psw::I, false),
                    _ => self.psw ^= psw::C,
                }
            }

            // ---- register moves ----
            0x5D => self.reg_op(bus, |s| {
                s.x = s.a;
                s.set_nz(s.x)
            }),
            0x7D => self.reg_op(bus, |s| {
                s.a = s.x;
                s.set_nz(s.a)
            }),
            0xDD => self.reg_op(bus, |s| {
                s.a = s.y;
                s.set_nz(s.a)
            }),
            0xFD => self.reg_op(bus, |s| {
                s.y = s.a;
                s.set_nz(s.y)
            }),
            0x9D => self.reg_op(bus, |s| {
                s.x = s.sp;
                s.set_nz(s.x)
            }),
            0xBD => self.reg_op(bus, |s| s.sp = s.x),

            // ---- loads ----
            0xE8 => {
                self.a = self.fetch(bus);
                self.set_nz(self.a);
            }
            0xCD => {
                self.x = self.fetch(bus);
                self.set_nz(self.x);
            }
            0x8D => {
                self.y = self.fetch(bus);
                self.set_nz(self.y);
            }
            0xE4 | 0xE5 | 0xE6 | 0xE7 | 0xF4 | 0xF5 | 0xF6 | 0xF7 => {
                let addr = self.alu_addr(bus, op & 0x1F);
                self.a = bus.read(addr);
                self.set_nz(self.a);
            }
            0xBF => {
                // MOV A, (X)+
                self.dummy(bus);
                self.a = bus.read(self.dp(self.x));
                bus.idle();
                self.x = self.x.wrapping_add(1);
                self.set_nz(self.a);
            }
            0xF8 => {
                let off = self.fetch(bus);
                self.x = bus.read(self.dp(off));
                self.set_nz(self.x);
            }
            0xF9 => {
                let off = self.fetch(bus);
                bus.idle();
                self.x = bus.read(self.dp(off.wrapping_add(self.y)));
                self.set_nz(self.x);
            }
            0xE9 => {
                let a = self.fetch16(bus);
                self.x = bus.read(a);
                self.set_nz(self.x);
            }
            0xEB => {
                let off = self.fetch(bus);
                self.y = bus.read(self.dp(off));
                self.set_nz(self.y);
            }
            0xFB => {
                let off = self.fetch(bus);
                bus.idle();
                self.y = bus.read(self.dp(off.wrapping_add(self.x)));
                self.set_nz(self.y);
            }
            0xEC => {
                let a = self.fetch16(bus);
                self.y = bus.read(a);
                self.set_nz(self.y);
            }

            // ---- stores (every store but MOV dp,dp / (X)+ reads its target first) ----
            0xC4 => {
                let off = self.fetch(bus);
                self.store(bus, self.dp(off), self.a);
            }
            0xC5 => {
                let a = self.fetch16(bus);
                self.store(bus, a, self.a);
            }
            0xC6 => {
                self.dummy(bus);
                self.store(bus, self.dp(self.x), self.a);
            }
            0xC7 => {
                let off = self.fetch(bus);
                bus.idle();
                let x = off.wrapping_add(self.x);
                let lo = bus.read(self.dp(x));
                let hi = bus.read(self.dp(x.wrapping_add(1)));
                self.store(bus, u16::from_le_bytes([lo, hi]), self.a);
            }
            0xD4 => {
                let off = self.fetch(bus);
                bus.idle();
                self.store(bus, self.dp(off.wrapping_add(self.x)), self.a);
            }
            0xD5 | 0xD6 => {
                let base = self.fetch16(bus);
                bus.idle();
                let i = if op == 0xD5 { self.x } else { self.y };
                self.store(bus, base.wrapping_add(i as u16), self.a);
            }
            0xD7 => {
                let off = self.fetch(bus);
                let lo = bus.read(self.dp(off));
                let hi = bus.read(self.dp(off.wrapping_add(1)));
                bus.idle();
                let a = u16::from_le_bytes([lo, hi]).wrapping_add(self.y as u16);
                self.store(bus, a, self.a);
            }
            0xAF => {
                // MOV (X)+, A
                self.dummy(bus);
                bus.idle();
                bus.write(self.dp(self.x), self.a);
                self.x = self.x.wrapping_add(1);
            }
            0xD8 => {
                let off = self.fetch(bus);
                self.store(bus, self.dp(off), self.x);
            }
            0xD9 => {
                let off = self.fetch(bus);
                bus.idle();
                self.store(bus, self.dp(off.wrapping_add(self.y)), self.x);
            }
            0xC9 => {
                let a = self.fetch16(bus);
                self.store(bus, a, self.x);
            }
            0xCB => {
                let off = self.fetch(bus);
                self.store(bus, self.dp(off), self.y);
            }
            0xDB => {
                let off = self.fetch(bus);
                bus.idle();
                self.store(bus, self.dp(off.wrapping_add(self.x)), self.y);
            }
            0xCC => {
                let a = self.fetch16(bus);
                self.store(bus, a, self.y);
            }
            0x8F => {
                // MOV dp, #imm
                let v = self.fetch(bus);
                let off = self.fetch(bus);
                self.store(bus, self.dp(off), v);
            }
            0xFA => {
                // MOV dp, dp (no dummy read of the target)
                let src = self.fetch(bus);
                let v = bus.read(self.dp(src));
                let dst = self.fetch(bus);
                bus.write(self.dp(dst), v);
            }

            // ---- index compares ----
            0xC8 | 0x3E | 0x1E | 0xAD | 0x7E | 0x5E => {
                let reg = if matches!(op, 0xC8 | 0x3E | 0x1E) { self.x } else { self.y };
                let v = match op {
                    0xC8 | 0xAD => self.fetch(bus),
                    0x3E | 0x7E => {
                        let off = self.fetch(bus);
                        bus.read(self.dp(off))
                    }
                    _ => {
                        let a = self.fetch16(bus);
                        bus.read(a)
                    }
                };
                self.compare(reg, v);
            }

            _ => unreachable!("SPC700 opcode {op:02X} not decoded"),
        }
    }

    /// The address of the ALU block's memory operand (columns 4-7, 14-17), spending the
    /// mode's cycles; the final data read is the caller's.
    fn alu_addr<B: SmpBus>(&mut self, bus: &mut B, col: u8) -> u16 {
        match col {
            0x04 => {
                let off = self.fetch(bus);
                self.dp(off)
            }
            0x05 => self.fetch16(bus),
            0x06 => {
                self.dummy(bus);
                self.dp(self.x)
            }
            0x07 => {
                let off = self.fetch(bus).wrapping_add(self.x);
                bus.idle();
                let lo = bus.read(self.dp(off));
                let hi = bus.read(self.dp(off.wrapping_add(1)));
                u16::from_le_bytes([lo, hi])
            }
            0x14 => {
                let off = self.fetch(bus);
                bus.idle();
                self.dp(off.wrapping_add(self.x))
            }
            0x15 | 0x16 => {
                let base = self.fetch16(bus);
                bus.idle();
                let i = if col == 0x15 { self.x } else { self.y };
                base.wrapping_add(i as u16)
            }
            0x17 => {
                let off = self.fetch(bus);
                bus.idle();
                let lo = bus.read(self.dp(off));
                let hi = bus.read(self.dp(off.wrapping_add(1)));
                u16::from_le_bytes([lo, hi]).wrapping_add(self.y as u16)
            }
            _ => unreachable!(),
        }
    }

    fn alu_op<B: SmpBus>(&mut self, bus: &mut B, col: u8, alu: Alu) {
        match col {
            0x08 => {
                let v = self.fetch(bus);
                self.a = self.alu(alu, self.a, v);
            }
            0x09 => {
                // dp(dst), dp(src)
                let src = self.fetch(bus);
                let s = bus.read(self.dp(src));
                let dst = self.fetch(bus);
                let a = self.dp(dst);
                let d = bus.read(a);
                let r = self.alu(alu, d, s);
                self.finish_mem(bus, alu, a, r);
            }
            0x18 => {
                // dp, #imm
                let s = self.fetch(bus);
                let dst = self.fetch(bus);
                let a = self.dp(dst);
                let d = bus.read(a);
                let r = self.alu(alu, d, s);
                self.finish_mem(bus, alu, a, r);
            }
            0x19 => {
                // (X), (Y)
                self.dummy(bus);
                let s = bus.read(self.dp(self.y));
                let a = self.dp(self.x);
                let d = bus.read(a);
                let r = self.alu(alu, d, s);
                self.finish_mem(bus, alu, a, r);
            }
            _ => {
                let addr = self.alu_addr(bus, col);
                let v = bus.read(addr);
                self.a = self.alu(alu, self.a, v);
            }
        }
    }

    /// Memory-destination ALU ops write back; CMP spends the cycle idle instead.
    fn finish_mem<B: SmpBus>(&mut self, bus: &mut B, alu: Alu, addr: u16, r: u8) {
        if alu == Alu::Cmp {
            bus.idle();
        } else {
            bus.write(addr, r);
        }
    }

    /// Returns the value to store in the destination (unchanged for CMP).
    fn alu(&mut self, op: Alu, a: u8, b: u8) -> u8 {
        let r = match op {
            Alu::Or => a | b,
            Alu::And => a & b,
            Alu::Eor => a ^ b,
            Alu::Cmp => {
                self.compare(a, b);
                return a;
            }
            Alu::Adc => self.adc(a, b),
            Alu::Sbc => self.adc(a, !b),
        };
        self.set_nz(r);
        r
    }

    fn adc(&mut self, a: u8, b: u8) -> u8 {
        let c = self.flag(psw::C) as u16;
        let r = a as u16 + b as u16 + c;
        self.set_flag(psw::C, r > 0xFF);
        self.set_flag(psw::H, (a & 0x0F) as u16 + (b & 0x0F) as u16 + c > 0x0F);
        self.set_flag(psw::V, !(a ^ b) & (a ^ r as u8) & 0x80 != 0);
        r as u8
    }

    /// ADDW (and SUBW with the operand complemented and carry in set): flags from the
    /// 16-bit result, H from bit 11.
    fn add16(&mut self, a: u16, b: u16, carry_in: bool) -> u16 {
        let c = carry_in as u32;
        let r = a as u32 + b as u32 + c;
        self.set_flag(psw::C, r > 0xFFFF);
        self.set_flag(psw::H, (a & 0x0FFF) as u32 + (b & 0x0FFF) as u32 + c > 0x0FFF);
        self.set_flag(psw::V, !(a ^ b) & (a ^ r as u16) & 0x8000 != 0);
        self.set_nz16(r as u16);
        r as u16
    }

    fn compare(&mut self, a: u8, b: u8) {
        self.set_flag(psw::C, a >= b);
        self.set_nz(a.wrapping_sub(b));
    }

    /// DIV YA, X. Quotient in A, remainder in Y; the overflow case follows the hardware's
    /// iterative divider (fullsnes / Anomie: results for Y >= 2X are not a plain division).
    fn div(&mut self) {
        let ya = self.ya() as u32;
        let x = self.x as u32;
        self.set_flag(psw::V, self.y as u32 >= x);
        self.set_flag(psw::H, (self.y & 0x0F) as u32 >= (x & 0x0F));
        if (self.y as u32) < (x << 1) {
            self.a = (ya / x) as u8;
            self.y = (ya % x) as u8;
        } else {
            let rem = ya - (x << 9);
            self.a = (255 - rem / (256 - x)) as u8;
            self.y = (x + rem % (256 - x)) as u8;
        }
        self.set_nz(self.a);
    }

    fn rmw_mem<B: SmpBus>(&mut self, bus: &mut B, addr: u16, op: Rmw) {
        let v = bus.read(addr);
        let r = self.modify(op, v);
        bus.write(addr, r);
    }

    fn modify(&mut self, op: Rmw, v: u8) -> u8 {
        let r = match op {
            Rmw::Asl => {
                self.set_flag(psw::C, v & 0x80 != 0);
                v << 1
            }
            Rmw::Rol => {
                let c = self.flag(psw::C) as u8;
                self.set_flag(psw::C, v & 0x80 != 0);
                (v << 1) | c
            }
            Rmw::Lsr => {
                self.set_flag(psw::C, v & 1 != 0);
                v >> 1
            }
            Rmw::Ror => {
                let c = (self.flag(psw::C) as u8) << 7;
                self.set_flag(psw::C, v & 1 != 0);
                (v >> 1) | c
            }
            Rmw::Dec => v.wrapping_sub(1),
            Rmw::Inc => v.wrapping_add(1),
        };
        self.set_nz(r);
        r
    }

    /// The 13-bit address and 3-bit bit number of the `mem.bit` operand.
    fn mem_bit<B: SmpBus>(&mut self, bus: &mut B) -> (u16, u8) {
        let w = self.fetch16(bus);
        (w & 0x1FFF, (w >> 13) as u8)
    }

    /// A store reads its target first (a dummy read the hardware does), then writes.
    #[inline]
    fn store<B: SmpBus>(&mut self, bus: &mut B, addr: u16, v: u8) {
        bus.read(addr);
        bus.write(addr, v);
    }

    fn branch<B: SmpBus>(&mut self, bus: &mut B, taken: bool) {
        let rel = self.fetch(bus) as i8;
        if taken {
            bus.idle();
            bus.idle();
            self.pc = self.pc.wrapping_add(rel as u16);
        }
    }

    fn flag_op<B: SmpBus>(&mut self, bus: &mut B, f: impl FnOnce(&mut Smp)) {
        self.dummy(bus);
        f(self);
    }

    fn reg_op<B: SmpBus>(&mut self, bus: &mut B, f: impl FnOnce(&mut Smp)) {
        self.dummy(bus);
        f(self);
    }
}

fn rmw_kind(op: u8) -> Rmw {
    match op >> 5 {
        0 => Rmw::Asl,
        1 => Rmw::Rol,
        2 => Rmw::Lsr,
        3 => Rmw::Ror,
        4 => Rmw::Dec,
        _ => Rmw::Inc,
    }
}
