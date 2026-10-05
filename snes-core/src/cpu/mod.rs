//! The 5A22's CPU: a WDC 65C816.
//!
//! One call to [`Cpu::step`] runs one instruction (or one interrupt entry), issuing every bus
//! cycle in order through [`CpuBus`]: program and data reads, writes, and internal operations
//! (`idle`). The bus turns each into master-clock time (6, 8 or 12 clocks by region) and runs
//! the rest of the machine; the CPU itself has no notion of time.
//!
//! Interrupts are sampled where the 65816 samples them: during an instruction's last cycle.
//! Every instruction calls [`CpuBus::last_cycle`] immediately before its final bus cycle, and
//! the bus latches the NMI/IRQ lines then. `step` checks the latch before the next fetch.
//!
//! References: the WDC W65C816S datasheet (cycle table, notes 1-21), fullsnes "CPU 65XX", and
//! the SingleStepTests 65816 suite (which pins the emulation-mode wrap quirks).

mod ops;
#[cfg(test)]
mod tests;

/// Status register bits.
pub mod flag {
    pub const C: u8 = 0x01;
    pub const Z: u8 = 0x02;
    pub const I: u8 = 0x04;
    pub const D: u8 = 0x08;
    /// X in native mode; B (break) in a pushed emulation-mode P.
    pub const X: u8 = 0x10;
    pub const M: u8 = 0x20;
    pub const V: u8 = 0x40;
    pub const N: u8 = 0x80;
}

