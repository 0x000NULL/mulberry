//! `snes-test`: inspect a cartridge header (more modes arrive with the machine).

use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(about = "Mulberry's headless test harness")]
struct Args {
    rom: PathBuf,
    /// Print the decoded header and exit.
    #[arg(long)]
    header: bool,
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
    Ok(())
}
