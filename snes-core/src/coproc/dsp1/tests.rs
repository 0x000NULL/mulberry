//! DSP-1 HLE: each command against values worked by hand from the manual's equations, and the
//! DR/SR protocol.

use super::*;
use crate::cart::{Chip, DspKind, Header, Mapping, Region};

fn hirom_header() -> Header {
    Header {
        offset: 0xFFC0,
        mapping: Mapping::HiRom,
        title: "TEST".into(),
        map_mode: 0x31,
        cart_type: 0x05,
        rom_size: 0x8_0000,
        sram_size: 2048,
        expansion_ram_size: 0,
        destination: 1,
        region: Region::Ntsc,
        version: 0,
        checksum: 0,
        complement: 0xFFFF,
        game_code: None,
        chips: vec![Chip::Dsp(DspKind::Dsp1)],
        battery: true,
        score: 0,
        reset_vector: 0x8000,
        fast_rom: true,
    }
}

const DR: u32 = 0x00_6000;
const SR: u32 = 0x00_7000;

/// Drives the DSP through the SNES-side ports like a game does.
struct Port(Dsp1);

impl Port {
    fn new() -> Port {
        Port(Dsp1::new(&hirom_header()))
    }
    fn cmd(&mut self, op: u8) {
        assert!(self.0.write(DR, op));
    }
    fn put(&mut self, w: i16) {
        self.0.write(DR, w as u8);
        self.0.write(DR, (w as u16 >> 8) as u8);
    }
    fn get(&mut self) -> i16 {
        let lo = self.0.read(DR).unwrap();
        let hi = self.0.read(DR).unwrap();
        u16::from_le_bytes([lo, hi]) as i16
    }
    fn run(&mut self, op: u8, params: &[i16], outputs: usize) -> Vec<i16> {
        self.cmd(op);
        for &p in params {
            self.put(p);
        }
        (0..outputs).map(|_| self.get()).collect()
    }
}

fn deg(d: f64) -> i16 {
    (d / 360.0 * 65536.0).round() as i64 as i16
}

#[test]
fn mapping() {
    let mut d = Dsp1::new(&hirom_header());
    assert_eq!(d.read(SR), Some(sr::RQM | sr::DRC));
    assert_eq!(d.read(0x80_7000), Some(sr::RQM | sr::DRC)); // $80-$BF mirror
    assert_eq!(d.read(0x20_6000), Some(0x80)); // MAD-2 boards: $20-$2F too
    assert_eq!(d.read(0x30_6000), None); // ... but $30-$3F is the SRAM
    assert_eq!(d.read(0x10_6000), None);
    assert_eq!(d.read(0x00_5FFF), None);
    assert_eq!(d.read(0x40_6000), None);
}

#[test]
fn multiply() {
    let mut p = Port::new();
    // 0.5 x 0.5 = 0.25 (T).
    assert_eq!(p.run(0x00, &[0x4000, 0x4000], 1), vec![0x2000]);
    // -0.5 x 0.75 = -0.375.
    assert_eq!(p.run(0x00, &[-0x4000, 0x6000], 1), vec![-0x3000]);
    // Integers: 100 x 200 = 20000 as H2, the high word of 2 x 20000 (0.61), rounded = 1.
    assert_eq!(p.run(0x00, &[100, 200], 1), vec![1]);
    // 20h behaves the same.
    assert_eq!(p.run(0x20, &[0x4000, 0x4000], 1), vec![0x2000]);
    // DR reads 0080h after the command.
    assert_eq!(p.0.read(DR), Some(0x80));
}

#[test]
fn inverse() {
    let mut p = Port::new();
    // 1 / (0.5 x 2^0) = 2 = 0.5 x 2^2.
    assert_eq!(p.run(0x10, &[0x4000, 0], 2), vec![0x4000, 2]);
    // 1 / (0.75 x 2^3) = 1/6 = 0.6667 x 2^-2.
    let r = p.run(0x10, &[0x6000, 3], 2);
    assert_eq!(r, vec![(2.0 / 3.0 * 32768.0f64).round() as i16, -2]);
    // Negative: 1 / -0.5 = -2 = -0.5 x 2^2.
    assert_eq!(p.run(0x10, &[-0x4000, 0], 2), vec![-0x4000, 2]);
}