/// What the CPU needs from the system bus.
pub trait CpuBus {
    fn read(&mut self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, value: u8);
    /// An internal operation cycle (no memory access; 6 master clocks on the SNES).
    fn idle(&mut self);
    /// An internal-operation cycle that drives `addr` on the address bus (implied
    /// instructions: PBR:PC). Only the system bus cares: see `Bus::idle_at`.
    fn idle_at(&mut self, _addr: u32) {
        self.idle();
    }
    /// Called right before the last bus cycle of an instruction: sample interrupt lines now.
    fn last_cycle(&mut self) {}
    /// A latched NMI edge, consumed by the call.
    fn take_nmi(&mut self) -> bool {
        false
    }
    /// The latched IRQ level (as of the last `last_cycle`).
    fn irq_pending(&mut self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum RunState {
    Running,
    /// WAI: halted until an interrupt line asserts (taken or not, if I is set).
    Waiting,
    /// STP: halted until reset.
    Stopped,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Cpu {
    pub a: u16,
    pub x: u16,
    pub y: u16,
    pub s: u16,
    pub d: u16,
    pub dbr: u8,
    pub pbr: u8,
    pub pc: u16,
    pub p: u8,
    pub e: bool,
    pub state: RunState,
    /// The I flag as it was when interrupts were last sampled (the last cycle of the previous
    /// instruction): CLI / SEI / PLP / REP / SEP take effect on masking one instruction late.
    pub i_sampled: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        Cpu::new()
    }
}

/// Interrupt vectors (bank 0).
pub mod vector {
    pub const COP_N: u16 = 0xFFE4;
    pub const BRK_N: u16 = 0xFFE6;
    pub const NMI_N: u16 = 0xFFEA;
    pub const IRQ_N: u16 = 0xFFEE;
    pub const COP_E: u16 = 0xFFF4;
    pub const NMI_E: u16 = 0xFFFA;
    pub const RESET: u16 = 0xFFFC;
    pub const IRQ_E: u16 = 0xFFFE;
}

impl Cpu {
    pub fn new() -> Cpu {
        Cpu {
            a: 0,
            x: 0,
            y: 0,
            s: 0x01FF,
            d: 0,
            dbr: 0,
            pbr: 0,
            pc: 0,
            p: flag::M | flag::X | flag::I,
            e: true,
            state: RunState::Running,
            i_sampled: true,
        }
    }

    /// /RES: emulation mode, M=X=I=1, D=0, DP=0, banks 0, SH=1, then the reset vector.
    pub fn reset<B: CpuBus>(&mut self, bus: &mut B) {
        self.e = true;
        self.p = (self.p | flag::M | flag::X | flag::I) & !flag::D;
        self.x &= 0xFF;
        self.y &= 0xFF;
        self.s = 0x0100 | (self.s & 0xFF);
        self.d = 0;
        self.dbr = 0;
        self.pbr = 0;
        self.state = RunState::Running;
        // The reset sequence: two internal cycles, three dummy stack reads, then the vector.
        bus.idle();
        bus.idle();
        for _ in 0..3 {
            bus.read(self.s as u32);
            self.s = 0x0100 | (self.s.wrapping_sub(1) & 0xFF);
        }
        let lo = bus.read(vector::RESET as u32);
        let hi = bus.read(vector::RESET as u32 + 1);
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    #[inline]
    pub fn m8(&self) -> bool {
        self.p & flag::M != 0
    }

    #[inline]
    pub fn x8(&self) -> bool {
        self.p & flag::X != 0
    }

    #[inline]
    fn flag(&self, f: u8) -> bool {
        self.p & f != 0
    }

    #[inline]
    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.p |= f
        } else {
            self.p &= !f
        }
    }

    /// Writes P, applying the side effects: X=1 clears the index high bytes; emulation mode
    /// forces M and X.
    pub fn set_p(&mut self, value: u8) {
        self.p = value;
        if self.e {
            self.p |= flag::M | flag::X;
        }
        if self.x8() {
            self.x &= 0xFF;
            self.y &= 0xFF;
        }
    }

    pub fn set_e(&mut self, e: bool) {
        self.e = e;
        if e {
            self.p |= flag::M | flag::X;
            self.x &= 0xFF;
            self.y &= 0xFF;
            self.s = 0x0100 | (self.s & 0xFF);
        }
    }

    #[inline]
    fn set_nz8(&mut self, v: u8) {
        self.set_flag(flag::Z, v == 0);
        self.set_flag(flag::N, v & 0x80 != 0);
    }

    #[inline]
    fn set_nz16(&mut self, v: u16) {
        self.set_flag(flag::Z, v == 0);
        self.set_flag(flag::N, v & 0x8000 != 0);
    }

    /// Runs one instruction, or takes a pending interrupt. Returns false while stopped (STP)
    /// or waiting (WAI) without an interrupt, after spending one idle cycle.
    pub fn step<B: CpuBus>(&mut self, bus: &mut B) -> bool {
        match self.state {
            RunState::Stopped => {
                bus.idle();
                return false;
            }
            RunState::Waiting => {
                bus.last_cycle();
                let nmi = bus.take_nmi();
                let irq = bus.irq_pending();
                if !nmi && !irq {
                    bus.idle();
                    return false;
                }
                self.state = RunState::Running;
                // WAI ends; with I set an IRQ just resumes execution (no handler).
                bus.idle();
                if nmi {
                    self.interrupt(bus, Interrupt::Nmi);
                    return true;
                }
                if irq && !self.flag(flag::I) {
                    self.interrupt(bus, Interrupt::Irq);
                    return true;
                }
            }
            RunState::Running => {}
        }
        if bus.take_nmi() {
            self.interrupt(bus, Interrupt::Nmi);
            return true;
        }
        if !self.i_sampled && bus.irq_pending() {
            self.interrupt(bus, Interrupt::Irq);
            return true;
        }
        let op = self.fetch(bus);
        self.execute(bus, op);
        true
    }

    /// Hardware interrupt entry: two dummy cycles (the opcode fetch that never ran is a read of
    /// PC on real hardware), then the push and vector sequence.
    pub fn interrupt<B: CpuBus>(&mut self, bus: &mut B, kind: Interrupt) {
        bus.read(self.pc_addr());
        bus.idle();
        self.enter_vector(bus, kind);
    }

    fn enter_vector<B: CpuBus>(&mut self, bus: &mut B, kind: Interrupt) {
        if !self.e {
            self.push8(bus, self.pbr);
        }
        self.push8(bus, (self.pc >> 8) as u8);
        self.push8(bus, self.pc as u8);
        let mut p = self.p;
        if self.e {
            // B flag: clear only for hardware interrupts (BRK and COP push it set); bit 5
            // always reads 1.
            p = if matches!(kind, Interrupt::Nmi | Interrupt::Irq) { p & !flag::X } else { p | flag::X };
            p |= flag::M;
        }
        self.push8(bus, p);
        self.p = (self.p | flag::I) & !flag::D;
        self.pbr = 0;
        let v = kind.vector(self.e);
        let lo = bus.read(v as u32);
        self.last(bus);
        let hi = bus.read(v as u32 + 1);
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    // ---- bus helpers -------------------------------------------------------------------

    /// The instruction's last cycle is next: the bus samples the interrupt lines, and the CPU
    /// samples its I flag alongside.
    #[inline]
    fn last<B: CpuBus>(&mut self, bus: &mut B) {
        self.i_sampled = self.p & flag::I != 0;
        bus.last_cycle();
    }

    #[inline]
    fn pc_addr(&self) -> u32 {
        (self.pbr as u32) << 16 | self.pc as u32
    }

    #[inline]
    fn fetch<B: CpuBus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read(self.pc_addr());
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline]
    fn fetch16<B: CpuBus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        u16::from_le_bytes([lo, hi])
    }

