//! Valley inn fixture. A small articulated model in metres, not a shipped rig.
//! The role of each beat is explicit. Time is a unit-rate physical 60 Hz clock.
use crate::math::{Wrench, V, X, Y, Z, ZERO};

pub const LAST: u16 = 256;
pub const FULL: u32 = 65532;
pub const STEP: u32 = FULL / 6;
pub const D: u64 = 729;
pub const DEN: u64 = D * D;
pub const KG: f64 = 2.;
pub const TABLE: f64 = 1.02;
pub const BRACE: V = V(-0.295, TABLE, -0.17);
pub const HALF: V = V(0.045, 0.09, 0.035);
pub const BAND: f64 = 0.028;
pub const PATCH: f64 = 0.020;
pub const PAD_RADIUS: f64 = 0.007;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    Table,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transform {
    pub p: V,
    pub c: f64,
    pub s: f64,
}
impl Transform {
    pub const IDENTITY: Self = Self { p: ZERO, c: 1., s: 0. };
    pub fn yaw(p: V, half_tangent: f64) -> Self {
        let d = 1. + half_tangent * half_tangent;
        Self { p, c: 2. / d - 1., s: 2. * half_tangent / d }
    }
    pub fn rotate(self, p: V) -> V {
        V(self.c * p.0 + self.s * p.2, p.1, self.c * p.2 - self.s * p.0)
    }
    pub fn at(self, p: V) -> V {
        self.p + self.rotate(p)
    }
    pub fn inverse(self) -> Self {
        let mut t = Self { p: ZERO, c: self.c, s: -self.s };
        t.p = t.rotate(-self.p);
        t
    }
    pub fn compose(self, b: Self) -> Self {
        Self { p: self.at(b.p), c: self.c * b.c - self.s * b.s, s: self.c * b.s + self.s * b.c }
    }
    pub fn matches(self, b: Self) -> bool {
        self.p.bounded(2.)
            && b.p.bounded(2.)
            && [self, b].iter().all(|t| (t.c * t.c + t.s * t.s - 1.).abs() <= 1e-12)
            && (self.p - b.p).norm2() <= 1e-24
            && (self.c - b.c).abs() <= 1e-12
            && (self.s - b.s).abs() <= 1e-12
    }
}

fn u(t: i32, start: i32, end: i32) -> f64 {
    (f64::from(t - start) / f64::from(end - start)).clamp(0., 1.)
}
fn ease(t: i32, start: i32, end: i32) -> f64 {
    let x = u(t, start, end);
    x * x * x * (10. + x * (6. * x - 15.))
}
pub(crate) fn smooth(j: u64) -> u64 {
    j * j * (27 - 2 * j)
}
fn ramp(t: i32, start: i32) -> u64 {
    smooth((t - start).clamp(0, 9) as u64)
}
fn units(k: u64) -> u32 {
    let x = k as f32 / D as f32;
    crate::math::nearest(f64::from(x) * f64::from(FULL)) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub action: &'static str,
    pub units: [u32; 3], // two grips and the table
    pub shares: [u64; 3],
}
pub(crate) fn schedule(t: i32, route: Route) -> Schedule {
    use Route::*;
    let receiving = if t <= 101 {
        ramp(t, 97)
    } else if t <= 125 || route == Table {
        smooth(4)
    } else if route == Cancel {
        smooth((129 - t).max(0) as u64)
    } else {
        ramp(t, 121)
    };
    let setting = if route == Cancel { 0 } else { ramp(t, 199) };
    let shares = [(D - receiving) * (D - setting), receiving * (D - setting), setting * D];
    let acquiring = ramp(t, 88);
    let release = D - ramp(t, 132);
    let finish = D - ramp(t, 210);
    let table = if route == Cancel { 0 } else { ramp(t, 190) };
    let targets = match route {
        Direct => [release, acquiring.min(finish), table],
        Table => [finish, acquiring.min(finish), table],
        Cancel => [D, acquiring.min(release), 0],
    };
    let action = match t {
        ..=30 => "step",
        31..=88 => "offer",
        89..=97 => "close",
        98..=101 => "share",
        102..=125 => "speech_hold",
        126..=132 => match route {
            Direct => "resume",
            Table => "keep_shared",
            Cancel => "reverse",
        },
        133..=141 if route != Table => "release",
        _ if route == Cancel => "withdraw",
        ..=190 => "lower",
        ..=199 => "seat",
        ..=210 => "set_down",
        ..=219 => "release",
        _ => "withdraw",
    };
    Schedule { action, units: targets.map(units), shares }
}

// One point per segment. The arrangement is a test input, not a physiological
// calibration. Rotating point masses contribute angular momentum explicitly.
pub const GRAMS: [u32; 19] = [
    11000, 6000, 9000, 4000, 1000, 1150, 1700, 1200, 450, 1150, 1700, 1200, 450, 6000, 3000, 1000, 6000,
    3000, 1000,
];
pub const JOINTS: [&str; 19] = [
    "pelvis",
    "chest",
    "head",
    "shoulder_l",
    "elbow_l",
    "wrist_l",
    "hand_l",
    "shoulder_r",
    "elbow_r",
    "wrist_r",
    "hand_r",
    "hip_l",
    "knee_l",
    "ankle_l",
    "sole_l",
    "hip_r",
    "knee_r",
    "ankle_r",
    "sole_r",
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub joint: [V; 19],
    pub socket: Transform,
    pub shift: f64,
}

