//! The S-DSP: eight BRR voices, envelopes, noise, pitch modulation, echo with its FIR filter,
//! and the mixer. [`Dsp::step`] runs one of the 32 steps (one SMP cycle each) that make a
//! 32 kHz stereo sample, so register writes land at the step the hardware reads them.
//!
//! Every formula follows fullsnes ("SNES APU DSP BRR Samples / Pitch / ADSR/Gain / Volume /
//! Control / Echo Registers"). Sample values inside the voice path are 15-bit, as on the chip.
//! The chip's final post-amp phase inversion (XOR FFFFh) is left out: it is inaudible and
//! keeps the output's sign matching the volumes.

/// Register offsets.
mod reg {
    pub const VOLL: usize = 0x0;
    pub const PITCHL: usize = 0x2;
    pub const PITCHH: usize = 0x3;
    pub const SRCN: usize = 0x4;
    pub const ADSR1: usize = 0x5;
    pub const ADSR2: usize = 0x6;
    pub const GAIN: usize = 0x7;
    pub const ENVX: usize = 0x8;
    pub const OUTX: usize = 0x9;
    pub const MVOLL: usize = 0x0C;
    pub const EVOLL: usize = 0x2C;
    pub const KON: usize = 0x4C;
    pub const KOFF: usize = 0x5C;
    pub const FLG: usize = 0x6C;
    pub const ENDX: usize = 0x7C;
    pub const EFB: usize = 0x0D;
    pub const PMON: usize = 0x2D;
    pub const NON: usize = 0x3D;
    pub const EON: usize = 0x4D;
    pub const DIR: usize = 0x5D;
    pub const ESA: usize = 0x6D;
    pub const EDL: usize = 0x7D;
    pub const FIR: usize = 0x0F;
}

