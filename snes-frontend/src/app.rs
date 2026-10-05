//! Application state machine: which screen is up, the running game session, and the per-frame
//! update/render split that `main.rs` drives.
//!
//! Screens: Library (01), Game (playing inside the desktop chrome; paused with the side panel,
//! or its Controls page, `desk`), Save states (03), Settings (04), Bench (D). Only the Game
//! screen (unpaused) and the Bench (running) advance the emulator.

use crate::audio::AudioOut;
use crate::config::{self, Cli, AUDIO_PACE_MAX_ADJUST, FAST_FORWARD_PRESENT, TITLE_REFRESH};
use crate::debug_ui::{self, Hotkey, HotkeyMap, TitleInfo};
use crate::desk::{self, ControlsOutcome, ControlsPanel, PauseCtx, PauseOutcome, PausePanel, PlayHit, PlayInfo};
use crate::glue::{Console, Machine, SNES_SLOTS};
use crate::library::Library;
use crate::overlay::Overlay;
use crate::pacing::{paced_period, FpsCounter, Pacer};
use crate::rewind::Rewind;
use crate::saves::SaveManager;
use crate::screens::bench::{BenchCtx, BenchOutcome, BenchScreen};
use crate::screens::library::{LibraryOutcome, LibraryScreen};
use crate::screens::settings::{SettingsCtx, SettingsOutcome, SettingsScreen};
use crate::screens::states::{StatesCtx, StatesOutcome, StatesScreen};
use crate::settings::{AudioMode, KeyBindings, PadBindings, PictureSize, PixelAspect, ResumeMode, Settings};
use crate::slots::{self, SlotSet};
use crate::ui::fmt::frames_to_secs;
use crate::ui::input::{Action, KeyMap, PadMap, UiInput};
use crate::ui::{self, Canvas, Fonts, NIGHT};
use crate::window::{base_lines, Chrome, Filter, Frame, Video};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    Library,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Library,
    Game,
    SaveStates { back: Back },
    Settings { back: Back },
    Bench,
}

pub const TOAST_TIME: Duration = Duration::from_millis(1500);
/// Frames between rewind states (rewinding plays back at this many times real speed).
pub const REWIND_EVERY: u64 = 2;
/// The pause panel's "Fast forward 2×".
pub const LATCHED_FF: u32 = 2;

/// The title a ROM file gives the game: the library's display name of its file name.
pub fn game_title(rom: &Path) -> String {
    let file = rom.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match crate::library::names::from_file_name(&file) {
        Some(n) => n.title,
        None => rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "SNES".into()),
    }
}

/// The paused game's panel: the pause menu or its Controls page.
pub enum Panel {
    Pause(PausePanel),
    Controls(ControlsPanel),
}

/// A loaded game and everything that runs it.
pub struct Session {
    pub console: Console,
    pub rom: PathBuf,
    pub game: String,
    pub code: String,
    /// The library's save id (`battery` / `none`).
    pub save: String,
    pub saves: SaveManager,
    /// When the `.srm` was last written this session.
    pub srm_written: Option<SystemTime>,
    pub slots: SlotSet,
    pub audio: Option<AudioOut>,
    pub pacer: Pacer,
    pub fps: FpsCounter,
    /// The emulated frame rate of the game's region.
    pub rate: f64,
    pub paused: bool,
    pub fast: bool,
    /// The pause panel's "Fast forward 2×": on until switched off.
    pub fast_latched: bool,
    was_fast: bool,
    /// Frames emulated in this session (also the autosave clock).
    pub frames: u64,
    samples: Vec<[i16; 2]>,
    last_present: Instant,
    last_title: Instant,
    pub started: Instant,
    pub panel: Option<Panel>,
    pub toast: Option<(String, Instant)>,
    /// Scratch picture the overlay draws into (never the core's own frame).
    scratch: Vec<u16>,
    /// Host time of the last `step()` and the wall time between the last two steps (Bench).
    pub host_ms: f64,
    pub paced_ms: f64,
    last_step: Option<Instant>,
    /// Frames between `.srm` writes (Settings › Saves).
    pub autosave_frames: u64,
    /// The last seconds of play (Settings › Rewind), and whether the last frame went backwards.
    pub rewind: Rewind,
    rewinding: bool,
    /// The live input of both ports, re-applied after every state load.
    input: [u16; 2],
    /// Frames run ahead of the real one and shown in its place (Settings › Run-ahead, 0-2).
    pub run_ahead: u8,
    /// RESUME / START OVER is showing over this picture (the place the last session quit).
    pub resume_prompt: Option<Vec<u16>>,
}

impl Session {
    pub fn new(rom: &Path, audio_mode: AudioMode, device: Option<&str>, volume: u8) -> Result<Self> {
        let mut console = Console::open(rom)?;
        let game = game_title(rom);
        let code = crate::glue::code_of(console.game_code.as_deref(), console.crc32());
        let save = crate::glue::save_kind(console.battery).to_string();
        println!("rom: {game} [{code}] {:?}, {}", console.region, console.cartridge_line());
        let saves = SaveManager::new(crate::glue::save_path_for(rom));
        match saves.load(&mut Machine(&mut console)) {
            Ok(true) => println!("loaded save {}", saves.path().display()),
            Ok(false) => {}
            Err(e) => eprintln!("warning: {e:#}"),
        }
        let slots = crate::glue::scan_slots(rom);
        let audio = if audio_mode == AudioMode::Off {
            None
        } else {
            match AudioOut::open_on(console.audio_rate() as f64, audio_mode == AudioMode::Muted, device, config::AUDIO_BUFFERING) {
                Ok(a) => {
                    a.set_gain(crate::audio::volume_gain(volume));
                    Some(a)
                }
                Err(e) => {
                    eprintln!("warning: audio unavailable ({e:#}); running without sound");
                    None
                }
            }
        };
        let now = Instant::now();
        let rate = config::fps(console.region);
        Ok(Session {
            console,
            rom: rom.to_path_buf(),
            game,
            code,
            save,
            saves,
            srm_written: None,
            slots,
            audio,
            pacer: Pacer::new(),
            fps: FpsCounter::new(),
            rate,
            paused: false,
            fast: false,
            fast_latched: false,
            was_fast: false,
            frames: 0,
            samples: Vec::with_capacity(4096),
            last_present: now,
            last_title: now,
            started: now,
            panel: None,
            toast: None,
            scratch: vec![0u16; config::SCREEN_W * config::SCREEN_H],
            host_ms: 0.0,
            paced_ms: 0.0,
            last_step: None,
            autosave_frames: 60,
            rewind: Rewind::new(0),
            rewinding: false,
            input: [0; 2],
            run_ahead: 0,
            resume_prompt: None,
        })
    }

    /// Run one emulated frame and feed audio/saves; `fast` drops audio.
    pub fn step(&mut self) {
        let t0 = Instant::now();
        if let Some(last) = self.last_step {
            self.paced_ms = t0.duration_since(last).as_secs_f64() * 1000.0;
        }
        self.last_step = Some(t0);
        if self.rewinding {
            self.rewinding = false;
            self.resync();
        }
        self.console.run_frame();
        if self.rewind.enabled() && self.frames.is_multiple_of(REWIND_EVERY) {
            self.rewind.push(self.console.save_state());
        }
        self.host_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.frames += 1;
        self.console.drain_audio(&mut self.samples);
        if let Some(a) = &mut self.audio
            && !self.fast
        {
            a.set_src_rate(self.console.audio_rate() as f64);
            a.push(&self.samples);
        }
        self.samples.clear();
        self.saves.poll(&mut Machine(&mut self.console));
        if self.frames.is_multiple_of(self.autosave_frames.max(1)) {
            self.flush_save();
        }
        self.run_ahead_frames();
        self.fps.tick();
    }

