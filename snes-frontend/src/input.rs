//! Keyboard (minifb) and gamepad (gilrs) -> SNES controller masks, one per port; the gamepads
//! themselves are `basket_app::pads` (two ports, `Ports::Assigned`).
//!
//! [`SNES_BUTTONS`] describes the twelve buttons to the generic input code, with the core's
//! serial-order bits (`snes_core::bus::button`). The live layouts are `ui::input::KeyMap` (one
//! per port) and `ui::input::PadMap` (one layout every pad shares, whichever port it drives);
//! the tables here are their defaults, player 1's as the Controls mock lists them.

use crate::ui::input::{ButtonSet, KeyMap, MenuRoles, PadMap};
#[cfg(test)]
use basket_app::pads::stick_to_dpad;
use gilrs::Button;
use minifb::Key;
use snes_core::bus::button as b;

pub const B: u16 = b::B;
pub const Y: u16 = b::Y;
pub const SELECT: u16 = b::SELECT;
pub const START: u16 = b::START;
pub const UP: u16 = b::UP;
pub const DOWN: u16 = b::DOWN;
pub const LEFT: u16 = b::LEFT;
pub const RIGHT: u16 = b::RIGHT;
pub const A: u16 = b::A;
pub const X: u16 = b::X;
pub const L: u16 = b::L;
pub const R: u16 = b::R;

/// Every button bit.
pub const ALL: u16 = 0xFFF0;

pub const NAMES: [&str; 12] = ["B", "Y", "SELECT", "START", "UP", "DOWN", "LEFT", "RIGHT", "A", "X", "L", "R"];

/// The controller's buttons in serial order, and the ones the menus use: A confirms, B backs
/// out, L and R turn pages, START starts.
pub const SNES_BUTTONS: ButtonSet = ButtonSet {
    names: &NAMES,
    bits: &[B, Y, SELECT, START, UP, DOWN, LEFT, RIGHT, A, X, L, R],
    roles: MenuRoles { up: UP, down: DOWN, left: LEFT, right: RIGHT, confirm: A, back: B, prev_page: L, next_page: R, start: START },
};

/// The bit of a button name, as the generic code wants it.
pub fn bit(name: &str) -> u16 {
    NAMES.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| SNES_BUTTONS.bits[i]).unwrap_or(0)
}

pub fn default_keymap() -> KeyMap {
    KeyMap::new(SNES_BUTTONS, KEYBOARD_MAP)
}

pub fn default_keymap_p2() -> KeyMap {
    KeyMap::new(SNES_BUTTONS, KEYBOARD_MAP_P2)
}

pub fn default_padmap() -> PadMap {
    PadMap::new(SNES_BUTTONS, GAMEPAD_MAP)
}

/// Default keyboard layout of player 1 (the Controls mock): arrows, B = Z, A = X, Y = A,
/// X = S, L = Q, R = W, Select = right Shift, Start = Enter.
pub const KEYBOARD_MAP: &[(Key, u16)] = &[
    (Key::Z, B),
    (Key::A, Y),
    (Key::RightShift, SELECT),
    (Key::Enter, START),
    (Key::Up, UP),
    (Key::Down, DOWN),
    (Key::Left, LEFT),
    (Key::Right, RIGHT),
    (Key::X, A),
    (Key::S, X),
    (Key::Q, L),
    (Key::W, R),
];

/// Default keyboard layout of player 2, clear of player 1 and of the hotkeys: I J K L for the
/// pad, V B F G for B A Y X, R / T for L / R, 1 / 2 for Select / Start.
pub const KEYBOARD_MAP_P2: &[(Key, u16)] = &[
    (Key::V, B),
    (Key::F, Y),
    (Key::Key1, SELECT),
    (Key::Key2, START),
    (Key::I, UP),
    (Key::K, DOWN),
    (Key::J, LEFT),
    (Key::L, RIGHT),
    (Key::B, A),
    (Key::G, X),
    (Key::R, L),
    (Key::T, R),
];

/// Default gamepad layout by face position (the SNES pad's B is at the bottom, A on the right,
/// Y on the left, X at the top), shoulders on the bumpers.
pub const GAMEPAD_MAP: &[(Button, u16)] = &[
    (Button::South, B),
    (Button::West, Y),
    (Button::Select, SELECT),
    (Button::Start, START),
    (Button::DPadUp, UP),
    (Button::DPadDown, DOWN),
    (Button::DPadLeft, LEFT),
    (Button::DPadRight, RIGHT),
    (Button::East, A),
    (Button::North, X),
    (Button::LeftTrigger, L),
    (Button::RightTrigger, R),
];

/// How long SELECT+START must be held to open the pause menu from a pad.
pub const PAD_PAUSE_HOLD: std::time::Duration = std::time::Duration::from_secs(1);

/// The controller route to the pause menu (the Fruit Basket couch convention, shared with
/// Strawberry and Crabapple): the Guide button, or SELECT+START held for [`PAD_PAUSE_HOLD`].
/// The hold fires once; both buttons must be released before it can fire again. The game still
/// sees them.
#[derive(Debug, Default)]
pub struct PadPause {
    held_since: Option<std::time::Instant>,
    fired: bool,
}