/// The 512-entry Gaussian interpolation table (fullsnes "4-Point Gaussian Interpolation").
#[rustfmt::skip]
const GAUSS: [i32; 512] = [
    0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,0x000,
    0x001,0x001,0x001,0x001,0x001,0x001,0x001,0x001,0x001,0x001,0x001,0x002,0x002,0x002,0x002,0x002,
    0x002,0x002,0x003,0x003,0x003,0x003,0x003,0x004,0x004,0x004,0x004,0x004,0x005,0x005,0x005,0x005,
    0x006,0x006,0x006,0x006,0x007,0x007,0x007,0x008,0x008,0x008,0x009,0x009,0x009,0x00A,0x00A,0x00A,
    0x00B,0x00B,0x00B,0x00C,0x00C,0x00D,0x00D,0x00E,0x00E,0x00F,0x00F,0x00F,0x010,0x010,0x011,0x011,
    0x012,0x013,0x013,0x014,0x014,0x015,0x015,0x016,0x017,0x017,0x018,0x018,0x019,0x01A,0x01B,0x01B,
    0x01C,0x01D,0x01D,0x01E,0x01F,0x020,0x020,0x021,0x022,0x023,0x024,0x024,0x025,0x026,0x027,0x028,
    0x029,0x02A,0x02B,0x02C,0x02D,0x02E,0x02F,0x030,0x031,0x032,0x033,0x034,0x035,0x036,0x037,0x038,
    0x03A,0x03B,0x03C,0x03D,0x03E,0x040,0x041,0x042,0x043,0x045,0x046,0x047,0x049,0x04A,0x04C,0x04D,
    0x04E,0x050,0x051,0x053,0x054,0x056,0x057,0x059,0x05A,0x05C,0x05E,0x05F,0x061,0x063,0x064,0x066,
    0x068,0x06A,0x06B,0x06D,0x06F,0x071,0x073,0x075,0x076,0x078,0x07A,0x07C,0x07E,0x080,0x082,0x084,
    0x086,0x089,0x08B,0x08D,0x08F,0x091,0x093,0x096,0x098,0x09A,0x09C,0x09F,0x0A1,0x0A3,0x0A6,0x0A8,
    0x0AB,0x0AD,0x0AF,0x0B2,0x0B4,0x0B7,0x0BA,0x0BC,0x0BF,0x0C1,0x0C4,0x0C7,0x0C9,0x0CC,0x0CF,0x0D2,
    0x0D4,0x0D7,0x0DA,0x0DD,0x0E0,0x0E3,0x0E6,0x0E9,0x0EC,0x0EF,0x0F2,0x0F5,0x0F8,0x0FB,0x0FE,0x101,
    0x104,0x107,0x10B,0x10E,0x111,0x114,0x118,0x11B,0x11E,0x122,0x125,0x129,0x12C,0x130,0x133,0x137,
    0x13A,0x13E,0x141,0x145,0x148,0x14C,0x150,0x153,0x157,0x15B,0x15F,0x162,0x166,0x16A,0x16E,0x172,
    0x176,0x17A,0x17D,0x181,0x185,0x189,0x18D,0x191,0x195,0x19A,0x19E,0x1A2,0x1A6,0x1AA,0x1AE,0x1B2,
    0x1B7,0x1BB,0x1BF,0x1C3,0x1C8,0x1CC,0x1D0,0x1D5,0x1D9,0x1DD,0x1E2,0x1E6,0x1EB,0x1EF,0x1F3,0x1F8,
    0x1FC,0x201,0x205,0x20A,0x20F,0x213,0x218,0x21C,0x221,0x226,0x22A,0x22F,0x233,0x238,0x23D,0x241,
    0x246,0x24B,0x250,0x254,0x259,0x25E,0x263,0x267,0x26C,0x271,0x276,0x27B,0x280,0x284,0x289,0x28E,
    0x293,0x298,0x29D,0x2A2,0x2A6,0x2AB,0x2B0,0x2B5,0x2BA,0x2BF,0x2C4,0x2C9,0x2CE,0x2D3,0x2D8,0x2DC,
    0x2E1,0x2E6,0x2EB,0x2F0,0x2F5,0x2FA,0x2FF,0x304,0x309,0x30E,0x313,0x318,0x31D,0x322,0x326,0x32B,
    0x330,0x335,0x33A,0x33F,0x344,0x349,0x34E,0x353,0x357,0x35C,0x361,0x366,0x36B,0x370,0x374,0x379,
    0x37E,0x383,0x388,0x38C,0x391,0x396,0x39B,0x39F,0x3A4,0x3A9,0x3AD,0x3B2,0x3B7,0x3BB,0x3C0,0x3C5,
    0x3C9,0x3CE,0x3D2,0x3D7,0x3DC,0x3E0,0x3E5,0x3E9,0x3ED,0x3F2,0x3F6,0x3FB,0x3FF,0x403,0x408,0x40C,
    0x410,0x415,0x419,0x41D,0x421,0x425,0x42A,0x42E,0x432,0x436,0x43A,0x43E,0x442,0x446,0x44A,0x44E,
    0x452,0x455,0x459,0x45D,0x461,0x465,0x468,0x46C,0x470,0x473,0x477,0x47A,0x47E,0x481,0x485,0x488,
    0x48C,0x48F,0x492,0x496,0x499,0x49C,0x49F,0x4A2,0x4A6,0x4A9,0x4AC,0x4AF,0x4B2,0x4B5,0x4B7,0x4BA,
    0x4BD,0x4C0,0x4C3,0x4C5,0x4C8,0x4CB,0x4CD,0x4D0,0x4D2,0x4D5,0x4D7,0x4D9,0x4DC,0x4DE,0x4E0,0x4E3,
    0x4E5,0x4E7,0x4E9,0x4EB,0x4ED,0x4EF,0x4F1,0x4F3,0x4F5,0x4F6,0x4F8,0x4FA,0x4FB,0x4FD,0x4FF,0x500,
    0x502,0x503,0x504,0x506,0x507,0x508,0x50A,0x50B,0x50C,0x50D,0x50E,0x50F,0x510,0x511,0x511,0x512,
    0x513,0x514,0x514,0x515,0x516,0x516,0x517,0x517,0x517,0x518,0x518,0x518,0x518,0x518,0x519,0x519,
];

/// Samples between steps for each 5-bit rate (fullsnes "ADSR/Gain (and Noise) Rates").
const RATE_PERIOD: [u32; 32] = [
    0, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40, 32,
    24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1,
];

/// Phase of each rate against the shared counter. The periods are 1, 3 or 5 times a power of
/// two, driven from shared 32/16/8 kHz... dividers, so the three families fire at different
/// offsets of the global counter.
const RATE_OFFSET: [u32; 32] = [
    0, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0,
    1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0,
];

