//! Epson RTC-4513 behind the SPC7110's $4840-$4842 (fullsnes "SNES Cart SPC7110 with RTC-4513").
//! Serial: CE high, a command nibble (3 = write, C = read), a start index, then 4-bit data
//! units with the index auto-incrementing. The clock runs from emulated time (deterministic):
//! one second per `SECOND` master clocks.

const SECOND: u64 = 21_477_272;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
enum Phase {
    #[default]
    Idle,
    Command,
    Read,
    Write,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Rtc {
    ce: bool,
    phase: Phase,
    index: u8,
    /// The next data nibble after a command is the start index.
    index_pending: bool,
    /// 16 nibble registers (fullsnes table): seconds, minutes, hours, day, month, year, week,
    /// control D/E/F.
    regs: [u8; 16],
    last_clock: u64,
    frac: u64,
    /// A second elapsed while HOLD was set.
    held_tick: bool,
}

impl Default for Rtc {
    fn default() -> Self {
        let mut regs = [0u8; 16];
        // 1996-01-01 00:00:00, Monday; 24-hour mode, clock running (F: 24/12=1, STOP=0).
        regs[6] = 1;
        regs[8] = 1;
        regs[0xA] = 6;
        regs[0xB] = 9;
        regs[0xF] = 0b0100;
        Rtc { ce: false, phase: Phase::Idle, index: 0, index_pending: false, regs, last_clock: 0, frac: 0, held_tick: false }
    }
}

impl Rtc {
    pub fn read(&mut self, reg: u16) -> u8 {
        match reg {
            0x4840 => self.ce as u8,
            0x4841 => {
                if self.phase != Phase::Read {
                    return 0;
                }
                let v = self.regs[self.index as usize];
                self.index = (self.index + 1) & 0xF;
                v
            }
            0x4842 => 0x80, // always ready
            _ => 0,
        }
    }

    pub fn write(&mut self, reg: u16, v: u8) {
        match reg {
            0x4840 => {
                let ce = v & 1 != 0;
                if ce && !self.ce {
                    self.phase = Phase::Command;
                }
                if !ce && self.ce {
                    self.phase = Phase::Idle;
                    // WRAP flags clear on CE low; TEST and RESET auto-clear.
                    for i in [3usize, 5, 7, 9, 0xC] {
                        self.regs[i] &= 0x7;
                    }
                    self.regs[0xF] &= !0b1001;
                }
                self.ce = ce;
            }
            0x4841 => {
                let n = v & 0xF;
                match self.phase {
                    Phase::Command => {
                        self.phase = match n {
                            0x3 => Phase::Write,
                            0xC => Phase::Read,
                            _ => Phase::Idle,
                        };
                        // The command is followed by the start index.
                        self.index_pending = self.phase != Phase::Idle;
                    }
                    Phase::Write => {
                        if self.index_pending {
                            self.index = n;
                            self.index_pending = false;
                        } else {
                            self.write_reg(self.index as usize, n);
                            self.index = (self.index + 1) & 0xF;
                        }
                    }
                    Phase::Read => {
                        if self.index_pending {
                            self.index = n;
                            self.index_pending = false;
                        }
                    }
                    Phase::Idle => {}
                }
            }
            _ => {}
        }
    }

    fn write_reg(&mut self, i: usize, n: u8) {
        if i == 0xD && n & 0b1000 != 0 {
            // 30ADJ: seconds to zero, rounding minutes up from >= 30.
            let sec = self.regs[0] + 10 * (self.regs[1] & 7);
            self.regs[0] = 0;
            self.regs[1] &= 0b1000;
            if sec >= 30 {
                self.tick_minutes();
            }
            self.regs[0xD] = n & 0b0111;
            return;
        }
        if i == 0xF && n & 1 != 0 {
            // RESET clears the sub-second divider, so the next second lands exactly one second
            // later (the cartridges' check program sets 23:59:59 and waits for the roll-over).
            self.frac = 0;
        }
        if i == 0xD && self.regs[0xD] & 1 != 0 && n & 1 == 0 && self.held_tick {
            // Releasing HOLD adds the second that passed while it was held.
            self.held_tick = false;
            self.regs[0xD] = n;
            self.tick_seconds();
            return;
        }
        self.regs[i] = n;
    }

