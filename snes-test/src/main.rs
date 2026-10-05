//! `snes-test`: run a ROM headless, print its header, hash or dump the frame.

use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(about = "Mulberry's headless test harness")]
struct Args {
    rom: PathBuf,
    /// Print the decoded header and exit.
    #[arg(long)]
    header: bool,
    /// Frames to run.
    #[arg(long, default_value_t = 60)]
    frames: u32,
    /// Print this many SRAM bytes (hex) after the run.
    #[arg(long, default_value_t = 8)]
    sram: usize,
    /// Write the final frame as a PNG.
    #[arg(long)]
    png: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let data = snes_test::load_rom(&args.rom)?;
    let cart = snes_core::cart::Cart::load(&data)?;
    let h = &cart.header;
    println!(
        "{}\t{}\t{:?}\tsram={}\tchips={:?}\tscore={}",
        args.rom.display(),
        h.mapping.name(),
        h.title,
        h.sram_size,
        h.chips,
        h.score
    );
    if args.header {
        return Ok(());
    }
    let mut snes = snes_core::Snes::new(cart);
    let start = std::time::Instant::now();
    for _ in 0..args.frames {
        snes.run_frame();
    }
    let el = start.elapsed();
    let (_, w, hgt) = snes.frame();
    println!(
        "{} frames in {:.2?} ({:.0} fps); frame {w}x{hgt} hash {:016x}",
        args.frames,
        el,
        args.frames as f64 / el.as_secs_f64(),
        snes_test::frame_hash(&snes)
    );
    let sram = &snes.bus.cart.sram;
    if !sram.is_empty() {
        let n = sram.len().min(args.sram);
        println!("sram[0..{n}] = {:02x?}  backdrop = {:04x}", &sram[..n], snes.bus.ppu.cgram[0]);
    }
    if let Some(p) = args.png {
        snes_test::write_png(&snes, &p)?;
    }
    Ok(())
}
