//! The 5A22's system bus: the memory map, the master clock, the CPU's own registers
//! ($4200-$421F), DMA/HDMA, and the B bus ($2100-$21FF: PPU, APU ports, WRAM port).
//!
//! Time moves only when the CPU touches the bus: each access adds its region's speed to the
//! master clock, and [`Bus::advance`] runs everything scheduled on the way (new lines, the
//! renderer, HDMA, the DRAM refresh, IRQ/NMI, auto-joypad). The APU runs on catch-up: it is
//! brought level with the master clock whenever the CPU touches $2140-$217F and at frame end.

use crate::apu::Apu;
use crate::cart::{Cart, Region};
use crate::cpu::CpuBus;
use crate::dma::{self, Channel};
use crate::ppu::Ppu;
use crate::timing::{self, *};

/// Joypad buttons in the SNES serial order (bit 15 = B first). `set_buttons` takes this layout.
pub mod button {
    pub const B: u16 = 0x8000;
    pub const Y: u16 = 0x4000;
    pub const SELECT: u16 = 0x2000;
    pub const START: u16 = 0x1000;
    pub const UP: u16 = 0x0800;
    pub const DOWN: u16 = 0x0400;
    pub const LEFT: u16 = 0x0200;
    pub const RIGHT: u16 = 0x0100;
    pub const A: u16 = 0x0080;
    pub const X: u16 = 0x0040;
    pub const L: u16 = 0x0020;
    pub const R: u16 = 0x0010;
}

/// After TIMEUP rises, a $4211 read sampled within this many clocks can't clear it: the
/// comparator still matches and sets it again. byuu's test_irq #6-#8: reads sampled 0 and 2
/// clocks after the flag rose leave it set, 4 clocks after clears it.
const IRQ_HOLD_CLOCKS: u64 = 4;

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Bus {
    /// Not in save states: the live cartridge is kept and only its SRAM is restored.
    #[cfg_attr(feature = "savestate", serde(skip, default = "Cart::empty"))]
    pub cart: Cart,
    pub wram: Vec<u8>,
    wram_addr: u32,
    pub ppu: Ppu,
    pub apu: Apu,
    pub dma: [Channel; 8],
    pub region: Region,

    // ---- clock ----
    /// Master clocks since power-on.
    pub clock: u64,
    /// Position in the current line, in master clocks.
    pub h: u32,
    pub v: u32,
    line_len: u32,
    /// The next H position at which `advance` has work to do.
    next_event: u32,
    pub frame_done: bool,
    pub frames: u64,
    /// SMP cycle the APU has been run up to.
    apu_target: u64,

    // ---- CPU registers ----
    nmitimen: u8,
    wrio: u8,
    wrmpya: u8,
    wrdiv: u16,
    htime: u16,
    vtime: u16,
    mdmaen: u8,
    hdmaen: u8,
    fastrom: bool,
    rdnmi: bool,
    timeup: bool,
    in_vblank: bool,
    autojoy_until: u64,
    /// Multiplier/divider: the result registers and the steps still to run.
    rddiv: u16,
    rdmpy: u16,
    alu_steps: u8,
    alu_div: bool,
    alu_wait: bool,
    alu_reload: bool,
    /// The multiplier's left shifter / the divider's right shifter.
    alu_shift: u32,
    // Interrupt latches
    nmi_edge: bool,
    nmi_edge_delayed: bool,
    nmi_latched: bool,
    irq_latched: bool,
    /// Set by the per-line scan when an H/V IRQ fires; cleared by the $4211 read.
    irq_h_pos: u32,
    timeup_clock: u64,
    /// This line's spilled H-IRQ position from the previous line (see `new_line`).
    irq_spill_h: u32,
    rdnmi_clock: u64,
    irq_done_line: u32,

    // ---- joypads ----
    pub pads: [u16; 4],
    joy: [u16; 4],
    joy_shift: [u32; 2],
    joy_latch: bool,

    /// CPU data-bus open bus value.
    pub mdr: u8,
    /// 0 = idle; 1 = $420B was just written; 2 = start the DMA at the next CPU cycle (the
    /// DMA begins one CPU cycle after the write: Sour's dma_irq_test).
    dma_pending: u8,
}

