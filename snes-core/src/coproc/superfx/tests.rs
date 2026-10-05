use super::*;

/// Runs a GSU program from a tiny ROM (bank 0, offset 0) until STOP.
fn run(program: &[u8], setup: impl FnOnce(&mut Gsu)) -> (Gsu, Vec<u8>) {
    let mut rom = vec![0x01u8; 0x8000];
    rom[..program.len()].copy_from_slice(program);
    let mut ram = vec![0u8; 0x8000];
    let mut g = Gsu::new();
    setup(&mut g);
    g.scmr |= 0x18;
    g.reg_write(0x301E, 0x00, &rom, &ram);
    g.reg_write(0x301F, 0x00, &rom, &ram);
    assert!(g.running());
    g.sync(1_000_000, &rom, &mut ram);
    assert!(!g.running(), "program didn't STOP");
    (g, ram)
}

#[test]
fn iwt_add_stop() {
    // IWT R1,#$1234; IWT R2,#$0101; FROM R1; TO R3; ADD R2; STOP; NOP
    let (g, _) = run(&[0xF1, 0x34, 0x12, 0xF2, 0x01, 0x01, 0xB1, 0x13, 0x52, 0x00, 0x01], |_| {});
    assert_eq!(g.r[3], 0x1335);
    assert!(g.irq());
    // R15 is two past the STOP.
    assert_eq!(g.r[15], 11);
}

#[test]
fn branch_delay_slot() {
    // IBT R0,#1; BRA +2 (from the next opcode at 4, to the STOP at 6); INC R1 (delay slot,
    // runs); INC R2 (skipped); STOP; NOP
    let (g, _) = run(&[0xA0, 0x01, 0x05, 0x02, 0xD1, 0xD2, 0x00, 0x01], |_| {});
    assert_eq!(g.r[1], 1, "the delay slot executes");
    assert_eq!(g.r[2], 0, "the branch skips INC R2");
}

#[test]
fn store_load_word() {
    // IWT R1,#$0010; IWT R0,#$BEEF; STW (R1); TO R2; LDW (R1); STOP; NOP
    let (g, ram) = run(&[0xF1, 0x10, 0x00, 0xF0, 0xEF, 0xBE, 0x31, 0x12, 0x41, 0x00, 0x01], |_| {});
    assert_eq!(&ram[0x10..0x12], &[0xEF, 0xBE]);
    assert_eq!(g.r[2], 0xBEEF);
}

#[test]
fn plot_4bpp() {
    // IBT R0,#5; COLOR; IBT R1,#3; IBT R2,#0; PLOT; STOP; NOP. SCMR = 4bpp, 128 high.
    let (g, ram) = run(&[0xA0, 0x05, 0x4E, 0xA1, 0x03, 0xA2, 0x00, 0x4C, 0x00, 0x01], |g| g.scmr = 0x01);
    // Pixel 3 of row 0, colour 5 = planes 0 and 2.
    assert_eq!(ram[0] & 0x10, 0x10);
    assert_eq!(ram[1] & 0x10, 0);
    assert_eq!(ram[16] & 0x10, 0x10);
    assert_eq!(g.r[1], 4, "PLOT advances R1");
}
