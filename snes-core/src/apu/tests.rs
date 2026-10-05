use super::*;

/// Runs the APU in small steps until `cpu_read(port) == value`, or panics after `limit` cycles.
fn wait_port(apu: &mut Apu, port: usize, value: u8, limit: u64) {
    let end = apu.cycles() + limit;
    while apu.cpu_read(port) != value {
        assert!(apu.cycles() < end, "port {port} never read {value:02X} (has {:02X})", apu.cpu_read(port));
        apu.run_until(apu.cycles() + 4);
    }
}

/// The main CPU's side of the boot protocol (fullsnes "Uploader"): one block, then execute.
fn upload(apu: &mut Apu, addr: u16, data: &[u8], entry: u16) {
    wait_port(apu, 0, 0xAA, 10_000);
    wait_port(apu, 1, 0xBB, 10_000);
    apu.cpu_write(2, addr as u8);
    apu.cpu_write(3, (addr >> 8) as u8);
    apu.cpu_write(1, 0x01);
    apu.cpu_write(0, 0xCC);
    wait_port(apu, 0, 0xCC, 1_000);
    for (i, &b) in data.iter().enumerate() {
        apu.cpu_write(1, b);
        apu.cpu_write(0, i as u8);
        wait_port(apu, 0, i as u8, 1_000);
    }
    let kick = ((data.len() + 2) as u8) | 1;
    apu.cpu_write(2, entry as u8);
    apu.cpu_write(3, (entry >> 8) as u8);
    apu.cpu_write(1, 0x00);
    apu.cpu_write(0, kick);
    wait_port(apu, 0, kick, 1_000);
}

#[test]
fn ipl_handshake() {
    let mut apu = Apu::new();
    apu.run_until(5_000);
    assert_eq!(apu.cpu_read(0), 0xAA);
    assert_eq!(apu.cpu_read(1), 0xBB);
    assert_eq!(apu.smp().sp, 0xEF);
}

#[test]
fn upload_and_run() {
    let mut apu = Apu::new();
    // MOV $F6,#$5A ; MOV $F7,#$A5 ; loop: BRA loop
    let program = [0x8F, 0x5A, 0xF6, 0x8F, 0xA5, 0xF7, 0x2F, 0xFE];
    upload(&mut apu, 0x0200, &program, 0x0200);
    assert_eq!(&apu.aram()[0x200..0x208], &program);
    apu.run_until(apu.cycles() + 100);
    assert_eq!(apu.cpu_read(2), 0x5A);
    assert_eq!(apu.cpu_read(3), 0xA5);
}

#[test]
fn upload_two_blocks_across_a_page() {
    let mut apu = Apu::new();
    let block: Vec<u8> = (0..300u32).map(|i| (i * 7) as u8).collect();
    // First block of 300 bytes at $02F0 (crosses $0300 and $0400), then execute $1000.
    wait_port(&mut apu, 0, 0xAA, 10_000);
    apu.cpu_write(2, 0xF0);
    apu.cpu_write(3, 0x02);
    apu.cpu_write(1, 1);
    apu.cpu_write(0, 0xCC);
    wait_port(&mut apu, 0, 0xCC, 1_000);
    for (i, &b) in block.iter().enumerate() {
        apu.cpu_write(1, b);
        apu.cpu_write(0, i as u8);
        wait_port(&mut apu, 0, i as u8, 1_000);
    }
    // Second block: the jump target, at $1000.
    let kick = ((block.len() + 2) as u8) | 1;
    apu.cpu_write(2, 0x00);
    apu.cpu_write(3, 0x10);
    apu.cpu_write(1, 1);
    apu.cpu_write(0, kick);
    wait_port(&mut apu, 0, kick, 1_000);
    let program = [0x8F, 0x77, 0xF5, 0x2F, 0xFE]; // MOV $F5,#$77 ; BRA *
    for (i, &b) in program.iter().enumerate() {
        apu.cpu_write(1, b);
        apu.cpu_write(0, i as u8);
        wait_port(&mut apu, 0, i as u8, 1_000);
    }
    let kick = ((program.len() + 2) as u8) | 1;
    apu.cpu_write(2, 0x00);
    apu.cpu_write(3, 0x10);
    apu.cpu_write(1, 0);
    apu.cpu_write(0, kick);
    wait_port(&mut apu, 0, kick, 1_000);
    assert_eq!(&apu.aram()[0x2F0..0x2F0 + 300], &block[..]);
    apu.run_until(apu.cycles() + 100);
    assert_eq!(apu.cpu_read(1), 0x77);
}

