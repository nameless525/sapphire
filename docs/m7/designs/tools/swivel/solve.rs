#![forbid(unsafe_code)]
//! M7 two-link swivel proposal. SI. Coordinates in one *translating* inertial-axis
//! frame with S=0, W=(0,0,d), neutral anatomy along +x. Ordered physical ticks.
const DELTA: f64 = std::f64::consts::PI / 180.;
const W: f64 = 120. * DELTA; // one speed unit, rad/s
const ALPHA: f64 = 60. * W; // one acceleration unit, rad/s²
const ALL: u64 = !0;
pub type Vec3 = [f64; 3];

/// Apparent gravity (m/s²), external force at W (N) and couple (N m).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Drive {
    pub g: Vec3,
    pub f: Vec3,
    pub moment: Vec3,
}

/// Affine center over one tick. The radius includes any padding.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Ball {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Tick<'a> {
    pub load: [Drive; 2],
    pub obstacles: &'a [Ball],
    pub legal_cells: u64,
}
/// Endpoint radii in shoulder/elbow/wrist order. Per-link masses, joint caps in N m.
#[derive(Clone, Copy, Debug)]
pub struct Arm {
    pub midpoint_mass: bool,
    pub a: f64,
    pub b: f64,
    pub d: f64,
    pub radii: [f64; 3],
    pub m: [f64; 2],
    pub limit: [f64; 2],
}
#[derive(Clone, Copy, Debug)]
pub struct Model {
    arm: Arm,
    h: f64,
    r: f64,
}
#[derive(Debug, PartialEq)]
pub enum Error {
    Rig,
    Geometry,
    Load,
    State,
    Span,
    Unknown,
}
fn vec_ok(v: Vec3, lim: f64) -> bool {
    v.into_iter().all(|x| x.abs() <= lim)
}
impl Arm {
    pub fn bind(self) -> Result<Model, Error> {
        let Self {
            a,
            b,
            d,
            radii,
            m,
            limit,
            ..
        } = self;
        if ![a, b].iter().all(|x| (0.1..=0.8).contains(x))
            || !(0.05..=1.6).contains(&d)
            || !radii.iter().all(|x| (0.005..=0.175).contains(x))
            || !m.iter().all(|x| (0.1..=8.).contains(x))
            || !limit.iter().all(|x| (0.05..=300.).contains(x))
            || !((a - b).abs() < d && d < a + b)
        {
            return Err(Error::Rig);
        }
        let h = (d * d + (a + b) * (a - b)) / (2. * d);
        let r = (((a + b) * (a + b) - d * d) * (d * d - (a - b) * (a - b))).sqrt() / (2. * d);
        if !(r >= 0.015 && h > 0. && h < d) {
            return Err(Error::Rig);
        }
        Ok(Model { arm: self, h, r })
    }
}
// 64 integer degrees centered at code 32. Bounded Taylor construction at compile time.
const fn table() -> [(f64, f64); 64] {
    let mut t = [(0., 0.); 64];
    let mut i = 0;
    while i < 64 {
        t[i] = unit((i as f64 - 32.) * DELTA);
        i += 1;
    }
    t
}
const fn unit(x: f64) -> (f64, f64) {
    let (mut a, mut b, mut c, mut s) = (1., x, 1., x);
    let mut n = 2u32;
    while n <= 20 {
        a *= -x * x / ((n - 1) * n) as f64;
        b *= -x * x / ((n + 1) * n) as f64;
        c += a;
        s += b;
        n += 2;
    }
    (c, s)
}
const CS: [(f64, f64); 64] = table();
fn low(n: usize) -> u64 {
    if n == 64 {
        ALL
    } else {
        (1 << n) - 1
    }
}
fn first_true(mut lo: usize, mut hi: usize, f: impl Fn(usize) -> bool) -> usize {
    while lo < hi {
        let j = (lo + hi) / 2;
        if f(j) {
            hi = j
        } else {
            lo = j + 1
        }
    }
    lo
}
// Dense arm is the 64-way direct mask baseline. Fast arm binary-searches
// a unimodal projection on the chart where cos θ > 0.
fn mask<const FAST: bool>(a: f64, b: f64, c: f64) -> u64 {
    let q = a * a + b * b;
    // sup |unit(θ)-unit(center)| <= π/360 < .008727
    let z = c - (0.008727 * q.sqrt() + 1e-9);
    if z * z > q {
        return if z > 0. { ALL } else { 0 };
    }
    let pass = |j: usize| a * CS[j].0 + b * CS[j].1 < z;
    if !FAST {
        let mut m = 0u64;
        for j in 0..64 {
            m |= u64::from(pass(j)) << j
        }
        return m;
    }
    // Flip a negative projection to peak-search instead of valley-search.
    let inv = a < 0.;
    let val = |j: usize| a.abs() * CS[j].0 + (if inv { -b } else { b }) * CS[j].1;
    let test = |j: usize| pass(j) == inv;
    let peak = if b.abs() >= a.abs() {
        if (b >= 0.) != inv {
            63
        } else {
            0
        }
    } else {
        first_true(0, 63, |j| val(j + 1) <= val(j))
    };
    if !test(peak) {
        return if inv { 0 } else { ALL };
    }
    let start = if test(0) {
        0
    } else {
        first_true(1, peak, test)
    };
    let end = if test(63) {
        64
    } else {
        first_true(peak + 1, 63, |j| !test(j))
    };
    let inside = low(end) ^ low(start);
    if inv {
        inside
    } else {
        !inside
    }
}

