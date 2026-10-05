//! The APU: the S-SMP (SPC700 CPU, 64 KiB ARAM, three timers, the four CPU ports) and the
//! S-DSP, on their own 24.576 MHz oscillator.
//!
//! Time is counted in SMP cycles (1.024 MHz). The main CPU's side runs the APU lazily:
//! [`Apu::run_until`] catches it up to a target cycle before a port access and at the end of
//! each frame. Every SMP bus cycle advances the timers; every 32nd produces a DSP sample.

pub mod dsp;
pub mod ipl;
pub mod smp;
#[cfg(test)]
mod tests;

use dsp::Dsp;
use smp::{Smp, SmpBus};

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct Timer {
    enabled: bool,
    /// $FA-$FC: divider (0 = 256).
    target: u8,
    /// Internal divider count.
    stage: u8,
    /// 4-bit output counter ($FD-$FF).
    out: u8,
}

impl Timer {
    fn tick(&mut self) {
        if !self.enabled {
            return;
        }
        self.stage = self.stage.wrapping_add(1);
        if self.stage == self.target {
            self.stage = 0;
            self.out = (self.out + 1) & 0x0F;
        }
    }
}

/// Everything the SMP addresses, plus the DSP it clocks.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct ApuBus {
    aram: Vec<u8>,
    dsp: Dsp,
    dsp_addr: u8,
    /// $F0 TEST: bit 3 set and bit 0 clear let the timers run, bit 1 enables RAM writes.
    test: u8,
    /// $F1.
    control: u8,
    /// CPU -> SMP ($2140-$2143 writes, read at $F4-$F7).
    input: [u8; 4],
    /// SMP -> CPU ($F4-$F7 writes, read at $2140-$2143).
    output: [u8; 4],
    /// $F8/$F9: two general-purpose registers (the S-SMP's unconnected P4/P5 ports). They
    /// are not the RAM underneath, which the DSP can write (blargg "$F0-$FF are not ram").
    aux: [u8; 2],
    timers: [Timer; 3],
    cycles: u64,
    samples: Vec<i16>,
}

impl ApuBus {
    /// One SMP cycle: a DSP step, and the timers' 64 kHz / 8 kHz stages, which the chip
    /// clocks from the same divider as the DSP (fullsnes: at DSP steps 0 and 16).
    #[inline]
    fn tick(&mut self) {
        let c = self.cycles;
        if c & 15 == 0 && self.test & 0x09 == 0x08 {
            self.timers[2].tick();
            if c & 127 == 0 {
                self.timers[0].tick();
                self.timers[1].tick();
            }
        }
        self.dsp.step(&mut self.aram);
        if let Some((l, r)) = self.dsp.sample_ready.take() {
            // Nobody draining (a headless run): keep the newest 4 seconds.
            if self.samples.len() >= MAX_QUEUED_SAMPLES {
                self.samples.drain(..MAX_QUEUED_SAMPLES / 2);
            }
            self.samples.push(l);
            self.samples.push(r);
        }
        self.cycles = c + 1;
    }

    fn read_io(&mut self, addr: u16) -> u8 {
        match addr {
            0xF2 => self.dsp_addr,
            0xF3 => self.dsp.read(self.dsp_addr),
            0xF4..=0xF7 => self.input[(addr - 0xF4) as usize],
            0xF8 | 0xF9 => self.aux[(addr - 0xF8) as usize],
            0xFD..=0xFF => {
                let t = &mut self.timers[(addr - 0xFD) as usize];
                let v = t.out;
                t.out = 0;
                v
            }
            // $F0, $F1 and $FA-$FC are write-only.
            _ => 0,
        }
    }

    fn write_io(&mut self, addr: u16, v: u8) {
        match addr {
            0xF0 => self.test = v,
            0xF1 => {
                for (i, t) in self.timers.iter_mut().enumerate() {
                    let on = v & (1 << i) != 0;
                    if on && !t.enabled {
                        t.stage = 0;
                        t.out = 0;
                    }
                    t.enabled = on;
                }
                if v & 0x10 != 0 {
                    self.input[0] = 0;
                    self.input[1] = 0;
                }
                if v & 0x20 != 0 {
                    self.input[2] = 0;
                    self.input[3] = 0;
                }
                self.control = v;
            }
            0xF2 => self.dsp_addr = v,
            0xF3 => self.dsp.write(self.dsp_addr, v),
            0xF4..=0xF7 => self.output[(addr - 0xF4) as usize] = v,
            0xF8 | 0xF9 => self.aux[(addr - 0xF8) as usize] = v,
            0xFA..=0xFC => self.timers[(addr - 0xFA) as usize].target = v,
            _ => {}
        }
    }
}