impl Bus {
    pub fn new(cart: Cart) -> Bus {
        let region = cart.header.region;
        Bus {
            fastrom: false,
            cart,
            wram: vec![0x55; 0x20000],
            wram_addr: 0,
            ppu: Ppu::new(region),
            apu: Apu::new(),
            dma: Default::default(),
            region,
            clock: 0,
            h: 0,
            v: 0,
            line_len: LINE_CLOCKS,
            next_event: 0,
            frame_done: false,
            frames: 0,
            apu_target: 0,
            nmitimen: 0,
            wrio: 0xFF,
            wrmpya: 0xFF,
            wrdiv: 0xFFFF,
            htime: 0x1FF,
            vtime: 0x1FF,
            mdmaen: 0,
            hdmaen: 0,
            rdnmi: false,
            timeup: false,
            in_vblank: false,
            autojoy_until: 0,
            rddiv: 0,
            rdmpy: 0,
            alu_steps: 0,
            alu_div: false,
            alu_shift: 0,
            alu_wait: false,
            alu_reload: false,
            nmi_edge: false,
            nmi_edge_delayed: false,
            nmi_latched: false,
            irq_latched: false,
            irq_h_pos: u32::MAX,
            timeup_clock: 0,
            irq_spill_h: u32::MAX,
            rdnmi_clock: 0,
            irq_done_line: u32::MAX,
            pads: [0; 4],
            joy: [0; 4],
            joy_shift: [0; 2],
            joy_latch: false,
            mdr: 0,
            dma_pending: 0,
        }
    }

    pub fn reset(&mut self) {
        self.cart.coproc.reset();
        self.nmitimen = 0;
        self.mdmaen = 0;
        self.hdmaen = 0;
        self.fastrom = false;
        self.rdnmi = false;
        self.timeup = false;
        self.wrio = 0xFF;
        self.apu.reset();
        self.apu_target = 0;
        self.ppu.forced_blank = true;
        self.recompute_irq_pos();
    }

    pub fn vdisp(&self) -> u32 {
        if self.ppu.overscan { 240 } else { 225 }
    }

    // ---- clock ---------------------------------------------------------------------

    /// Advances the master clock by `n`, running everything scheduled on the way.
    #[inline]
    pub fn advance(&mut self, n: u32) {
        self.clock += n as u64;
        self.h += n;
        if self.h >= self.next_event {
            self.run_events();
        }
    }

    /// Handles every event at or before the current H position, then picks the next one.
    fn run_events(&mut self) {
        loop {
            if self.h >= self.line_len {
                self.h -= self.line_len;
                self.new_line();
                continue;
            }
            let ev = self.next_event;
            if ev > self.h {
                return;
            }
            self.event_at(ev);
            self.next_event = self.event_after(ev);
        }
    }

    /// The first scheduled H position strictly after `h` on this line (or line end).
    fn event_after(&self, h: u32) -> u32 {
        let mut next = self.line_len;
        let mut consider = |p: u32| {
            if p > h && p < next {
                next = p;
            }
        };
        if self.v == 0 {
            consider(HDMA_INIT_H);
        }
        consider(RENDER_H);
        consider(REFRESH_H);
        if self.v < self.vdisp() {
            consider(HDMA_H);
        }
        if self.v == self.vdisp() {
            consider(NMI_H);
            consider(AUTOJOY_H);
        }
        consider(self.irq_h_pos);
        consider(self.irq_spill_h);
        next
    }

    fn event_at(&mut self, h: u32) {
        if h == HDMA_INIT_H && self.v == 0 {
            self.hdma_init();
        }
        if h == RENDER_H && self.v >= 1 && self.v < self.vdisp() {
            self.ppu.render_line(self.v);
        }
        if h == REFRESH_H {
            // DRAM refresh: the CPU is held for 40 clocks.
            self.stall(REFRESH_CLOCKS);
        }
        if h == HDMA_H && self.v < self.vdisp() {
            self.hdma_transfer();
        }
        if h == NMI_H && self.v == self.vdisp() {
            self.rdnmi = true;
            self.rdnmi_clock = self.clock - (self.h - h) as u64;
            if self.nmitimen & 0x80 != 0 {
                self.nmi_edge = true;
            }
        }
        if h == AUTOJOY_H && self.v == self.vdisp() && self.nmitimen & 1 != 0 {
            self.auto_joypad();
        }
        if h == self.irq_h_pos {
            self.check_irq();
        }
        if h == self.irq_spill_h {
            self.irq_spill_h = u32::MAX;
            if !self.timeup {
                self.timeup_clock = self.clock - (self.h - h) as u64;
            }
            self.timeup = true;
        }
    }