/// The shared rate counter runs down from this value and wraps.
const COUNTER_RANGE: u32 = 0x7800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
enum EnvMode {
    Release,
    Attack,
    Decay,
    Sustain,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Voice {
    /// Ring of the last 12 decoded 15-bit samples; BRR decodes 4 at a time into it.
    pub(super) buf: [i16; 12],
    /// Where the next 4 decoded samples go (0, 4 or 8).
    buf_pos: usize,
    /// Pitch counter: bits 14-12 pick the sample, 11-4 the Gaussian index (max $7FFF).
    interp_pos: u32,
    /// The BRR block being played, and the offset of its next data byte (1, 3, 5, 7).
    brr_addr: u16,
    brr_offset: u16,
    /// Samples left in the key-on sequence (5 after KON).
    kon_delay: u8,
    mode: EnvMode,
    /// 11-bit envelope level.
    env: i32,
    /// The level GAIN bent-increase compares against: the last computed level, clipped to
    /// 11 bits, which can differ from `env` after a negative result.
    hidden_env: i32,
    /// ENVX as it will be written at this voice's V9.
    t_envx_out: u8,
    /// SRCN as read at V1.
    srcn: u8,
}

impl Voice {
    fn new() -> Voice {
        Voice {
            buf: [0; 12],
            buf_pos: 0,
            interp_pos: 0,
            brr_addr: 0,
            brr_offset: 1,
            kon_delay: 0,
            mode: EnvMode::Release,
            env: 0,
            hidden_env: 0,
            t_envx_out: 0,
            srcn: 0,
        }
    }
}

/// The S-DSP, stepped once per SMP cycle: 32 steps make one output sample.
///
/// The step schedule follows the fullsnes "SNES APU Low Level Timings" chart (whose T numbers
/// are these steps plus one). Each voice's work is split into phases V1-V9:
///
/// - V1 SRCN read: the DIR table entry address is formed
/// - V2 DIR entry (start address on key-on, else loop address), ADSR1, PITCHL
/// - V3 PITCHH, the BRR header and data byte, PMON, ADSR2/GAIN, FLG.7, the output sample,
///   the envelope, BRR decoding and the pitch counter (split into V3a/V3b/V3c for voice 0,
///   whose V3 straddles the echo steps)
/// - V4 the left mix (VOLL), V5 the right mix (VOLR) and the ENDX flag, V6 OUTX latched,
///   V7 ENDX written, V8 OUTX written, V9 ENVX written
///
/// Echo and global work happens at steps 22-30.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Dsp {
    regs: Vec<u8>,
    pub(super) voices: [Voice; 8],
    /// Step within the sample, 0-31.
    step: u8,
    /// The envelope/noise rate counter.
    counter: u32,
    /// Noise LFSR, 15 bits.
    noise: i32,
    /// KON bits written since they were last taken.
    new_kon: u8,
    /// KON/KOFF are acted on every other sample.
    every_other_sample: bool,
    kon: u8,
    t_koff: u8,
    // Values latched by one step for a later one.
    t_pmon: u8,
    t_non: u8,
    t_eon: u8,
    t_dir: u8,
    t_esa: u8,
    t_echo_enabled: bool,
    t_brr_next_addr: u16,
    t_adsr0: u8,
    t_brr_header: u8,
    t_brr_byte: u8,
    t_pitch: u32,
    /// The current voice's output after the envelope (16-bit, bit 0 clear); PMON's input
    /// for the next voice.
    t_output: i32,
    t_looped: u8,
    /// V3 found the voice needs 4 more samples; V4 decodes them.
    t_decode: bool,
    endx_buf: u8,
    envx_buf: u8,
    outx_buf: u8,
    t_main_out: [i32; 2],
    t_echo_out: [i32; 2],
    t_echo_in: [i32; 2],
    // Echo.
    t_echo_ptr: u16,
    echo_offset: u32,
    echo_length: u32,
    echo_hist: [[i32; 2]; 8],
    echo_hist_pos: usize,
    /// The output sample being built, and the finished one.
    out: [i32; 2],
    pub(super) sample_ready: Option<(i16, i16)>,
}

impl Default for Dsp {
    fn default() -> Self {
        Dsp::new()
    }
}

#[inline]
fn clamp16(v: i32) -> i32 {
    v.clamp(-0x8000, 0x7FFF)
}