    /// Run-ahead: from the real frame just played, run `run_ahead` more with the same input,
    /// keep their picture and throw away their sound, then load the real frame back. The game
    /// reacts to a press `run_ahead` frames sooner on screen; rewind and saves only ever see
    /// real frames. `load_state` keeps the live picture.
    fn run_ahead_frames(&mut self) {
        if self.run_ahead == 0 || self.fast {
            return;
        }
        let real = self.console.save_state();
        for _ in 0..self.run_ahead {
            self.console.run_frame();
        }
        self.console.drain_audio(&mut self.samples);
        self.samples.clear();
        // the core's load keeps the live (run-ahead) picture
        if self.console.load_state(&real).is_ok() {
            self.reapply_input();
        }
    }

    /// A state load brings back the input of the moment it was saved: put the live one back.
    fn reapply_input(&mut self) {
        let [a, b] = self.input;
        self.set_buttons(a, b);
    }

    pub fn flush_save(&mut self) {
        match self.saves.flush(&mut Machine(&mut self.console)) {
            Ok(true) => {
                println!("save written: {}", self.saves.path().display());
                self.srm_written = Some(SystemTime::now());
            }
            Ok(false) => {}
            Err(e) => eprintln!("save failed: {e:#}"),
        }
    }

    /// ".srm written 14:32", or empty before the first write.
    pub fn srm_note(&self) -> String {
        match self.srm_written {
            Some(t) => format!(".srm written {}", crate::ui::fmt::fmt_when(t)),
            None => String::new(),
        }
    }

    /// Audio queue reset after a state load or a fast-forward edge.
    pub fn resync(&mut self) {
        if let Some(a) = &mut self.audio {
            a.flush();
        }
        self.pacer.reset();
        self.fps.reset();
    }

    pub fn set_fast(&mut self, held: bool) {
        self.fast = (held || self.fast_latched) && !self.paused;
        if self.fast != self.was_fast {
            self.resync();
            self.was_fast = self.fast;
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            if !paused {
                self.pacer.reset();
                self.fps.reset();
            }
        }
    }

    /// Play one frame backwards: load the newest rewind state and run a frame from it (the
    /// picture is not part of a state), without sound. False when there is nothing left.
    pub fn rewind_step(&mut self) -> bool {
        if !self.rewinding {
            // the newest state is this frame (or the one before): start one further back
            self.rewind.pop();
        }
        let Some(state) = self.rewind.pop() else { return false };
        if self.console.load_state(&state).is_err() {
            self.rewind.clear();
            return false;
        }
        self.rewinding = true;
        self.reapply_input();
        self.console.run_frame();
        self.console.drain_audio(&mut self.samples);
        self.samples.clear();
        self.fps.tick();
        true
    }

    /// Seconds of rewind to keep (0 = off).
    pub fn set_rewind_seconds(&mut self, secs: u32) {
        self.rewind.set_capacity((secs as f64 * self.rate / REWIND_EVERY as f64).round() as usize);
    }

    /// The two players' buttons (`snes_core::bus::button` bits).
    pub fn set_buttons(&mut self, p1: u16, p2: u16) {
        self.console.set_buttons(0, p1);
        self.console.set_buttons(1, p2);
        self.input = [p1, p2];
    }

    /// Press the console's reset button.
    pub fn reset(&mut self) {
        self.flush_save();
        self.console.reset();
        self.resync();
    }

    /// Play time as the design counts it: frames rendered by the machine.
    pub fn play_secs(&self) -> u64 {
        frames_to_secs(self.console.frame_count(), self.rate)
    }

    pub fn show_toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        println!("{text}");
        self.toast = Some((text, Instant::now()));
    }

    /// Save the machine into `slot`.
    pub fn save_slot(&mut self, slot: u8) -> Result<()> {
        let play = self.play_secs();
        let meta = SNES_SLOTS.save(&Machine(&mut self.console), &self.rom, slot, play)?;
        self.slots.set(meta);
        Ok(())
    }

    /// `--slot N`: load `slot` into the freshly booted machine. A failed load leaves the boot
    /// untouched (the core swaps in the decoded state only on success), so play goes on from it.
    pub fn load_start_slot(&mut self, slot: u8) -> bool {
        match self.load_slot(slot) {
            Ok(()) => {
                println!("loaded slot {slot}");
                true
            }
            Err(e) => {
                eprintln!("error: slot {slot}: {e}; starting from a fresh boot");
                false
            }
        }
    }

    pub fn load_slot(&mut self, slot: u8) -> Result<(), slots::SlotError> {
        let meta = SNES_SLOTS.load(&mut Machine(&mut self.console), &self.rom, slot)?;
        self.slots.set(meta);
        self.state_loaded();
        Ok(())
    }

    fn state_loaded(&mut self) {
        self.reapply_input();
        self.resync();
    }

    /// Keep the place on quitting (`RESUME_SLOT`, never one of the eight).
    pub fn save_resume(&mut self) -> Result<()> {
        let play = self.play_secs();
        SNES_SLOTS.save(&Machine(&mut self.console), &self.rom, crate::glue::RESUME_SLOT, play)?;
        Ok(())
    }

    /// The picture of a loadable resume state, if there is one.
    pub fn resume_picture(&self) -> Option<Vec<u16>> {
        match SNES_SLOTS.read_meta(&self.rom, crate::glue::RESUME_SLOT) {
            Ok(m) if m.broken.is_none() => Some(m.frame_full),
            Ok(m) => {
                eprintln!("resume: {}", m.broken.unwrap_or_default());
                None
            }
            Err(_) => None,
        }
    }

    /// Go back to where the last session quit.
    pub fn load_resume(&mut self) -> Result<(), slots::SlotError> {
        SNES_SLOTS.load(&mut Machine(&mut self.console), &self.rom, crate::glue::RESUME_SLOT)?;
        self.state_loaded();
        Ok(())
    }

    /// At the start of a game: resume straight away, or show the prompt, when there is a place
    /// to resume.
    pub fn offer_resume(&mut self, mode: ResumeMode) {
        if mode == ResumeMode::Off {
            return;
        }
        let Some(picture) = self.resume_picture() else { return };
        if mode == ResumeMode::Always {
            self.answer_resume(true);
        } else {
            self.set_paused(true);
            self.resume_prompt = Some(picture);
        }
    }

    /// The prompt's answer: resume (true) or start over; play starts either way.
    pub fn answer_resume(&mut self, resume: bool) {
        self.resume_prompt = None;
        self.set_paused(false);
        if resume {
            match self.load_resume() {
                Ok(()) => self.show_toast("RESUMED"),
                Err(e) => {
                    eprintln!("resume: {e}");
                    self.show_toast("COULDN'T RESUME");
                }
            }
        }
    }

    pub fn title(&self) -> String {
        debug_ui::format_title(&TitleInfo {
            game: &self.game,
            code: &self.code,
            fps: self.fps.fps,
            paused: self.paused,
            fast_forward: self.fast,
            audio: self.audio.as_ref().map(|a| (a.device_rate(), a.underruns())),
        })
    }

    /// The frame to present: the core's own frame, or the 256x224 picture with the overlay (a
    /// toast or the resume prompt) drawn on a copy.
    fn frame_to_present(&mut self, now: Instant) -> Frame<'_> {
        if let Some((_, t)) = self.toast
            && now.duration_since(t) >= TOAST_TIME
        {
            self.toast = None;
        }
        if self.toast.is_none() && self.resume_prompt.is_none() {
            let (px, w, h) = self.console.frame();
            return Frame { px, w, h };
        }
        match &self.resume_prompt {
            Some(p) if p.len() == self.scratch.len() => self.scratch.copy_from_slice(p),
            _ => self.scratch.copy_from_slice(self.console.framebuffer()),
        }
        let mut o = Overlay::new(&mut self.scratch);
        if self.resume_prompt.is_some() {
            o.dim();
            crate::overlay::resume::draw(&mut o);
        } else if let Some((text, _)) = &self.toast {
            o.toast(text);
        }
        Frame { px: &self.scratch, w: config::SCREEN_W, h: config::SCREEN_H }
    }
}