impl Pose {
    pub fn points(self) -> [V; 19] {
        let j = self.joint;
        let mid = |a: usize, b: usize| (j[a] + j[b]) * 0.5;
        [
            j[0],
            mid(0, 1),
            j[1],
            j[2],
            mid(1, 2),
            j[3],
            mid(3, 4),
            mid(4, 5),
            j[6],
            j[7],
            mid(7, 8),
            mid(8, 9),
            j[10],
            mid(11, 12),
            mid(12, 13),
            j[14],
            mid(15, 16),
            mid(16, 17),
            j[18],
        ]
    }
    pub fn center(self) -> V {
        self.points().iter().zip(GRAMS).fold(ZERO, |x, (&p, m)| x + p * f64::from(m)) / 60000.
    }
    pub fn soles(self) -> [V; 2] {
        [self.joint[14], self.joint[18]]
    }
    pub fn demand(self, prev: Self, next: Self) -> Wrench {
        let mut w = Wrench::default();
        let c = self.center();
        let (x0, x, x1) = (prev.points(), self.points(), next.points());
        for i in 0..19 {
            let a = ((x0[i] - x[i]) + (x1[i] - x[i])) * 3600.;
            w.at(x[i] - c, (a + Y * 9.81) * (f64::from(GRAMS[i]) / 1000.));
        }
        w
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub actors: [Pose; 2],
    pub cup: Transform,
}
impl Sample {
    pub fn item_demand(self, prev: Self, next: Self) -> Wrench {
        let acc = ((prev.cup.p - self.cup.p) + (next.cup.p - self.cup.p)) * 3600.;
        // Discrete angular momentum of the box via the relative rotation sine.
        // Iyy = m * (half_x² + half_z²) / 3. No roll, pitch or free liquid.
        let alpha = (self.cup.inverse().compose(prev.cup).s + self.cup.inverse().compose(next.cup).s) * 3600.;
        Wrench { f: (acc + Y * 9.81) * KG, m: Y * (KG * (HALF.0 * HALF.0 + HALF.2 * HALF.2) / 3. * alpha) }
    }
}

fn bend(start: V, end: V, pole: V, a: f64, b: f64) -> Option<V> {
    let d = end - start;
    let len = d.norm();
    if !(len > (a - b).abs() + 0.001 && len < a + b - 0.001) {
        return None;
    }
    let ray = d / len;
    let x = (a * a - b * b + len * len) / (2. * len);
    let side = (pole - ray * pole.dot(ray)).unit();
    let elbow = start + ray * x + side * (a * a - x * x).sqrt();
    if !elbow.bounded(2.) {
        return None;
    }
    Some(elbow)
}

pub(crate) fn grip_offset(actor: usize) -> V {
    if actor == 0 {
        V(-0.095, BAND, 0.)
    } else {
        V(0.095, -BAND, 0.)
    }
}

fn pose(t: i32, route: Route, actor: usize, cup: Transform) -> Option<Pose> {
    use Route::*;
    let a = actor == 0;
    let face = if a { 1. } else { -1. };
    let settle = ease(t, 32, 89);
    let withdraw = ease(t, 144, 190);
    // All routes share the same anticipation. The choice at 126 may
    // affect acceleration there, never a sample during the speech hold.
    let shared = smooth(4) as f64 / D as f64;
    let finish = ease(t, 126, 178);
    let exchange = shared * ease(t, 52, 102)
        + match route {
            Direct => (1. - shared) * finish,
            Cancel => -shared * finish,
            Table => 0.,
        };
    // Preview, not an instantaneous displacement on release. Use the nominal
    // 0.48 m reach and blend through anticipation, transfer and unloading.
    let loaded = (if a { 1. - exchange } else { exchange })
        * (if route == Cancel { 1. } else { 1. - ease(t, 162, 231) });
    let shift = -face * loaded * KG / 60. * 0.48;
    let step = u(t, 0, 30);
    let lift = 64. * step * step * step * (1. - step) * (1. - step) * (1. - step);
    let soles = if a {
        [V(-0.505, 0., -0.09), V(-0.505, 0., 0.09)]
    } else {
        [V(0.54, 0., 0.08), V(0.695 - 0.225 * ease(t, 0, 30), 0.047 * lift, -0.08)]
    };
    let x = if a { -0.505 + 0.015 * settle - 0.009 * withdraw } else { 0.54 - 0.035 * settle };
    let z = if a { 0. } else { 0.08 * (1. - settle) };
    let root = V(x + shift, 0.885, z);
    let sx = root.0 + face * (0.020 + 0.023 * settle - 0.018 * withdraw);
    let brace = BRACE + Y * 0.05;
    let sy = if a {
        brace.1 + (0.32 * 0.32 - (sx - brace.0).powi(2)).sqrt()
    } else {
        1.345 - 0.018 * settle + 0.010 * withdraw
    };
    let top = V(sx, sy, z);
    let mut j = [ZERO; 19];
    j[0] = root;
    j[1] = top - Y * 0.075;
    j[2] = top + Y * 0.205 + X * (face * (0.019 + 0.022 * (ease(t, 78, 113) - ease(t, 118, 161))));
    for i in 0..2 {
        let h = 11 + 4 * i;
        let side = face * (2. * i as f64 - 1.);
        j[h] = root + Z * (side * 0.085);
        j[h + 2] = soles[i] + Y * 0.075;
        j[h + 1] = bend(j[h], j[h + 2], X * face, 0.445, 0.435)?;
        j[h + 3] = soles[i];
        j[3 + 4 * i] = top + Z * (side * 0.17);
    }
    if a {
        j[4] = brace;
        j[5] = j[4] + V(0.95, 0.25, -0.05).unit() * 0.27;
        j[6] = j[5] + V(0.064, 0.01, 0.);
    } else {
        j[5] = top + V(-0.080 - 0.025 * lift, -0.48, 0.24);
        j[4] = bend(j[3], j[5], V(1., -1., 0.3), 0.32, 0.27)?;
        j[6] = j[5] + V(-0.025, -0.06, 0.);
    }
    let enter = if a { 1. } else { ease(t, 26, 88) };
    let exit = match (route, a) {
        (Cancel, true) => 0.,
        (Cancel, false) | (Direct, true) => ease(t, 141, 190),
        _ => ease(t, 219, 255),
    };
    let grip = enter * (1. - exit);
    let rest = top + V(face * 0.12, -0.230, face * 0.29);
    let wrist = cup.at(grip_offset(actor));
    // Align across the cup before reaching around it. On exit retract
    // along the palm normal first. A straight wrist lerp clips the rim.
    let free = 1. - grip;
    let local = cup.inverse().rotate(rest - wrist);
    let lateral = ((free - 0.12).max(0.) / 0.88).powi(2);
    j[9] = wrist + cup.rotate(V(local.0 * free, local.1 * free, local.2 * lateral));
    j[8] = bend(j[7], j[9], V(-0.3 * face, -1., 1.8 * face), 0.32, 0.27)?;
    // The wrist orientation follows the rigid cup during engagement. Opposed
    // surfaces on opposing sides of the cup are two contacts, not two hands.
    let socket = Transform { p: j[9], c: face * cup.c, s: face * cup.s };
    j[10] = socket.at(X * 0.05);
    if j.iter().any(|q| !q.bounded(2.)) {
        return None;
    }
    Some(Pose { joint: j, socket, shift })
}

pub(crate) fn sample(t: i32, route: Route) -> Option<Sample> {
    let enter = ease(t, 34, 88);
    let exit = ease(t, 141, 190);
    let dest = match route {
        Route::Direct => 0.085,
        Route::Table => 0.,
        Route::Cancel => -0.10,
    };
    let drop = if route == Route::Cancel { 0.015 } else { 1.205 - (TABLE + HALF.1) };
    let cup = Transform::yaw(
        V(-0.10 * (1. - enter) + dest * exit, 1.19 + 0.015 * enter - drop * exit, 0.),
        0.15 - 0.11 * enter + 0.06 * exit,
    );
    Some(Sample { actors: [pose(t, route, 0, cup)?, pose(t, route, 1, cup)?], cup })
}

// Two opposing pressure strips on the right hand. Each is a rigid proxy
// with 25 and 65 mm material points, not a full set of phalanges. The second
// closes 25 ms later (1.5 ticks). Geometry follows the wrist, never the load.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pads {
    pub hinges: [V; 2],
    pub centers: [V; 4], // same point order as the four force sites
}
pub(crate) fn pads(t: i32, route: Route, actor: usize, socket: Transform) -> Pads {
    let release = match (route, actor) {
        (Route::Direct, 0) | (Route::Cancel, 1) => 132,
        (Route::Cancel, 0) => 1000,
        _ => 210,
    };
    let facing = if actor == 0 { 1. } else { -1. };
    let mut p = Pads::default();
    for i in 0..2 {
        let side = if i == 0 { -facing } else { facing };
        let phase = |start: i32| {
            let x = ((f64::from(t - start) - if side < 0. { 0. } else { 1.5 }) / 7.5).clamp(0., 1.);
            x * x * (3. - 2. * x)
        };
        let open = if actor == 0 { 0. } else { 1. - phase(88) } + phase(release);
        let turn = Transform::yaw(ZERO, 0.45 * open);
        let base = V(0.05, 0., side * (HALF.2 + PAD_RADIUS));
        p.hinges[i] = socket.at(base);
        for j in 0..2 {
            let length = if j == actor { 0.025 } else { 0.065 };
            p.centers[i * 2 + j] = socket.at(base + V(turn.c, 0., side * turn.s) * length);
        }
    }
    p
}
