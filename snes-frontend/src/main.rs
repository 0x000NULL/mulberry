//! Mulberry, the desktop player for snes-core: minifb window, cpal audio, gilrs gamepads, and
//! the GUI of the Fruit Basket emulators (library, play and pause chrome, save states, settings,
//! bench) on the shared `fruit-basket` crates.
//!
//! Layout: `app` (screens and the game session), `desk` (the window-resolution chrome around a
//! game: play bar, pause panel, controls panel), `ui` (basket-ui), `window` (minifb, input
//! snapshot, the game picture's fast path), `input` (SNES button masks for two players),
//! `glue` (snes-core behind the generic traits), `pixels` (the BGR555 colour table),
//! `debug_ui` (hotkeys, register dump, screenshots, title bar), `config` (CLI + constants).
//!
//! `--headless --frames N [--dump-screen out.png] rom.sfc` runs without a window and prints
//! the frame hash (`snes-test`'s); `--bench N` measures the core's speed.
//!
//! Default keys (Controls mock): arrows = D-pad, Z = B, X = A, A = Y, S = X, Q / W = L / R,
//! right Shift = Select, Enter = Start (player 2: I J K L, V B F G, R / T, 1 / 2). Esc or P
//! pause; Tab (held) fast-forward; F5 save state; F7 load state; F2 save states; F6 write the
//! .srm; F4 reset; N frame step; Backspace (held) rewind; F10 registers; F11 screenshot;
//! F12 bench. Gamepads by face position: South = B, East = A, West = Y, North = X, bumpers
//! L / R; the first pad is player 1. Keys and pad buttons are rebindable.

mod app;
mod brand;
mod config;
mod debug_ui;
mod desk;
mod glue;
mod input;
mod overlay;
mod pinned;
mod pixels;
mod recent;
mod render_tests;
mod rewind;
mod screens;
mod settings;
mod window;

// the generic half of the frontend (fruit-basket), under the module names Strawberry uses
use basket_app::{audio, icon, library, pacing, prefs, saves, slots};
use basket_ui as ui;

use anyhow::{bail, Result};
use clap::Parser;
use config::Cli;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = if cli.headless {
        headless(&cli)
    } else if let Some(n) = cli.bench {
        match &cli.rom {
            Some(rom) => glue::Console::open(rom).and_then(|mut c| bench(&mut c, n)),
            None => Err(anyhow::anyhow!("--bench needs a ROM")),
        }
    } else {
        run(&cli)
    };
    match result {
        Ok(()) => ExitCode::from(0),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

/// `--headless`: run the ROM for `--frames`, print the frame hash (`snes-test`'s xxh3-64),
/// optionally write the last frame as PNG at the size the core made it.
fn headless(cli: &Cli) -> Result<()> {
    let Some(rom) = &cli.rom else { bail!("--headless needs a ROM") };
    let snes = snes_test::run_rom(rom, cli.frames)?;
    if let Some(p) = &cli.dump_screen {
        snes_test::write_png(&snes, p)?;
    }
    println!("{:016x}", snes_test::frame_hash(&snes));
    Ok(())
}

/// Headless speed measurement; the output format is consumed by performance tracking.
fn bench(c: &mut glue::Console, frames: u32) -> Result<()> {
    let mut sink = Vec::new();
    let t0 = Instant::now();
    for _ in 0..frames {
        c.run_frame();
        sink.clear();
        c.drain_audio(&mut sink);
    }
    let dt = t0.elapsed().as_secs_f64();
    println!("{frames} frames in {dt:.2}s = {:.1} fps (hash {:016x})", frames as f64 / dt, snes_test::frame_hash(&c.snes));
    Ok(())
}

fn run(cli: &Cli) -> Result<()> {
    let mut app = app::App::new(cli)?;
    let (w, h) = app.initial_window_size();
    let title = match &app.session {
        Some(s) => format!("{} [{}]", s.game, s.code),
        None => config::APP_NAME.to_string(),
    };
    if app.session.is_none() {
        println!("library: {} folder(s)", app.library.folders().len());
    }
    let mut video = if cli.fullscreen { window::Video::new_fullscreen(&title, w, h)? } else { window::Video::new(&title, w, h)? };
    video.set_brand_icon(app::App::cache_dir().as_deref());
    app.apply_video(&mut video);
    let (vw, vh) = video.size();
    println!("window: {vw}x{vh}{}", if cli.fullscreen { " (fullscreen)" } else { "" });
    let mut pads = basket_app::pads::Gamepads::new(app.settings.ports());

    while video.is_open() && !app.quit {
        let polls = pads.poll_ports(&[&app.padmap; 2]);
        let input = video.gather_input([&app.keymap, &app.keymap_p2], &polls, Instant::now());
        app.update(&input, &video)?;
        if app.quit {
            break;
        }
        if app.settings_dirty {
            app.apply_settings(&mut video);
            pads.set_ports(app.settings.ports());
        }
        app.render(&mut video)?;
        app.pace();
    }
    let size = video.size();
    app.shutdown(size);
    Ok(())
}