/// `<rom stem>.controls.toml` beside the game: the Controls page's layout for this game.
pub fn controls_path(rom: &Path) -> PathBuf {
    rom.with_extension("controls.toml")
}

/// A game's own key layout (both keyboards and the pad), when it has one.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GameControls {
    pub keymap: KeyBindings,
    pub keymap_p2: KeyBindings,
    pub gamepad: PadBindings,
}

impl GameControls {
    pub fn load(rom: &Path) -> Option<GameControls> {
        toml::from_str(&std::fs::read_to_string(controls_path(rom)).ok()?).ok()
    }

    pub fn save(&self, rom: &Path) -> Result<()> {
        std::fs::write(controls_path(rom), toml::to_string(self)?)?;
        Ok(())
    }
}

/// Run-time options: the command line plus what the settings file resolved to.
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub fullspeed: bool,
    pub exit_after: Option<u64>,
    /// `--scale N` was given: the window opens at exactly the picture's size.
    pub exact_window: bool,
    /// `--fullscreen`: borderless at the display size for this run, picture only.
    pub fullscreen: bool,
    /// `--exit-on-quit`: quitting the game ends the program instead of opening the library.
    pub exit_on_quit: bool,
}

pub struct App {
    pub screen: Screen,
    pub session: Option<Session>,
    /// Player 1's and player 2's keyboards, and the layout every gamepad shares (the game's
    /// own while one with a saved layout is running).
    pub keymap: KeyMap,
    pub keymap_p2: KeyMap,
    pub padmap: PadMap,
    pub hotkeys: HotkeyMap,
    pub opts: RunOptions,
    pub canvas: Canvas,
    pub quit: bool,
    /// Current slot (1..=8): what F5/F7 act on; the last slot used in any menu.
    pub slot_cursor: u8,
    pub bench: BenchScreen,
    pub library: Library,
    library_screen: LibraryScreen,
    /// The games played most recently (the library's RECENT tab).
    recent: crate::recent::Recent,
    /// The window title names the game; in the library it is set once.
    title_is_library: bool,
    pub settings: Settings,
    settings_path: Option<PathBuf>,
    settings_screen: SettingsScreen,
    audio_devices: Vec<String>,
    /// Settings changed: re-apply to the video/audio/session on the next loop iteration.
    pub settings_dirty: bool,
    /// Fast-forward speed limit as a multiple of real time (None = as fast as the host allows).
    pub ff_limit: Option<u32>,
    /// The save-states screen while it is open, and (without a session) the game it shows.
    states: Option<StatesScreen>,
    states_rom: Option<(PathBuf, String, SlotSet)>,
    /// Frame step requested while paused (N).
    step: bool,
    pad_pause: crate::input::PadPause,
    /// The playing chrome, redrawn only when its text or the window size changes.
    chrome: Option<CachedChrome>,
}

/// The playing chrome with the text it was drawn for and its click targets.
type CachedChrome = (String, Chrome, Vec<(desk::R, PlayHit)>);

/// The folder name under the user's config and cache dirs.
pub const APP_DIR: &str = "mulberry";

impl App {
    pub fn new(cli: &Cli) -> Result<Self> {
        let settings_path = Settings::default_path();
        let mut settings = settings_path.as_deref().map(Settings::load).unwrap_or_default();
        settings.apply_cli(cli);
        let opts = RunOptions { fullspeed: cli.fullspeed, exit_after: cli.exit_after, exact_window: cli.scale.is_some(), fullscreen: cli.fullscreen, exit_on_quit: cli.exit_on_quit };
        let keymap = settings.to_keymap();
        let keymap_p2 = settings.to_keymap_p2();
        let padmap = settings.to_padmap();
        let hotkeys = settings.to_hotkeys();
        let ff_limit = settings.ff_limit.factor();
        let folders = Self::library_folders(&settings, cli.rom.as_deref());
        let library = Library::new(folders, Self::cache_dir(), std::sync::Arc::new(crate::glue::SnesPlatform));
        let mut app = App {
            screen: Screen::Library,
            session: None,
            keymap,
            keymap_p2,
            padmap,
            hotkeys,
            opts,
            canvas: Canvas::new(ui::tokens::layout::DESIGN_W, ui::tokens::layout::DESIGN_H, Fonts::new()),
            quit: false,
            slot_cursor: 1,
            bench: BenchScreen::new(),
            library,
            library_screen: LibraryScreen::new(),
            recent: crate::recent::Recent::load(Self::cache_dir().map(|d| d.join("recent.toml"))),
            title_is_library: false,
            settings,
            settings_path,
            settings_screen: SettingsScreen::new(),
            audio_devices: AudioOut::list_devices(),
            settings_dirty: false,
            ff_limit,
            states: None,
            states_rom: None,
            step: false,
            pad_pause: crate::input::PadPause::default(),
            chrome: None,
        };
        app.library_screen.set_tab(app.settings.library_tab);
        app.library_screen.set_favourites(&app.settings.favourites);
        app.library_screen.set_recent(&app.recent.paths());
        if let Some(rom) = &cli.rom {
            app.start_game(rom, cli.offers_resume())?;
            app.library_screen.select(rom);
            if let Some(n) = cli.slot {
                app.slot_cursor = n;
                if let Some(s) = app.session.as_mut() {
                    s.load_start_slot(n);
                }
            }
        }
        Ok(app)
    }

    /// `<cache dir>/mulberry`: the library index, title captures and the window icon.
    pub fn cache_dir() -> Option<PathBuf> {
        dirs::cache_dir().map(|d| d.join(APP_DIR))
    }

