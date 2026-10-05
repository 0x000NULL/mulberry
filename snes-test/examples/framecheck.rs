//! Per-frame master clocks, SMP cycles and audio samples (debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("rom");
    let data = snes_test::load_rom(std::path::Path::new(&path)).unwrap();
    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
    let mut buf = Vec::new();
    let (mut c0, mut a0) = (snes.bus.clock, snes.bus.apu.cycles());
    snes.drain_audio(&mut buf);
    buf.clear();
    for f in 0..10 {
        snes.run_frame();
        snes.drain_audio(&mut buf);
        let (c, a) = (snes.bus.clock, snes.bus.apu.cycles());
        println!("frame {f}: clocks {} smp {} samples {} v={} frames={}", c - c0, a - a0, buf.len() / 2, snes.bus.v, snes.bus.frames);
        buf.clear();
        c0 = c;
        a0 = a;
    }
}