#[derive(Clone, Copy, Debug)]
struct Bound {
    c: f64,
    b: [f64; 2],
    z: [f64; 2],
}
impl Bound {
    // Joint torque norm² - cap² = c + b·p - (z·p)².
    // Every x gives an upper bound via (z·p-x)² >= 0. Union across x.
    fn safe<const FAST: bool>(self) -> u64 {
        let Self {
            c,
            b: [u, v],
            z: [x, y],
        } = self;
        let tangent = |t: f64| mask::<FAST>(u - 2. * t * x, v - 2. * t * y, -c - t * t);
        let mut m = tangent(x);
        if m != ALL {
            // Cover projections at the two chart edges and midpoint.
            m |= tangent(x * CS[0].0 + y * CS[0].1);
            m |= tangent(x * CS[63].0 + y * CS[63].1);
        }
        m
    }
}

impl Model {
    pub fn shape(self) -> [f64; 2] {
        [self.h, self.r]
    }
    fn bounds(self, load: Drive, alpha: f64, w2: f64) -> [Bound; 2] {
        let Arm {
            m: [mu, ml],
            d,
            limit: [ts, te],
            ..
        } = self.arm;
        let r = self.r;
        let h = self.h;
        let l = d - h;
        let Drive {
            f,
            g,
            moment: [mx, my, mz],
        } = load;
        let m = mu + ml;
        let second = if self.arm.midpoint_mass {
            0.25
        } else {
            1. / 3.
        };
        let tip = 0.5 - second;
        let a = m * h * second + ml * d * tip;
        let rho = m * r * second;
        let [px, py, pz] = [0, 1, 2].map(|i| 0.5 * ml * g[i] + f[i]);
        let [qx, qy, _] = [0, 1, 2].map(|i| (h * m + d * ml) * 0.5 * g[i] + d * f[i]);
        let [rx, ry, rz] = g.map(|x| 0.5 * r * m * x);
        // External wrist couple shifts Q and the axial torque.
        let (qx, qy) = (qx + my, qy - mx);
        // T_shoulder = [Qq-U, -Qp+V, Z-Rq] in (p,q,n)
        let (u, v, z) = (a * r * alpha, rz - a * r * w2, rho * r * alpha - mz);
        let sh = Bound {
            c: qx * qx + qy * qy + rx * rx + ry * ry + u * u + v * v + z * z - ts * ts,
            b: [
                -2. * (u * qy + v * qx + z * ry),
                2. * (u * qx - v * qy + z * rx),
            ],
            z: [rx, ry],
        };
        // T_elbow = [Bq-I, -Bp-K, r Pq-H].
        let j = ml * r * alpha * tip;
        let (ii, k, hh) = (l * j, r * pz + l * ml * r * w2 * tip, r * j + mz);
        let (bx, by) = (l * px + my, l * py - mx);
        let el = Bound {
            c: bx * bx + by * by + ii * ii + k * k + hh * hh + r * r * (px * px + py * py)
                - te * te,
            b: [
                2. * (k * bx - ii * by - hh * r * py),
                2. * (k * by + ii * bx + hh * r * px),
            ],
            z: [r * px, r * py],
        };
        [sh, el]
    }
    // A linearly tapered capsule consists of all spheres between A and E.
    // At link fraction t the squared clearance test is B - 2tH + Ct² > 0.
    // For B>0 take min((B+Ct²)/(2t)) over 0<t<=1 to isolate H.
    fn point<const SEARCH: bool>(self, [x, y, z]: Vec3, radius: f64, debit: f64) -> u64 {
        let Arm {
            a,
            b,
            d,
            radii: [s, e, w],
            ..
        } = self.arm;
        let clear = |origin: f64, base: f64, length: f64| {
            let dz = z - origin;
            let r0 = radius + base;
            let dr = e - base;
            let b = x * x + y * y + dz * dz - r0 * r0 - debit;
            if b <= 1e-10 {
                return 0;
            }
            let c = length * length - dr * dr;
            let threshold = if b >= c {
                (b + c) * 0.5
            } else {
                (b * c).sqrt()
            };
            mask::<SEARCH>(
                x * self.r,
                y * self.r,
                threshold - dz * (self.h - origin) - r0 * dr,
            )
        };
        clear(0., s, a) & clear(d, w, b)
    }

