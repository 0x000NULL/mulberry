//! DSP-1 command trace over a frame window (debugging aid):
//! dsptrace <rom> <input.toml> <from> <to>
use snes_core::coproc::Coproc;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = snes_test::load_rom(std::path::Path::new(&a[1])).unwrap();
    let script = snes_test::InputScript::load(std::path::Path::new(&a[2])).unwrap();
    let (from, to): (u32, u32) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let mut snes = snes_core::Snes::from_rom(&data).unwrap();
    snes_test::run_with_input(&mut snes, &script, to, |f, s| {
        if let Coproc::Dsp1(d) = &mut s.bus.cart.coproc {
            if f == from {
                d.trace = Some(Vec::new());
            }
            if let Some(t) = d.trace.as_mut() {
                for (op, p, o) in t.drain(..) {
                    println!("{f} {op:02X} {:?} -> {:?}", p, o.iter().map(|&v| v as i16).collect::<Vec<_>>());
                }
            }
        }
    })
    .unwrap();
}
