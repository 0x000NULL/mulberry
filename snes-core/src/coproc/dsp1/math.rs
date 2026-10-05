//! The DSP1 commands, from the SNES Development Manual Book II, section 3, chapters 3, 5 and 6.
//!
//! Data types (manual table 3-3-1): A angle (2*pi/65536), T fixed point (2^-15), I integer,
//! 2I double integer (raw x 2), I8 8.8 fixed point, M/C float coefficient (2^-15) / exponent,
//! H2/L2 the words of a D2 "double precision half integer" (a 32-bit value whose LSB is always
//! 0, i.e. the true value x 2). A product of two T values is therefore taken as the high word of
//! (k*l*2), which is k*l >> 15.
//!
//! Every function is evaluated exactly and rounded once to its output format. The DSP computes
//! sin/cos, 1/x and sqrt with its own tables and iterations, so the hardware can differ from
//! these results by a few LSBs; nothing here reproduces those internal tables.
//!
//! The projection commands (02h Parameter, 0Ah/1Ah Raster, 06h Project, 0Eh Target) are given
//! in the manual as geometry (figures 3-5-7 to 3-5-14), not equations; `Projection` implements
//! that geometry. The conventions the figures leave open are recorded on each function.

use std::f64::consts::PI;

/// Parameters each command takes, or `None` for a code the DSP1 program doesn't decode.
pub fn param_count(op: u8) -> Option<usize> {
    Some(match op {
        0x00 | 0x20 => 2,               // Multiply (20h: see `run`)
        0x10 => 2,                      // Inverse
        0x04 => 2,                      // Triangle
        0x08 => 3,                      // Radius
        0x18 | 0x38 => 4,               // Range (38h: fullsnes "vector size comparison")
        0x28 => 3,                      // Distance
        0x0C => 3,                      // Rotate
        0x1C => 6,                      // Polar
        0x02 => 7,                      // Parameter
        0x0A | 0x1A => 1,               // Raster
        0x06 => 3,                      // Project
        0x0E => 2,                      // Target
        0x01 | 0x11 | 0x21 => 4,        // Attitude A/B/C
        0x0D | 0x1D | 0x2D => 3,        // Objective A/B/C
        0x03 | 0x13 | 0x23 => 3,        // Subjective A/B/C
        0x0B | 0x1B | 0x2B => 3,        // Scalar A/B/C
        0x14 => 6,                      // Gyrate
        0x0F | 0x1F | 0x2F => 1,        // memory test, data ROM, version
        _ => return None,
    })
}

#[inline]
fn angle(a: i16) -> f64 {
    a as f64 * PI / 32768.0
}

/// Rounds an exact value to a 16-bit word, saturating.
#[inline]
fn word(v: f64) -> u16 {
    v.round().clamp(-32768.0, 32767.0) as i16 as u16
}

/// A T (Q15) value.
#[inline]
fn t(v: i16) -> f64 {
    v as f64 / 32768.0
}

/// sin/cos in Q15 (the "unit" of T is 2^-15; 1.0 saturates to 7FFFh).
#[inline]
fn sin_cos(a: i16) -> (f64, f64) {
    let r = angle(a);
    (r.sin(), r.cos())
}

fn rot_z(th: f64) -> [[f64; 3]; 3] {
    [[th.cos(), -th.sin(), 0.0], [th.sin(), th.cos(), 0.0], [0.0, 0.0, 1.0]]
}

fn rot_x(ph: f64) -> [[f64; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, ph.cos(), -ph.sin()], [0.0, ph.sin(), ph.cos()]]
}

fn rot_y(ps: f64) -> [[f64; 3]; 3] {
    [[ps.cos(), 0.0, ps.sin()], [0.0, 1.0, 0.0], [-ps.sin(), 0.0, ps.cos()]]
}

fn transpose(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for (i, row) in m.iter().enumerate() {
        for (j, v) in row.iter().enumerate() {
            o[j][i] = *v;
        }
    }
    o
}

fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

/// Row vector times matrix.
fn vm(v: [f64; 3], m: [[f64; 3]; 3]) -> [f64; 3] {
    [0, 1, 2].map(|j| (0..3).map(|i| v[i] * m[i][j]).sum())
}

