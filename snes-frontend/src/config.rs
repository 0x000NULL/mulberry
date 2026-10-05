//! Command line and fixed tuning constants.

use clap::Parser;
use snes_core::cart::Region;
use std::path::PathBuf;
use std::time::Duration;

/// The product name: window title, settings header, docs.
pub const APP_NAME: &str = "Mulberry";

/// The frontend's picture (`glue::PIC_W` x `glue::PIC_H`): what the overlay, slots and the
/// library work on. The window shows the core's own frame, hi-res and interlaced included.
pub const SCREEN_W: usize = crate::glue::PIC_W;
pub const SCREEN_H: usize = crate::glue::PIC_H;
pub const SCREEN: crate::ui::Screen = crate::ui::Screen { w: SCREEN_W as u32, h: SCREEN_H as u32 };
/// Lines kept clear at the top and the bottom: none (the SNES picture is already 224 lines).
pub const OVERSCAN: usize = 0;

/// Emulated frame rate of a region: the master clock over the clocks per frame (NTSC
/// 21.477272 MHz / (1364 * 262 - 2) = 60.0988 Hz averaged over the short line of odd frames;
/// PAL 21.28137 MHz / (1364 * 312) = 50.007 Hz).
pub fn fps(region: Region) -> f64 {
    match region {
        Region::Ntsc => (236_250_000.0 / 11.0) / (1364.0 * 262.0 - 2.0),
        Region::Pal => 21_281_370.0 / (1364.0 * 312.0),
    }
}

/// One emulated frame of wall time.
pub fn frame_period(region: Region) -> Duration {
    Duration::from_secs_f64(1.0 / fps(region))
}

/// Audio ring buffer capacity (0.25 s); audio-clocked pacing keeps it near 0.05 s.
pub const AUDIO_BUFFERING: crate::audio::Buffering = crate::audio::Buffering { ring_secs: 0.25, target_secs: 0.05 };
/// Maximum relative speed adjustment applied by audio-clocked pacing (+-2%).
pub const AUDIO_PACE_MAX_ADJUST: f64 = 0.02;

/// Title bar refresh interval.
pub const TITLE_REFRESH: Duration = Duration::from_millis(500);
/// Minimum interval between window presents while fast-forwarding.
pub const FAST_FORWARD_PRESENT: Duration = Duration::from_millis(16);

#[derive(Parser, Debug, Clone)]
#[command(name = "mulberry", about = "Mulberry, a SNES emulator (Fruit Basket No. 8)", version)]
pub struct Cli {
    /// ROM file: a .sfc / .smc, or a .zip containing one. Without it the library opens.
    pub rom: Option<PathBuf>,
    /// Fixed picture scale (256x224 * N) and a window that fits it exactly; default: the
    /// 1280x800 design size with the largest whole-number picture that fits.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=10))]
    pub scale: Option<u32>,
    /// Start the ROM from save-state slot N (1-8); an empty or unreadable slot boots normally.
    #[arg(long, value_name = "N", requires = "rom", value_parser = clap::value_parser!(u8).range(1..=8))]
    pub slot: Option<u8>,
    /// Start the ROM from power-on, without the resume point, whatever Settings › Resume says.
    /// The resume point is kept; quitting this run replaces it as usual.
    #[arg(long, requires = "rom")]
    pub no_resume: bool,
    /// Borderless window covering the display, for this run only (nothing is saved).
    #[arg(long, conflicts_with = "scale")]
    pub fullscreen: bool,
    /// The pause menu's QUIT exits the program (code 0) instead of returning to the library.
    #[arg(long)]
    pub exit_on_quit: bool,
    /// Extra library folder (repeatable). The folder of a ROM given on the command line is
    /// always included.
    #[arg(long, value_name = "DIR")]
    pub library: Vec<PathBuf>,
    /// Do not open an audio device; pacing uses the wall clock only.
    #[arg(long)]
    pub no_audio: bool,
    /// Open the audio device but output silence (pacing still follows the audio clock).
    #[arg(long)]
    pub mute: bool,
    /// Run N frames headless, print fps and the framebuffer hash, then exit.
    #[arg(long, value_name = "N")]
    pub bench: Option<u32>,
    /// Disable frame pacing: run as fast as the host allows.
    #[arg(long)]
    pub fullspeed: bool,
    /// Quit after N emulated frames (automated smoke tests).
    #[arg(long, hide = true, value_name = "N")]
    pub exit_after: Option<u64>,
    /// Run without a window: N frames (`--frames`), then print the frame hash (as `snes-test`
    /// does).
    #[arg(long)]
    pub headless: bool,
    /// Frames to run headless.
    #[arg(long, default_value_t = 600)]
    pub frames: u32,
    /// Headless: write the final frame as PNG.
    #[arg(long, value_name = "PNG")]
    pub dump_screen: Option<PathBuf>,
}

