//! Stand-in for the APU until the SPC700 / S-DSP land: the IPL's $AA/$BB greeting, then
//! ports that echo what the CPU writes (enough for most upload loops to fall through).
//! Same interface as `apu::Apu`.

pub struct Apu {
    out: [u8; 4],
    cycles: u64,
}

impl Default for Apu {
    fn default() -> Self {
        Apu::new()
    }
}

impl Apu {
    pub fn new() -> Apu {
        Apu { out: [0xAA, 0xBB, 0, 0], cycles: 0 }
    }
    pub fn reset(&mut self) {
        *self = Apu::new();
    }
    pub fn cpu_read(&mut self, port: usize) -> u8 {
        self.out[port]
    }
    pub fn cpu_write(&mut self, port: usize, v: u8) {
        self.out[port] = v;
    }
    pub fn run_until(&mut self, smp_cycle: u64) {
        self.cycles = smp_cycle;
    }
    pub fn cycles(&self) -> u64 {
        self.cycles
    }
    pub fn drain_samples(&mut self, _out: &mut Vec<i16>) {}
}