/// The projection state set by Parameter (02h) and used by Raster, Project and Target.
///
/// Geometry (manual figures 3-5-7, 3-5-8): the base point B = (Fx, Fy, Fz) in ground
/// coordinates (the BG map's x and y, see `horizontal_axes`, and Z up). The line of sight has azimuth Aas (east = 0, positive
/// toward north) and zenith angle Azs, measured from the zenith to the line back toward the
/// viewer (0 = looking straight down, 90 deg = level). The viewpoint E sits Lfe behind B on that line; the screen is perpendicular to it at
/// distance Les from E (256 = the screen width, a 50 deg field of view). Screen coordinates
/// are centred: H right-positive, V down-positive. Ground coordinates are the BG / Mode 7 map
/// coordinates of the plane Z = 0.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Projection {
    /// Viewpoint.
    e: [f64; 3],
    /// Unit line of sight, screen right and screen down vectors.
    d: [f64; 3],
    right: [f64; 3],
    down: [f64; 3],
    les: f64,
    lfe: f64,
    /// Ground centre (where the line of sight meets Z = 0).
    c: [f64; 2],
}

/// The horizontal forward and screen-right directions for azimuth `aas`, in the coordinates the
/// CPU uses for the ground: the BG / Mode 7 map (x right, y down). The manual measures the
/// azimuth from East, positive toward North, and figure 3-5-10 draws the BG with East up and
/// North left - so forward = East cos(a) + North sin(a) = (-sin a, -cos a), and screen-right
/// is that turned a quarter clockwise on the map. (Super Mario Kart's start grid confirms
/// azimuth 0 faces up the map.)
fn horizontal_axes(aas: f64) -> ([f64; 2], [f64; 2]) {
    ([-aas.sin(), -aas.cos()], [aas.cos(), -aas.sin()])
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Projection {
    /// 02h Parameter: Fx Fy Fz [CI], Lfe Les [U], Aas Azs [A] -> Vof Vva [I], Cx Cy [CI].
    pub fn parameter(&mut self, p: &[i16]) -> [i16; 4] {
        let f = [p[0] as f64, p[1] as f64, p[2] as f64];
        let lfe = p[3] as u16 as f64;
        let les = p[4] as u16 as f64;
        let (aas, azs) = (angle(p[5]), angle(p[6]));
        // Azs is the angle between the zenith and the line from the ground back toward the
        // viewer (figure 3-5-8 draws it at the ground end): 0 = looking straight down,
        // 90 deg = level. So the line of sight's Z component is -cos(Azs).
        let (fwd, right) = horizontal_axes(aas);
        let d = [azs.sin() * fwd[0], azs.sin() * fwd[1], -azs.cos()];
        let right = [right[0], right[1], 0.0];
        // down = screen-down: in the line of sight's vertical plane, perpendicular to it.
        let down = [-azs.cos() * fwd[0], -azs.cos() * fwd[1], -azs.sin()];
        let e = [f[0] - lfe * d[0], f[1] - lfe * d[1], f[2] - lfe * d[2]];
        let c = if d[2] < -1e-9 {
            let k = -e[2] / d[2];
            [e[0] + k * d[0], e[1] + k * d[1]]
        } else {
            [f[0], f[1]]
        };
        *self = Projection { e, d, right, down, les, lfe, c };
        // Vva: the raster of the horizon, V of a level ray along the azimuth.
        let level = [fwd[0], fwd[1], 0.0];
        let vva = self.screen_v(level);
        // Vof: the raster of the imaginary centre of the projection - the screen centre.
        let vof = 0.0;
        [
            vof as i16,
            vva.round().clamp(-32768.0, 32767.0) as i16,
            c[0].round().clamp(-32768.0, 32767.0) as i16,
            c[1].round().clamp(-32768.0, 32767.0) as i16,
        ]
    }

    /// V (down-positive) of a direction from the viewpoint.
    fn screen_v(&self, dir: [f64; 3]) -> f64 {
        let depth = dot(dir, self.d);
        if depth.abs() < 1e-12 {
            return if dot(dir, self.down) < 0.0 { -32768.0 } else { 32767.0 };
        }
        self.les * dot(dir, self.down) / depth
    }

    /// 0Ah/1Ah Raster for screen raster `v` (centred, down-positive): the Mode 7 matrix
    /// A, B, C, D [I8] mapping screen pixels to ground pixels on that line, so that with the
    /// Mode 7 centre at (Cx, Cy) and the scroll putting it at the screen centre, column 0 of
    /// raster v lands on the ground point under it. Above the horizon the ray never meets the
    /// ground; the elements saturate.
    pub fn raster(&self, v: i16) -> [i16; 4] {
        let v = v as f64;
        let w = [
            self.les * self.d[0] + v * self.down[0],
            self.les * self.d[1] + v * self.down[1],
            self.les * self.d[2] + v * self.down[2],
        ];
        if w[2] > -1e-9 || self.e[2] <= 0.0 {
            return [0x7FFF, 0, 0, 0x7FFF];
        }
        let k = -self.e[2] / w[2];
        let a = k * self.right[0];
        let c = k * self.right[1];
        let gx = self.e[0] + k * w[0];
        let gy = self.e[1] + k * w[1];
        let (b, d) = if v.abs() < 1e-9 { (0.0, 0.0) } else { ((gx - self.c[0]) / v, (gy - self.c[1]) / v) };
        [a, b, c, d].map(|x| (x * 256.0).round().clamp(-32768.0, 32767.0) as i16)
    }

    /// 06h Project: global x y z [I] -> H V [I] (centred screen coordinates) and the
    /// enlargement ratio M [I]: Lfe / depth in 2^-8 units (256 = an object at the base point is
    /// drawn at its own size).
    pub fn project(&self, p: &[i16]) -> [i16; 3] {
        let rel = [p[0] as f64 - self.e[0], p[1] as f64 - self.e[1], p[2] as f64 - self.e[2]];
        let depth = dot(rel, self.d);
        if depth <= 1e-9 {
            return [0x7FFF, 0x7FFF, 0];
        }
        let h = self.les * dot(rel, self.right) / depth;
        let v = self.les * dot(rel, self.down) / depth;
        let m = self.lfe.max(1.0) / depth * 256.0;
        [h, v, m].map(|x| x.round().clamp(-32768.0, 32767.0) as i16)
    }

    /// 0Eh Target: screen h v [I] (centred) -> the ground point X Y [I] it shows.
    pub fn target(&self, p: &[i16]) -> [i16; 2] {
        let (h, v) = (p[0] as f64, p[1] as f64);
        let w = [0, 1, 2].map(|i| self.les * self.d[i] + h * self.right[i] + v * self.down[i]);
        if w[2] > -1e-9 {
            return [0x7FFF, 0x7FFF];
        }
        let k = -self.e[2] / w[2];
        [self.e[0] + k * w[0], self.e[1] + k * w[1]].map(|x| x.round().clamp(-32768.0, 32767.0) as i16)
    }
}

/// Runs command `op` on its parameters; returns the output words in order.
pub fn run(op: u8, p: &[i16], att: &mut [[[f64; 3]; 3]; 3], proj: &mut Projection) -> Vec<u16> {
    let matrix = ((op >> 4) & 3).min(2) as usize; // A/B/C from bits 4-5
    match op {
        // 5.1.1 Multiply: k x l = M [T/H2], rounded. 20h isn't in the manual; fullsnes lists it
        // as another "16-bit multiplication", so it shares 00h's behaviour.
        0x00 | 0x20 => {
            let prod = p[0] as i64 * p[1] as i64;
            vec![((prod + 0x4000) >> 15) as i16 as u16]
        }
        // 5.1.2 Inverse: 1 / (a x 2^b) = A x 2^B, A [M] normalised to 0.5 <= |A| < 1.
        0x10 => inverse(p[0], p[1]).to_vec(),
        // 5.1.3 Triangle: S = r sin(theta), C = r cos(theta); outputs S then C.
        0x04 => {
            let (s, c) = sin_cos(p[0]);
            let r = p[1] as f64;
            vec![word(r * s), word(r * c)]
        }
        // 5.2.1 Radius: x^2 + y^2 + z^2 = L, as the D2 words L2 (low), H2 (high).
        0x08 => {
            let l = (p[0] as i64).pow(2) + (p[1] as i64).pow(2) + (p[2] as i64).pow(2);
            let raw = (l << 1) as u32;
            vec![raw as u16, (raw >> 16) as u16]
        }
        // 5.2.2 Range: x^2 + y^2 + z^2 - r^2 = D [T/H2].
        0x18 | 0x38 => {
            let s = (p[0] as i64).pow(2) + (p[1] as i64).pow(2) + (p[2] as i64).pow(2) - (p[3] as i64).pow(2);
            vec![(s >> 15) as i16 as u16]
        }
        // 5.2.3 Distance: sqrt(x^2 + y^2 + z^2) = R. DSP1/1A get this wrong (fullsnes: fixed
        // in DSP1B, which is what we are).
        0x28 => {
            let s = (p[0] as f64).powi(2) + (p[1] as f64).powi(2) + (p[2] as f64).powi(2);
            vec![word(s.sqrt())]
        }
        // 5.3.1 Rotate: (x1, y1) rotated counterclockwise by theta.
        0x0C => {
            let (s, c) = sin_cos(p[0]);
            let (x, y) = (p[1] as f64, p[2] as f64);
            vec![word(x * c - y * s), word(x * s + y * c)]
        }
        // 5.3.2 Polar: (x, y, z) Ry(phi) Rx(psi) Rz(theta) = (X, Y, Z); inputs theta (Z),
        // psi (X), phi (Y), x, y, z.
        0x1C => {
            let m = mul(mul(rot_y(angle(p[2])), rot_x(angle(p[1]))), rot_z(angle(p[0])));
            vm([p[3] as f64, p[4] as f64, p[5] as f64], m).map(word).to_vec()
        }
        0x02 => proj.parameter(p).map(|v| v as u16).to_vec(),
        0x0A | 0x1A => proj.raster(p[0]).map(|v| v as u16).to_vec(),
        0x06 => proj.project(p).map(|v| v as u16).to_vec(),
        0x0E => proj.target(p).map(|v| v as u16).to_vec(),
        // 5.5.1 Attitude: m [T], theta, psi, phi -> matrix A/B/C (equation 5-9: transposed
        // rotations, applied phi, then psi, then theta). In the body frame (F, L, U) that
        // Objective / Subjective use, theta is yaw about U, psi pitch about L (positive = nose
        // up) and phi roll about F. Our reading of the manual's figure had put psi on the
        // F axis and phi on L; Pilotwings shows otherwise: with psi as roll its flight model
        // has no pitch feedback and the plane rolls off on its own. The theta and phi signs are
        // the only pair under which its plane turns where it banks and stays stable (the other
        // three diverge). docs/COMPAT.md, Pilotwings.
        0x01 | 0x11 | 0x21 => {
            let m = t(p[0]);
            let r = mul(mul(transpose(rot_x(angle(p[3]))), transpose(rot_y(-angle(p[2])))), transpose(rot_z(-angle(p[1]))));
            att[matrix] = r.map(|row| row.map(|v| v * m));
            Vec::new()
        }
        // 5.5.2 Objective: (x, y, z) M^-1 = (F, L, U) [2I]; M^-1 is the transpose (the manual).
        // 2I is the raw word = the value x 2 (the data types above).
        0x0D | 0x1D | 0x2D => {
            let v = vm([p[0] as f64, p[1] as f64, p[2] as f64], transpose(att[matrix]));
            v.map(|x| word(x * 2.0)).to_vec()
        }
        // 5.5.3 Subjective: (F, L, U) [2I] M = (X, Y, Z) [I]: the value is the raw word / 2.
        0x03 | 0x13 | 0x23 => {
            let v = vm([p[0] as f64 / 2.0, p[1] as f64 / 2.0, p[2] as f64 / 2.0], att[matrix]);
            v.map(word).to_vec()
        }
        // 5.5.4 Scalar: S = x Mfx + y Mfy + z Mfz (the forward row).
        0x0B | 0x1B | 0x2B => {
            let f = att[matrix][0];
            vec![word(p[0] as f64 * f[0] + p[1] as f64 * f[1] + p[2] as f64 * f[2])]
        }
        // 5.6.1 Gyrate (equation 5-13, as printed): inputs theta_i, psi_i (X), phi_i (Y),
        // dtheta, dpsi, dphi.
        0x14 => {
            let [th, ps, ph, dth, dps, dph] = [0, 1, 2, 3, 4, 5].map(|i| angle(p[i]));
            let th_o = th + (dth * ph.cos() - dps * ph.sin()) / ps.cos();
            let ps_o = ps + (dth * ph.sin() + dps * ph.cos());
            let ph_o = ph - ps.tan() * (dth * ph.cos() + dps * ph.sin()) + dph;
            [th_o, ps_o, ph_o].map(|a| ((a * 32768.0 / PI).round() as i64) as i16 as u16).to_vec()
        }
        // Test commands (fullsnes): 0Fh memory test returns 0000h (pass); 1Fh would stream the
        // 1024-word internal data ROM, which isn't embedded (no firmware): zeros instead;
        // 2Fh returns the program version, 0101h = DSP1B.
        0x0F => vec![0x0000],
        0x1F => vec![0; 1024],
        0x2F => vec![0x0101],
        _ => Vec::new(),
    }
}

/// 1 / (a x 2^b) as a normalised float (A in [0.5, 1) or [-1, -0.5), exponent B).
fn inverse(a: i16, b: i16) -> [u16; 2] {
    if a == 0 {
        // Division by zero: the largest representable magnitude.
        return [0x7FFF, 0x002F];
    }
    let x = t(a) * 2f64.powi(b as i32);
    let inv = 1.0 / x;
    let (mut m, mut e) = (inv, 0i32);
    while m.abs() >= 1.0 {
        m /= 2.0;
        e += 1;
    }
    while m.abs() < 0.5 {
        m *= 2.0;
        e -= 1;
    }
    let mut q = (m * 32768.0).round();
    if q >= 32768.0 {
        q = 16384.0;
        e += 1;
    }
    if q < -32768.0 {
        q = -16384.0;
        e += 1;
    }
    [q as i16 as u16, e.clamp(-32766, 32767) as i16 as u16]
}