    /// STOP (F bit 1) and RESET (F bit 0) halt the clock; HOLD (D bit 0) only defers
    /// the count.
    fn running(&self) -> bool {
        self.regs[0xF] & 0b0011 == 0
    }

    pub fn sync(&mut self, clock: u64) {
        if clock <= self.last_clock {
            self.last_clock = clock;
            return;
        }
        self.frac += clock - self.last_clock;
        self.last_clock = clock;
        if !self.running() {
            self.frac = 0;
            return;
        }
        while self.frac >= SECOND {
            self.frac -= SECOND;
            if self.regs[0xD] & 1 != 0 {
                self.held_tick = true;
            } else {
                self.tick_seconds();
            }
        }
    }

    /// BCD increment of a (low nibble, high nibble mask) pair; returns true on wrap to `min`.
    fn bump(&mut self, lo: usize, hi_mask: u8, max: u8, min: u8) -> bool {
        let hi = lo + 1;
        let v = self.regs[lo] + 10 * (self.regs[hi] & hi_mask) + 1;
        let (v, wrapped) = if v > max { (min, true) } else { (v, false) };
        self.regs[lo] = v % 10;
        self.regs[hi] = (self.regs[hi] & !hi_mask) | (v / 10);
        wrapped
    }

    fn tick_seconds(&mut self) {
        if self.ce {
            // WRAP: the time changed while the chip was selected; software re-reads.
            for i in [3usize, 5, 7, 9, 0xC] {
                self.regs[i] |= 0b1000;
            }
        }
        if self.bump(0, 0x7, 59, 0) {
            self.tick_minutes();
        }
    }

    fn tick_minutes(&mut self) {
        if self.bump(2, 0x7, 59, 0) && self.bump(4, 0x3, 23, 0) {
            self.regs[0xC] = (self.regs[0xC] & 0b1000) | ((self.regs[0xC] + 1) % 7);
            if self.bump(6, 0x3, 31, 1) && self.bump(8, 0x1, 12, 1) {
                self.bump(0xA, 0xF, 99, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(rtc: &mut Rtc, cmd: u8, index: u8) {
        rtc.write(0x4840, 0);
        rtc.write(0x4840, 1);
        rtc.write(0x4841, cmd);
        rtc.write(0x4841, index);
    }

    #[test]
    fn new_year_roll_over() {
        let mut rtc = Rtc::default();
        // Stop + reset, write 99-12-31 23:59:59 (Saturday), then run (F = 24h only).
        command(&mut rtc, 3, 0xF);
        rtc.write(0x4841, 0b0111);
        command(&mut rtc, 3, 0);
        for n in [9, 5, 9, 5, 3, 2, 1, 3, 2, 1, 9, 9, 6] {
            rtc.write(0x4841, n);
        }
        command(&mut rtc, 3, 0xF);
        rtc.write(0x4841, 0b0100);
        rtc.write(0x4840, 0);
        rtc.sync(SECOND / 2);
        rtc.sync(SECOND + 1000);
        command(&mut rtc, 0xC, 0);
        let got: Vec<u8> = (0..13).map(|_| rtc.read(0x4841)).collect();
        // 00-01-01 00:00:00, Sunday.
        assert_eq!(got, [0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
    }

    #[test]
    fn hold_defers_the_second() {
        let mut rtc = Rtc::default();
        command(&mut rtc, 3, 0xD);
        rtc.write(0x4841, 1); // HOLD
        rtc.sync(SECOND + 10);
        assert_eq!(rtc.regs[0], 0, "held");
        command(&mut rtc, 3, 0xD);
        rtc.write(0x4841, 0); // release
        assert_eq!(rtc.regs[0], 1, "the held second lands on release");
    }
}
