//! The desktop chrome around a game, from the Mulberry mocks (`docs/mocks/`, Desk-Pause and
//! Desk-Controls; the playing bar follows the shared desktop Play mock): a 56 px head with the
//! way back to the Library, a 44 px foot of key hints, and while paused a 400 px side panel
//! beside the dimmed game. Night palette (`tokens.json`: bg, panel, ink, muted, rule, seed,
//! faded); Archivo for the interface, IBM Plex Mono for data and keys, and Silkscreen (the
//! 5x5 bitmap font, at whole-number blocks only) for the fruit's name and number. No mark over
//! a game (rule 4).
//!
//! Each panel keeps the hit rectangles of its last render, so the mouse works alongside the
//! keyboard and the pad (Up/Down move between rows, Left/Right within one, A/Enter chooses,
//! B/Esc goes back).

use crate::input;
#[cfg(test)]
use crate::input::KEYBOARD_MAP;
use crate::overlay::font5x5;
use crate::slots::SlotSet;
use crate::ui::input::{key_name, pad_button_name, Action, KeyMap, PadMap, UiInput};
use crate::ui::text::Style;
use crate::ui::tokens::{hex, Rgb};
use crate::ui::Canvas;
use crate::window::{scale_into_at, Frame};
use minifb::Key;
use std::sync::OnceLock;

/// The Night chrome colours (`docs/mocks/.../tokens.json`).
pub mod col {
    use super::*;
    pub const BG: Rgb = hex(0x141414);
    pub const PANEL: Rgb = hex(0x1C1B19);
    pub const INK: Rgb = hex(0xEDE6D6);
    pub const MUTED: Rgb = hex(0xA39D90);
    pub const RULE: Rgb = hex(0x3A3733);
    pub const SEED: Rgb = hex(0xE5483C);
    pub const FADED: Rgb = hex(0x8C8679);
    /// The scrim over a paused game: rgba(0, 0, 0, 0.62).
    pub const SCRIM_KEEP: f32 = 0.38;
}

pub const HEAD_H: f32 = 56.0;
pub const FOOT_H: f32 = 44.0;
pub const PANEL_W: f32 = 400.0;
pub const PAD: f32 = 24.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.1 >= self.y && p.0 < self.x + self.w && p.1 < self.y + self.h
    }
}

// --- primitives ---------------------------------------------------------------------------------

fn mono(size: f32, c: Rgb) -> Style {
    Style::data(size).color(c)
}

fn ui(size: f32, c: Rgb) -> Style {
    Style::interface(size).color(c)
}

fn ui_bold(size: f32, c: Rgb) -> Style {
    Style::interface_bold(size).color(c)
}

/// Archivo 11 px bold, uppercase, tracked: the mock's `.l` labels.
fn label_style(c: Rgb) -> Style {
    Style::label().size(11.0).color(c)
}

/// Text vertically centred on `cy`; returns the advance.
fn text_mid(cv: &mut Canvas, x: f32, cy: f32, text: &str, st: &Style) -> f32 {
    let (asc, desc, _) = cv.fonts.line_metrics(st.face, st.size);
    cv.text_baseline(x, (cy + (asc - desc) / 2.0).round(), text, st)
}

/// The mock's key hint `.k`: IBM Plex Mono 12 in a 1.5 px box, 24 px tall, at least 26 wide.
pub fn kbd(cv: &mut Canvas, x: f32, y: f32, label: &str, c: Rgb) -> f32 {
    let st = mono(12.0, c);
    let w = kbd_w(cv, label);
    cv.stroke_rect(x + 0.75, y + 0.75, w - 1.5, 22.5, 1.5, c);
    let tw = cv.measure(label, &st);
    text_mid(cv, x + (w - tw) / 2.0, y + 12.0, label, &st);
    w
}

pub fn kbd_w(cv: &mut Canvas, label: &str) -> f32 {
    (cv.measure(label, &mono(12.0, col::INK)) + 12.0).max(26.0).round()
}

/// Silkscreen: the 5x5 bitmap font with every dot a `block` x `block` square (8 px line per
/// block). Returns the width.
pub fn silkscreen(cv: &mut Canvas, x: f32, y: f32, text: &str, block: f32, c: Rgb) -> f32 {
    let mut cx = x;
    for ch in text.chars() {
        for (row, bits) in font5x5::glyph(ch).iter().enumerate() {
            for colm in 0..font5x5::GLYPH_W {
                if bits & (0b10000 >> colm) != 0 {
                    cv.fill_rect(cx + colm as f32 * block, y + row as f32 * block, block, block, c);
                }
            }
        }
        cx += font5x5::ADVANCE as f32 * block;
    }
    cx - x - if text.is_empty() { 0.0 } else { block }
}

fn chevron_left(cv: &mut Canvas, x: f32, cy: f32, size: f32, c: Rgb) {
    let s = size / 24.0;
    cv.line(x + 15.0 * s, cy - 7.0 * s, x + 8.0 * s, cy, 1.8, c);
    cv.line(x + 8.0 * s, cy, x + 15.0 * s, cy + 7.0 * s, 1.8, c);
}

/// "‹ Library"-style link: chevron then 15 px semibold. Returns its rectangle.
fn back_link(cv: &mut Canvas, x: f32, cy: f32, label: &str, size: f32, c: Rgb) -> R {
    chevron_left(cv, x - 4.0, cy, 18.0, c);
    let w = text_mid(cv, x + 18.0, cy, label, &ui_bold(size, c));
    R { x: x - 4.0, y: cy - 22.0, w: w + 26.0, h: 44.0 }
}

/// 2 px focus ring 4 px outside a rectangle.
fn focus_ring(cv: &mut Canvas, r: R) {
    cv.stroke_rect(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0, 2.0, col::INK);
}

/// The head: back link on the left, the centred mono status. Returns the back link's rect.
pub fn head(cv: &mut Canvas, w: f32, back: &str, centre: &str) -> R {
    cv.fill_rect(0.0, 0.0, w, HEAD_H, col::BG);
    cv.fill_rect(0.0, HEAD_H - 1.0, w, 1.0, col::RULE);
    let r = back_link(cv, 28.0, HEAD_H / 2.0, back, 15.0, col::MUTED);
    let st = mono(12.0, col::MUTED);
    let tw = cv.measure(centre, &st);
    text_mid(cv, ((w - tw) / 2.0).round(), HEAD_H / 2.0, centre, &st);
    r
}