impl Dsp {
    pub fn new() -> Dsp {
        let mut d = Dsp {
            regs: vec![0; 128],
            voices: std::array::from_fn(|_| Voice::new()),
            step: 0,
            counter: 0,
            noise: 0x4000,
            new_kon: 0,
            every_other_sample: true,
            kon: 0,
            t_koff: 0,
            t_pmon: 0,
            t_non: 0,
            t_eon: 0,
            t_dir: 0,
            t_esa: 0,
            t_echo_enabled: false,
            t_brr_next_addr: 0,
            t_adsr0: 0,
            t_brr_header: 0,
            t_brr_byte: 0,
            t_pitch: 0,
            t_output: 0,
            t_looped: 0,
            t_decode: false,
            endx_buf: 0,
            envx_buf: 0,
            outx_buf: 0,
            t_main_out: [0; 2],
            t_echo_out: [0; 2],
            t_echo_in: [0; 2],
            t_echo_ptr: 0,
            echo_offset: 0,
            echo_length: 0,
            echo_hist: [[0; 2]; 8],
            echo_hist_pos: 0,
            out: [0; 2],
            sample_ready: None,
        };
        d.reset();
        d
    }

    pub fn reset(&mut self) {
        self.regs[reg::FLG] = 0xE0;
        self.regs[reg::ENDX] = 0;
        for v in &mut self.voices {
            *v = Voice::new();
        }
        self.step = 0;
        self.counter = 0;
        self.noise = 0x4000;
        self.new_kon = 0;
        self.every_other_sample = true;
        self.kon = 0;
        self.echo_offset = 0;
        self.echo_length = 0;
        self.echo_hist = [[0; 2]; 8];
        self.echo_hist_pos = 0;
        self.sample_ready = None;
    }

    pub fn read(&self, addr: u8) -> u8 {
        self.regs[addr as usize & 0x7F]
    }

    pub fn write(&mut self, addr: u8, v: u8) {
        let a = addr as usize;
        if a >= 0x80 {
            return; // $80-$FF are read-only mirrors
        }
        self.regs[a] = v;
        match a {
            reg::ENDX => {
                // Any write acknowledges every flag, and the pending copy with it.
                self.endx_buf = 0;
                self.regs[a] = 0;
            }
            reg::KON => self.new_kon = v,
            _ if a & 0x0F == reg::ENVX => self.envx_buf = v,
            _ if a & 0x0F == reg::OUTX => self.outx_buf = v,
            _ => {}
        }
    }

    /// Debugging: a voice's envelope phase (0 release, 1 attack, 2 decay, 3 sustain), level
    /// and hidden level.
    pub fn voice_debug(&self, v: usize) -> (u8, i32, i32) {
        let voice = &self.voices[v & 7];
        (voice.mode as u8, voice.env, voice.hidden_env)
    }

    #[inline]
    fn vreg(&self, v: usize, r: usize) -> u8 {
        self.regs[v << 4 | r]
    }

    fn rate_fires(&self, rate: u32) -> bool {
        let rate = rate as usize & 0x1F;
        if rate == 0 {
            return false;
        }
        (self.counter + RATE_OFFSET[rate]).is_multiple_of(RATE_PERIOD[rate])
    }

    /// One step (one SMP cycle). After step 31 the finished stereo sample is in
    /// `sample_ready`.
    pub fn step(&mut self, ram: &mut [u8]) {
        match self.step {
            0 => {
                self.v5(0);
                self.v2(1, ram);
            }
            1 => {
                self.v6(0);
                self.v3(1, ram);
            }
            // Steps 2-19: voice k's V7, voice k+1's V4 and voice k+3's V1 (then V8/V5/V2,
            // then V9/V6/V3) in a repeating pattern of three.
            2..=19 => {
                let k = (self.step as usize - 2) / 3;
                match (self.step - 2) % 3 {
                    0 => {
                        self.v7(k);
                        self.v4(k + 1, ram);
                        self.v1((k + 3) & 7);
                    }
                    1 => {
                        self.v8(k);
                        self.v5(k + 1);
                        self.v2(k + 2, ram);
                    }
                    _ => {
                        self.v9(k);
                        self.v6(k + 1);
                        self.v3(k + 2, ram);
                    }
                }
            }
            20 => {
                self.v7(6);
                self.v4(7, ram);
                self.v1(1);
            }
            21 => {
                self.v8(6);
                self.v5(7);
                self.v2(0, ram);
            }
            22 => {
                self.v3a(0);
                self.v9(6);
                self.v6(7);
                self.echo22(ram);
            }
            23 => {
                self.v7(7);
                self.echo23(ram);
            }
            24 => {
                self.v8(7);
                self.echo24();
            }
            25 => {
                self.v3b(0, ram);
                self.v9(7);
                self.echo25();
            }
            26 => self.echo26(),
            27 => {
                self.misc27();
                self.echo27();
            }
            28 => {
                self.misc28();
                self.echo28();
            }
            29 => {
                self.misc29();
                self.echo29(ram);
            }
            30 => {
                self.misc30();
                self.v3c(0);
                self.echo30(ram);
            }
            _ => {
                self.v4(0, ram);
                self.v1(2);
            }
        }
        self.step = (self.step + 1) & 31;
    }