    fn geometry<const SEARCH: bool>(self, t: &Tick) -> Result<u64, Error> {
        if t.obstacles.len() > 4 {
            return Err(Error::Geometry);
        }
        let mut m = t.legal_cells;
        for &Ball { a: x, b: y, radius } in t.obstacles {
            if !vec_ok(x, 8.) || !vec_ok(y, 8.) || !(0.001..=2.).contains(&radius) {
                return Err(Error::Geometry);
            }
            let mid = [0, 1, 2].map(|i| 0.5 * (x[i] + y[i]));
            let [u, v, w] = [0, 1, 2].map(|i| y[i] - x[i]);
            // Along each half chord, the exact squared distance lies below
            // interpolation by u(1-u)|half|², never more than |y-x|²/16.
            let debit = (u * u + v * v + w * w) / 16.;
            m &= self.point::<SEARCH>(x, radius, debit);
            if x != y {
                m &= self.point::<SEARCH>(mid, radius, debit)
                    & self.point::<SEARCH>(y, radius, debit)
            }
        }
        Ok(m)
    }

    fn loads<const SEARCH: bool>(self, drive: Drive) -> Result<Gates, Error> {
        if !vec_ok(drive.g, 40.) || !vec_ok(drive.f, 600.) || !vec_ok(drive.moment, 80.) {
            return Err(Error::Load);
        }
        let mut gates = [[ALL; 3]; 3];
        for (i, row) in gates.iter_mut().enumerate() {
            let peak = 1.5 * ALPHA * (i as f64 - 1.);
            for (j, cell) in row.iter_mut().enumerate() {
                let speed = W * j as f64;
                for limit in self.bounds(drive, peak, speed * speed) {
                    *cell &= limit.safe::<SEARCH>()
                }
            }
        }
        Ok(gates)
    }
    pub fn compiler(self) -> Compiler {
        Compiler {
            model: self,
            last: None,
        }
    }
}

type Gates = [[u64; 3]; 3];

/// At most one load endpoint survives a tick. No pose, obstacle, force witness
/// or acceptance is reused. The model owning this entry cannot be changed.
pub struct Compiler {
    model: Model,
    last: Option<(Drive, Gates)>,
}