/// The foot: key hints from the left, a mono note on the right.
pub fn foot(cv: &mut Canvas, w: f32, h: f32, keys: &[(&str, &str)], right: &str) {
    let y0 = h - FOOT_H;
    cv.fill_rect(0.0, y0, w, FOOT_H, col::BG);
    cv.fill_rect(0.0, y0, w, 1.0, col::RULE);
    let mut x = PAD;
    let cy = y0 + FOOT_H / 2.0;
    for (k, verb) in keys {
        x += kbd(cv, x, cy - 12.0, k, col::MUTED) + 8.0;
        x += text_mid(cv, x, cy, verb, &ui(13.0, col::MUTED)) + 20.0;
    }
    let st = mono(11.0, col::FADED);
    let tw = cv.measure(right, &st);
    text_mid(cv, w - PAD - tw, cy, right, &st);
}

// --- dimmed picture ------------------------------------------------------------------------------

/// The game colours behind the scrim: `lut` * 0.38.
fn scrim_lut() -> &'static [u32] {
    static LUT: OnceLock<Vec<u32>> = OnceLock::new();
    LUT.get_or_init(|| {
        crate::pixels::lut()
            .iter()
            .map(|&c| {
                let ch = |s: u32| (((c >> s) & 0xFF) as f32 * col::SCRIM_KEEP).round() as u32;
                ch(16) << 16 | ch(8) << 8 | ch(0)
            })
            .collect()
    })
}

/// Draws `frame` at `size`, centred in `area`, through `lut`.
fn picture(cv: &mut Canvas, frame: Frame, size: (u32, u32), area: R, lut: &[u32]) {
    let (pw, ph) = (size.0 as usize, size.1 as usize);
    if pw == 0 || ph == 0 {
        return;
    }
    let mut buf = vec![0u32; pw * ph];
    scale_into_at(frame, lut, pw, ph, &mut buf, pw, 0, 0);
    let rgb: Vec<u8> = buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    let x = (area.x + (area.w - pw as f32) / 2.0).round() as i32;
    let y = (area.y + (area.h - ph as f32) / 2.0).round() as i32;
    cv.blit_rgb(&rgb, pw, ph, x, y);
}

// --- playing -----------------------------------------------------------------------------------

/// What the playing bar shows.
pub struct PlayInfo<'a> {
    pub game: &'a str,
    /// After the game in the head: "60.1 fps · 3× integer · 8:7".
    pub status: &'a str,
    /// The foot's right-hand note: "mulberry 0.1.0 · .srm written 14:32".
    pub note: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayHit {
    Library,
    SaveState,
    Pause,
}

/// The playing chrome on a `w` x `h` canvas: head, foot, the letterbox between. Returns the
/// picture area and the clickable rectangles.
pub fn draw_play(cv: &mut Canvas, info: &PlayInfo) -> (R, Vec<(R, PlayHit)>) {
    let (w, h) = (cv.width(), cv.height());
    cv.clear(col::BG);
    let mut hits = Vec::new();
    let centre = format!("{} · {}", info.game, info.status);
    hits.push((head(cv, w, "Library", &centre), PlayHit::Library));
    // pause: a 44 px square with two bars; save state: an outlined button
    let px = w - PAD - 44.0;
    let py = (HEAD_H - 44.0) / 2.0;
    cv.stroke_rect(px + 0.75, py + 0.75, 42.5, 42.5, 1.5, col::INK);
    cv.fill_rect(px + 17.0, py + 15.0, 3.0, 14.0, col::INK);
    cv.fill_rect(px + 24.0, py + 15.0, 3.0, 14.0, col::INK);
    hits.push((R { x: px, y: py, w: 44.0, h: 44.0 }, PlayHit::Pause));
    let st = ui_bold(14.0, col::INK);
    let bw = cv.measure("Save state", &st) + 32.0;
    let bx = px - 16.0 - bw;
    cv.stroke_rect(bx + 0.75, py + 0.75, bw - 1.5, 42.5, 1.5, col::INK);
    text_mid(cv, bx + 16.0, HEAD_H / 2.0, "Save state", &st);
    hits.push((R { x: bx, y: py, w: bw, h: 44.0 }, PlayHit::SaveState));
    foot(cv, w, h, &[("Esc", "Pause"), ("F5", "Save state"), ("F7", "Load state"), ("Tab", "Fast forward")], info.note);
    (R { x: 0.0, y: HEAD_H, w, h: h - HEAD_H - FOOT_H }, hits)
}

// --- paused ------------------------------------------------------------------------------------

/// Everything the pause panel shows.
pub struct PauseCtx<'a> {
    pub game: &'a str,
    pub frame: Frame<'a>,
    /// The picture's size while playing (it keeps it behind the scrim).
    pub picture_size: (u32, u32),
    pub slots: &'a SlotSet,
    pub slot_cursor: u8,
    pub fast: bool,
    pub fill: bool,
    pub tv: bool,
    pub scale: u32,
    /// `[CHIP] · battery save` / `battery save` / `no save`.
    pub cartridge: &'a str,
    /// ".srm written 14:32", or empty.
    pub srm_note: &'a str,
    pub version: &'a str,
}

/// The pause panel's focusable items, in rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseItem {
    Resume,
    SaveState,
    LoadState,
    FastForward,
    Controls,
    State(u8),
    Screen,
    Aspect,
    Quit,
}