    fn new_line(&mut self) {
        self.cart.sync(self.clock);
        // An H/HV IRQ whose position (HTIME + the 14-clock comparator delay) lies past the end
        // of this line fires early on the next one - except after the short NTSC line and the
        // frame's last line, where dot 339 never matches (demo_irq #6).
        let mode = (self.nmitimen >> 4) & 3;
        let lines = timing::lines_per_frame(self.region, self.ppu.interlace(), self.ppu.field);
        let spill = matches!(mode, 1 | 3)
            && self.irq_h_pos != u32::MAX
            && self.irq_h_pos >= self.line_len
            && self.line_len == LINE_CLOCKS
            && self.v + 1 < lines
            && (mode == 1 || self.v == self.vtime as u32);
        self.irq_spill_h = if spill { self.irq_h_pos - self.line_len } else { u32::MAX };
        self.v += 1;
        let interlace = self.ppu.interlace();
        if self.v >= timing::lines_per_frame(self.region, interlace, self.ppu.field) {
            self.v = 0;
            self.ppu.field = !self.ppu.field;
            self.in_vblank = false;
            self.ppu.in_vblank = false;
            self.rdnmi = false;
            self.ppu.frame_start();
        }
        self.line_len = timing::line_clocks(self.region, self.v, interlace, self.ppu.field);
        if self.v == self.vdisp() {
            self.in_vblank = true;
            self.ppu.in_vblank = true;
            self.ppu.frame_end();
            if !self.ppu.forced_blank {
                self.ppu.reload_oam_addr();
            }
            self.frame_done = true;
            self.frames += 1;
        }
        self.irq_done_line = u32::MAX;
        self.next_event = self.event_after(0);
    }

    /// The H position (master clocks) at which this line's H/V IRQ comparison fires.
    fn recompute_irq_pos(&mut self) {
        let mode = (self.nmitimen >> 4) & 3;
        self.irq_h_pos = match mode {
            0 => u32::MAX,
            // V-IRQ only: fires shortly after the start of line VTIME.
            2 => 10,
            // H or HV: HTIME dots in, plus the comparator's 14-clock delay.
            _ if self.htime > 339 => u32::MAX,
            // (a position past the line's end is handled as a spill into the next line)
            _ => dot_to_h(self.htime as u32) + 14,
        };
        // A position already passed on this line is compared from the next line on.
        self.next_event = self.event_after(self.h);
    }

    /// V-only IRQs compare V for the whole line: enabling one through $4200 on the matching
    /// line after the comparator position fires at once, and again after every disable/enable
    /// pair (test_irq4200). Rewriting VTIME on that line doesn't (demo_irq #3).
    fn recheck_virq(&mut self) {
        if (self.nmitimen >> 4) & 3 == 2 && self.v == self.vtime as u32 && self.h >= self.irq_h_pos && !self.timeup {
            self.timeup = true;
            self.timeup_clock = self.clock;
        }
    }

    fn check_irq(&mut self) {
        if self.irq_done_line == self.v {
            return;
        }
        let mode = (self.nmitimen >> 4) & 3;
        let fire = match mode {
            1 => true,
            2 | 3 => self.v == self.vtime as u32,
            _ => false,
        };
        if fire {
            if !self.timeup {
                // The exact clock H reached the comparator position, not the end of the CPU
                // cycle that crossed it.
                self.timeup_clock = self.clock - (self.h - self.irq_h_pos.min(self.h)) as u64;
            }
            self.timeup = true;
            self.irq_done_line = self.v;
        }
    }

    // ---- APU catch-up ----------------------------------------------------------------

    /// Brings the APU level with the master clock.
    pub fn sync_apu(&mut self) {
        let (num, den) = match self.region {
            Region::Ntsc => (NTSC_MASTER_NUM, NTSC_MASTER_DEN),
            Region::Pal => (PAL_MASTER_HZ, 1),
        };
        // smp_cycles = clock * SMP_HZ / master_hz = clock * SMP_HZ * den / num
        let target = (self.clock as u128 * SMP_HZ as u128 * den as u128 / num as u128) as u64;
        if target > self.apu_target {
            self.apu_target = target;
            self.apu.run_until(target);
        }
    }

