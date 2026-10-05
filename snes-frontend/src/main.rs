//! Mulberry: the SNES player. Until the window lands (M4) only the headless runner works:
//! `mulberry --headless --frames N --dump-screen out.png rom.sfc`.

use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "mulberry", version, about = "Mulberry, a SNES emulator (Fruit Basket No. 8)")]
struct Args {
    /// The game: .sfc / .smc, or a .zip holding one.
    rom: Option<PathBuf>,
    /// Run without a window.
    #[arg(long)]
    headless: bool,
    /// With --headless: frames to run.
    #[arg(long, default_value_t = 600)]
    frames: u32,
    /// With --headless: write the last frame here as a PNG.
    #[arg(long)]
    dump_screen: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let Some(rom) = args.rom else {
        anyhow::bail!("mulberry: give a ROM (the library window arrives in M4)");
    };
    if !args.headless {
        anyhow::bail!("mulberry: the window arrives in M4; use --headless");
    }
    let snes = snes_test::run_rom(&rom, args.frames)?;
    if let Some(p) = args.dump_screen {
        snes_test::write_png(&snes, &p)?;
    }
    println!("{:016x}", snes_test::frame_hash(&snes));
    Ok(())
}