const PAUSE_ROWS: [&[PauseItem]; 7] = [
    &[PauseItem::Resume],
    &[PauseItem::SaveState, PauseItem::LoadState],
    &[PauseItem::FastForward, PauseItem::Controls],
    &[PauseItem::State(1), PauseItem::State(2), PauseItem::State(3), PauseItem::State(4)],
    &[PauseItem::Screen],
    &[PauseItem::Aspect],
    &[PauseItem::Quit],
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PauseOutcome {
    None,
    Resume,
    /// Save into the current slot.
    SaveState,
    /// Open the Save states screen to choose one.
    LoadStates,
    ToggleFast,
    Controls,
    /// The current slot moved (1-4).
    SelectSlot(u8),
    LoadSlot(u8),
    /// Integer (false) or Fill (true).
    Fill(bool),
    /// 8:7 square (false) or 4:3 TV (true).
    Tv(bool),
    Quit,
}

pub struct PausePanel {
    row: usize,
    col: usize,
    hits: Vec<(R, PauseItem, Option<bool>)>,
    library_hit: R,
}

impl Default for PausePanel {
    fn default() -> Self {
        Self::new()
    }
}

impl PausePanel {
    pub fn new() -> Self {
        PausePanel { row: 0, col: 0, hits: Vec::new(), library_hit: R::default() }
    }

    pub fn focus(&self) -> PauseItem {
        let row = PAUSE_ROWS[self.row];
        row[self.col.min(row.len() - 1)]
    }

    fn set_focus(&mut self, item: PauseItem) {
        for (r, row) in PAUSE_ROWS.iter().enumerate() {
            if let Some(c) = row.iter().position(|i| *i == item) {
                self.row = r;
                self.col = c;
            }
        }
    }

    pub fn update(&mut self, input: &UiInput, ctx_fill: bool, ctx_tv: bool) -> PauseOutcome {
        if input.clicked {
            if self.library_hit.contains(input.mouse) {
                return PauseOutcome::Quit;
            }
            if let Some((_, item, choice)) = self.hits.iter().find(|(r, _, _)| r.contains(input.mouse)).cloned() {
                self.set_focus(item);
                return match (item, choice) {
                    (PauseItem::Screen, Some(v)) => PauseOutcome::Fill(v),
                    (PauseItem::Aspect, Some(v)) => PauseOutcome::Tv(v),
                    _ => self.choose(item, ctx_fill, ctx_tv),
                };
            }
        }
        for a in &input.actions {
            let before = self.focus();
            match a {
                Action::Back => return PauseOutcome::Resume,
                Action::Up => {
                    self.row = self.row.saturating_sub(1);
                }
                Action::Down => {
                    self.row = (self.row + 1).min(PAUSE_ROWS.len() - 1);
                }
                Action::Left | Action::Right => {
                    let right = *a == Action::Right;
                    match self.focus() {
                        PauseItem::Screen => return PauseOutcome::Fill(right),
                        PauseItem::Aspect => return PauseOutcome::Tv(right),
                        _ => {
                            let n = PAUSE_ROWS[self.row].len();
                            self.col = if right { (self.col + 1).min(n - 1) } else { self.col.saturating_sub(1) };
                        }
                    }
                }
                Action::Confirm | Action::Start => return self.choose(self.focus(), ctx_fill, ctx_tv),
                _ => {}
            }
            // keep the column where the row allows it
            self.col = self.col.min(PAUSE_ROWS[self.row].len() - 1);
            if let PauseItem::State(n) = self.focus()
                && self.focus() != before
            {
                return PauseOutcome::SelectSlot(n);
            }
        }
        PauseOutcome::None
    }

    fn choose(&self, item: PauseItem, fill: bool, tv: bool) -> PauseOutcome {
        match item {
            PauseItem::Resume => PauseOutcome::Resume,
            PauseItem::SaveState => PauseOutcome::SaveState,
            PauseItem::LoadState => PauseOutcome::LoadStates,
            PauseItem::FastForward => PauseOutcome::ToggleFast,
            PauseItem::Controls => PauseOutcome::Controls,
            PauseItem::State(n) => PauseOutcome::LoadSlot(n),
            PauseItem::Screen => PauseOutcome::Fill(!fill),
            PauseItem::Aspect => PauseOutcome::Tv(!tv),
            PauseItem::Quit => PauseOutcome::Quit,
        }
    }

    pub fn render(&mut self, cv: &mut Canvas, ctx: &PauseCtx) {
        let (w, h) = (cv.width(), cv.height());
        cv.clear(col::BG);
        self.hits.clear();
        let paused = format!("{} · paused", ctx.game);
        self.library_hit = head(cv, w, "Library", &paused);
        let px = w - PANEL_W;
        let area = R { x: 0.0, y: HEAD_H, w: px, h: h - HEAD_H - FOOT_H };
        picture(cv, ctx.frame, ctx.picture_size, area, scrim_lut());
        // the panel
        cv.fill_rect(px, HEAD_H, PANEL_W, h - HEAD_H - FOOT_H, col::PANEL);
        cv.fill_rect(px, HEAD_H, 2.0, h - HEAD_H - FOOT_H, col::INK);
        let x0 = px + PAD;
        let cw = PANEL_W - 2.0 * PAD;
        let mut y = HEAD_H + PAD;
        // MULBERRY ........ NO.8 (Silkscreen 24 / 16, baselines together)
        silkscreen(cv, x0, y + 4.0, crate::brand::WORDMARK, 3.0, col::INK);
        let num = crate::brand::NUMBER.to_ascii_uppercase();
        let nw = font5x5::width(&num) as f32 * 2.0 - 1.0;
        silkscreen(cv, x0 + cw - nw, y + 9.0, &num, 2.0, col::SEED);
        y += 24.0 + 6.0;
        cv.text(x0, y, &format!("paused · {}", ctx.game), &mono(12.0, col::MUTED));
        y += 18.0 + 16.0;
        let focus = self.focus();

        // Resume
        let r = R { x: x0, y, w: cw, h: 52.0 };
        cv.fill_rect(r.x, r.y, r.w, r.h, col::INK);
        let st = ui_bold(18.0, col::BG);
        let tw = cv.measure("Resume", &st);
        let kw = kbd_w(cv, "Esc");
        let gx = x0 + (cw - tw - 12.0 - kw) / 2.0;
        text_mid(cv, gx, y + 26.0, "Resume", &st);
        kbd(cv, gx + tw + 12.0, y + 14.0, "Esc", col::BG);
        self.hit(cv, r, PauseItem::Resume, None, focus);
        y += 52.0 + 16.0;

        // the 2x2 grid
        let bw = ((cw - 8.0) / 2.0).floor();
        let cells: [(PauseItem, String, Option<&str>, bool); 4] = [
            (PauseItem::SaveState, "Save state".into(), Some("F5"), false),
            (PauseItem::LoadState, "Load state…".into(), Some("F7"), false),
            (PauseItem::FastForward, "Fast forward 2×".into(), Some("Tab"), ctx.fast),
            (PauseItem::Controls, "Controls…".into(), None, false),
        ];
        for (i, (item, text, key, on)) in cells.iter().enumerate() {
            let r = R { x: x0 + (i % 2) as f32 * (bw + 8.0), y: y + (i / 2) as f32 * 52.0, w: bw, h: 44.0 };
            let (fg, kc) = if *on { (col::BG, col::BG) } else { (col::INK, col::MUTED) };
            if *on {
                cv.fill_rect(r.x, r.y, r.w, r.h, col::INK);
            } else {
                cv.stroke_rect(r.x + 0.75, r.y + 0.75, r.w - 1.5, r.h - 1.5, 1.5, col::INK);
            }
            text_mid(cv, r.x + 12.0, r.y + 22.0, text, &ui_bold(14.0, fg));
            if let Some(k) = key {
                let kw = kbd_w(cv, k);
                kbd(cv, r.x + r.w - 12.0 - kw, r.y + 10.0, k, kc);
            }
            self.hit(cv, r, *item, None, focus);
        }
        y += 96.0 + 16.0;

        // States 1-4
        cv.text(x0, y, "States", &label_style(col::MUTED));
        y += 22.0;
        let tw_ = ((cw - 24.0) / 4.0).floor();
        let th = (tw_ * 7.0 / 8.0).round();
        for n in 1..=4u8 {
            let r = R { x: x0 + (n - 1) as f32 * (tw_ + 8.0), y, w: tw_, h: th };
            let meta = ctx.slots.get(n);
            let selected = ctx.slot_cursor == n;
            match meta {
                Some(m) if m.broken.is_none() && m.frame_full.len() == crate::glue::PIC_W * crate::glue::PIC_H => {
                    let fr = Frame { px: &m.frame_full, w: crate::glue::PIC_W, h: crate::glue::PIC_H };
                    picture(cv, fr, (tw_ as u32, th as u32), r, crate::pixels::lut());
                }
                Some(_) => cv.fill_rect(r.x, r.y, r.w, r.h, hex(0x000000)),
                None => cv.dashed_rect(r.x + 0.75, r.y + 0.75, r.w - 1.5, r.h - 1.5, 1.5, 4.0, col::RULE),
            }
            if meta.is_some() {
                if selected {
                    cv.stroke_rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 2.0, col::INK);
                } else {
                    cv.stroke_rect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, 1.0, col::RULE);
                }
            } else if selected {
                cv.stroke_rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 2.0, col::INK);
            }
            let caption = match meta {
                Some(m) if m.broken.is_some() => format!("{n} · can't load"),
                // the mock: the time for today's saves, the day for older ones
                Some(m) => {
                    let when = crate::ui::fmt::fmt_when(m.saved_at);
                    match when.strip_prefix("today ") {
                        Some(time) => format!("{n} · {time}"),
                        None => format!("{n} · {}", when.rsplit_once(' ').map_or(when.as_str(), |(day, _)| day)),
                    }
                }
                None => format!("{n} · empty"),
            };
            let cc = if meta.is_none() {
                col::FADED
            } else if selected {
                col::INK
            } else {
                col::MUTED
            };
            let st = mono(10.0, cc);
            let caption = cv.fonts.ellipsize(&st, &caption, tw_);
            cv.text(r.x, r.y + th + 6.0, &caption, &st);
            self.hit(cv, R { h: th + 20.0, ..r }, PauseItem::State(n), None, focus);
        }
        y += th + 6.0 + 14.0 + 16.0;

        // Screen / Aspect / Cartridge
        cv.fill_rect(x0, y, cw, 1.0, col::RULE);
        let scale_label = format!("Integer · {}×", ctx.scale);
        y = self.toggle_row(cv, x0, y, cw, "Screen", [&scale_label, "Fill"], ctx.fill, PauseItem::Screen, focus);
        y = self.toggle_row(cv, x0, y, cw, "Aspect", ["8:7 · square", "4:3 · TV"], ctx.tv, PauseItem::Aspect, focus);
        let rh = 48.0;
        text_mid(cv, x0, y + rh / 2.0, "Cartridge", &label_style(col::MUTED));
        let st = mono(12.0, col::INK);
        let tw = cv.measure(ctx.cartridge, &st);
        text_mid(cv, x0 + cw - tw, y + rh / 2.0, ctx.cartridge, &st);
        cv.fill_rect(x0, y + rh, cw, 1.0, col::RULE);

        // Quit to library ......... .srm written HH:MM
        let by = h - FOOT_H - PAD - 22.0;
        let st = ui(15.0, col::MUTED);
        let qw = text_mid(cv, x0, by, "Quit to library", &st);
        let (asc, desc, _) = cv.fonts.line_metrics(st.face, st.size);
        cv.underline(x0, (by + (asc - desc) / 2.0).round(), qw, col::MUTED);
        self.hit(cv, R { x: x0, y: by - 22.0, w: qw, h: 44.0 }, PauseItem::Quit, None, focus);
        let st = mono(11.0, col::FADED);
        let tw = cv.measure(ctx.srm_note, &st);
        text_mid(cv, x0 + cw - tw, by, ctx.srm_note, &st);

        foot(cv, w, h, &[("Esc", "Resume"), ("↑↓", "Move"), ("Enter", "Choose")], &format!("mulberry {}", ctx.version));
    }

    /// LABEL ........ [ a | b ]: a segmented pair, `second` selecting the right one.
    #[allow(clippy::too_many_arguments)]
    fn toggle_row(&mut self, cv: &mut Canvas, x0: f32, y: f32, cw: f32, label: &str, opts: [&str; 2], second: bool, item: PauseItem, focus: PauseItem) -> f32 {
        let rh = 56.0;
        text_mid(cv, x0, y + rh / 2.0, label, &label_style(col::MUTED));
        let st = ui_bold(13.0, col::INK);
        let ws = opts.map(|o| (cv.measure(o, &st) + 24.0).round());
        let total = ws[0] + ws[1] + 3.0;
        let gx = x0 + cw - total;
        let gy = y + 10.0;
        cv.stroke_rect(gx + 0.75, gy + 0.75, total - 1.5, 34.5, 1.5, col::INK);
        let mut x = gx + 1.5;
        for (i, o) in opts.iter().enumerate() {
            let on = (i == 1) == second;
            if on {
                cv.fill_rect(x, gy + 1.5, ws[i], 33.0, col::INK);
            }
            text_mid(cv, x + 12.0, gy + 18.0, o, &ui_bold(13.0, if on { col::BG } else { col::INK }));
            self.hits.push((R { x, y: gy, w: ws[i], h: 36.0 }, item, Some(i == 1)));
            x += ws[i];
        }
        if focus == item {
            focus_ring(cv, R { x: gx, y: gy, w: total, h: 36.0 });
        }
        cv.fill_rect(x0, y + rh, cw, 1.0, col::RULE);
        y + rh
    }

    fn hit(&mut self, cv: &mut Canvas, r: R, item: PauseItem, choice: Option<bool>, focus: PauseItem) {
        if item == focus {
            focus_ring(cv, r);
        }
        self.hits.push((r, item, choice));
    }
}

