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
    /// Input script (TOML, see `snes_test::InputScript`).
    #[arg(long)]
    input: Option<PathBuf>,
    /// Also write `<png stem>-<frame>.png` at these frames (comma-separated).
    #[arg(long, value_delimiter = ',')]
    shots: Vec<u32>,
    /// Print the PPU's mode / screen registers at these frames (comma-separated).
    #[arg(long, value_delimiter = ',')]
    ppu: Vec<u32>,
    /// Print the echo registers on every frame where echo is enabled.
    #[arg(long)]
    echo_watch: bool,
    /// Print the S-DSP's echo / mixing registers after the run.
    #[arg(long)]
    dsp: bool,
    /// Write all audio (32 kHz stereo, 16-bit) to this WAV file.
    #[arg(long)]
    wav: Option<PathBuf>,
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
    let script = match &args.input {
        Some(p) => snes_test::InputScript::load(p)?,
        None => snes_test::InputScript::default(),
    };
    let start = std::time::Instant::now();
    let shot_base = args.png.clone().unwrap_or_else(|| PathBuf::from("shot.png"));
    let mut shot_err = None;
    let mut audio: Vec<i16> = Vec::new();
    let want_audio = args.wav.is_some();
    snes_test::run_with_input(&mut snes, &script, args.frames, |f, s| {
        if want_audio {
            s.drain_audio(&mut audio);
        }
        if args.echo_watch {
            let d = |a: u8| s.bus.apu.dsp_read(a);
            if d(0x4D) != 0 || d(0x2C) != 0 || d(0x3C) != 0 || d(0x6C) & 0x20 == 0 {
                println!("echo@{f}: EON {:02x} EVOL {:02x}/{:02x} FLG {:02x} EDL {}", d(0x4D), d(0x2C), d(0x3C), d(0x6C), d(0x7D) & 15);
            }
        }
        if args.ppu.contains(&f) {
            let p = &s.bus.ppu;
            println!(
                "ppu@{f}: mode {} (BG3 prio {}) tiles {:x} SETINI {:02x} TM {:02x} TS {:02x} CGWSEL {:02x} CGADSUB {:02x} mosaic {:02x} frame {}x{}",
                p.bgmode & 7, (p.bgmode >> 3) & 1, p.bgmode >> 4, p.setini, p.tm, p.ts, p.cgwsel, p.cgadsub, p.mosaic,
                p.frame_width, p.frame_height
            );
        }
        if args.shots.contains(&f) {
            let p = shot_base.with_file_name(format!(
                "{}-{f:05}.png",
                shot_base.file_stem().unwrap().to_string_lossy()
            ));
            if let Err(e) = snes_test::write_png(&*s, &p) {
                shot_err = Some(e);
            }
        }
    })?;
    if let Some(e) = shot_err {
        return Err(e);
    }
    if args.dsp {
        let d = |a: u8| snes.bus.apu.dsp_read(a);
        println!(
            "dsp: MVOL {:02x}/{:02x} EVOL {:02x}/{:02x} FLG {:02x} (echo writes {}) EON {:02x} EDL {} ESA {:02x} EFB {:02x} KON-ever voices: ENVX {:?}",
            d(0x0C), d(0x1C), d(0x2C), d(0x3C), d(0x6C),
            if d(0x6C) & 0x20 == 0 { "on" } else { "off" },
            d(0x4D), d(0x7D) & 15, d(0x6D), d(0x0D),
            (0..8).map(|v| d(v * 0x10 + 8)).collect::<Vec<_>>()
        );
    }
    if let Some(p) = &args.wav {
        snes.drain_audio(&mut audio);
        snes_test::write_wav(p, &audio)?;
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