#[test]
fn triangle() {
    let mut p = Port::new();
    // r = 1000 at 30 deg: S = 500, C = 866.
    assert_eq!(p.run(0x04, &[deg(30.0), 1000], 2), vec![500, 866]);
    // r = 192 at 11.25 deg (Super Mario Kart's numbers): S = 37.46, C = 188.31.
    assert_eq!(p.run(0x04, &[0x0800, 192], 2), vec![37, 188]);
}

#[test]
fn radius_range_distance() {
    let mut p = Port::new();
    // 3^2 + 4^2 + 12^2 = 169, as D2 (x2) = 338.
    assert_eq!(p.run(0x08, &[3, 4, 12], 2), vec![338, 0]);
    // A big one: 30000^2 x 3 = 2.7e9 x 2 = 5.4e9 wraps 32 bits like the D2 words do.
    let r = p.run(0x08, &[30000, 30000, 30000], 2);
    let raw = (2_700_000_000u64 * 2) as u32;
    assert_eq!(r, vec![raw as u16 as i16, (raw >> 16) as u16 as i16]);
    // Range (T): 0.5^2 + 0.5^2 + 0 - 0.5^2 = 0.25.
    assert_eq!(p.run(0x18, &[0x4000, 0x4000, 0, 0x4000], 1), vec![0x2000]);
    // Distance: |(3, 4, 12)| = 13.
    assert_eq!(p.run(0x28, &[3, 4, 12], 1), vec![13]);
}

#[test]
fn rotate_and_polar() {
    let mut p = Port::new();
    // (100, 0) rotated counterclockwise by 90 deg = (0, 100).
    assert_eq!(p.run(0x0C, &[deg(90.0), 100, 0], 2), vec![0, 100]);
    // Polar with only theta = 90 deg (about Z): (x, y, z) Rz = (-y... ) row vector:
    // (100, 0, 0) [[c, -s, 0], [s, c, 0], [0, 0, 1]] = (100c, -100s, 0) = (0, -100, 0).
    assert_eq!(p.run(0x1C, &[deg(90.0), 0, 0, 100, 0, 0], 3), vec![0, -100, 0]);
    // Only phi = 90 deg (about Y): (100, 0, 0) Ry = (100c, 0, 100s) = (0, 0, 100).
    assert_eq!(p.run(0x1C, &[0, 0, deg(90.0), 100, 0, 0], 3), vec![0, 0, 100]);
}

#[test]
fn attitude_objective_subjective_scalar() {
    let mut p = Port::new();
    // Attitude A with m = 0.5 and theta = 90 deg: M = 0.5 [[0, -1, 0], [1, 0, 0], [0, 0, 1]]
    // (the forward axis yaws onto -y).
    assert!(p.run(0x01, &[0x4000, deg(90.0), 0, 0], 0).is_empty());
    // Subjective: (F, L, U) [2I] = 100 -> true (50, 0, 0); x M = (0, -25, 0).
    assert_eq!(p.run(0x03, &[100, 0, 0], 3), vec![0, -25, 0]);
    // Objective: (0, 100, 0) M^T = (-50, 0, 0), as 2I = -100.
    assert_eq!(p.run(0x0D, &[0, 100, 0], 3), vec![-100, 0, 0]);
    // Scalar with the forward row (0, -0.5, 0): (10, 200, 30) -> -100.
    assert_eq!(p.run(0x0B, &[10, 200, 30], 1), vec![-100]);
    // Matrices B and C are separate.
    assert!(p.run(0x11, &[0x7FFF, 0, 0, 0], 0).is_empty());
    assert_eq!(p.run(0x1B, &[100, 0, 0], 1), vec![100]);
    assert_eq!(p.run(0x0B, &[10, 200, 30], 1), vec![-100]);
}

#[test]
fn attitude_axes() {
    let mut p = Port::new();
    // psi pitches: +90 deg turns the forward axis up.
    assert!(p.run(0x01, &[0x7FFF, 0, deg(90.0), 0], 0).is_empty());
    assert_eq!(p.run(0x03, &[200, 0, 0], 3), vec![0, 0, 100]);
    // phi rolls about the forward axis: +90 deg turns the left axis up.
    assert!(p.run(0x01, &[0x7FFF, 0, 0, deg(90.0)], 0).is_empty());
    assert_eq!(p.run(0x03, &[0, 200, 0], 3), vec![0, 0, 100]);
    assert_eq!(p.run(0x03, &[200, 0, 0], 3), vec![100, 0, 0]);
}