// --- controls ----------------------------------------------------------------------------------

/// A row of the Controls list: its label and the buttons it binds, in the order a rebind asks
/// for them (the D-pad takes four keys, L·R and Select·Start two).
pub const CONTROL_ROWS: [(&str, &[u16]); 7] = [
    ("D-pad", &[input::UP, input::DOWN, input::LEFT, input::RIGHT]),
    ("B", &[input::B]),
    ("A", &[input::A]),
    ("Y", &[input::Y]),
    ("X", &[input::X]),
    ("L · R", &[input::L, input::R]),
    ("Select · Start", &[input::SELECT, input::START]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Keyboard,
    Gamepad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CtlFocus {
    Player,
    Device,
    Row(usize),
    Reset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlsOutcome {
    None,
    /// Back to the pause panel.
    Back,
    /// A binding changed (the app saves it for this game).
    Changed,
}

pub struct ControlsPanel {
    pub player: usize,
    pub device: Device,
    focus: CtlFocus,
    /// The row being rebound and how many of its buttons are done.
    waiting: Option<(usize, usize)>,
    hits: Vec<(R, CtlFocus, Option<usize>)>,
    back_hit: R,
}

impl Default for ControlsPanel {
    fn default() -> Self {
        Self::new()
    }
}

/// The text a row shows for its keys: "Arrow keys" for the default arrows, else the names.
pub fn row_keys(km: &KeyMap, bits: &[u16]) -> String {
    let keys: Vec<Key> = bits.iter().map(|b| km.key_for(*b)).collect();
    if keys == [Key::Up, Key::Down, Key::Left, Key::Right] {
        return "Arrow keys".into();
    }
    keys.iter().map(|k| if *k == Key::Unknown { "—".to_string() } else { pretty_key(*k) }).collect::<Vec<_>>().join(" · ")
}

/// Key names as the mock writes them ("R-Shift", "Enter").
fn pretty_key(k: Key) -> String {
    match k {
        Key::RightShift => "R-Shift".into(),
        Key::LeftShift => "L-Shift".into(),
        Key::Enter => "Enter".into(),
        _ => key_name(k),
    }
}

pub fn row_pad(pm: &PadMap, bits: &[u16]) -> String {
    bits.iter().map(|b| pad_button_name(pm.button_for(*b)).to_string()).collect::<Vec<_>>().join(" · ")
}

impl ControlsPanel {
    pub fn new() -> Self {
        ControlsPanel { player: 0, device: Device::Keyboard, focus: CtlFocus::Row(0), waiting: None, hits: Vec::new(), back_hit: R::default() }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// `keymaps`: both players' keyboards; `padmap`: the layout every pad shares.
    pub fn update(&mut self, input: &UiInput, keymaps: [&mut KeyMap; 2], padmap: &mut PadMap) -> ControlsOutcome {
        let [k1, k2] = keymaps;
        let km: &mut KeyMap = if self.player == 0 { k1 } else { k2 };
        if let Some((row, done)) = self.waiting {
            if input.pressed(Key::Escape) {
                self.waiting = None;
                return ControlsOutcome::None;
            }
            let bits = CONTROL_ROWS[row].1;
            if input.pressed(Key::Delete) {
                for b in bits {
                    if self.device == Device::Keyboard {
                        km.rebind(*b, Key::Unknown);
                    }
                }
                self.waiting = None;
                return ControlsOutcome::Changed;
            }
            let bound = match self.device {
                Device::Keyboard => input.pressed.iter().find(|k| crate::ui::input::bindable(**k) && **k != Key::Escape && **k != Key::Delete).map(|k| {
                    km.rebind(bits[done], *k);
                }),
                Device::Gamepad => input.pad_buttons.first().map(|b| {
                    padmap.rebind(bits[done], *b);
                }),
            };
            if bound.is_some() {
                self.waiting = if done + 1 < bits.len() { Some((row, done + 1)) } else { None };
                return ControlsOutcome::Changed;
            }
            return ControlsOutcome::None;
        }
        if input.clicked {
            if self.back_hit.contains(input.mouse) {
                return ControlsOutcome::Back;
            }
            if let Some((_, f, choice)) = self.hits.iter().find(|(r, _, _)| r.contains(input.mouse)).cloned() {
                self.focus = f;
                return self.choose(f, choice, km, padmap);
            }
        }
        let order = self.order();
        for a in &input.actions {
            let i = order.iter().position(|f| *f == self.focus).unwrap_or(0);
            match a {
                Action::Back => return ControlsOutcome::Back,
                Action::Up => self.focus = order[i.saturating_sub(1)],
                Action::Down => self.focus = order[(i + 1).min(order.len() - 1)],
                Action::Left | Action::Right => match self.focus {
                    CtlFocus::Player => self.player = (*a == Action::Right) as usize,
                    CtlFocus::Device => self.device = if *a == Action::Right { Device::Gamepad } else { Device::Keyboard },
                    _ => {}
                },
                Action::Confirm | Action::Start => return self.choose(self.focus, None, km, padmap),
                _ => {}
            }
        }
        ControlsOutcome::None
    }

    fn order(&self) -> Vec<CtlFocus> {
        let mut v = vec![CtlFocus::Player, CtlFocus::Device];
        v.extend((0..CONTROL_ROWS.len()).map(CtlFocus::Row));
        v.push(CtlFocus::Reset);
        v
    }

    fn choose(&mut self, f: CtlFocus, choice: Option<usize>, km: &mut KeyMap, padmap: &mut PadMap) -> ControlsOutcome {
        match f {
            CtlFocus::Player => {
                self.player = choice.unwrap_or(1 - self.player);
                ControlsOutcome::None
            }
            CtlFocus::Device => {
                self.device = if self.device == Device::Keyboard { Device::Gamepad } else { Device::Keyboard };
                ControlsOutcome::None
            }
            CtlFocus::Row(r) => {
                self.waiting = Some((r, 0));
                ControlsOutcome::None
            }
            CtlFocus::Reset => {
                match self.device {
                    Device::Keyboard => *km = if self.player == 0 { input::default_keymap() } else { input::default_keymap_p2() },
                    Device::Gamepad => *padmap = input::default_padmap(),
                }
                ControlsOutcome::Changed
            }
        }
    }

    /// The button the controller drawing rings: the row being rebound, else the focused one.
    fn ringed(&self) -> Option<u16> {
        let row = match (self.waiting, self.focus) {
            (Some((r, done)), _) => return Some(CONTROL_ROWS[r].1[done]),
            (None, CtlFocus::Row(r)) => r,
            _ => return None,
        };
        Some(CONTROL_ROWS[row].1[0])
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(&mut self, cv: &mut Canvas, game: &str, frame: Frame, picture_size: (u32, u32), keymaps: [&KeyMap; 2], padmap: &PadMap, version: &str) {
        let (w, h) = (cv.width(), cv.height());
        cv.clear(col::BG);
        self.hits.clear();
        head(cv, w, "Library", &format!("{game} · paused"));
        let px = w - PANEL_W;
        picture(cv, frame, picture_size, R { x: 0.0, y: HEAD_H, w: px, h: h - HEAD_H - FOOT_H }, scrim_lut());
        cv.fill_rect(px, HEAD_H, PANEL_W, h - HEAD_H - FOOT_H, col::PANEL);
        cv.fill_rect(px, HEAD_H, 2.0, h - HEAD_H - FOOT_H, col::INK);
        let x0 = px + PAD;
        let cw = PANEL_W - 2.0 * PAD;
        let mut y = HEAD_H + PAD;
        self.back_hit = back_link(cv, x0 + 4.0, y + 8.0, "Paused", 14.0, col::MUTED);
        y += 26.0;
        cv.text(x0, y, "Controls", &Style::display(30.0).color(col::INK));
        y += 40.0;

        // Player 1 | Player 2 · DEVICE [Keyboard v]
        let st = ui_bold(13.0, col::INK);
        let mut x = x0;
        for (i, name) in ["Player\n1", "Player\n2"].iter().enumerate() {
            let r = R { x, y, w: 72.0, h: 38.0 };
            let on = self.player == i;
            if on {
                cv.fill_rect(r.x, r.y, r.w, r.h, col::INK);
            }
            cv.stroke_rect(r.x + 0.75, r.y + 0.75, r.w - 1.5, r.h - 1.5, 1.5, col::INK);
            let c = if on { col::BG } else { col::INK };
            for (l, line) in name.lines().enumerate() {
                let lw = cv.measure(line, &st);
                text_mid(cv, r.x + (r.w - lw) / 2.0, r.y + 11.0 + l as f32 * 14.0, line, &st.color(c));
            }
            self.hits.push((r, CtlFocus::Player, Some(i)));
            x += 71.0;
        }
        if self.focus == CtlFocus::Player {
            focus_ring(cv, R { x: x0, y, w: 143.0, h: 38.0 });
        }
        let lx = x + 8.0 + 8.0;
        let lw = text_mid(cv, lx, y + 19.0, "Device", &label_style(col::MUTED));
        let dx = lx + lw + 12.0;
        let dr = R { x: dx, y, w: x0 + cw - dx, h: 38.0 };
        cv.stroke_rect(dr.x + 0.75, dr.y + 0.75, dr.w - 1.5, dr.h - 1.5, 1.5, col::INK);
        let dev = match self.device {
            Device::Keyboard => "Keyboard",
            Device::Gamepad => "Controller",
        };
        text_mid(cv, dr.x + 12.0, dr.y + 19.0, dev, &ui_bold(13.0, col::INK));
        // the select's arrow
        let ax = dr.x + dr.w - 18.0;
        cv.line(ax - 4.0, y + 17.0, ax, y + 21.0, 1.6, col::INK);
        cv.line(ax, y + 21.0, ax + 4.0, y + 17.0, 1.6, col::INK);
        self.hits.push((dr, CtlFocus::Device, None));
        if self.focus == CtlFocus::Device {
            focus_ring(cv, dr);
        }
        y += 38.0 + 18.0;

        // the controller, 352 x 128, its ringed button filled
        controller(cv, x0, y, self.ringed(), col::INK, col::MUTED, col::BG);
        y += 128.0 + 14.0;

        // the rows
        let km = keymaps[self.player];
        cv.fill_rect(x0, y, cw, 1.0, col::RULE);
        for (i, (name, bits)) in CONTROL_ROWS.iter().enumerate() {
            let r = R { x: x0, y, w: cw, h: 37.0 };
            let waiting = self.waiting.map(|(row, _)| row) == Some(i);
            if waiting || self.focus == CtlFocus::Row(i) {
                cv.fill_rect(r.x - 8.0, r.y + 1.0, r.w + 16.0, r.h - 1.0, col::BG);
            }
            text_mid(cv, x0, y + 18.5, name, &ui_bold(14.0, col::INK));
            let value = match self.device {
                Device::Keyboard => row_keys(km, bits),
                Device::Gamepad => row_pad(padmap, bits),
            };
            if waiting {
                let st = ui_bold(13.0, col::INK);
                let tw = cv.measure("Press a key…", &st) + 24.0;
                let b = R { x: x0 + cw - tw, y: y + 5.0, w: tw, h: 28.0 };
                cv.stroke_rect(b.x + 0.75, b.y + 0.75, b.w - 1.5, b.h - 1.5, 1.5, col::INK);
                text_mid(cv, b.x + 12.0, b.y + 14.0, "Press a key…", &st);
                cv.stroke_rect(b.x - 4.0, b.y - 4.0, b.w + 8.0, b.h + 8.0, 2.0, col::INK);
            } else {
                let st = mono(13.0, col::INK);
                let tw = cv.measure(&value, &st) + 22.0;
                let b = R { x: x0 + cw - tw, y: y + 5.0, w: tw, h: 28.0 };
                cv.stroke_rect(b.x + 0.5, b.y + 0.5, b.w - 1.0, b.h - 1.0, 1.0, col::RULE);
                text_mid(cv, b.x + 11.0, b.y + 14.0, &value, &st);
                if self.focus == CtlFocus::Row(i) {
                    focus_ring(cv, b);
                }
            }
            self.hits.push((r, CtlFocus::Row(i), None));
            cv.fill_rect(x0, y + 37.0, cw, 1.0, col::RULE);
            y += 37.0;
        }

        // Reset to defaults ........ Esc cancels · saved per game
        let by = h - FOOT_H - PAD - 22.0;
        let st = ui(15.0, col::MUTED);
        let rw = text_mid(cv, x0, by, "Reset to defaults", &st);
        let (asc, desc, _) = cv.fonts.line_metrics(st.face, st.size);
        cv.underline(x0, (by + (asc - desc) / 2.0).round(), rw, col::MUTED);
        let rr = R { x: x0, y: by - 22.0, w: rw, h: 44.0 };
        self.hits.push((rr, CtlFocus::Reset, None));
        if self.focus == CtlFocus::Reset {
            focus_ring(cv, R { x: x0, y: by - 12.0, w: rw, h: 24.0 });
        }
        let note = "Esc cancels · saved per game";
        let st = mono(11.0, col::MUTED);
        let tw = cv.measure(note, &st);
        text_mid(cv, x0 + cw - tw, by, note, &st);
        foot(cv, w, h, &[("Esc", "Cancel"), ("Del", "Clear key")], &format!("mulberry {version}"));
    }
}

/// The SNES controller line drawing of the Controls mock (352 x 128 at (x, y)): shoulders, the
/// body, the cross, Select / Start, and the four face buttons; `ringed` is filled and ringed.
/// `ink` draws, `muted` labels, `bg` is the ground (text on a filled button).
pub fn controller(cv: &mut Canvas, x: f32, y: f32, ringed: Option<u16>, ink: Rgb, muted: Rgb, bg: Rgb) {
    // shoulders
    let l_on = ringed == Some(input::L);
    let r_on = ringed == Some(input::R);
    cv.fill_rect(x + 40.0, y + 13.0, 46.0, if l_on { 3.0 } else { 1.8 }, if l_on { ink } else { muted });
    cv.fill_rect(x + 266.0, y + 13.0, 46.0, if r_on { 3.0 } else { 1.8 }, if r_on { ink } else { muted });
    let lab = Style::interface_bold(11.0).color(muted);
    cv.text_center(x + 63.0, y - 3.0, "L", &lab);
    cv.text_center(x + 289.0, y - 3.0, "R", &lab);
    // body
    cv.stroke_round_rect(x + 6.0, y + 20.0, 340.0, 104.0, [52.0; 4], 1.8, ink);
    // the cross
    let pad_on = matches!(ringed, Some(b) if b == input::UP || b == input::DOWN || b == input::LEFT || b == input::RIGHT);
    let cross = [(46.0, 52.0), (62.0, 52.0), (62.0, 36.0), (78.0, 36.0), (78.0, 52.0), (94.0, 52.0), (94.0, 68.0), (78.0, 68.0), (78.0, 84.0), (62.0, 84.0), (62.0, 68.0), (46.0, 68.0)];
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(x + cross[0].0, y + cross[0].1);
    for (cx, cy) in &cross[1..] {
        pb.line_to(x + cx, y + cy);
    }
    pb.close();
    if let Some(path) = pb.finish() {
        if pad_on {
            cv.fill_path(&path, ink, tiny_skia::Transform::identity());
        }
        cv.stroke_path(&path, 1.8, ink, false, tiny_skia::Transform::identity());
    }
    // Select and Start: 28 x 10 pills turned 24 degrees
    for (cx, bit) in [(154.0, input::SELECT), (192.0, input::START)] {
        let path = pill(x + cx, y + 71.0, 28.0, 10.0, -24f32.to_radians());
        if let Some(p) = path {
            if ringed == Some(bit) {
                cv.fill_path(&p, ink, tiny_skia::Transform::identity());
            }
            cv.stroke_path(&p, 1.8, ink, false, tiny_skia::Transform::identity());
        }
    }
    // face buttons
    let face = [(282.0, 40.0, input::X, "X"), (256.0, 66.0, input::Y, "Y"), (308.0, 66.0, input::A, "A"), (282.0, 92.0, input::B, "B")];
    for (cx, cy, bit, name) in face {
        let on = ringed == Some(bit);
        if on {
            cv.circle(x + cx, y + cy, 13.0, ink);
            cv.stroke_circle(x + cx, y + cy, 19.0, 2.6, ink);
        } else {
            cv.stroke_circle(x + cx, y + cy, 13.0, 1.8, ink);
        }
        let st = Style::interface_bold(11.0).color(if on { bg } else { muted });
        let tw = cv.measure(name, &st);
        text_mid(cv, x + cx - tw / 2.0, y + cy, name, &st);
    }
}

/// A stadium (pill) of `w` x `h` centred on (cx, cy), rotated by `angle`.
fn pill(cx: f32, cy: f32, w: f32, h: f32, angle: f32) -> Option<tiny_skia::Path> {
    let r = h / 2.0;
    let half = w / 2.0 - r;
    let (s, c) = angle.sin_cos();
    let rot = |px: f32, py: f32| (cx + px * c - py * s, cy + px * s + py * c);
    let mut pb = tiny_skia::PathBuilder::new();
    let steps = 12;
    let mut first = true;
    // right cap (-90..90 degrees) then left cap (90..270)
    for (ox, a0) in [(half, -90.0f32), (-half, 90.0f32)] {
        for i in 0..=steps {
            let a = (a0 + 180.0 * i as f32 / steps as f32).to_radians();
            let (px, py) = rot(ox + r * a.cos(), r * a.sin());
            if first {
                pb.move_to(px, py);
                first = false;
            } else {
                pb.line_to(px, py);
            }
        }
    }
    pb.close();
    pb.finish()
}

/// The default keyboard layout of player 1 as the Controls list words it (for the tests).
#[cfg(test)]
pub fn default_row_texts() -> Vec<(String, String)> {
    let km = KeyMap::new(input::SNES_BUTTONS, KEYBOARD_MAP);
    CONTROL_ROWS.iter().map(|(n, bits)| (n.to_string(), row_keys(&km, bits))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Fonts;

    fn input_with(actions: &[Action]) -> UiInput {
        UiInput { actions: actions.to_vec(), mouse: (-1.0, -1.0), ..UiInput::default() }
    }

    #[test]
    fn the_controls_list_reads_like_the_mock() {
        let rows = default_row_texts();
        let want = [("D-pad", "Arrow keys"), ("B", "Z"), ("A", "X"), ("Y", "A"), ("X", "S"), ("L · R", "Q · W"), ("Select · Start", "R-Shift · Enter")];
        for (got, (n, k)) in rows.iter().zip(want) {
            assert_eq!((got.0.as_str(), got.1.as_str()), (n, k));
        }
    }

    #[test]
    fn pause_navigation_moves_by_rows_and_columns() {
        let mut p = PausePanel::new();
        assert_eq!(p.focus(), PauseItem::Resume);
        assert_eq!(p.update(&input_with(&[Action::Down]), false, false), PauseOutcome::None);
        assert_eq!(p.focus(), PauseItem::SaveState);
        p.update(&input_with(&[Action::Right]), false, false);
        assert_eq!(p.focus(), PauseItem::LoadState);
        p.update(&input_with(&[Action::Down]), false, false);
        assert_eq!(p.focus(), PauseItem::Controls, "the column is kept");
        assert_eq!(p.update(&input_with(&[Action::Down]), false, false), PauseOutcome::SelectSlot(2));
        p.update(&input_with(&[Action::Down]), false, false);
        assert_eq!(p.focus(), PauseItem::Screen);
        assert_eq!(p.update(&input_with(&[Action::Right]), false, false), PauseOutcome::Fill(true));
        assert_eq!(p.update(&input_with(&[Action::Confirm]), true, false), PauseOutcome::Fill(false));
        p.update(&input_with(&[Action::Down]), false, false);
        assert_eq!(p.update(&input_with(&[Action::Right]), false, false), PauseOutcome::Tv(true));
        p.update(&input_with(&[Action::Down, Action::Down]), false, false);
        assert_eq!(p.focus(), PauseItem::Quit);
        assert_eq!(p.update(&input_with(&[Action::Confirm]), false, false), PauseOutcome::Quit);
        assert_eq!(p.update(&input_with(&[Action::Back]), false, false), PauseOutcome::Resume);
    }

    #[test]
    fn controls_rebind_a_whole_row_then_reset() {
        let mut c = ControlsPanel::new();
        let (mut k1, mut k2, mut pm) = (input::default_keymap(), input::default_keymap_p2(), input::default_padmap());
        // D-pad row: Enter starts, then four keys
        assert_eq!(c.update(&input_with(&[Action::Confirm]), [&mut k1, &mut k2], &mut pm), ControlsOutcome::None);
        assert!(c.waiting());
        for k in [Key::I, Key::K, Key::J, Key::L] {
            let inp = UiInput { pressed: vec![k], ..UiInput::default() };
            assert_eq!(c.update(&inp, [&mut k1, &mut k2], &mut pm), ControlsOutcome::Changed);
        }
        assert!(!c.waiting());
        assert_eq!(row_keys(&k1, CONTROL_ROWS[0].1), "I · K · J · L");
        // Esc cancels a rebind without changing anything
        c.update(&input_with(&[Action::Confirm]), [&mut k1, &mut k2], &mut pm);
        let esc = UiInput { pressed: vec![Key::Escape], ..UiInput::default() };
        assert_eq!(c.update(&esc, [&mut k1, &mut k2], &mut pm), ControlsOutcome::None);
        assert_eq!(row_keys(&k1, CONTROL_ROWS[0].1), "I · K · J · L");
        // reset to defaults
        c.focus = CtlFocus::Reset;
        assert_eq!(c.update(&input_with(&[Action::Confirm]), [&mut k1, &mut k2], &mut pm), ControlsOutcome::Changed);
        assert_eq!(k1, input::default_keymap());
    }

    #[test]
    fn panels_render_at_the_design_size() {
        let mut cv = Canvas::new(1280, 800, Fonts::new());
        let fb = vec![0x7FFFu16; 256 * 224];
        let frame = Frame { px: &fb, w: 256, h: 224 };
        let slots = SlotSet { slots: vec![None; 9] };
        let ctx = PauseCtx { game: "Game", frame, picture_size: (768, 672), slots: &slots, slot_cursor: 1, fast: false, fill: false, tv: false, scale: 3, cartridge: "SuperFX · battery save", srm_note: ".srm written 14:32", version: "0.1.0" };
        let mut p = PausePanel::new();
        p.render(&mut cv, &ctx);
        // the scrimmed white picture, the panel, its 2 px ink edge
        assert_eq!(cv.pixel(400, 400), [97, 97, 97]);
        assert_eq!(cv.pixel(1000, 700), col::PANEL);
        assert_eq!(cv.pixel(880, 400), col::INK);
        let (k1, k2, pm) = (input::default_keymap(), input::default_keymap_p2(), input::default_padmap());
        let mut c = ControlsPanel::new();
        c.render(&mut cv, "Game", frame, (768, 672), [&k1, &k2], &pm, "0.1.0");
        assert_eq!(cv.pixel(1000, 700), col::PANEL);
    }
}
