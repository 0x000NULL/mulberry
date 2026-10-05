use super::*;

/// 16 MiB flat RAM, recording nothing: enough to run small programs.
struct Flat(Vec<u8>);

impl CpuBus for Flat {
    fn read(&mut self, addr: u32) -> u8 {
        self.0[addr as usize]
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.0[addr as usize] = value;
    }
    fn idle(&mut self) {}
}

fn run(program: &[u8], steps: usize) -> (Cpu, Flat) {
    let mut bus = Flat(vec![0; 1 << 24]);
    bus.0[0x8000..0x8000 + program.len()].copy_from_slice(program);
    bus.0[0xFFFC] = 0x00;
    bus.0[0xFFFD] = 0x80;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    for _ in 0..steps {
        cpu.step(&mut bus);
    }
    (cpu, bus)
}

#[test]
fn native_mode_16bit_add() {
    // CLC; XCE; REP #$30; LDA #$1234; CLC; ADC #$0001; STA $10
    let (cpu, bus) = run(
        &[0x18, 0xFB, 0xC2, 0x30, 0xA9, 0x34, 0x12, 0x18, 0x69, 0x01, 0x00, 0x85, 0x10],
        7,
    );
    assert!(!cpu.e);
    assert_eq!(cpu.a, 0x1235);
    assert_eq!(&bus.0[0x10..0x12], &[0x35, 0x12]);
}

#[test]
fn decimal_adc() {
    // SED; LDA #$58; CLC; ADC #$46 -> $04, C=1
    let (cpu, _) = run(&[0xF8, 0xA9, 0x58, 0x18, 0x69, 0x46], 4);
    assert_eq!(cpu.a & 0xFF, 0x04);
    assert!(cpu.p & flag::C != 0);
}