    // ---- voices ------------------------------------------------------------------------

    /// SRCN is read four steps (and one other voice's V1) ahead of V2, so it is latched per
    /// voice (blargg "V1 srcn.start/loop").
    fn v1(&mut self, v: usize) {
        self.voices[v].srcn = self.vreg(v, reg::SRCN);
    }

    fn v2(&mut self, v: usize, ram: &[u8]) {
        // Key-on reads the start address, otherwise the loop address.
        let dir_addr = (self.t_dir as u16) << 8 | (self.voices[v].srcn as u16) << 2;
        let entry = dir_addr.wrapping_add(if self.voices[v].kon_delay != 0 { 0 } else { 2 });
        self.t_brr_next_addr =
            u16::from_le_bytes([ram[entry as usize], ram[entry.wrapping_add(1) as usize]]);
        self.t_adsr0 = self.vreg(v, reg::ADSR1);
        self.t_pitch = self.vreg(v, reg::PITCHL) as u32;
    }

    fn v3(&mut self, v: usize, ram: &[u8]) {
        self.v3a(v);
        self.v3b(v, ram);
        self.v3c(v);
    }

    fn v3a(&mut self, v: usize) {
        self.t_pitch |= (self.vreg(v, reg::PITCHH) as u32 & 0x3F) << 8;
    }

    fn v3b(&mut self, v: usize, ram: &[u8]) {
        let voice = &self.voices[v];
        self.t_brr_byte = ram[voice.brr_addr.wrapping_add(voice.brr_offset) as usize];
        self.t_brr_header = ram[voice.brr_addr as usize];
    }

    fn v3c(&mut self, v: usize) {
        let bit = 1u8 << v;
        // Pitch modulation by the previous voice's output.
        if self.t_pmon & bit != 0 {
            self.t_pitch =
                (self.t_pitch as i32 + (((self.t_output >> 5) * self.t_pitch as i32) >> 10)) as u32;
        }

        if self.voices[v].kon_delay != 0 {
            if self.voices[v].kon_delay == 5 {
                let voice = &mut self.voices[v];
                voice.brr_addr = self.t_brr_next_addr;
                voice.brr_offset = 1;
                voice.buf_pos = 0;
                self.t_brr_header = 0; // the header isn't acted on yet
            }
            let voice = &mut self.voices[v];
            voice.env = 0;
            voice.hidden_env = 0;
            voice.interp_pos = 0;
            voice.kon_delay -= 1;
            // Three of the four remaining key-on samples decode 4 samples each.
            if voice.kon_delay & 3 != 0 {
                voice.interp_pos = 0x4000;
            }
            self.t_pitch = 0;
        }

        // The sample: Gaussian interpolation, or the noise generator.
        let mut output = if self.t_non & bit != 0 {
            ((self.noise << 1) as i16) as i32
        } else {
            self.interpolate(v)
        };
        // Envelope.
        output = ((output * self.voices[v].env) >> 11) & !1;
        self.t_output = output;
        self.voices[v].t_envx_out = (self.voices[v].env >> 4) as u8;

        // Immediate silence: soft reset, or a block that ends without looping.
        if self.regs[reg::FLG] & 0x80 != 0 || self.t_brr_header & 3 == 1 {
            let voice = &mut self.voices[v];
            voice.mode = EnvMode::Release;
            voice.env = 0;
        }

        if self.every_other_sample {
            if self.t_koff & bit != 0 {
                self.voices[v].mode = EnvMode::Release;
            }
            if self.kon & bit != 0 {
                self.voices[v].kon_delay = 5;
                self.voices[v].mode = EnvMode::Attack;
            }
        }

        if self.voices[v].kon_delay == 0 {
            self.run_envelope(v);
        }

        // Whether V4 decodes 4 more samples, then the pitch counter.
        let voice = &mut self.voices[v];
        self.t_decode = voice.interp_pos >= 0x4000;
        voice.interp_pos = ((voice.interp_pos & 0x3FFF) + self.t_pitch).min(0x7FFF);
    }