impl PadPause {
    /// `pad_pressed`: pad buttons that went down this frame; `mask`: player 1's buttons held
    /// now. True when the pause menu should toggle.
    pub fn update(&mut self, pad_pressed: &[Button], mask: u16, now: std::time::Instant) -> bool {
        let combo = SELECT | START;
        let mut toggle = pad_pressed.contains(&Button::Mode);
        if mask & combo == combo {
            let since = *self.held_since.get_or_insert(now);
            if !self.fired && now.duration_since(since) >= PAD_PAUSE_HOLD {
                self.fired = true;
                toggle = true;
            }
        } else {
            self.held_since = None;
            self.fired = false;
        }
        toggle
    }
}

/// Drop simultaneous opposite directions (possible when keyboard and pad disagree); a real pad
/// cannot report them and some games misbehave.
pub fn sanitize(mask: u16) -> u16 {
    let mut m = mask & ALL;
    if m & (LEFT | RIGHT) == (LEFT | RIGHT) {
        m &= !(LEFT | RIGHT);
    }
    if m & (UP | DOWN) == (UP | DOWN) {
        m &= !(UP | DOWN);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: &MenuRoles = &SNES_BUTTONS.roles;

    #[test]
    fn pad_pause_is_guide_or_a_one_second_select_start_hold() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let combo = SELECT | START;
        let mut p = PadPause::default();
        assert!(p.update(&[Button::Mode], 0, at(0)), "Guide toggles at once");
        assert!(!p.update(&[], 0, at(16)));
        assert!(!p.update(&[], combo, at(100)));
        assert!(!p.update(&[], combo | A, at(1099)));
        assert!(p.update(&[], combo, at(1100)), "a 1 s hold fires");
        assert!(!p.update(&[], combo, at(3000)), "once per hold");
        assert!(!p.update(&[], START, at(3016)));
        assert!(!p.update(&[], combo, at(3600)));
        assert!(p.update(&[], combo, at(4600)), "release, then hold again");
    }

    #[test]
    fn the_set_follows_the_core() {
        assert_eq!(SNES_BUTTONS.names.len(), SNES_BUTTONS.bits.len());
        for (n, b) in SNES_BUTTONS.names.iter().zip(SNES_BUTTONS.bits) {
            assert_eq!(bit(n), *b, "{n}");
        }
        assert_eq!(SNES_BUTTONS.bits.iter().fold(0, |m, b| m | b), ALL);
        assert!(SNES_BUTTONS.bits.iter().enumerate().all(|(i, b)| *b == 0x8000 >> i), "serial order");
        assert_eq!(bit("nonsense"), 0);
    }

    #[test]
    fn default_maps_match_the_mock_and_never_overlap() {
        let m = default_keymap();
        for (k, b) in [(Key::Z, B), (Key::X, A), (Key::A, Y), (Key::S, X), (Key::Q, L), (Key::W, R), (Key::RightShift, SELECT), (Key::Enter, START)] {
            assert_eq!(m.key_for(b), k);
        }
        assert_eq!(m.mask(|k| matches!(k, Key::X | Key::Left)), A | LEFT);
        let p2 = default_keymap_p2();
        assert_eq!(p2.mask(|k| matches!(k, Key::B | Key::I | Key::Key2)), A | UP | START);
        for k in &m.keys {
            assert!(!p2.keys.contains(k), "{k:?} is bound twice");
        }
        for k in m.keys.iter().chain(&p2.keys) {
            assert!(!crate::debug_ui::HOTKEYS.iter().any(|(h, _)| h == k), "{k:?} is a hotkey");
        }
        let p = default_padmap();
        assert_eq!((p.button_for(B), p.button_for(A), p.button_for(Y), p.button_for(X)), (Button::South, Button::East, Button::West, Button::North));
        assert_eq!(p.mask(|b| matches!(b, Button::East | Button::DPadLeft)), A | LEFT);
        let acts = crate::ui::input::actions(&m, &[Key::X, Key::Z, Key::Q, Key::W, Key::Enter], &[Key::Up], 0, 0);
        use crate::ui::input::Action::*;
        assert_eq!(acts, vec![Up, Confirm, Back, PrevPage, NextPage, Start]);
    }

    #[test]
    fn stick_mapping() {
        assert_eq!(stick_to_dpad(0.0, 0.0, 0.5, ROLES), 0);
        assert_eq!(stick_to_dpad(1.0, 0.0, 0.5, ROLES), RIGHT);
        assert_eq!(stick_to_dpad(-0.6, 0.9, 0.5, ROLES), LEFT | UP);
    }

    #[test]
    fn sanitize_opposites() {
        assert_eq!(sanitize(LEFT | RIGHT | A), A);
        assert_eq!(sanitize(UP | DOWN | LEFT), LEFT);
        assert_eq!(sanitize(0xFFFF), ALL & !(LEFT | RIGHT | UP | DOWN));
    }
}