impl Cli {
    /// The command-line ROM picks up where the last session quit (per Settings › Resume): not
    /// when it starts from a slot, nor with `--no-resume`.
    pub fn offers_resume(&self) -> bool {
        self.slot.is_none() && !self.no_resume
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_period_matches_the_ntsc_rate() {
        let ntsc = fps(Region::Ntsc);
        assert!((ntsc - 60.0988).abs() < 1e-3, "{ntsc}");
        let p = frame_period(Region::Ntsc);
        assert!((p.as_secs_f64() - 1.0 / ntsc).abs() < 1e-9);
        assert!((fps(Region::Pal) - 50.007).abs() < 1e-2, "{}", fps(Region::Pal));
        assert_eq!(SCREEN, crate::ui::Screen { w: 256, h: 224 });
    }

    #[test]
    fn slot_flag_needs_a_rom_and_a_slot_in_range() {
        let cli = Cli::try_parse_from(["mulberry", "--slot", "3", "game.sfc"]).unwrap();
        assert_eq!(cli.slot, Some(3));
        assert_eq!(Cli::try_parse_from(["mulberry", "game.sfc"]).unwrap().slot, None);
        for bad in ["0", "9", "x"] {
            assert!(Cli::try_parse_from(["mulberry", "--slot", bad, "game.sfc"]).is_err(), "--slot {bad}");
        }
        assert!(Cli::try_parse_from(["mulberry", "--slot", "2"]).is_err());
    }

    #[test]
    fn no_resume_needs_a_rom_and_turns_the_resume_offer_off() {
        assert!(Cli::try_parse_from(["mulberry", "game.sfc"]).unwrap().offers_resume());
        let cli = Cli::try_parse_from(["mulberry", "game.sfc", "--no-resume"]).unwrap();
        assert!(cli.no_resume && !cli.offers_resume());
        assert!(!Cli::try_parse_from(["mulberry", "--slot", "2", "game.sfc"]).unwrap().offers_resume());
        let cli = Cli::try_parse_from(["mulberry", "game.sfc", "--no-resume", "--fullscreen", "--exit-on-quit"]).unwrap();
        assert!(cli.fullscreen && cli.exit_on_quit && !cli.offers_resume());
        assert!(Cli::try_parse_from(["mulberry", "--no-resume"]).is_err());
    }

    #[test]
    fn couch_flags_parse() {
        let cli = Cli::try_parse_from(["mulberry", "game.sfc", "--fullscreen", "--exit-on-quit", "--slot", "1"]).unwrap();
        assert!(cli.fullscreen && cli.exit_on_quit);
        let cli = Cli::try_parse_from(["mulberry", "game.sfc"]).unwrap();
        assert!(!cli.fullscreen && !cli.exit_on_quit);
        assert!(Cli::try_parse_from(["mulberry", "game.sfc", "--fullscreen", "--scale", "3"]).is_err());
    }

    #[test]
    fn headless_command_line_parses() {
        let c = Cli::parse_from(["mulberry", "--headless", "--frames", "60", "--dump-screen", "out.png", "rom.sfc"]);
        assert!(c.headless);
        assert_eq!(c.frames, 60);
        assert_eq!(c.dump_screen, Some(PathBuf::from("out.png")));
        assert_eq!(c.rom, Some(PathBuf::from("rom.sfc")));
        let c = Cli::parse_from(["mulberry", "--bench", "1200", "--no-audio", "rom.sfc"]);
        assert_eq!((c.bench, c.no_audio, c.headless), (Some(1200), true, false));
    }
}