impl Compiler {
    pub fn compile<const SEARCH: bool, const REUSE: bool>(
        &mut self,
        t: &Tick,
    ) -> Result<Edges, Error> {
        let geom = self.model.geometry::<SEARCH>(t)?;
        let [x, y] = t.load;
        let mut gates = match self.last {
            Some((key, rows)) if REUSE && key == x => rows,
            _ => self.model.loads::<SEARCH>(x)?,
        };
        if x != y {
            let end = self.model.loads::<SEARCH>(y)?;
            if REUSE {
                self.last = Some((y, end))
            }
            for (row, z) in gates.iter_mut().zip(end) {
                for (v, w) in row.iter_mut().zip(z) {
                    *v &= w
                }
            }
        } else if REUSE {
            self.last = Some((x, gates))
        }
        let mut edges = Edges::default();
        for (bits, (i, j)) in edges.0.iter_mut().zip(TRANS) {
            let corner = |speed: usize| gates[1][speed] & gates[j + 1 - i][speed];
            let cells = geom & corner(i.abs_diff(2)) & corner(j.abs_diff(2));
            // Every intervening 1-degree cell, including both end cells.
            let delta = i + j;
            *bits = cells;
            for step in 1..=delta.abs_diff(4) {
                *bits &= if delta >= 4 {
                    cells >> step
                } else {
                    cells << step
                };
            }
        }
        Ok(edges)
    }
}

// Speeds are indexed 0..4 (stationary = 2). One step of acceleration
// changes lane by one. An edge advances i+j-4 degrees, never reversing.
pub(crate) const TRANS: [(usize, usize); 13] = [
    (0, 0),
    (0, 1),
    (1, 0),
    (1, 1),
    (1, 2),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 2),
    (3, 3),
    (3, 4),
    (4, 3),
    (4, 4),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges(pub(crate) [u64; 13]);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    code: u8,
    lane: u8,
}

pub const HOME: State = State { code: 32, lane: 2 };
impl State {
    /// Degrees and signed multiples of 120 degrees/s.
    pub fn new(angle: i32, speed: i32) -> Result<Self, Error> {
        if !(-32..=31).contains(&angle) || !(-2..=2).contains(&speed) {
            return Err(Error::State);
        }
        Ok(Self {
            code: (angle + 32) as u8,
            lane: (speed + 2) as u8,
        })
    }
    pub fn angle(self) -> i32 {
        i32::from(self.code) - 32
    }
    pub fn speed(self) -> i32 {
        i32::from(self.lane) - 2
    }
    pub fn pole(self) -> (f64, f64) {
        CS[usize::from(self.code)]
    }
    /// Evaluate a planned edge with the quartic. This method checks its
    /// kinematics only. It cannot validate the obstacle or load inputs.
    pub fn interpolate(self, next: Self, u: f64) -> Result<(f64, f64), Error> {
        let (k, j) = (self.speed(), next.speed());
        if k.abs_diff(j) > 1 || self.angle() + k + j != next.angle() || !(0.0..=1.).contains(&u) {
            return Err(Error::State);
        }
        let pos = f64::from(self.angle())
            + 2. * u * (f64::from(k) + f64::from(j - k) * u * u * (1. - 0.5 * u));
        Ok(unit(pos * DELTA))
    }
}