    /// The left mix, and BRR decoding: the block's second data byte is read here, a step
    /// after V3 read the first (blargg "V3 BRR.sample.msb").
    fn v4(&mut self, v: usize, ram: &[u8]) {
        self.t_looped = 0;
        if self.t_decode {
            self.decode_brr(v, ram);
            let voice = &mut self.voices[v];
            voice.brr_offset += 2;
            if voice.brr_offset >= 9 {
                // The next block: the loop address after an end block.
                voice.brr_addr = voice.brr_addr.wrapping_add(9);
                if self.t_brr_header & 1 != 0 {
                    voice.brr_addr = self.t_brr_next_addr;
                    self.t_looped = 1 << v;
                }
                voice.brr_offset = 1;
            }
        }
        self.voice_output(v, 0);
    }

    fn v5(&mut self, v: usize) {
        self.voice_output(v, 1);
        // ENDX: set by a looping block, cleared by key-on.
        let bit = 1u8 << v;
        let mut endx = self.endx_buf | self.t_looped;
        if self.voices[v].kon_delay == 5 {
            endx &= !bit;
        }
        self.endx_buf = endx;
    }

    fn v6(&mut self, _v: usize) {
        self.outx_buf = (self.t_output >> 8) as u8;
    }

    fn v7(&mut self, _v: usize) {
        self.regs[reg::ENDX] = self.endx_buf;
        self.envx_buf = self.voices[_v].t_envx_out;
    }

    fn v8(&mut self, v: usize) {
        self.regs[v << 4 | reg::OUTX] = self.outx_buf;
    }

    fn v9(&mut self, v: usize) {
        self.regs[v << 4 | reg::ENVX] = self.envx_buf;
    }

    /// Adds the voice's output to the main mix (and the echo mix) for one side.
    fn voice_output(&mut self, v: usize, ch: usize) {
        let vol = self.vreg(v, reg::VOLL + ch) as i8 as i32;
        let amp = (self.t_output * vol) >> 7;
        self.t_main_out[ch] = clamp16(self.t_main_out[ch] + amp);
        if self.t_eon & (1 << v) != 0 {
            self.t_echo_out[ch] = clamp16(self.t_echo_out[ch] + amp);
        }
    }

    /// The 4-point Gaussian interpolation of the voice's ring at its pitch counter.
    fn interpolate(&self, v: usize) -> i32 {
        let voice = &self.voices[v];
        let i = ((voice.interp_pos >> 4) & 0xFF) as usize;
        let base = voice.buf_pos + (voice.interp_pos >> 12) as usize;
        let s = |k: usize| voice.buf[(base + k) % 12] as i32;
        // 15-bit samples in, a 16-bit sum out: the third addition wraps, the last saturates.
        // The result is the 15-bit sample kept in 16 bits with bit 0 clear.
        let mut out = (GAUSS[0xFF - i] * s(0)) >> 10;
        out += (GAUSS[0x1FF - i] * s(1)) >> 10;
        out += (GAUSS[0x100 + i] * s(2)) >> 10;
        out = out as i16 as i32;
        out += (GAUSS[i] * s(3)) >> 10;
        clamp16(out) & !1
    }

    /// Decodes the next 4 samples of the voice's BRR block into its ring.
    fn decode_brr(&mut self, v: usize, ram: &[u8]) {
        let voice = &self.voices[v];
        let second = ram[voice.brr_addr.wrapping_add(voice.brr_offset + 1) as usize];
        let nybbles = (self.t_brr_byte as u16) << 8 | second as u16;
        let header = self.t_brr_header;
        let shift = header >> 4;
        let filter = (header >> 2) & 3;
        let voice = &mut self.voices[v];
        let pos = voice.buf_pos;
        for k in 0..4 {
            let n = ((nybbles >> (12 - 4 * k)) & 0xF) as i32;
            let n = (n << 28) >> 28;
            let idx = pos + k;
            let p1 = voice.buf[(idx + 11) % 12] as i32;
            let p2 = voice.buf[(idx + 10) % 12] as i32;
            voice.buf[idx] = brr_sample(n, shift, filter, p1, p2) as i16;
        }
        voice.buf_pos = (pos + 4) % 12;
    }