    /// Settings folders, then the command-line ROM's folder, else `./Games` when it exists.
    fn library_folders(settings: &Settings, rom: Option<&Path>) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = settings.library_folders.clone();
        if let Some(parent) = rom.and_then(|r| r.parent()) {
            let p = if parent.as_os_str().is_empty() { PathBuf::from(".") } else { parent.to_path_buf() };
            if !folders.contains(&p) {
                folders.push(p);
            }
        }
        if folders.is_empty() {
            let games = PathBuf::from("Games");
            if games.is_dir() {
                folders.push(games);
            }
        }
        folders
    }

    fn update_library(&mut self, input: &UiInput) -> Result<()> {
        self.library.poll();
        match self.library_screen.update(input, &self.library) {
            LibraryOutcome::None => {}
            LibraryOutcome::Quit => self.quit = true,
            LibraryOutcome::Play(p) => {
                if let Err(e) = self.start_game(&p, true) {
                    eprintln!("cannot start {}: {e:#}", p.display());
                }
            }
            LibraryOutcome::ResumeLatest(p) => match self.start_game(&p, false) {
                Ok(()) => {
                    let latest = self.session.as_ref().and_then(|s| s.slots.latest().map(|m| m.slot));
                    if let (Some(n), Some(s)) = (latest, self.session.as_mut()) {
                        self.slot_cursor = n;
                        match s.load_slot(n) {
                            Ok(()) => println!("resumed slot {n}"),
                            Err(e) => eprintln!("state load failed: {e}"),
                        }
                    }
                }
                Err(e) => eprintln!("cannot start {}: {e:#}", p.display()),
            },
            LibraryOutcome::OpenStates(p) => self.open_states(Back::Library, Some(&p)),
            LibraryOutcome::ToggleFavourite(p) => {
                let favs = &mut self.settings.favourites;
                match favs.iter().position(|f| *f == p) {
                    Some(i) => {
                        favs.remove(i);
                    }
                    None => favs.push(p),
                }
                self.library_screen.set_favourites(&self.settings.favourites);
                self.save_settings();
            }
            LibraryOutcome::TabChanged(t) => {
                self.settings.library_tab = t;
                self.save_settings();
            }
            LibraryOutcome::OpenFolder(p) => Self::open_folder(&p),
            LibraryOutcome::OpenSettings => {
                self.open_settings(Back::Library);
                // folders are added on the System spread
                self.settings_screen.show_spread(1);
            }
        }
        Ok(())
    }

    /// Show a folder in the desktop's file manager (explorer / open / xdg-open).
    fn open_folder(p: &Path) {
        if !p.is_dir() {
            eprintln!("open folder: {} does not exist", p.display());
            return;
        }
        let program = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = std::process::Command::new(program).arg(p).spawn() {
            eprintln!("open folder: {e}");
        }
    }

    /// The key layouts in force: the game's own when it has saved one, else the settings'.
    fn use_layouts(&mut self, rom: Option<&Path>) {
        match rom.and_then(GameControls::load) {
            Some(g) => {
                self.keymap = g.keymap.to_keymap(crate::input::default_keymap());
                self.keymap_p2 = g.keymap_p2.to_keymap(crate::input::default_keymap_p2());
                self.padmap = g.gamepad.to_padmap(crate::input::default_padmap());
            }
            None => {
                self.keymap = self.settings.to_keymap();
                self.keymap_p2 = self.settings.to_keymap_p2();
                self.padmap = self.settings.to_padmap();
            }
        }
    }

    /// Boot `rom` and switch to the Game screen. `offer_resume`: a plain start (not one that
    /// loads a slot straight away) picks up where the last session quit, per Settings › Resume.
    pub fn start_game(&mut self, rom: &Path, offer_resume: bool) -> Result<()> {
        let mut s = Session::new(rom, self.settings.audio, self.settings.audio_device.as_deref(), self.settings.volume)?;
        s.autosave_frames = self.settings.autosave_frames;
        s.run_ahead = self.settings.run_ahead;
        s.set_rewind_seconds(self.settings.rewind_seconds);
        self.recent.touch(rom, crate::slots::now_secs());
        self.library_screen.set_recent(&self.recent.paths());
        if offer_resume {
            s.offer_resume(self.settings.resume);
        }
        self.title_is_library = false;
        self.slot_cursor = s.slots.latest().map(|m| m.slot).unwrap_or(1);
        self.use_layouts(Some(rom));
        self.session = Some(s);
        self.screen = Screen::Game;
        Ok(())
    }

    /// Flush saves and drop the session; back to the library.
    pub fn end_game(&mut self) {
        if let Some(mut s) = self.session.take() {
            self.finish_session(&mut s);
            self.library_screen.select(&s.rom);
            self.library_screen.refresh_slots();
        }
        self.use_layouts(None);
        self.title_is_library = false;
        self.screen = Screen::Library;
    }

    /// A session ends (Quit, or the window closing): keep the place for Resume, write the
    /// battery save, count the play time.
    fn finish_session(&mut self, s: &mut Session) {
        // a session still at the prompt has not played: keep the place it would resume
        if self.settings.resume != ResumeMode::Off
            && s.frames > 0
            && s.resume_prompt.is_none()
            && let Err(e) = s.save_resume()
        {
            eprintln!("resume state: {e:#}");
        }
        s.flush_save();
        self.library.record_played(&s.rom, frames_to_secs(s.frames, s.rate));
    }

    /// Initial window size: `--scale N` means exactly the picture at N inside the chrome, else
    /// the remembered size, else the design size (1280x800, the 3x picture in the chrome).
    pub fn initial_window_size(&self) -> (usize, usize) {
        match (self.opts.exact_window, self.settings.picture, self.settings.window) {
            (true, PictureSize::Fixed(s), _) => {
                let (w, h) = self.settings.shape().size_at(224, s);
                (w.max(960) as usize, (h as f32 + desk::HEAD_H + desk::FOOT_H) as usize)
            }
            (_, _, Some((w, h))) if w >= 320 && h >= 240 => (w as usize, h as usize),
            _ => (ui::tokens::layout::DESIGN_W as usize, ui::tokens::layout::DESIGN_H as usize),
        }
    }

    /// Give the window the picture settings (filter, shape).
    pub fn apply_video(&self, video: &mut Video) {
        video.filter = match self.settings.filter {
            crate::settings::Filter::None => Filter::None,
            crate::settings::Filter::Scanlines => Filter::Scanlines,
            crate::settings::Filter::FrameBlend => Filter::FrameBlend,
        };
        video.shape = self.settings.shape();
    }

    /// Push the current settings into the video, audio and session; persist them.
    pub fn apply_settings(&mut self, video: &mut Video) {
        self.settings_dirty = false;
        self.apply_video(video);
        self.chrome = None;
        self.ff_limit = self.settings.ff_limit.factor();
        if let Some(s) = self.session.as_mut() {
            s.autosave_frames = self.settings.autosave_frames;
            s.run_ahead = self.settings.run_ahead;
            s.set_rewind_seconds(self.settings.rewind_seconds);
            let gain = crate::audio::volume_gain(self.settings.volume);
            match self.settings.audio {
                AudioMode::Off => {
                    s.audio = None;
                }
                mode => {
                    let want_device = self.settings.audio_device.clone();
                    let reopen = s.audio.is_none() || s.audio.as_ref().map(|a| a.device_name() != want_device.as_deref().unwrap_or("")).unwrap_or(false) && want_device.is_some();
                    if reopen {
                        match AudioOut::open_on(s.console.audio_rate() as f64, mode == AudioMode::Muted, want_device.as_deref(), config::AUDIO_BUFFERING) {
                            Ok(a) => s.audio = Some(a),
                            Err(e) => eprintln!("warning: audio unavailable ({e:#})"),
                        }
                        s.resync();
                    }
                    if let Some(a) = s.audio.as_mut() {
                        a.set_muted(mode == AudioMode::Muted);
                        a.set_gain(gain);
                    }
                }
            }
        }
        let rom = self.session.as_ref().map(|s| s.rom.clone());
        self.use_layouts(rom.as_deref());
        self.hotkeys = self.settings.to_hotkeys();
        let folders = Self::library_folders(&self.settings, rom.as_deref());
        if folders != self.library.folders() {
            self.library = Library::new(folders, Self::cache_dir(), std::sync::Arc::new(crate::glue::SnesPlatform));
            self.library_screen = LibraryScreen::new();
        }
        self.save_settings();
    }

    fn save_settings(&self) {
        if let Some(p) = &self.settings_path
            && let Err(e) = self.settings.save(p)
        {
            eprintln!("warning: settings not saved: {e:#}");
        }
    }

    /// Open the settings manual from the game or the library.
    pub fn open_settings(&mut self, back: Back) {
        if let Some(s) = self.session.as_mut() {
            s.panel = None;
            s.set_paused(true);
        }
        self.settings_screen.reset();
        let dir = self.session.as_ref().and_then(|s| s.rom.parent().map(|p| p.to_path_buf()));
        self.settings_screen.set_game_dir(dir);
        self.screen = Screen::Settings { back };
    }

    fn update_settings(&mut self, input: &UiInput, back: Back) {
        // the manual edits the global layouts, whatever the running game uses
        let (mut k1, mut k2, mut pm) = (self.settings.to_keymap(), self.settings.to_keymap_p2(), self.settings.to_padmap());
        let outcome = {
            let mut ctx = SettingsCtx {
                settings: &mut self.settings,
                keymaps: [&mut k1, &mut k2],
                padmap: &mut pm,
                hotkeys: &mut self.hotkeys,
                audio_devices: &self.audio_devices,
                rebinding: false,
            };
            self.settings_screen.update(input, &mut ctx)
        };
        match outcome {
            SettingsOutcome::None => {}
            SettingsOutcome::Changed => {
                self.settings.from_keymap(&k1);
                self.settings.from_keymap_p2(&k2);
                self.settings.from_padmap(&pm);
                self.settings.from_hotkeys(&self.hotkeys);
                self.settings_dirty = true;
            }
            SettingsOutcome::Back => {
                self.settings_screen.reset();
                self.go_back(back);
            }
            SettingsOutcome::OpenFolder(p) => Self::open_folder(&p),
        }
    }

    /// The picture's size and whole-number scale for a frame of `lines` lines in a `w` x `h`
    /// area (Integer: the settings' scale or the largest that fits; Fill: as large as fits).
    pub fn picture_size(&self, lines: u32, w: u32, h: u32) -> ((u32, u32), u32) {
        let shape = self.settings.shape();
        let fit = shape.fit_scale(lines, w, h);
        match self.settings.picture {
            PictureSize::Fill => {
                let (w1, h1) = shape.size_at(lines, 1);
                let k = (w as f32 / w1 as f32).min(h as f32 / h1 as f32).max(1.0);
                (((w1 as f32 * k).floor() as u32, (h1 as f32 * k).floor() as u32), k.floor() as u32)
            }
            PictureSize::Fixed(n) => {
                let s = n.min(fit).max(1);
                (shape.size_at(lines, s), s)
            }
            PictureSize::Largest => (shape.size_at(lines, fit), fit),
        }
    }

    /// The play area of a `w` x `h` window: inside the chrome, or all of it in full screen.
    fn play_area(&self, w: usize, h: usize) -> (u32, u32) {
        if self.opts.fullscreen {
            (w as u32, h as u32)
        } else {
            (w as u32, (h as f32 - desk::HEAD_H - desk::FOOT_H).max(1.0) as u32)
        }
    }

    /// One iteration: react to input, advance the emulator if it is running.
    pub fn update(&mut self, input: &UiInput, video: &Video) -> Result<()> {
        self.step = false;
        match self.screen {
            Screen::Game => self.update_game(input, video)?,
            Screen::Library => self.update_library(input)?,
            Screen::SaveStates { back } => self.update_states(input, back)?,
            Screen::Settings { back } => self.update_settings(input, back),
            Screen::Bench => self.update_bench(input, video)?,
        }
        Ok(())
    }

    /// Open the save-states screen for the running game (or for `rom` from the library).
    pub fn open_states(&mut self, back: Back, rom: Option<&Path>) {
        if let Some(s) = self.session.as_mut() {
            s.panel = None;
            s.set_paused(true);
            self.states_rom = None;
        } else if let Some(rom) = rom {
            self.states_rom = Some((rom.to_path_buf(), game_title(rom), SNES_SLOTS.scan(rom)));
        } else {
            return;
        }
        self.states = Some(StatesScreen::new(self.slot_cursor));
        self.screen = Screen::SaveStates { back };
    }

    fn update_states(&mut self, input: &UiInput, back: Back) -> Result<()> {
        let Some(mut screen) = self.states.take() else {
            self.go_back(back);
            return Ok(());
        };
        let outcome = {
            let (slots, game, running) = match (&self.session, &self.states_rom) {
                (Some(s), _) => (&s.slots, s.game.as_str(), true),
                (None, Some((_, name, slots))) => (slots, name.as_str(), false),
                (None, None) => {
                    self.go_back(back);
                    return Ok(());
                }
            };
            let ctx = StatesCtx { slots, game, running };
            let mut o = screen.update(input, &ctx);
            if o == StatesOutcome::None && !screen.dialog_open() && input.pressed(minifb::Key::Escape) {
                o = StatesOutcome::Back;
            }
            o
        };
        self.slot_cursor = screen.selected().clamp(1, 8);
        let mut keep = true;
        match outcome {
            StatesOutcome::None => {}
            StatesOutcome::Back => {
                keep = false;
                self.go_back(back);
            }
            StatesOutcome::Load(n) => {
                self.slot_cursor = n;
                if self.session.is_none()
                    && let Some((rom, _, _)) = self.states_rom.take()
                {
                    self.start_game(&rom, false)?;
                }
                if let Some(s) = self.session.as_mut() {
                    match s.load_slot(n) {
                        Ok(()) => {
                            println!("state loaded from slot {n}");
                            s.set_paused(false);
                            keep = false;
                            self.screen = Screen::Game;
                        }
                        Err(e) => eprintln!("state load failed: {e}"),
                    }
                }
            }
            StatesOutcome::SaveOver(n) => {
                self.slot_cursor = n;
                if let Some(s) = self.session.as_mut() {
                    match s.save_slot(n) {
                        Ok(()) => println!("state saved to slot {n}"),
                        Err(e) => eprintln!("state save failed: {e:#}"),
                    }
                }
            }
            StatesOutcome::Delete(n) => {
                let rom = self.session.as_ref().map(|s| s.rom.clone()).or_else(|| self.states_rom.as_ref().map(|(r, _, _)| r.clone()));
                if let Some(rom) = rom {
                    match slots::delete(&rom, n) {
                        Ok(()) => {
                            println!("deleted slot {n}");
                            if let Some(s) = self.session.as_mut() {
                                s.slots.clear(n);
                            }
                            if let Some((_, _, set)) = self.states_rom.as_mut() {
                                set.clear(n);
                            }
                        }
                        Err(e) => eprintln!("{e:#}"),
                    }
                }
            }
        }
        if keep {
            self.states = Some(screen);
        } else {
            self.states = None;
        }
        Ok(())
    }

    /// Switch to the Bench.
    pub fn open_bench(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.panel = None;
            s.set_paused(true);
            self.screen = Screen::Bench;
        }
    }

    pub fn close_bench(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.set_paused(false);
        }
        self.screen = Screen::Game;
    }

    fn update_bench(&mut self, input: &UiInput, video: &Video) -> Result<()> {
        let hotkeys = self.hotkeys.pressed(input);
        let slot = self.slot_cursor;
        if hotkeys.contains(&Hotkey::Bench) {
            self.close_bench();
            return Ok(());
        }
        let _ = self.bench.update(input) == BenchOutcome::MutesChanged;
        let Some(s) = self.session.as_mut() else { return Ok(()) };
        for hk in hotkeys {
            match hk {
                Hotkey::Pause => {
                    let p = !s.paused;
                    s.set_paused(p);
                }
                Hotkey::FrameStep => self.step = true,
                Hotkey::DumpIo => debug_ui::dump_io(&s.console),
                Hotkey::Reset => s.reset(),
                Hotkey::SaveState => match s.save_slot(slot) {
                    Ok(()) => println!("state saved to slot {slot}"),
                    Err(e) => eprintln!("state save failed: {e:#}"),
                },
                Hotkey::LoadState => match s.load_slot(slot) {
                    Ok(()) => println!("state loaded from slot {slot}"),
                    Err(e) => eprintln!("state load failed: {e}"),
                },
                Hotkey::Screenshot => match debug_ui::screenshot(&s.console, &s.rom) {
                    Ok(p) => println!("screenshot: {}", p.display()),
                    Err(e) => eprintln!("screenshot failed: {e:#}"),
                },
                _ => {}
            }
        }
        s.set_fast(video.is_key_down(self.hotkeys.fast_forward));
        s.set_buttons(input.game_mask, video.p2_mask);
        if !s.paused || self.step {
            s.step();
        }
        Ok(())
    }

    fn go_back(&mut self, back: Back) {
        self.screen = match back {
            Back::Game if self.session.is_some() => {
                if let Some(s) = self.session.as_mut() {
                    s.set_paused(false);
                }
                Screen::Game
            }
            _ => Screen::Library,
        };
    }

    fn quit_game(&mut self) {
        self.end_game();
        if self.opts.exit_on_quit {
            self.quit = true;
        }
    }

    fn update_game(&mut self, input: &UiInput, video: &Video) -> Result<()> {
        let mut hotkeys: Vec<Hotkey> = self.hotkeys.pressed(input);
        let now = Instant::now();
        // the controller route to the pause menu: Guide, or SELECT+START held 1 s
        if self.pad_pause.update(&input.pad_buttons, input.game_mask, now) && !hotkeys.contains(&Hotkey::Pause) {
            hotkeys.push(Hotkey::Pause);
        }
        let slot = self.slot_cursor;
        let Some(s) = self.session.as_mut() else { return Ok(()) };

        // --- resume prompt: A (or Enter) resumes, B (or Esc) starts over ------------------------
        if s.resume_prompt.is_some() {
            if input.action(Action::Confirm) || input.action(Action::Start) {
                s.answer_resume(true);
            } else if input.action(Action::Back) || hotkeys.contains(&Hotkey::Pause) {
                s.answer_resume(false);
            }
            return Ok(());
        }

        // --- the Controls page ------------------------------------------------------------------
        if let Some(Panel::Controls(mut c)) = s.panel.take() {
            let rom = s.rom.clone();
            let out = c.update(input, [&mut self.keymap, &mut self.keymap_p2], &mut self.padmap);
            match out {
                ControlsOutcome::None => s.panel = Some(Panel::Controls(c)),
                ControlsOutcome::Back => s.panel = Some(Panel::Pause(PausePanel::new())),
                ControlsOutcome::Changed => {
                    let g = GameControls { keymap: KeyBindings::from_keymap(&self.keymap), keymap_p2: KeyBindings::from_keymap(&self.keymap_p2), gamepad: PadBindings::from_padmap(&self.padmap) };
                    if let Err(e) = g.save(&rom) {
                        eprintln!("controls not saved: {e:#}");
                    }
                    s.panel = Some(Panel::Controls(c));
                }
            }
            return Ok(());
        }

        // --- the pause panel ---------------------------------------------------------------------
        if let Some(Panel::Pause(mut p)) = s.panel.take() {
            if hotkeys.contains(&Hotkey::Pause) {
                s.set_paused(false);
                return Ok(());
            }
            if hotkeys.contains(&Hotkey::Bench) {
                s.panel = Some(Panel::Pause(p));
                self.open_bench();
                return Ok(());
            }
            if hotkeys.contains(&Hotkey::SaveStates) {
                self.open_states(Back::Game, None);
                return Ok(());
            }
            if hotkeys.contains(&Hotkey::FrameStep) {
                self.step = true;
            }
            let fill = self.settings.picture == PictureSize::Fill;
            let tv = self.settings.pixel_aspect == PixelAspect::Tv;
            let mut keep = true;
            match p.update(input, fill, tv) {
                PauseOutcome::None => {}
                PauseOutcome::Resume => keep = false,
                PauseOutcome::SaveState => match s.save_slot(slot) {
                    Ok(()) => s.show_toast(format!("SAVED TO SLOT {slot}")),
                    Err(e) => {
                        eprintln!("state save failed: {e:#}");
                        s.show_toast(format!("SAVE FAILED: {e}"));
                    }
                },
                PauseOutcome::LoadStates => {
                    self.open_states(Back::Game, None);
                    return Ok(());
                }
                PauseOutcome::ToggleFast => s.fast_latched = !s.fast_latched,
                PauseOutcome::Controls => {
                    s.panel = Some(Panel::Controls(ControlsPanel::new()));
                    return Ok(());
                }
                PauseOutcome::SelectSlot(n) => self.slot_cursor = n,
                PauseOutcome::LoadSlot(n) => {
                    self.slot_cursor = n;
                    if s.slots.get(n).is_some() {
                        match s.load_slot(n) {
                            Ok(()) => {
                                s.show_toast(format!("LOADED SLOT {n}"));
                                keep = false;
                            }
                            Err(e) => {
                                eprintln!("state load failed: {e}");
                                s.show_toast(format!("LOAD FAILED: {e}"));
                            }
                        }
                    }
                }
                PauseOutcome::Fill(f) => {
                    self.settings.picture = if f { PictureSize::Fill } else { PictureSize::Largest };
                    self.settings_dirty = true;
                }
                PauseOutcome::Tv(t) => {
                    self.settings.pixel_aspect = if t { PixelAspect::Tv } else { PixelAspect::Square };
                    self.settings_dirty = true;
                }
                PauseOutcome::Quit => {
                    self.quit_game();
                    return Ok(());
                }
            }
            let Some(s) = self.session.as_mut() else { return Ok(()) };
            if keep {
                s.panel = Some(Panel::Pause(p));
            } else {
                s.set_paused(false);
            }
            if self.step {
                s.step();
            }
            return Ok(());
        }

        // --- the playing chrome's buttons -------------------------------------------------------------
        if input.clicked {
            let hit = self.chrome.as_ref().and_then(|(_, _, hits)| hits.iter().find(|(r, _)| r.contains(input.mouse)).map(|(_, h)| *h));
            match hit {
                Some(PlayHit::Library) => {
                    self.quit_game();
                    return Ok(());
                }
                Some(PlayHit::Pause) => hotkeys.push(Hotkey::Pause),
                Some(PlayHit::SaveState) => hotkeys.push(Hotkey::SaveState),
                None => {}
            }
        }
        let Some(s) = self.session.as_mut() else { return Ok(()) };

        // --- hotkeys while playing -------------------------------------------------------------
        for hk in hotkeys {
            match hk {
                Hotkey::Pause => {
                    s.set_paused(true);
                    s.panel = Some(Panel::Pause(PausePanel::new()));
                }
                Hotkey::FrameStep => self.step = s.paused,
                Hotkey::DumpIo => debug_ui::dump_io(&s.console),
                Hotkey::Screenshot => match debug_ui::screenshot(&s.console, &s.rom) {
                    Ok(p) => {
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        s.show_toast(format!("SCREENSHOT {name}"));
                    }
                    Err(e) => eprintln!("screenshot failed: {e:#}"),
                },
                Hotkey::SaveNow => match s.saves.force_write(&mut Machine(&mut s.console)) {
                    Ok(true) => {
                        s.srm_written = Some(SystemTime::now());
                        s.show_toast(".SRM WRITTEN");
                    }
                    Ok(false) => s.show_toast("NO BATTERY SAVE"),
                    Err(e) => eprintln!("save failed: {e:#}"),
                },
                Hotkey::SaveState => match s.save_slot(slot) {
                    Ok(()) => s.show_toast(format!("SAVED TO SLOT {slot}")),
                    Err(e) => eprintln!("state save failed: {e:#}"),
                },
                Hotkey::LoadState => match s.load_slot(slot) {
                    Ok(()) => s.show_toast(format!("LOADED SLOT {slot}")),
                    Err(e) => {
                        eprintln!("state load failed: {e}");
                        s.show_toast(format!("LOAD FAILED: {e}"));
                    }
                },
                Hotkey::Reset => {
                    s.reset();
                    s.show_toast("RESET");
                }
                Hotkey::Bench => {
                    self.open_bench();
                    return Ok(());
                }
                Hotkey::SaveStates => {
                    self.open_states(Back::Game, None);
                    return Ok(());
                }
                // held, not pressed: read below
                Hotkey::Rewind => {}
            }
        }
        let rewinding = !s.paused && self.hotkeys.key_for(Hotkey::Rewind).is_some_and(|k| video.is_key_down(k));
        s.set_fast(video.is_key_down(self.hotkeys.fast_forward) && !rewinding);
        s.set_buttons(input.game_mask, video.p2_mask);
        if rewinding {
            s.rewind_step();
        } else if !s.paused || self.step {
            s.step();
            if self.opts.exit_after.is_some_and(|n| s.frames >= n) {
                self.quit = true;
            }
        }
        Ok(())
    }

    /// The head's status after the game: "60.1 fps · 3× integer · 8:7".
    fn play_status(&self, fps: f64, scale: u32) -> String {
        let size = match self.settings.picture {
            PictureSize::Fill => "fill".to_string(),
            _ => format!("{scale}× integer"),
        };
        let shape = if self.settings.pixel_aspect == PixelAspect::Tv { "4:3" } else { "8:7" };
        format!("{fps:.1} fps · {size} · {shape}")
    }

    /// Draw the current screen and present it.
    pub fn render(&mut self, video: &mut Video) -> Result<()> {
        let (w, h) = video.size();
        match self.screen {
            Screen::Game => {
                let (aw, ah) = self.play_area(w, h);
                let Some(s) = self.session.as_ref() else { return Ok(()) };
                let lines = base_lines(s.console.frame().2);
                let (size, scale) = self.picture_size(lines, aw, ah);
                if s.panel.is_some() {
                    self.render_panel(video, w, h, size, scale)?;
                } else {
                    self.render_play(video, w, h, scale)?;
                }
                let s = self.session.as_mut().unwrap();
                if s.last_title.elapsed() >= TITLE_REFRESH {
                    video.set_title(&s.title());
                    s.last_title = Instant::now();
                }
            }
            Screen::SaveStates { .. } => {
                self.canvas.resize(w as u32, h as u32);
                let (slots, game, running) = match (&self.session, &self.states_rom) {
                    (Some(s), _) => (&s.slots, s.game.as_str(), true),
                    (None, Some((_, name, slots))) => (slots, name.as_str(), false),
                    (None, None) => return Ok(()),
                };
                let ctx = StatesCtx { slots, game, running };
                if let Some(screen) = self.states.as_mut() {
                    screen.render(&mut self.canvas, &ctx);
                }
                video.present_canvas(&self.canvas)?;
            }
            Screen::Settings { .. } => {
                self.canvas.resize(w as u32, h as u32);
                let (mut k1, mut k2, mut pm) = (self.settings.to_keymap(), self.settings.to_keymap_p2(), self.settings.to_padmap());
                let ctx = SettingsCtx {
                    settings: &mut self.settings,
                    keymaps: [&mut k1, &mut k2],
                    padmap: &mut pm,
                    hotkeys: &mut self.hotkeys,
                    audio_devices: &self.audio_devices,
                    rebinding: false,
                };
                self.settings_screen.render(&mut self.canvas, &ctx);
                video.present_canvas(&self.canvas)?;
            }
            Screen::Library => {
                self.canvas.resize(w as u32, h as u32);
                self.library.poll();
                self.library_screen.render(&mut self.canvas, &self.library);
                video.present_canvas(&self.canvas)?;
                if !self.title_is_library {
                    video.set_title(config::APP_NAME);
                    self.title_is_library = true;
                }
            }
            Screen::Bench => {
                let Some(s) = self.session.as_mut() else { return Ok(()) };
                self.canvas.resize(w as u32, h as u32);
                let ctx = BenchCtx {
                    console: &s.console,
                    code: &s.code,
                    save: &s.save,
                    rate: s.rate,
                    host_ms: s.host_ms,
                    paced_ms: s.paced_ms,
                    audio_underruns: s.audio.as_ref().map(|a| a.underruns()),
                    running: !s.paused,
                };
                self.bench.render(&mut self.canvas, &ctx);
                video.present_canvas(&self.canvas)?;
                if s.last_title.elapsed() >= TITLE_REFRESH {
                    video.set_title(&s.title());
                    s.last_title = Instant::now();
                }
            }
        }
        Ok(())
    }

    fn render_play(&mut self, video: &mut Video, w: usize, h: usize, scale: u32) -> Result<()> {
        // the chrome, redrawn only when what it says changes
        if !self.opts.fullscreen {
            let s = self.session.as_ref().unwrap();
            let status = self.play_status(s.fps.fps, scale);
            let srm = s.srm_note();
            let note = if srm.is_empty() { format!("mulberry {}", env!("CARGO_PKG_VERSION")) } else { format!("mulberry {} · {srm}", env!("CARGO_PKG_VERSION")) };
            let key = format!("{w}x{h}|{}|{status}|{note}", s.game);
            if self.chrome.as_ref().is_none_or(|(k, _, _)| *k != key) {
                self.canvas.resize(w as u32, h as u32);
                let (area, hits) = desk::draw_play(&mut self.canvas, &PlayInfo { game: &s.game, status: &status, note: &note });
                let mut buf = Vec::new();
                self.canvas.to_0rgb(&mut buf);
                let chrome = Chrome { buf, w, h, area: (area.x as i32, area.y as i32, area.w as u32, area.h as u32) };
                self.chrome = Some((key, chrome, hits));
            }
        }
        let (aw, ah) = self.play_area(w, h);
        let lines = base_lines(self.session.as_ref().unwrap().console.frame().2);
        let (size, _) = self.picture_size(lines, aw, ah);
        let s = self.session.as_mut().unwrap();
        let now = Instant::now();
        if !s.fast || s.last_present.elapsed() >= FAST_FORWARD_PRESENT {
            let frame = s.frame_to_present(now);
            let chrome = if self.opts.fullscreen { None } else { self.chrome.as_ref().map(|(_, c, _)| c) };
            video.present_game(frame, size, scale, NIGHT.bg, chrome)?;
            s.last_present = Instant::now();
        } else {
            video.poll();
        }
        Ok(())
    }

    fn render_panel(&mut self, video: &mut Video, w: usize, h: usize, size: (u32, u32), scale: u32) -> Result<()> {
        self.canvas.resize(w as u32, h as u32);
        let fill = self.settings.picture == PictureSize::Fill;
        let tv = self.settings.pixel_aspect == PixelAspect::Tv;
        let slot_cursor = self.slot_cursor;
        let s = self.session.as_mut().unwrap();
        let cart = s.console.cartridge_line();
        let srm = s.srm_note();
        let (px, fw, fh) = s.console.frame();
        let frame = Frame { px, w: fw, h: fh };
        // the panel beside the picture leaves it less room: shrink to fit the left side
        let left_w = (w as f32 - desk::PANEL_W).max(1.0) as u32;
        let size = if size.0 > left_w {
            let k = left_w as f32 / size.0 as f32;
            ((size.0 as f32 * k) as u32, (size.1 as f32 * k) as u32)
        } else {
            size
        };
        match s.panel.as_mut() {
            Some(Panel::Pause(p)) => {
                let ctx = PauseCtx {
                    game: &s.game,
                    frame,
                    picture_size: size,
                    slots: &s.slots,
                    slot_cursor,
                    fast: s.fast_latched,
                    fill,
                    tv,
                    scale,
                    cartridge: &cart,
                    srm_note: &srm,
                    version: env!("CARGO_PKG_VERSION"),
                };
                p.render(&mut self.canvas, &ctx);
            }
            Some(Panel::Controls(c)) => {
                c.render(&mut self.canvas, &s.game, frame, size, [&self.keymap, &self.keymap_p2], &self.padmap, env!("CARGO_PKG_VERSION"));
            }
            None => {}
        }
        video.present_canvas(&self.canvas)
    }

    /// Sleep until the next frame is due.
    pub fn pace(&mut self) {
        match (self.screen, self.session.as_mut()) {
            (Screen::Game | Screen::Bench, Some(s)) if !s.paused => {
                if self.opts.fullspeed {
                    return;
                }
                let base_period = config::frame_period(s.console.region);
                if s.fast {
                    let limit = if s.fast_latched { Some(LATCHED_FF) } else { self.ff_limit };
                    match limit {
                        Some(n) if n > 1 => s.pacer.wait(base_period / n),
                        _ => {}
                    }
                    return;
                }
                let period = match (&s.audio, self.settings.pacing) {
                    (Some(a), crate::settings::Pacing::AudioClocked) => paced_period(base_period, a.fill(), a.target_fill(), AUDIO_PACE_MAX_ADJUST),
                    _ => base_period,
                };
                s.pacer.wait(period);
            }
            (_, s) => {
                if let Some(s) = s {
                    s.pacer.reset();
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        }
    }

    /// Final save flush, remembered window size and the exit statistics line.
    pub fn shutdown(&mut self, window: (usize, usize)) {
        if !self.opts.exact_window && !self.opts.fullscreen {
            self.settings.window = Some((window.0 as u32, window.1 as u32));
            self.save_settings();
        }
        if let Some(mut s) = self.session.take() {
            self.finish_session(&mut s);
            let audio_stats = match &s.audio {
                Some(a) => format!("audio underruns {}, dropped frames {}", a.underruns(), a.dropped()),
                None => "no audio".to_string(),
            };
            let wall = s.started.elapsed().as_secs_f64();
            println!(
                "exit after {} frames in {wall:.2}s (avg {:.2} fps); late frames {}; sleep margin {:?}; {audio_stats}",
                s.frames,
                s.frames as f64 / wall.max(1e-9),
                s.pacer.late_frames,
                s.pacer.margin()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mulberry-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn titles_come_from_the_file_name() {
        assert_eq!(game_title(Path::new("C:/Games/Super Mario World (USA).sfc")), "Super Mario World");
        assert_eq!(game_title(Path::new("test.sfc")), "test");
    }

    #[test]
    fn start_slot_loads_a_saved_state_and_an_empty_one_keeps_the_boot() {
        let dir = temp("slot");
        let rom = dir.join("Loop (USA).sfc");
        std::fs::write(&rom, crate::glue::tests::test_rom(false)).unwrap();
        let mut s = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        assert!(!s.load_start_slot(4), "empty slot");
        assert_eq!(s.console.frame_count(), 0, "the boot is untouched");
        for _ in 0..30 {
            s.step();
        }
        s.save_slot(4).unwrap();
        let frame = s.console.frame_count();
        let mut fresh = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        assert!(fresh.load_start_slot(4));
        assert_eq!(fresh.console.frame_count(), frame, "booted from slot 4");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitting_keeps_the_place_and_the_next_start_offers_it() {
        let dir = temp("resume");
        let rom = dir.join("Loop (USA).sfc");
        std::fs::write(&rom, crate::glue::tests::test_rom(false)).unwrap();
        let mut s = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        s.offer_resume(ResumeMode::Ask);
        assert!(s.resume_prompt.is_none() && !s.paused, "nothing to resume yet");
        for _ in 0..40 {
            s.step();
        }
        s.save_resume().unwrap();
        let place = s.console.save_state();
        assert!(s.slots.slots.iter().all(|m| m.is_none()), "not one of the eight slots");

        let mut ask = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        ask.offer_resume(ResumeMode::Ask);
        assert!(ask.paused, "the game waits for the answer");
        assert!(ask.resume_prompt.is_some());
        let shown = ask.frame_to_present(Instant::now());
        assert_eq!((shown.w, shown.h), (256, 224), "the prompt is drawn on the picture");
        ask.answer_resume(true);
        assert!(!ask.paused && ask.resume_prompt.is_none());
        assert_eq!(ask.console.save_state(), place, "resumed");

        let mut fresh = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        fresh.offer_resume(ResumeMode::Ask);
        fresh.answer_resume(false);
        assert_eq!(fresh.console.frame_count(), 0, "START OVER boots fresh");

        let mut always = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        always.offer_resume(ResumeMode::Always);
        assert!(always.resume_prompt.is_none() && !always.paused);
        assert_eq!(always.console.save_state(), place);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_ahead_keeps_the_real_machine() {
        let dir = temp("runahead");
        let rom = dir.join("Loop (USA).sfc");
        std::fs::write(&rom, crate::glue::tests::test_rom(true)).unwrap();
        for n in 1..=2u8 {
            let mut ahead = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
            ahead.run_ahead = n;
            let mut replay = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
            for _ in 0..8 {
                ahead.set_buttons(0x8080, 0);
                ahead.step();
                replay.set_buttons(0x8080, 0);
                replay.step();
            }
            assert_eq!(ahead.console.save_state(), replay.console.save_state(), "run-ahead {n}: the real machine is untouched");
            assert_eq!(ahead.console.buttons(0), 0x8080, "the live input is back after the load");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rewind_steps_back_through_recent_frames() {
        let dir = temp("rewind");
        let rom = dir.join("Loop (USA).sfc");
        std::fs::write(&rom, crate::glue::tests::test_rom(false)).unwrap();
        let mut s = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        s.set_rewind_seconds(1);
        for _ in 0..200 {
            s.step();
        }
        let cap = (config::fps(snes_core::cart::Region::Ntsc) / REWIND_EVERY as f64).round() as usize;
        assert_eq!(s.rewind.len(), cap, "one second of states");
        let now = s.console.frame_count();
        assert!(s.rewind_step());
        let back = s.console.frame_count();
        assert!(back < now && back + 2 * REWIND_EVERY >= now, "{back} vs {now}");
        while s.rewind_step() {}
        assert!(s.console.frame_count() + 55 < now, "about a second back");
        s.step();
        assert!(s.rewind.len() <= 1, "play resumes and records again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_runs_resets_and_saves() {
        let dir = temp("session");
        let rom = dir.join("Loop (USA).sfc");
        std::fs::write(&rom, crate::glue::tests::test_rom(true)).unwrap();
        let mut s = Session::new(&rom, AudioMode::Off, None, 10).unwrap();
        assert_eq!((s.game.as_str(), s.save.as_str()), ("Loop", "battery"));
        assert!((s.rate - 60.0988).abs() < 1e-3);
        s.set_buttons(0x8000, 0x0080);
        assert_eq!((s.console.buttons(0), s.console.buttons(1)), (0x8000, 0x0080));
        for _ in 0..3 {
            s.step();
        }
        assert_eq!(s.frames, 3);
        s.save_slot(1).unwrap();
        assert!(s.slots.get(1).is_some());
        s.reset();
        assert!(s.load_slot(1).is_ok());
        s.flush_save();
        assert!(crate::glue::save_path_for(&rom).is_file(), "battery RAM written beside the ROM as .srm");
        assert!(s.srm_note().starts_with(".srm written "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn game_controls_round_trip_beside_the_rom() {
        let dir = temp("controls");
        let rom = dir.join("Game (USA).sfc");
        assert!(GameControls::load(&rom).is_none());
        let mut km = crate::input::default_keymap();
        km.rebind(crate::input::A, minifb::Key::C);
        let g = GameControls { keymap: KeyBindings::from_keymap(&km), keymap_p2: KeyBindings::from_keymap(&crate::input::default_keymap_p2()), gamepad: PadBindings::from_padmap(&crate::input::default_padmap()) };
        g.save(&rom).unwrap();
        assert_eq!(controls_path(&rom).file_name().unwrap(), "Game (USA).controls.toml");
        assert_eq!(GameControls::load(&rom).unwrap(), g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