#[test]
fn timers_rates() {
    let mut apu = Apu::new();
    let b = &mut apu.bus;
    b.write_io(0xFA, 4); // timer 0: 8 kHz / 4
    b.write_io(0xFC, 0); // timer 2: 64 kHz / 256
    b.write_io(0xF1, 0x05);
    for _ in 0..128 * 4 * 3 {
        b.tick();
    }
    assert_eq!(b.read_io(0xFD), 3);
    assert_eq!(b.read_io(0xFD), 0, "reading clears the counter");
    for _ in 0..16 * 256 * 2 - 128 * 4 * 3 {
        b.tick();
    }
    assert_eq!(b.read_io(0xFF), 2);
    // Timer 1 was never enabled.
    assert_eq!(b.read_io(0xFE), 0);
    // The 4-bit counter wraps. (Restart the timer: lowering the divider mid-count would make
    // the up-counting stage wrap through 256 first, as on hardware.)
    b.write_io(0xF1, 0x04);
    b.write_io(0xFA, 1);
    b.write_io(0xF1, 0x05);
    for _ in 0..128 * 17 {
        b.tick();
    }
    assert_eq!(b.read_io(0xFD), 1);
}

/// DIR at $0200 entry 0 -> sample at $0300 (and loop to it).
fn sample_setup(aram: &mut [u8], header: u8, data: &[u8; 8]) {
    aram[0x200..0x204].copy_from_slice(&[0x00, 0x03, 0x00, 0x03]);
    aram[0x300] = header;
    aram[0x301..0x309].copy_from_slice(data);
}

#[test]
fn brr_decode() {
    let mut apu = Apu::new();
    let b = &mut apu.bus;
    // Shift 12, filter 0, end+loop; nibbles 7, -8, 1, -1, then shift 13+ behaviour separately.
    sample_setup(&mut b.aram, 0xC3, &[0x78, 0x1F, 0, 0, 0, 0, 0, 0]);
    b.dsp.write(0x5D, 0x02);
    b.dsp.write(0x04, 0x00);
    b.dsp.key_on(0, &b.aram);
    b.dsp.decode_block(0, &b.aram);
    let buf = b.dsp.voices[0].buf;
    assert_eq!(&buf[3..7], &[0x3800, -0x4000, 0x0800, -0x0800]);
    assert_ne!(b.dsp.read(0x7C) & 1, 0, "ENDX set at the start of an end block");

    // Shift 13: decodes as nibble SAR 3 at shift 12.
    sample_setup(&mut b.aram, 0xD0, &[0x78, 0, 0, 0, 0, 0, 0, 0]);
    b.dsp.key_on(0, &b.aram);
    b.dsp.decode_block(0, &b.aram);
    assert_eq!(&b.dsp.voices[0].buf[3..5], &[0, -2048]);

    // Filter 1 against the previous sample: new = s + p1 - p1/16 (p1 = 0x3800 from 7 << 11).
    sample_setup(&mut b.aram, 0xC4, &[0x70, 0, 0, 0, 0, 0, 0, 0]);
    b.dsp.key_on(0, &b.aram);
    b.dsp.decode_block(0, &b.aram);
    let p1 = 0x3800i32;
    let want2 = p1 + ((-p1) >> 4); // second sample: nibble 0 plus the filtered first
    assert_eq!(b.dsp.voices[0].buf[3] as i32, 0x3800);
    assert_eq!(b.dsp.voices[0].buf[4] as i32, want2);
}

fn start_voice(apu: &mut Apu, flg: u8) {
    let b = &mut apu.bus;
    // Square-ish wave, looping forever.
    sample_setup(&mut b.aram, 0xC3, &[0x77, 0x77, 0x77, 0x77, 0x99, 0x99, 0x99, 0x99]);
    let d = &mut b.dsp;
    d.write(0x5D, 0x02); // DIR
    d.write(0x00, 0x7F); // V0VOLL
    d.write(0x01, 0x7F); // V0VOLR
    d.write(0x02, 0x00); // pitch $1000 = 32 kHz
    d.write(0x03, 0x10);
    d.write(0x04, 0x00);
    d.write(0x05, 0x8F); // ADSR, fastest attack
    d.write(0x06, 0xE0); // sustain level 7, no sustain decay
    d.write(0x0C, 0x7F); // MVOL
    d.write(0x1C, 0x7F);
    d.write(0x6C, flg);
    d.write(0x4C, 0x01); // KON voice 0
}