    fn run_envelope(&mut self, v: usize) {
        let adsr0 = self.t_adsr0;
        let adsr1 = self.vreg(v, reg::ADSR2);
        let gain = self.vreg(v, reg::GAIN);
        let voice = &self.voices[v];
        let mut env = voice.env;

        if voice.mode == EnvMode::Release {
            self.voices[v].env = (env - 8).max(0);
            return;
        }

        let rate;
        if adsr0 & 0x80 != 0 {
            match voice.mode {
                EnvMode::Attack => {
                    rate = ((adsr0 as u32 & 0x0F) << 1) + 1;
                    env += if rate < 31 { 0x20 } else { 0x400 };
                }
                EnvMode::Decay => {
                    env -= ((env - 1) >> 8) + 1;
                    rate = ((adsr0 as u32 >> 3) & 0x0E) + 0x10;
                }
                _ => {
                    env -= ((env - 1) >> 8) + 1;
                    rate = adsr1 as u32 & 0x1F;
                }
            }
        } else if gain & 0x80 == 0 {
            // Direct gain.
            env = (gain as i32 & 0x7F) << 4;
            rate = 31;
        } else {
            rate = gain as u32 & 0x1F;
            match (gain >> 5) & 3 {
                0 => env -= 0x20,
                1 => env -= ((env - 1) >> 8) + 1,
                2 => env += 0x20,
                _ => env += if voice.hidden_env < 0x600 { 0x20 } else { 0x08 },
            }
        }

        // The new level is computed every sample, and the phase logic runs on it every
        // sample; the rate only decides whether the level itself is stored (blargg
        // "attack->decay during gain", "decay->sustain during gain").
        //
        // Bent increase compares against this value next time. It saturates at 0x7FF,
        // while a negative result keeps its low 11 bits and so reads as large.
        self.voices[v].hidden_env = if env > 0x7FF { 0x7FF } else { env & 0x7FF };
        // Sustain level: ADSR2 bits 7-5, (mis)read from GAIN bits 7-5 in gain modes.
        let level = if adsr0 & 0x80 != 0 { adsr1 >> 5 } else { gain >> 5 };
        let fires = self.rate_fires(rate);
        let voice = &mut self.voices[v];
        if voice.mode == EnvMode::Decay && (env >> 8) == level as i32 {
            voice.mode = EnvMode::Sustain;
        }
        // Attack ends when the level leaves 11 bits, either way (a decrease below 0 too).
        if !(0..=0x7FF).contains(&env) && voice.mode == EnvMode::Attack {
            voice.mode = EnvMode::Decay;
        }
        if fires {
            voice.env = env.clamp(0, 0x7FF);
        }
    }

    // ---- echo and global steps ---------------------------------------------------------

    fn echo_read(&mut self, ch: usize, ram: &[u8]) {
        let a = self.t_echo_ptr.wrapping_add(2 * ch as u16);
        let s = i16::from_le_bytes([ram[a as usize], ram[a.wrapping_add(1) as usize]]) as i32;
        self.echo_hist[self.echo_hist_pos][ch] = s >> 1;
    }

    fn fir(&self, i: usize, ch: usize) -> i32 {
        let s = self.echo_hist[(self.echo_hist_pos + i + 1) & 7][ch];
        // A tap of -128 against -$4000 gives +$8000, which wraps: the product is 16 bits
        // (blargg "Random/echo data").
        ((s * self.regs[reg::FIR | i << 4] as i8 as i32) >> 6) as i16 as i32
    }

    fn echo22(&mut self, ram: &[u8]) {
        self.echo_hist_pos = (self.echo_hist_pos + 1) & 7;
        self.t_echo_ptr = ((self.t_esa as u16) << 8).wrapping_add(self.echo_offset as u16);
        self.echo_read(0, ram);
        let l = self.fir(0, 0);
        let r = self.fir(0, 1);
        self.t_echo_in = [l, r];
    }

    fn echo23(&mut self, ram: &[u8]) {
        let l = self.fir(1, 0) + self.fir(2, 0);
        let r = self.fir(1, 1) + self.fir(2, 1);
        self.t_echo_in[0] += l;
        self.t_echo_in[1] += r;
        self.echo_read(1, ram);
    }

    fn echo24(&mut self) {
        for i in 3..6 {
            self.t_echo_in[0] += self.fir(i, 0);
            self.t_echo_in[1] += self.fir(i, 1);
        }
    }

    fn echo25(&mut self) {
        let mut l = self.t_echo_in[0] + self.fir(6, 0);
        let mut r = self.t_echo_in[1] + self.fir(6, 1);
        l = l as i16 as i32;
        r = r as i16 as i32;
        // The last tap saturates; the filter's output has bit 0 cleared.
        self.t_echo_in[0] = clamp16(l + self.fir(7, 0)) & !1;
        self.t_echo_in[1] = clamp16(r + self.fir(7, 1)) & !1;
    }

