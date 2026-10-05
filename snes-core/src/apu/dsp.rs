//! The S-DSP: eight BRR voices, envelopes, noise, pitch modulation, echo with its FIR filter,
//! and the mixer. One call to [`Dsp::sample`] produces one 32 kHz stereo sample (the DSP's
//! 32-cycle period); register writes from the SMP take effect at the next sample.
//!
//! Every formula follows fullsnes ("SNES APU DSP BRR Samples / Pitch / ADSR/Gain / Volume /
//! Control / Echo Registers"). Sample values inside the voice path are 15-bit, as on the chip.
//! The chip's final post-amp phase inversion (XOR FFFFh) is left out: it is inaudible and
//! keeps the output's sign matching the volumes.

/// Register offsets.
mod reg {
    pub const VOLL: usize = 0x0;
    pub const VOLR: usize = 0x1;
    pub const PITCHL: usize = 0x2;
    pub const PITCHH: usize = 0x3;
    pub const SRCN: usize = 0x4;
    pub const ADSR1: usize = 0x5;
    pub const ADSR2: usize = 0x6;
    pub const GAIN: usize = 0x7;
    pub const ENVX: usize = 0x8;
    pub const OUTX: usize = 0x9;
    pub const MVOLL: usize = 0x0C;
    pub const MVOLR: usize = 0x1C;
    pub const EVOLL: usize = 0x2C;
    pub const EVOLR: usize = 0x3C;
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
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Voice {
    /// Decoded 15-bit samples: [0..3] the previous block's last three, [3..19] this block.
    pub(super) buf: [i16; 19],
    /// Pitch counter: bits 15-12 the sample in the block, 11-4 the Gaussian index.
    counter: u32,
    /// Address of the BRR block being played.
    brr_addr: u16,
    /// Header of the BRR block being played.
    brr_header: u8,
    /// Samples left before a keyed-on voice starts (5 after KON).
    kon_delay: u8,
    mode: EnvMode,
    /// 11-bit envelope level.
    env: i32,
    /// Last 15-bit output (after the envelope): PMON's input for the next voice.
    out: i32,
}

impl Voice {
    fn new() -> Voice {
        Voice {
            buf: [0; 19],
            counter: 0,
            brr_addr: 0,
            brr_header: 0,
            kon_delay: 0,
            mode: EnvMode::Release,
            env: 0,
            out: 0,
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Dsp {
    regs: Vec<u8>,
    pub(super) voices: [Voice; 8],
    counter: u32,
    /// Noise LFSR, 15 bits.
    noise: u16,
    /// KON as written, consumed at the next 16 kHz poll.
    kon_pending: u8,
    /// KON/KOFF are polled every other sample.
    poll_phase: bool,
    hist_l: [i16; 8],
    hist_r: [i16; 8],
    fir_pos: usize,
    /// Echo ring position in 4-byte entries, and its length (latched when it wraps to 0).
    echo_idx: u32,
    echo_len: u32,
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

/// 15-bit wrap: bit 15 is dropped and bit 14 becomes the sign.
#[inline]
fn wrap15(v: i32) -> i32 {
    (((v as i16) << 1) >> 1) as i32
}

impl Dsp {
    pub fn new() -> Dsp {
        let mut d = Dsp {
            regs: vec![0; 128],
            voices: std::array::from_fn(|_| Voice::new()),
            counter: 0,
            noise: 0x4000,
            kon_pending: 0,
            poll_phase: false,
            hist_l: [0; 8],
            hist_r: [0; 8],
            fir_pos: 0,
            echo_idx: 0,
            echo_len: 0,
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
        self.counter = 0;
        self.noise = 0x4000;
        self.kon_pending = 0;
        self.poll_phase = false;
        self.echo_idx = 0;
        self.echo_len = 0;
    }

    pub fn read(&self, addr: u8) -> u8 {
        self.regs[addr as usize & 0x7F]
    }

    pub fn write(&mut self, addr: u8, v: u8) {
        let a = addr as usize;
        if a >= 0x80 {
            return; // $80-$FF are read-only mirrors
        }
        match a {
            reg::ENDX => self.regs[a] = 0, // any write acknowledges every flag
            reg::KON => {
                self.regs[a] = v;
                self.kon_pending = v;
            }
            _ => self.regs[a] = v,
        }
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

    /// Produces one stereo sample, reading BRR data and the echo buffer from (and writing the
    /// echo buffer to) `aram`.
    pub fn sample(&mut self, aram: &mut [u8]) -> (i16, i16) {
        self.counter = if self.counter == 0 { COUNTER_RANGE - 1 } else { self.counter - 1 };

        let flg = self.regs[reg::FLG];
        if self.rate_fires((flg & 0x1F) as u32) {
            let n = self.noise;
            self.noise = ((n >> 1) & 0x3FFF) | (((n ^ (n >> 1)) & 1) << 14);
        }

        // KON / KOFF at 16 kHz.
        self.poll_phase = !self.poll_phase;
        let (kon, koff) = if self.poll_phase {
            let k = self.kon_pending;
            self.kon_pending = 0;
            (k, self.regs[reg::KOFF])
        } else {
            (0, 0)
        };

        let (mut main_l, mut main_r, mut echo_l, mut echo_r) = (0i32, 0i32, 0i32, 0i32);
        let pmon = self.regs[reg::PMON];
        let non = self.regs[reg::NON];
        let eon = self.regs[reg::EON];
        let mut prev_out = 0i32;
        for v in 0..8 {
            let bit = 1u8 << v;
            // 1. KOFF / soft reset, 2. KON.
            if flg & 0x80 != 0 {
                self.voices[v].mode = EnvMode::Release;
                self.voices[v].env = 0;
            }
            if koff & bit != 0 {
                self.voices[v].mode = EnvMode::Release;
            }
            if kon & bit != 0 {
                self.key_on(v, aram);
            }

            let out = self.run_voice(v, aram, prev_out, pmon & bit != 0 && v > 0, non & bit != 0);
            prev_out = out;

            let voll = self.vreg(v, reg::VOLL) as i8 as i32;
            let volr = self.vreg(v, reg::VOLR) as i8 as i32;
            let l = (out * voll) >> 6;
            let r = (out * volr) >> 6;
            main_l = clamp16(main_l + l);
            main_r = clamp16(main_r + r);
            if eon & bit != 0 {
                echo_l = clamp16(echo_l + l);
                echo_r = clamp16(echo_r + r);
            }
        }

        // Echo: read the oldest entry, filter, mix, write the new one.
        let base = (self.regs[reg::ESA] as u32) << 8;
        let addr = (base + self.echo_idx * 4) & 0xFFFF;
        let rd = |a: u32| -> i16 {
            i16::from_le_bytes([aram[(a & 0xFFFF) as usize], aram[((a + 1) & 0xFFFF) as usize]])
        };
        self.hist_l[self.fir_pos] = rd(addr) >> 1;
        self.hist_r[self.fir_pos] = rd(addr + 2) >> 1;
        let fir_l = self.fir(self.hist_l);
        let fir_r = self.fir(self.hist_r);

        let mvoll = self.regs[reg::MVOLL] as i8 as i32;
        let mvolr = self.regs[reg::MVOLR] as i8 as i32;
        let evoll = self.regs[reg::EVOLL] as i8 as i32;
        let evolr = self.regs[reg::EVOLR] as i8 as i32;
        let mut out_l = clamp16(((main_l * mvoll) >> 7) + ((fir_l * evoll) >> 7));
        let mut out_r = clamp16(((main_r * mvolr) >> 7) + ((fir_r * evolr) >> 7));
        if flg & 0x40 != 0 {
            out_l = 0;
            out_r = 0;
        }

        let efb = self.regs[reg::EFB] as i8 as i32;
        let in_l = clamp16(echo_l + ((fir_l * efb) >> 7)) & !1;
        let in_r = clamp16(echo_r + ((fir_r * efb) >> 7)) & !1;
        if flg & 0x20 == 0 {
            let mut wr = |a: u32, v: i32| {
                let b = (v as i16).to_le_bytes();
                aram[(a & 0xFFFF) as usize] = b[0];
                aram[((a + 1) & 0xFFFF) as usize] = b[1];
            };
            wr(addr, in_l);
            wr(addr + 2, in_r);
        }
        self.fir_pos = (self.fir_pos + 1) & 7;
        if self.echo_idx == 0 {
            self.echo_len = ((self.regs[reg::EDL] & 0x0F) as u32) << 9;
        }
        self.echo_idx += 1;
        if self.echo_idx >= self.echo_len {
            self.echo_idx = 0;
        }

        (out_l as i16, out_r as i16)
    }

    /// The 8-tap FIR over the history ring (newest at `fir_pos`): the first seven products
    /// sum without overflow handling (16-bit wrap), the last addition saturates.
    fn fir(&self, hist: [i16; 8]) -> i32 {
        let mut sum = 0i32;
        for k in 0..7 {
            let s = hist[(self.fir_pos + 1 + k) & 7] as i32;
            let c = self.regs[reg::FIR | k << 4] as i8 as i32;
            sum += (s * c) >> 6;
        }
        sum = sum as i16 as i32;
        let c7 = self.regs[reg::FIR | 7 << 4] as i8 as i32;
        clamp16(sum + ((hist[self.fir_pos] as i32 * c7) >> 6))
    }

    fn dir_entry(&self, aram: &[u8], v: usize, offset: u16) -> u16 {
        let srcn = self.vreg(v, reg::SRCN) as u16;
        let a = ((self.regs[reg::DIR] as u16) << 8).wrapping_add(srcn * 4 + offset);
        u16::from_le_bytes([aram[a as usize], aram[a.wrapping_add(1) as usize]])
    }

    pub(super) fn key_on(&mut self, v: usize, aram: &[u8]) {
        let start = self.dir_entry(aram, v, 0);
        let voice = &mut self.voices[v];
        voice.kon_delay = 5;
        voice.mode = EnvMode::Attack;
        voice.env = 0;
        voice.counter = 0;
        voice.brr_addr = start;
        voice.buf = [0; 19];
        voice.out = 0;
        self.regs[reg::ENDX] &= !(1 << v);
    }

    /// Decodes the 16 samples of the block at the voice's address into buf[3..19], after
    /// moving the previous block's last three to buf[0..3]. Sets ENDX when the block carries
    /// the end flag (at the start of decoding, as the hardware does).
    pub(super) fn decode_block(&mut self, v: usize, aram: &[u8]) {
        let voice = &mut self.voices[v];
        voice.buf.copy_within(16..19, 0);
        let addr = voice.brr_addr;
        let header = aram[addr as usize];
        voice.brr_header = header;
        let shift = header >> 4;
        let filter = (header >> 2) & 3;
        for i in 0..16 {
            let byte = aram[addr.wrapping_add(1 + (i / 2) as u16) as usize];
            let nibble = if i % 2 == 0 { byte >> 4 } else { byte & 0x0F };
            let n = ((nibble << 4) as i8 >> 4) as i32;
            let s = if shift <= 12 { (n << shift) >> 1 } else { (n >> 3) << 11 };
            let p1 = voice.buf[2 + i] as i32;
            let p2 = voice.buf[1 + i] as i32;
            let filtered = match filter {
                0 => s,
                1 => s + p1 + ((-p1) >> 4),
                2 => s + p1 * 2 + ((-p1 * 3) >> 5) - p2 + (p2 >> 4),
                _ => s + p1 * 2 + ((-p1 * 13) >> 6) - p2 + ((p2 * 3) >> 4),
            };
            voice.buf[3 + i] = wrap15(clamp16(filtered)) as i16;
        }
        if header & 1 != 0 {
            self.regs[reg::ENDX] |= 1 << v;
        }
    }

    /// Advances one voice by one sample; returns its 15-bit output after the envelope.
    fn run_voice(&mut self, v: usize, aram: &[u8], prev_out: i32, pmon: bool, noise: bool) -> i32 {
        if self.voices[v].kon_delay > 0 {
            self.voices[v].kon_delay -= 1;
            if self.voices[v].kon_delay == 0 {
                self.decode_block(v, aram);
            }
            self.regs[v << 4 | reg::ENVX] = 0;
            self.regs[v << 4 | reg::OUTX] = 0;
            self.voices[v].out = 0;
            return 0;
        }

        // The sample at the current position.
        let raw = if noise {
            ((self.noise << 1) as i16 >> 1) as i32
        } else {
            let voice = &self.voices[v];
            let idx = (voice.counter >> 12) as usize;
            let i = ((voice.counter >> 4) & 0xFF) as usize;
            let b = &voice.buf;
            let mut out = (GAUSS[0xFF - i] * b[idx] as i32) >> 10;
            out += (GAUSS[0x1FF - i] * b[idx + 1] as i32) >> 10;
            out += (GAUSS[0x100 + i] * b[idx + 2] as i32) >> 10;
            out = out as i16 as i32;
            out += (GAUSS[i] * b[idx + 3] as i32) >> 10;
            clamp16(out) >> 1
        };

        self.run_envelope(v);
        let voice = &mut self.voices[v];
        let out = (raw * voice.env) >> 11;
        voice.out = out;

        // Pitch: step the counter, crossing into the next block on carry.
        let mut step =
            ((self.regs[v << 4 | reg::PITCHH] as u32 & 0x3F) << 8) | self.regs[v << 4 | reg::PITCHL] as u32;
        if pmon {
            let factor = ((prev_out >> 4) + 0x400) as u32;
            step = (step * factor) >> 10;
        }
        let voice = &mut self.voices[v];
        voice.counter += step;
        if voice.counter > 0xFFFF {
            voice.counter &= 0xFFFF;
            self.next_block(v, aram);
        }

        self.regs[v << 4 | reg::ENVX] = (self.voices[v].env >> 4) as u8;
        self.regs[v << 4 | reg::OUTX] = (out >> 7) as u8;
        out
    }

    /// Leaves the current block: on its end flag jump to the loop address (and, without the
    /// loop flag, release with the envelope at zero), else go on to the next block.
    fn next_block(&mut self, v: usize, aram: &[u8]) {
        let header = self.voices[v].brr_header;
        if header & 1 != 0 {
            let lp = self.dir_entry(aram, v, 2);
            let voice = &mut self.voices[v];
            voice.brr_addr = lp;
            if header & 2 == 0 {
                voice.mode = EnvMode::Release;
                voice.env = 0;
            }
        } else {
            let voice = &mut self.voices[v];
            voice.brr_addr = voice.brr_addr.wrapping_add(9);
        }
        self.decode_block(v, aram);
    }

    fn run_envelope(&mut self, v: usize) {
        let adsr1 = self.vreg(v, reg::ADSR1);
        let adsr2 = self.vreg(v, reg::ADSR2);
        let gain = self.vreg(v, reg::GAIN);
        let mode = self.voices[v].mode;
        let env = self.voices[v].env;

        if mode == EnvMode::Release {
            self.voices[v].env = (env - 8).max(0);
            return;
        }

        let (rate, new) = if adsr1 & 0x80 != 0 {
            match mode {
                EnvMode::Attack => {
                    let rate = (adsr1 as u32 & 0x0F) * 2 + 1;
                    (rate, env + if rate == 31 { 1024 } else { 32 })
                }
                EnvMode::Decay => (((adsr1 as u32 >> 4) & 7) * 2 + 16, env - (((env - 1) >> 8) + 1)),
                _ => (adsr2 as u32 & 0x1F, env - (((env - 1) >> 8) + 1)),
            }
        } else if gain & 0x80 == 0 {
            // Direct gain: a fixed level, applied at once.
            (32, (gain as i32 & 0x7F) << 4)
        } else {
            let rate = gain as u32 & 0x1F;
            let new = match (gain >> 5) & 3 {
                0 => env - 32,
                1 => env - (((env - 1) >> 8) + 1),
                2 => env + 32,
                _ => env + if env < 0x600 { 32 } else { 8 },
            };
            (rate, new)
        };

        let direct = adsr1 & 0x80 == 0 && gain & 0x80 == 0;
        if !direct && !self.rate_fires(rate) {
            return;
        }
        // Phase tracking runs in GAIN modes too; there the decay boundary is (mis)read from
        // GAIN bits 7-5.
        let boundary_bits = if adsr1 & 0x80 != 0 { adsr2 >> 5 } else { gain >> 5 };
        let voice = &mut self.voices[v];
        if voice.mode == EnvMode::Attack && new >= 0x7E0 {
            voice.mode = EnvMode::Decay;
        }
        let new = new.clamp(0, 0x7FF);
        if voice.mode == EnvMode::Decay && new <= ((boundary_bits as i32) + 1) * 0x100 {
            voice.mode = EnvMode::Sustain;
        }
        voice.env = new;
    }
}