    /// Time the CPU loses to the DRAM refresh or HDMA, from inside the event loop.
    #[inline]
    fn stall(&mut self, n: u32) {
        self.clock += n as u64;
        self.h += n;
    }

    // ---- multiplier / divider ----------------------------------------------------------

    /// One CPU cycle of the multiplier/divider: one bit per cycle, results visible as they
    /// form (tested behaviour from the muldiv_tests notes: multiply starts with RDDIV = B:A and
    /// shifts it right, adding the left-shifted B when bit 0 is set; divide starts with
    /// RDMPY = WRDIV and shifts RDDIV left, subtracting B<<15>>step when it fits).
    #[inline]
    fn alu_step(&mut self) {
        if self.alu_steps == 0 {
            return;
        }
        if self.alu_wait {
            // The cycle after the starting write does no step (mul_timing / div_timing: at
            // CLK n, n steps are done).
            self.alu_wait = false;
            return;
        }
        if self.alu_div {
            self.rddiv <<= 1;
            if self.rdmpy as u32 >= self.alu_shift {
                self.rdmpy = (self.rdmpy as u32 - self.alu_shift) as u16;
                self.rddiv |= 1;
            }
            self.alu_shift >>= 1;
            if self.alu_reload {
                // A WRDIVB write mid-division reloads RDMPY one cycle late, after this step
                // (div_behavior #6-#8 pin the position together with the start delay).
                self.alu_reload = false;
                self.rdmpy = self.wrdiv;
            }
        } else {
            if self.rddiv & 1 != 0 {
                self.rdmpy = self.rdmpy.wrapping_add(self.alu_shift as u16);
            }
            self.alu_shift <<= 1;
            self.rddiv >>= 1;
        }
        self.alu_steps -= 1;
    }

    // ---- CPU-side memory map -----------------------------------------------------------

    fn read_a(&mut self, addr: u32) -> u8 {
        let bank = addr >> 16;
        let off = (addr & 0xFFFF) as u16;
        if bank & 0x40 == 0 {
            match off {
                0x0000..=0x1FFF => return self.wram[off as usize],
                0x2100..=0x21FF => return self.read_b(off as u8),
                0x4016 => return self.read_joyser(0),
                0x4017 => return self.read_joyser(1),
                0x4200..=0x421F => return self.read_cpu_reg(off),
                0x4300..=0x437F => {
                    let ch = ((off >> 4) & 7) as usize;
                    return self.dma[ch].read((off & 0xF) as u8).unwrap_or(self.mdr);
                }
                _ => {}
            }
        } else if bank == 0x7E || bank == 0x7F {
            return self.wram[(addr & 0x1FFFF) as usize];
        }
        self.cart.sync(self.clock);
        self.cart.cpu_read(addr).unwrap_or(self.mdr)
    }

    fn write_a(&mut self, addr: u32, v: u8) {
        let bank = addr >> 16;
        let off = (addr & 0xFFFF) as u16;
        if bank & 0x40 == 0 {
            match off {
                0x0000..=0x1FFF => {
                    self.wram[off as usize] = v;
                    return;
                }
                0x2100..=0x21FF => {
                    self.write_b(off as u8, v);
                    return;
                }
                0x4016 => {
                    let latch = v & 1 != 0;
                    if latch {
                        self.joy_shift = [self.pads[0] as u32, self.pads[1] as u32];
                    }
                    self.joy_latch = latch;
                    return;
                }
                0x4200..=0x421F => {
                    self.write_cpu_reg(off, v);
                    return;
                }
                0x4300..=0x437F => {
                    let ch = ((off >> 4) & 7) as usize;
                    self.dma[ch].write((off & 0xF) as u8, v);
                    return;
                }
                _ => {}
            }
        } else if bank == 0x7E || bank == 0x7F {
            self.wram[(addr & 0x1FFFF) as usize] = v;
            return;
        }
        self.cart.sync(self.clock);
        self.cart.cpu_write(addr, v);
    }

    fn read_joyser(&mut self, port: usize) -> u8 {
        let bit = if self.joy_latch {
            (self.pads[port] >> 15) as u8 & 1
        } else {
            let b = ((self.joy_shift[port] >> 15) & 1) as u8;
            // After 16 reads a standard pad returns 1s.
            self.joy_shift[port] = (self.joy_shift[port] << 1) | 1;
            b
        };
        (self.mdr & 0xFC) | bit
    }