#[test]
fn gyrate() {
    let mut p = Port::new();
    // With psi = phi = 0: theta_o = theta + dtheta, psi_o = psi + dpsi, phi_o = phi + dphi.
    let r = p.run(0x14, &[deg(10.0), 0, 0, deg(5.0), deg(3.0), deg(2.0)], 3);
    assert_eq!(r, vec![deg(10.0) + deg(5.0), deg(3.0), deg(2.0)]);
}

#[test]
fn projection_geometry() {
    let mut p = Port::new();
    // Base point (512, 512, 0) on the ground, viewer 100 back, screen at 256, facing up the map
    // (azimuth 0), looking 45 deg down (zenith 45 deg).
    let out = p.run(0x02, &[512, 512, 0, 100, 256, 0, deg(45.0)], 4);
    // The ground centre is the base point; the horizon is 256 x cot(45) = 256 rasters up.
    assert_eq!(out, vec![0, -256, 512, 512]);
    // The base point projects to the screen centre at the ratio Lfe / depth = 1 (256).
    assert_eq!(p.run(0x06, &[512, 512, 0], 3), vec![0, 0, 256]);
    // Target on the screen centre finds the base point again.
    assert_eq!(p.run(0x0E, &[0, 0], 2), vec![512, 512]);
    // A point ahead (up the map) is above the centre; one to the right is right of it.
    let ahead = p.run(0x06, &[512, 400, 0], 3);
    assert!(ahead[1] < 0 && ahead[0] == 0, "{ahead:?}");
    let right = p.run(0x06, &[560, 512, 0], 3);
    assert!(right[0] > 0 && right[1] == 0, "{right:?}");
    // Raster at the centre line: A = ground pixels per screen pixel along screen-right (+x),
    // C = 0; the viewpoint is 100 back so one screen pixel spans 100/256 ground pixels there.
    p.cmd(0x0A);
    p.put(0);
    let (a, b, c, d) = (p.get(), p.get(), p.get(), p.get());
    assert_eq!((a, c), ((100.0f64 / 256.0 * 256.0).round() as i16, 0));
    assert_eq!((b, d), (0, 0));
    // The next raster follows automatically (B and D: the row's centre over the raster offset).
    let next = (p.get(), p.get(), p.get());
    assert!(next.1 == 0 && next.2 == 0 && next.0 <= a, "{next:?}");
    // 8000h written in place of reading D ends the command.
    p.put(-0x8000);
    assert_eq!(p.0.read(SR), Some(sr::RQM | sr::DRC));
    assert_eq!(p.0.read(DR), Some(0x80));
    // Fifty rasters further down the screen is nearer the viewer: smaller ground steps.
    p.cmd(0x0A);
    p.put(50);
    let near = p.get();
    assert!(near < a, "{near} vs {a}");
    p.get();
    p.get();
    p.put(-0x8000);
}

#[test]
fn protocol_handshakes() {
    let mut p = Port::new();
    // $80 bytes in command mode start nothing (the resync idiom).
    p.cmd(0x80);
    p.cmd(0x80);
    assert_eq!(p.0.read(SR).unwrap() & sr::DRC, sr::DRC);
    // In 16-bit mode SR shows which byte is next.
    p.cmd(0x00);
    assert_eq!(p.0.read(SR), Some(sr::RQM));
    p.0.write(DR, 0x00);
    assert_eq!(p.0.read(SR), Some(sr::RQM | sr::DRS));
    p.0.write(DR, 0x40);
    // A read while a parameter is due hands the DSP DR's contents (4000h again).
    let _ = p.0.read(DR);
    let _ = p.0.read(DR);
    assert_eq!(p.get(), 0x2000);
    // A write where a result is due skips it.
    let _ = p.run(0x04, &[0x0800, 192], 0);
    p.put(0);
    assert_eq!(p.get(), 188);
    assert_eq!(p.0.read(DR), Some(0x80));
    // Version (2Fh): DSP1B.
    assert_eq!(p.run(0x2F, &[0], 1), vec![0x0101]);
    assert_eq!(p.run(0x0F, &[0], 1), vec![0]);
}

#[test]
fn program_version_follows_the_board() {
    // fullsnes "DSP Mapping": LoROM DSP boards are DSP1/DSP1A (0100h), the HiROM MAD-2 boards
    // DSP1B (0101h).
    let hi = hirom_header();
    assert_eq!(program_version(&hi), 0x0101);
    let lo = Header { mapping: Mapping::LoRom, offset: 0x7FC0, map_mode: 0x20, ..hi };
    assert_eq!(program_version(&lo), 0x0100);
}