    /// Emulation-mode stack: S stays in page 1 for the 6502 instructions.
    #[inline]
    fn push8<B: CpuBus>(&mut self, bus: &mut B, v: u8) {
        bus.write(self.s as u32, v);
        self.s = if self.e { 0x0100 | (self.s.wrapping_sub(1) & 0xFF) } else { self.s.wrapping_sub(1) };
    }

    #[inline]
    fn pull8<B: CpuBus>(&mut self, bus: &mut B) -> u8 {
        self.s = if self.e { 0x0100 | (self.s.wrapping_add(1) & 0xFF) } else { self.s.wrapping_add(1) };
        bus.read(self.s as u32)
    }

    /// The 65816-only stack instructions (PEA, PEI, PER, PHD, PLD, PLB, JSL, RTL)
    /// move S as a full 16-bit register even in emulation mode; SH is forced back to 1 after.
    #[inline]
    fn push8_new<B: CpuBus>(&mut self, bus: &mut B, v: u8) {
        bus.write(self.s as u32, v);
        self.s = self.s.wrapping_sub(1);
    }

    #[inline]
    fn pull8_new<B: CpuBus>(&mut self, bus: &mut B) -> u8 {
        self.s = self.s.wrapping_add(1);
        bus.read(self.s as u32)
    }

    #[inline]
    fn fix_sh(&mut self) {
        if self.e {
            self.s = 0x0100 | (self.s & 0xFF);
        }
    }

    /// Direct-page address of `off + index`. In emulation mode with DL = 0 the 6502 modes wrap
    /// inside the page; otherwise the sum wraps in bank 0.
    #[inline]
    fn dp(&self, off: u8, index: u16) -> u32 {
        if self.e && self.d & 0xFF == 0 {
            (self.d | (off as u16).wrapping_add(index) & 0xFF) as u32
        } else {
            self.d.wrapping_add(off as u16).wrapping_add(index) as u32
        }
    }

    /// The extra internal cycle direct-page modes take when DL != 0.
    #[inline]
    fn dp_penalty<B: CpuBus>(&self, bus: &mut B) {
        if self.d & 0xFF != 0 {
            bus.idle();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupt {
    Nmi,
    Irq,
    Brk,
    Cop,
}

impl Interrupt {
    fn vector(self, e: bool) -> u16 {
        match (self, e) {
            (Interrupt::Nmi, false) => vector::NMI_N,
            (Interrupt::Nmi, true) => vector::NMI_E,
            (Interrupt::Irq, false) => vector::IRQ_N,
            (Interrupt::Irq, true) => vector::IRQ_E,
            (Interrupt::Brk, false) => vector::BRK_N,
            (Interrupt::Brk, true) => vector::IRQ_E,
            (Interrupt::Cop, false) => vector::COP_N,
            (Interrupt::Cop, true) => vector::COP_E,
        }
    }
}