    /// B bus ($21xx).
    fn read_b(&mut self, reg: u8) -> u8 {
        match reg {
            0x37 => {
                // SLHV: reading latches the counters (only if WRIO bit 7 is set).
                if self.wrio & 0x80 != 0 {
                    self.latch_counters();
                }
                self.mdr
            }
            0x00..=0x3F => self.ppu.read(reg, self.mdr),
            0x40..=0x7F => {
                self.sync_apu();
                self.apu.cpu_read((reg & 3) as usize)
            }
            0x80 => {
                let v = self.wram[self.wram_addr as usize];
                self.wram_addr = (self.wram_addr + 1) & 0x1FFFF;
                v
            }
            _ => self.mdr,
        }
    }

    fn write_b(&mut self, reg: u8, v: u8) {
        match reg {
            0x00 => {
                self.ppu.write(reg, v);
                // Mid-line: the line was drawn at RENDER_H; re-shade from the beam on.
                if self.h > RENDER_H && self.h < RENDER_H + 4 * 256 {
                    self.ppu.inidisp_mid_line(((self.h - RENDER_H) / 4) as usize);
                }
            }
            0x01..=0x3F => self.ppu.write(reg, v),
            0x40..=0x7F => {
                self.sync_apu();
                self.apu.cpu_write((reg & 3) as usize, v);
            }
            0x80 => {
                self.wram[self.wram_addr as usize] = v;
                self.wram_addr = (self.wram_addr + 1) & 0x1FFFF;
            }
            0x81 => self.wram_addr = (self.wram_addr & 0x1FF00) | v as u32,
            0x82 => self.wram_addr = (self.wram_addr & 0x100FF) | (v as u32) << 8,
            0x83 => self.wram_addr = (self.wram_addr & 0x0FFFF) | ((v as u32 & 1) << 16),
            _ => {}
        }
    }

    fn latch_counters(&mut self) {
        self.latch_counters_at(0);
    }

    /// Latches the H/V counters as they will be `later` clocks from now.
    fn latch_counters_at(&mut self, later: u32) {
        let short = self.line_len < LINE_CLOCKS;
        let (mut h, mut v) = (self.h + later, self.v);
        if h >= self.line_len {
            h -= self.line_len;
            v += 1;
        }
        let dot = h_to_dot(h, short);
        self.ppu.latch_counters(dot, v);
    }

    fn read_cpu_reg(&mut self, off: u16) -> u8 {
        match off {
            0x4210 => {
                let v = (self.rdnmi as u8) << 7 | (self.mdr & 0x70) | 0x02;
                // Like TIMEUP: a read in the first clocks after the flag rises leaves it set.
                if self.clock.saturating_sub(self.rdnmi_clock) >= IRQ_HOLD_CLOCKS {
                    self.rdnmi = false;
                }
                v
            }
            0x4211 => {
                let v = (self.timeup as u8) << 7 | (self.mdr & 0x7F);
                // While the comparator still matches (the first clocks after the flag rises)
                // the read can't clear it: it is set again (test_irq #6-#8).
                if self.clock.saturating_sub(self.timeup_clock) >= IRQ_HOLD_CLOCKS {
                    self.timeup = false;
                }
                v
            }
            0x4212 => {
                let hblank = self.h < 4 || self.h >= dot_to_h(274);
                let busy = self.clock < self.autojoy_until;
                (self.in_vblank as u8) << 7 | (hblank as u8) << 6 | (self.mdr & 0x3E) | busy as u8
            }
            0x4213 => self.wrio,
            0x4214 => self.rddiv as u8,
            0x4215 => (self.rddiv >> 8) as u8,
            0x4216 => self.rdmpy as u8,
            0x4217 => (self.rdmpy >> 8) as u8,
            0x4218..=0x421F => {
                let i = ((off - 0x4218) / 2) as usize;
                let w = self.joy[i];
                if off & 1 == 0 { w as u8 } else { (w >> 8) as u8 }
            }
            _ => self.mdr,
        }
    }