/// All exits are at rest. With k signed speed units left, the number of
/// changes to rest is |k|+2q. Only the rest lane can spend all four pairs
/// under a cap of eight. Keep the incomparable angle/speed states.
pub const MAX_CHANGES: usize = 8;
pub const MAX_TICKS: usize = 64;
const PAIRS: usize = MAX_CHANGES / 2;
type Layer = [u64; 5];
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Budget {
    levels: [Layer; PAIRS], // at most |k| + 2q speed changes, q=0..3
    rest: u64,              // k=0, q=4
}
impl Budget {
    /// Every allowed terminal angle has zero velocity.
    pub fn rest(angle: i32) -> Result<Self, Error> {
        let bit = 1 << State::new(angle, 0)?.code;
        Ok(Self {
            levels: [[0, 0, bit, 0, 0]; PAIRS],
            rest: bit,
        })
    }
    pub fn both(mut self, other: Self) -> Self {
        for (a, b) in self
            .levels
            .iter_mut()
            .flatten()
            .zip(other.levels.into_iter().flatten())
        {
            *a &= b
        }
        self.rest &= other.rest;
        self
    }
    pub fn cost(&self, s: State) -> Option<usize> {
        let i = usize::from(s.lane);
        let bit = 1 << s.code;
        for (q, row) in self.levels.iter().enumerate() {
            if row[i] & bit != 0 {
                return Some(i.abs_diff(2) + 2 * q);
            }
        }
        (i == 2 && self.rest & bit != 0).then_some(MAX_CHANGES)
    }
}
impl Edges {
    #[inline]
    fn predecessors(&self, next: &Budget) -> Budget {
        // m_ij maps lane i to j in TRANS order. Align by -(i+j-4).
        // Only outward steps spend a pair (the step and a future brake).
        let [m00, m01, m10, m11, m12, m21, m22, m23, m32, m33, m34, m43, m44] = self.0;
        let mut prior = [0; 5];
        let mut before = Budget::default();
        for (&row, out) in next.levels.iter().zip(&mut before.levels) {
            let [a, b, c, d, e] = row;
            *out = [
                m00 & (a << 4) | m01 & (b << 3),
                m10 & (prior[0] << 3) | m11 & (b << 2) | m12 & (c << 1),
                m21 & (prior[1] << 1) | m22 & c | m23 & (prior[3] >> 1),
                m32 & (c >> 1) | m33 & (d >> 2) | m34 & (prior[4] >> 3),
                m43 & (d >> 3) | m44 & (e >> 4),
            ];
            prior = row;
        }
        before.rest = m21 & (prior[1] << 1) | m22 & next.rest | m23 & (prior[3] >> 1);
        before
    }

    /// With no suffix, greedily brake toward the neutral gesture. With a
    /// suffix, minimize worst-case speed changes first. Stable tie order.
    pub fn step(&self, current: State, tail: Option<&Budget>) -> Option<State> {
        let mut best = None;
        for (&starts, (i, j)) in self.0.iter().zip(TRANS) {
            if i != usize::from(current.lane) || starts & (1 << current.code) == 0 {
                continue;
            }
            let speed = j as i32 - 2;
            let angle = current.angle() + current.speed() + speed;
            let Ok(to) = State::new(angle, speed) else {
                continue;
            };
            let changes = if let Some(suffix) = tail {
                let Some(future) = suffix.cost(to) else {
                    continue;
                };
                let total = future + i.abs_diff(j);
                if total > MAX_CHANGES {
                    continue;
                }
                total
            } else {
                0
            };
            let stopped = angle + speed * speed.abs();
            let key = (changes, stopped.abs(), speed.abs(), angle.abs(), j);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, to))
            }
        }
        best.map(|(_, s)| s)
    }
}

/// Store the suffix sets for a prefix or a complete plan. Require a bounded
/// caller-owned buffer. A failed proposal grants no authority to move.
pub fn backward(edges: &[Edges], goal: Budget, store: &mut [Budget]) -> Result<(), Error> {
    if edges.len() > MAX_TICKS || store.len() != edges.len() + 1 {
        return Err(Error::Span);
    }
    store[edges.len()] = goal;
    for t in (0..edges.len()).rev() {
        store[t] = edges[t].predecessors(&store[t + 1])
    }
    Ok(())
}
pub fn plan(
    edges: &[Edges],
    start: State,
    goal: Budget,
    store: &mut [Budget],
    path: &mut [State],
) -> Result<usize, Error> {
    if path.len() != store.len() {
        return Err(Error::Span);
    }
    backward(edges, goal, store)?;
    let cost = store[0].cost(start).ok_or(Error::Unknown)?;
    path[0] = start;
    for (t, edge) in edges.iter().enumerate() {
        path[t + 1] = edge
            .step(path[t], Some(&store[t + 1]))
            .expect("nonempty predecessor");
    }
    Ok(cost)
}

#[cfg(test)]
#[path = "oracle.rs"]
mod oracle;