#[test]
fn voice_makes_sound() {
    let mut apu = Apu::new();
    start_voice(&mut apu, 0x20);
    let b = &mut apu.bus;
    let mut peak = 0i32;
    for _ in 0..2000 {
        let (l, r) = b.dsp.sample(&mut b.aram);
        assert_eq!(l, r);
        peak = peak.max((l as i32).abs());
    }
    assert!(peak > 10_000, "peak {peak}");
    assert_eq!(b.dsp.read(0x08), 0x7F, "envelope reached the top");
    assert_ne!(b.dsp.read(0x7C) & 1, 0, "ENDX after looping");

    // KOFF: the release takes the envelope down by 8 a sample.
    b.dsp.write(0x5C, 0x01);
    for _ in 0..300 {
        b.dsp.sample(&mut b.aram);
    }
    assert_eq!(b.dsp.read(0x08), 0);

    // Through the whole APU: samples come out at 32 kHz (one per 32 SMP cycles).
    let mut out = Vec::new();
    apu.drain_samples(&mut out);
    let c = apu.cycles();
    apu.run_until(c + 32 * 100);
    out.clear();
    apu.drain_samples(&mut out);
    assert!((199..=202).contains(&out.len()), "{} values", out.len());
}

#[test]
fn mute_and_soft_reset() {
    let mut apu = Apu::new();
    // FLG reset value $E0: soft reset + mute; nothing comes out.
    start_voice(&mut apu, 0xE0);
    let b = &mut apu.bus;
    for _ in 0..500 {
        assert_eq!(b.dsp.sample(&mut b.aram), (0, 0));
    }
}

#[test]
fn echo_writes_into_aram() {
    let mut apu = Apu::new();
    start_voice(&mut apu, 0x00); // echo writes enabled
    let b = &mut apu.bus;
    b.aram[0x4000..0x5000].fill(0x55);
    let d = &mut b.dsp;
    d.write(0x6D, 0x40); // ESA = $4000
    d.write(0x7D, 0x01); // EDL = 1: 2 KiB
    d.write(0x4D, 0x01); // EON voice 0
    d.write(0x0F, 0x7F); // FIR0
    d.write(0x0D, 0x00); // EFB
    d.write(0x2C, 0x7F); // EVOL
    d.write(0x3C, 0x7F);
    for _ in 0..1500 {
        b.dsp.sample(&mut b.aram);
    }
    let buf = &b.aram[0x4000..0x4800];
    assert!(buf.iter().any(|&x| x != 0x55), "echo buffer written");
    assert!(buf.chunks(2).all(|w| w[0] & 1 == 0), "bit 0 of every echo sample is clear");
    assert!(b.aram[0x4800..0x5000].iter().all(|&x| x == 0x55), "nothing past EDL");

    // ECEN set: no more writes.
    b.dsp.write(0x6C, 0x20);
    b.aram[0x4000..0x4800].fill(0x11);
    for _ in 0..600 {
        b.dsp.sample(&mut b.aram);
    }
    assert!(b.aram[0x4000..0x4800].iter().all(|&x| x == 0x11));
}

#[test]
fn noise_and_pitch_modulation_run() {
    let mut apu = Apu::new();
    start_voice(&mut apu, 0x3C); // noise rate $1C, echo off
    let b = &mut apu.bus;
    b.dsp.write(0x3D, 0x01); // NON voice 0
    let mut seen = std::collections::HashSet::new();
    for _ in 0..1000 {
        seen.insert(b.dsp.sample(&mut b.aram).0);
    }
    assert!(seen.len() > 50, "noise varies ({} values)", seen.len());
}

#[test]
fn ipl_rom_switch() {
    let mut apu = Apu::new();
    let b = &mut apu.bus;
    b.aram[0xFFC0] = 0x12;
    assert_eq!(b.read(0xFFC0), ipl::IPL[0]);
    b.write_io(0xF1, 0x00);
    assert_eq!(b.read(0xFFC0), 0x12);
    // Writes always land in RAM, ROM mapped or not.
    b.write_io(0xF1, 0x80);
    b.write(0xFFC1, 0x34);
    assert_eq!(b.aram[0xFFC1], 0x34);
}