    fn write_cpu_reg(&mut self, off: u16, v: u8) {
        match off {
            0x4200 => {
                let was_nmi = self.nmitimen & 0x80 != 0;
                self.nmitimen = v;
                if !was_nmi && v & 0x80 != 0 && self.rdnmi {
                    // Enabling NMI during V-blank with the flag still set fires it, but the
                    // edge is seen one CPU cycle later: a last-cycle check that begins as this
                    // write ends misses it (byuu's test_nmi #27).
                    self.nmi_edge_delayed = true;
                }
                if v & 0x30 == 0 {
                    self.timeup = false;
                }
                self.recompute_irq_pos();
                self.recheck_virq();
            }
            0x4201 => {
                if self.wrio & 0x80 != 0 && v & 0x80 == 0 {
                    // A write takes effect at the end of its cycle, 4 clocks after the point
                    // reads sample the bus (test_irqb #4: IRQ pushes PCL into $4201).
                    self.latch_counters_at(4);
                }
                self.wrio = v;
            }
            0x4202 => self.wrmpya = v,
            0x4203 => {
                // Clears RDMPY even mid-operation; starts only if idle (the value is ignored
                // otherwise).
                self.rdmpy = 0;
                if self.alu_steps == 0 {
                    self.rddiv = (v as u16) << 8 | self.wrmpya as u16;
                    self.alu_shift = v as u32;
                    self.alu_div = false;
                    self.alu_steps = 8;
                    self.alu_wait = true;
                }
            }
            0x4204 => self.wrdiv = (self.wrdiv & 0xFF00) | v as u16,
            0x4205 => self.wrdiv = (self.wrdiv & 0x00FF) | (v as u16) << 8,
            0x4206 => {
                // Reloads RDMPY from WRDIV even mid-operation; starts only if idle.
                if self.alu_steps != 0 && self.alu_div {
                    self.alu_reload = true;
                } else {
                    self.rdmpy = self.wrdiv;
                }
                if self.alu_steps == 0 {
                    self.alu_shift = (v as u32) << 15;
                    self.alu_div = true;
                    self.alu_steps = 16;
                    self.alu_wait = true;
                }
            }
            0x4207 => {
                self.htime = (self.htime & 0x100) | v as u16;
                self.recompute_irq_pos();
            }
            0x4208 => {
                self.htime = (self.htime & 0xFF) | ((v as u16 & 1) << 8);
                self.recompute_irq_pos();
            }
            0x4209 => self.vtime = (self.vtime & 0x100) | v as u16,
            0x420A => self.vtime = (self.vtime & 0xFF) | ((v as u16 & 1) << 8),
            0x420B => {
                self.mdmaen = v;
                if v != 0 {
                    self.dma_pending = 1;
                }
            }
            0x420C => self.hdmaen = v,
            0x420D => self.fastrom = v & 1 != 0,
            _ => {}
        }
    }

    fn auto_joypad(&mut self) {
        self.joy = [self.pads[0], self.pads[1], self.pads[2], self.pads[3]];
        // The serial ports are left as if 16 bits had been clocked out.
        self.joy_shift = [0xFFFF_FFFF, 0xFFFF_FFFF];
        self.autojoy_until = self.clock + AUTOJOY_CLOCKS;
    }

    // ---- DMA ---------------------------------------------------------------------------

    /// A-bus access for DMA: the DMA controller can't reach the B bus or its own registers
    /// through the A bus.
    fn dma_read_a(&mut self, addr: u32) -> u8 {
        let off = addr & 0xFFFF;
        if addr & 0x40_0000 == 0 && ((0x2100..=0x21FF).contains(&off) || (0x4300..=0x437F).contains(&off)) {
            return self.mdr;
        }
        self.read_a(addr)
    }

    fn dma_write_a(&mut self, addr: u32, v: u8) {
        let off = addr & 0xFFFF;
        if addr & 0x40_0000 == 0 && ((0x2100..=0x21FF).contains(&off) || (0x4300..=0x437F).contains(&off)) {
            return;
        }
        self.write_a(addr, v);
    }

    fn dma_byte(&mut self, ch: usize, a_addr: u32, b_reg: u8) {
        let bank = a_addr >> 16;
        let a_is_wram = bank == 0x7E || bank == 0x7F || (bank & 0x40 == 0 && a_addr & 0xFFFF < 0x2000);
        if b_reg == 0x80 && a_is_wram {
            // WRAM can't be both ends of a transfer: the $2180 side does nothing (no access, no
            // address step). WRAM -> $2180 writes nothing; $2180 -> WRAM writes $00 (byuu's
            // test_dmavalid and its hardware .srm).
            if self.dma[ch].b_to_a() {
                self.dma_write_a(a_addr, 0x00);
            } else {
                self.mdr = self.dma_read_a(a_addr);
            }
            return;
        }
        if self.dma[ch].b_to_a() {
            let v = self.read_b(b_reg);
            self.dma_write_a(a_addr, v);
            self.mdr = v;
        } else {
            let v = self.dma_read_a(a_addr);
            self.write_b(b_reg, v);
            self.mdr = v;
        }
    }