impl SmpBus for ApuBus {
    fn read(&mut self, addr: u16) -> u8 {
        self.tick();
        if (0xF0..=0xFF).contains(&addr) {
            return self.read_io(addr);
        }
        if addr >= 0xFFC0 && self.control & 0x80 != 0 {
            return ipl::IPL[(addr - 0xFFC0) as usize];
        }
        self.aram[addr as usize]
    }

    fn write(&mut self, addr: u16, v: u8) {
        self.tick();
        if (0xF0..=0xFF).contains(&addr) {
            self.write_io(addr, v);
        }
        // Writes reach the RAM under the I/O ports and under the IPL ROM too, unless TEST
        // bit 1 write-protects it.
        if self.test & 0x02 != 0 {
            self.aram[addr as usize] = v;
        }
    }

    fn idle(&mut self) {
        self.tick();
    }
}

/// Queued output samples kept when nobody drains them: 4 s of 32 kHz stereo.
const MAX_QUEUED_SAMPLES: usize = 32_000 * 2 * 4;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Apu {
    smp: Smp,
    bus: ApuBus,
}

impl Default for Apu {
    fn default() -> Self {
        Apu::new()
    }
}

impl Apu {
    pub fn new() -> Apu {
        let mut apu = Apu {
            smp: Smp::new(),
            bus: ApuBus {
                aram: vec![0; 0x10000],
                dsp: Dsp::new(),
                dsp_addr: 0,
                test: 0x0A,
                control: 0xB0,
                input: [0; 4],
                output: [0; 4],
                aux: [0; 2],
                timers: Default::default(),
                cycles: 0,
                samples: Vec::new(),
            },
        };
        apu.reset();
        apu
    }

    /// Reset: ports cleared, timers off, the IPL ROM mapped, the SMP at the reset vector.
    pub fn reset(&mut self) {
        let b = &mut self.bus;
        b.test = 0x0A;
        b.control = 0xB0;
        b.input = [0; 4];
        b.output = [0; 4];
        b.timers = Default::default();
        b.dsp_addr = 0;
        b.dsp.reset();
        b.cycles = 0;
        b.samples.clear();
        self.smp.reset(&mut self.bus);
    }

    /// $2140+port as read by the main CPU.
    pub fn cpu_read(&mut self, port: usize) -> u8 {
        self.bus.output[port & 3]
    }

    /// $2140+port as written by the main CPU.
    pub fn cpu_write(&mut self, port: usize, v: u8) {
        self.bus.input[port & 3] = v;
    }

    /// Runs until at least `smp_cycle` SMP cycles have elapsed since reset.
    pub fn run_until(&mut self, smp_cycle: u64) {
        while self.bus.cycles < smp_cycle {
            self.smp.step(&mut self.bus);
        }
    }

    pub fn cycles(&self) -> u64 {
        self.bus.cycles
    }

    /// Appends the 32 kHz stereo samples produced since the last call (interleaved L, R).
    pub fn drain_samples(&mut self, out: &mut Vec<i16>) {
        out.append(&mut self.bus.samples);
    }

    pub fn aram(&self) -> &[u8] {
        &self.bus.aram
    }

    pub fn aram_mut(&mut self) -> &mut [u8] {
        &mut self.bus.aram
    }

    pub fn smp(&self) -> &Smp {
        &self.smp
    }

    /// Debugging: a voice's envelope phase, level and hidden level.
    pub fn voice_debug(&self, v: usize) -> (u8, i32, i32) {
        self.bus.dsp.voice_debug(v)
    }

    pub fn dsp_read(&self, addr: u8) -> u8 {
        self.bus.dsp.read(addr)
    }
}