    fn echo_output(&self, ch: usize) -> i32 {
        let mvol = self.regs[reg::MVOLL + 0x10 * ch] as i8 as i32;
        let evol = self.regs[reg::EVOLL + 0x10 * ch] as i8 as i32;
        clamp16(((self.t_main_out[ch] * mvol) >> 7) + ((self.t_echo_in[ch] * evol) >> 7))
    }

    fn echo26(&mut self) {
        self.out[0] = self.echo_output(0);
        // Feedback into the echo mix: a 16-bit sum that wraps rather than saturates
        // (EFB = -128 against -$8000 gives +$8000; blargg "Random/echo data").
        let efb = self.regs[reg::EFB] as i8 as i32;
        let l = (self.t_echo_out[0] + ((self.t_echo_in[0] * efb) >> 7)) as i16 as i32;
        let r = (self.t_echo_out[1] + ((self.t_echo_in[1] * efb) >> 7)) as i16 as i32;
        self.t_echo_out = [l & !1, r & !1];
    }

    fn echo27(&mut self) {
        let mut l = self.out[0];
        let mut r = self.echo_output(1);
        self.t_main_out = [0, 0];
        if self.regs[reg::FLG] & 0x40 != 0 {
            l = 0;
            r = 0;
        }
        self.sample_ready = Some((l as i16, r as i16));
    }

    fn echo28(&mut self) {
        self.t_echo_enabled = self.regs[reg::FLG] & 0x20 == 0;
    }

    fn echo_write(&mut self, ch: usize, ram: &mut [u8]) {
        if self.t_echo_enabled {
            let a = self.t_echo_ptr.wrapping_add(2 * ch as u16);
            let b = (self.t_echo_out[ch] as i16).to_le_bytes();
            ram[a as usize] = b[0];
            ram[a.wrapping_add(1) as usize] = b[1];
        }
        self.t_echo_out[ch] = 0;
    }

    fn echo29(&mut self, ram: &mut [u8]) {
        self.t_esa = self.regs[reg::ESA];
        if self.echo_offset == 0 {
            self.echo_length = ((self.regs[reg::EDL] & 0x0F) as u32) << 11;
        }
        self.echo_offset += 4;
        if self.echo_offset >= self.echo_length {
            self.echo_offset = 0;
        }
        self.echo_write(0, ram);
        self.t_echo_enabled = self.regs[reg::FLG] & 0x20 == 0;
    }

    fn echo30(&mut self, ram: &mut [u8]) {
        self.echo_write(1, ram);
    }

    fn misc27(&mut self) {
        self.t_pmon = self.regs[reg::PMON] & 0xFE; // voice 0 can't be modulated
    }

    fn misc28(&mut self) {
        self.t_non = self.regs[reg::NON];
        self.t_eon = self.regs[reg::EON];
        self.t_dir = self.regs[reg::DIR];
    }

    fn misc29(&mut self) {
        self.every_other_sample = !self.every_other_sample;
        if self.every_other_sample {
            self.new_kon &= !self.kon; // KON bits are cleared once acted on
        }
    }

    fn misc30(&mut self) {
        if self.every_other_sample {
            self.kon = self.new_kon;
            self.t_koff = self.regs[reg::KOFF];
        }
        self.counter = if self.counter == 0 { COUNTER_RANGE - 1 } else { self.counter - 1 };
        // Noise.
        if self.rate_fires(self.regs[reg::FLG] as u32 & 0x1F) {
            let n = self.noise;
            let feedback = (n << 13) ^ (n << 14);
            self.noise = (feedback & 0x4000) ^ (n >> 1);
        }
    }
}

/// One BRR sample: the nybble scaled by the shift, plus the filter of the previous two
/// (fullsnes "BRR Samples"), clamped to 16 bits and wrapped to 15.
pub(super) fn brr_sample(n: i32, shift: u8, filter: u8, p1: i32, p2: i32) -> i32 {
    let s = if shift <= 12 { (n << shift) >> 1 } else { (n >> 3) << 11 };
    let f = match filter {
        0 => s,
        1 => s + p1 + ((-p1) >> 4),
        2 => s + p1 * 2 + ((-p1 * 3) >> 5) - p2 + (p2 >> 4),
        _ => s + p1 * 2 + ((-p1 * 13) >> 6) - p2 + ((p2 * 3) >> 4),
    };
    (((clamp16(f) as i16) << 1) >> 1) as i32
}