    /// Runs the general-purpose DMA requested by $420B. The CPU is halted throughout.
    fn run_dma(&mut self) {
        self.dma_pending = 0;
        // 8 clocks of overhead (the caller aligned to the DMA clock).
        self.advance(8);
        for ch in 0..8 {
            if self.mdmaen & (1 << ch) == 0 {
                continue;
            }
            self.advance(8);
            let pattern = dma::pattern(self.dma[ch].dmap);
            let step = self.dma[ch].step();
            let mut i = 0usize;
            loop {
                let c = &self.dma[ch];
                let a_addr = (c.a1b as u32) << 16 | c.a1t as u32;
                let b_reg = c.bbad.wrapping_add(pattern[i % pattern.len()]);
                // The cartridge sees which DMA channel's read this is (the S-DD1 decompresses
                // in the DMA path; HDMA reads inside `advance` stay ordinary).
                self.cart.coproc.set_dma(Some(ch as u8));
                self.dma_byte(ch, a_addr, b_reg);
                self.cart.coproc.set_dma(None);
                self.advance(8);
                let c = &mut self.dma[ch];
                c.a1t = c.a1t.wrapping_add(step as u16);
                c.das = c.das.wrapping_sub(1);
                i += 1;
                if c.das == 0 {
                    break;
                }
                // HDMA (run inside `advance`) preempts DMA, and an HDMA init or transfer on
                // this same channel kills the DMA where it stands (byuu's test_dma #1-#2).
                if self.mdmaen & (1 << ch) == 0 {
                    break;
                }
            }
            self.cart.coproc.dma_end(ch as u8);
            self.mdmaen &= !(1 << ch);
        }
        self.mdmaen = 0;
    }

    // ---- HDMA --------------------------------------------------------------------------

    fn hdma_init(&mut self) {
        // Every channel is live again for the new frame with its transfer flag cleared; one
        // enabled mid-frame without an init runs from whatever its registers hold (test_hdma
        // #2, test_hdmatiming #3: the first run after init doesn't transfer).
        for c in self.dma.iter_mut() {
            c.hdma_terminated = false;
            c.hdma_do_transfer = false;
        }
        if self.hdmaen == 0 {
            return;
        }
        self.stall(18);
        for ch in 0..8 {
            if self.hdmaen & (1 << ch) == 0 {
                continue;
            }
            // Init cancels a DMA on the same channel.
            self.mdmaen &= !(1 << ch);
            self.dma[ch].a2a = self.dma[ch].a1t;
            // Each channel's 8 clocks, as in the transfer phase (test_hdma #1: the first
            // OPHCT latch after an init with one indirect channel reads $38).
            self.stall(8);
            self.hdma_load_entry(ch);
        }
    }

    /// Loads the next line-count byte (and indirect address) of a channel's table.
    fn hdma_load_entry(&mut self, ch: usize) {
        let bank = (self.dma[ch].a1b as u32) << 16;
        let a = self.dma[ch].a2a;
        // The line-count fetch adds no time of its own (test_hdmatiming: a line load costs
        // nothing beyond the channel's 8 clocks; an indirect address load adds 16).
        let ntrl = self.read_a(bank | a as u32);
        let c = &mut self.dma[ch];
        c.a2a = a.wrapping_add(1);
        c.ntrl = ntrl;
        c.hdma_terminated = ntrl == 0;
        c.hdma_do_transfer = true;
        if c.indirect() {
            let a = self.dma[ch].a2a;
            if ntrl != 0 {
                let lo = self.read_a(bank | a as u32);
                let hi = self.read_a(bank | a.wrapping_add(1) as u32);
                self.stall(16);
                let c = &mut self.dma[ch];
                c.das = u16::from_le_bytes([lo, hi]);
                c.a2a = a.wrapping_add(2);
            } else {
                // A terminating entry still fetches one byte, into DAS high, with DAS low
                // cleared (byuu's test_hdma #1: DAS = $AA00, A2A = start + 2, 8 more clocks).
                let hi = self.read_a(bank | a as u32);
                self.stall(8);
                let c = &mut self.dma[ch];
                c.das = (hi as u16) << 8;
                c.a2a = a.wrapping_add(1);
            }
        }
    }

    fn hdma_transfer(&mut self) {
        let active = self.hdmaen;
        if active == 0 || self.dma.iter().enumerate().all(|(i, c)| active & (1 << i) == 0 || c.hdma_terminated) {
            return;
        }
        self.stall(18);
        // All channels transfer first, then all reload their line counters (test_hdmatiming:
        // the two phases aren't interleaved per channel).
        let live: Vec<usize> = (0..8).filter(|&ch| active & (1 << ch) != 0 && !self.dma[ch].hdma_terminated).collect();
        for &ch in &live {
            self.mdmaen &= !(1 << ch);
            self.stall(8);
            if self.dma[ch].hdma_do_transfer {
                let pattern = dma::pattern(self.dma[ch].dmap);
                for &off in pattern {
                    let c = &self.dma[ch];
                    let b_reg = c.bbad.wrapping_add(off);
                    let a_addr = if c.indirect() {
                        (c.dasb as u32) << 16 | c.das as u32
                    } else {
                        (c.a1b as u32) << 16 | c.a2a as u32
                    };
                    self.dma_byte(ch, a_addr, b_reg);
                    self.stall(8);
                    let c = &mut self.dma[ch];
                    if c.indirect() {
                        c.das = c.das.wrapping_add(1);
                    } else {
                        c.a2a = c.a2a.wrapping_add(1);
                    }
                }
            }
        }
        for &ch in &live {
            let c = &mut self.dma[ch];
            c.ntrl = c.ntrl.wrapping_sub(1);
            c.hdma_do_transfer = c.ntrl & 0x80 != 0;
            if c.ntrl & 0x7F == 0 {
                self.hdma_load_entry(ch);
            }
        }
    }

    // ---- per-access bookkeeping -------------------------------------------------------

    #[inline]
    fn cpu_cycle(&mut self, clocks: u32) {
        if self.nmi_edge_delayed {
            self.nmi_edge_delayed = false;
            self.nmi_edge = true;
        }
        match self.dma_pending {
            0 => {}
            1 => self.dma_pending = 2,
            _ => {
                // The DMA controller takes the bus at a CPU cycle edge, aligned to its 8-clock
                // counter; afterwards the CPU resumes only on a boundary of the cycle it was
                // about to run: the time spent is rounded up to a whole number of that cycle's
                // length (byuu's test_hdma #1 calibrates on the resulting phase).
                let start = self.clock;
                self.advance(((8 - self.clock % 8) % 8) as u32);
                self.run_dma();
                let spent = (self.clock - start) as u32;
                self.advance((clocks - spent % clocks) % clocks);
            }
        }
        self.advance(clocks);
        self.alu_step();
    }
}

impl CpuBus for Bus {
    #[inline]
    fn read(&mut self, addr: u32) -> u8 {
        self.cpu_cycle(access_clocks(addr, self.fastrom));
        let v = self.read_a(addr);
        self.mdr = v;
        v
    }

    #[inline]
    fn write(&mut self, addr: u32, value: u8) {
        self.cpu_cycle(access_clocks(addr, self.fastrom));
        self.mdr = value;
        self.write_a(addr, value);
    }

    #[inline]
    fn idle(&mut self) {
        self.cpu_cycle(IO_CLOCKS);
    }

    /// An internal cycle still drives the address, and a B-bus address strobes /PARD: a B-bus
    /// register with a read side effect (WMDATA's increment, SLHV's latch) sees a read. Six
    /// clocks either way. test_irqb #5 (code running from $217F) needs it.
    fn idle_at(&mut self, addr: u32) {
        self.cpu_cycle(IO_CLOCKS);
        let off = addr & 0xFFFF;
        if addr & 0x40_0000 == 0 && (0x2100..=0x21FF).contains(&off) {
            self.read_b(off as u8);
        }
    }

    fn last_cycle(&mut self) {
        if self.nmi_edge {
            self.nmi_edge = false;
            self.nmi_latched = true;
        }
        self.irq_latched = (self.timeup && self.nmitimen & 0x30 != 0) || self.cart.coproc.irq();
    }

    fn take_nmi(&mut self) -> bool {
        std::mem::take(&mut self.nmi_latched)
    }

    fn irq_pending(&mut self) -> bool {
        self.irq_latched
    }
}

