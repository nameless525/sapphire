//! Bounded 6D support check. The solver never supplies identity, geometry or limits.
//! Each column of A is one physical site. An internal force occurs with both signs.

use crate::math::{Wrench, V};

pub const BODIES: usize = 3;
pub const SITES: usize = 26;
pub const WORLD: u8 = 255;
// Quantized contract. Residual tolerances are per axis, per body.
pub const NM: i128 = 1_000_000_000;
pub const UN: i128 = 1_000_000;
pub const FORCE_EPS: i128 = 100; // micro-newtons
pub const MOMENT_EPS: i128 = FORCE_EPS * NM; // femto-newton metres
pub type Force = [i32; 3];
pub type Witness = [Force; SITES];
pub type Dual = [[i16; 6]; BODIES];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Domain,
    Order,
    Normal(u16),
    Cap(u16),
    Slip(u16),
    Force(u8),
    Torque(u8),
    Joint(u8, u8),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Body {
    pub c: [i32; 3],      // nm
    pub force: [i64; 3],  // µN
    pub moment: [i64; 3], // fN·m about c
}
impl Body {
    pub fn new(c: V, demand: Wrench) -> Result<Self, Fault> {
        if !c.bounded(2.) || !demand.f.bounded(5000.) || !demand.m.bounded(8000.) {
            return Err(Fault::Domain);
        }
        Ok(Self {
            c: c.quantize(1e9),
            force: demand.f.array().map(|x| crate::math::nearest(x * 1e6)),
            moment: demand.m.array().map(|x| crate::math::nearest(x * 1e15)),
        })
    }
    pub fn demand(self) -> Wrench {
        Wrench {
            f: V::from(self.force.map(|x| x as f64)) / 1e6,
            m: V::from(self.moment.map(|x| x as f64)) / 1e15,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Site {
    pub body: u8,
    pub other: u8,   // force on body. other gets -f unless WORLD
    pub id: u16,     // ordered site within the sealed geometry
    pub p: [i32; 3], // nm
    pub n: [i16; 3], // normalize this integer direction, no float in verification
    pub mu: u16,     // milli
    pub cap: i32,    // µN normal bound
}
impl Site {
    pub fn new(id: u16, body: u8, other: u8, p: V, n: V, mu: u16, cap: i32) -> Result<Self, Fault> {
        if !p.bounded(2.) || (n.norm2() - 1.).abs() > 1e-10 || !n.bounded(1.) {
            return Err(Fault::Domain);
        }
        Ok(Self { id, body, other, p: p.quantize(1e9), n: n.quantize(1e4).map(|v| v as i16), mu, cap })
    }
    fn check(self, bodies: usize) -> Result<(), Fault> {
        if self.body as usize >= bodies
            || (self.other != WORLD && (self.other as usize >= bodies || self.body == self.other))
            || !valid_point(self.p)
            || self.mu > 1500
            || !(1..=1_500_000_000).contains(&self.cap)
            || !(99_970_000..=100_030_000).contains(&norm2(self.n.map(i128::from)))
        {
            return Err(Fault::Domain);
        }
        Ok(())
    }
    fn arm(self, center: [i32; 3]) -> I3 {
        std::array::from_fn(|i| self.p[i] as i128 - center[i] as i128)
    }
    // Cone projected onto the supplied direction. Squaring follows the sign test.
    // Even hostile i32 force components keep (mu²+10⁶)(f·n)² < 4.6e33.
    fn cone(self, f: I3) -> Result<(), Fault> {
        let n = self.n.map(i128::from);
        let n2 = norm2(n);
        let d = dot(n, f);
        if d < 0 {
            return Err(Fault::Normal(self.id));
        }
        if d * d > n2 * (self.cap as i128).pow(2) {
            return Err(Fault::Cap(self.id));
        }
        if (norm2(f) * n2 - d * d) * 1_000_000 > (self.mu as i128).pow(2) * d * d {
            return Err(Fault::Slip(self.id));
        }
        Ok(())
    }

    // Support function of { f: ||ft|| <= mu fn, 0 <= fn <= cap }.
    // Round OUTWARDS. v is in nm/s and |v_k| <= 2*4096*(1+8)*10^9.
    // n² v² < 1.65e36. The final scaled numerator is < 5e36.
    fn support_upper(self, v: I3) -> i128 {
        let n = self.n.map(i128::from);
        let d = dot(n, v);
        let n2 = norm2(n);
        let radicand = n2 * norm2(v) - d * d;
        let root = radicand.isqrt();
        let ceil = root + i128::from(root * root != radicand);
        let numerator = (d * 1000 + self.mu as i128 * ceil).max(0) * self.cap as i128 * 1_000_000;
        let denominator = 1000 * (n2 * 1_000_000_000_000).isqrt();
        (numerator + denominator - 1) / denominator
    }
}

type I3 = [i128; 3];
fn valid_point(p: [i32; 3]) -> bool {
    p.iter().all(|x| x.unsigned_abs() <= 2_000_000_000)
}
fn dot(a: I3, b: I3) -> i128 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm2(a: I3) -> i128 {
    dot(a, a)
}
fn cross([a, b, c]: I3, [x, y, z]: I3) -> I3 {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Problem {
    pub bodies: [Body; BODIES],
    pub sites: [Site; SITES],
    pub nb: usize,
    pub ns: usize,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Closure {
    pub max_force: i128,
    pub max_moment: i128,
}

impl Problem {
    pub fn check(&self) -> Result<(), Fault> {
        if self.ns > SITES || !(1..=BODIES).contains(&self.nb) {
            return Err(Fault::Domain);
        }
        for b in &self.bodies[..self.nb] {
            if !valid_point(b.c)
                || b.force.iter().any(|x| x.unsigned_abs() > 5_000_000_000)
                || b.moment.iter().any(|x| x.unsigned_abs() > 8_000_000_000_000_000_000)
            {
                return Err(Fault::Domain);
            }
        }
        let mut prev = 0;
        for site in &self.sites[..self.ns] {
            if site.id <= prev {
                return Err(Fault::Order);
            }
            prev = site.id;
            site.check(self.nb)?;
        }
        Ok(())
    }

    // No tolerances on pressure, friction, force direction or identity.
    pub fn verify(&self, rows: &Witness) -> Result<Closure, Fault> {
        self.check()?;
        if rows[self.ns..].iter().any(|&f| f != [0; 3]) {
            return Err(Fault::Domain);
        }
        let mut totals = [[[0i128; 3]; 2]; BODIES];
        for (site, force) in self.sites[..self.ns].iter().zip(rows) {
            let f = force.map(i128::from);
            site.cone(f)?;
            for (id, sign) in [(site.body, 1), (site.other, -1)] {
                if id == WORLD {
                    continue;
                }
                let i = id as usize;
                let m = cross(site.arm(self.bodies[i].c), f);
                for k in 0..3 {
                    totals[i][0][k] += sign * f[k];
                    totals[i][1][k] += sign * m[k];
                }
            }
        }
        let mut result = Closure::default();
        for (i, b) in self.bodies[..self.nb].iter().enumerate() {
            for k in 0..3 {
                let f = (totals[i][0][k] - b.force[k] as i128).abs();
                let m = (totals[i][1][k] - b.moment[k] as i128).abs();
                if f > FORCE_EPS {
                    return Err(Fault::Force(i as u8));
                }
                if m > MOMENT_EPS {
                    return Err(Fault::Torque(i as u8));
                }
                result.max_force = result.max_force.max(f);
                result.max_moment = result.max_moment.max(m);
            }
        }
        Ok(result)
    }

    // A strictly positive gap proves that NO allowed force field works, even
    // granting the verifier's full componentwise balance tolerances. A nonpositive
    // result says nothing. In particular it is never a feasibility witness.
    pub fn gap(&self, axis: &Dual) -> Result<i128, Fault> {
        self.check()?;
        if axis.iter().flatten().any(|x| x.unsigned_abs() > 4096) {
            return Err(Fault::Domain);
        }
        let mut power = 0;
        for (i, b) in self.bodies[..self.nb].iter().enumerate() {
            for k in 0..3 {
                let v = axis[i][k] as i128 * NM;
                let w = axis[i][k + 3] as i128;
                power += b.force[k] as i128 * v + b.moment[k] as i128 * w
                    - FORCE_EPS * v.abs()
                    - MOMENT_EPS * w.abs();
            }
        }
        for site in &self.sites[..self.ns] {
            let mut v = [0; 3];
            for (id, sign) in [(site.body, 1), (site.other, -1)] {
                if id == WORLD {
                    continue;
                }
                let i = id as usize;
                let w = std::array::from_fn(|k| axis[i][k + 3] as i128);
                let spin = cross(w, site.arm(self.bodies[i].c));
                for k in 0..3 {
                    v[k] += sign * (NM * axis[i][k] as i128 + spin[k]);
                }
            }
            power -= site.support_upper(v);
        }
        Ok(power)
    }
}

// Sufficient proof over one declared affine interval. Raw normals before
// normalization, centers, site points, forces, limits and demanded wrenches
// vary linearly. Any change of binding or nonlinear animation requires its
// own evidence. False means "no certificate", never proof of a bad sample.
pub fn affine_bridge(a: &Problem, f: &Witness, b: &Problem, g: &Witness) -> Result<bool, Fault> {
    a.verify(f)?;
    b.verify(g)?;
    if a.nb != b.nb || a.ns != b.ns {
        return Ok(false);
    }
    let mut mixed = [[0i128; 3]; BODIES];
    for i in 0..a.ns {
        let (s, t) = (a.sites[i], b.sites[i]);
        if (s.id, s.body, s.other) != (t.id, t.body, t.other) {
            return Ok(false);
        }
        let (n, m) = (s.n.map(i128::from), t.n.map(i128::from));
        let (u, v) = (f[i].map(i128::from), g[i].map(i128::from));
        let (c, d) = (s.cap as i128, t.cap as i128);
        let mu = s.mu.min(t.mu) as i128;
        let sum = |x: I3, y: I3| std::array::from_fn(|k| x[k] + y[k]);
        // q's projection gives a common linear lower bound for |n(t)|.
        let q = sum(n, m);
        let (p0, p1) = (dot(q, n), dot(q, m));
        if p0 <= 0 || p1 <= 0 {
            return Ok(false);
        }
        // Quadratic Bernstein controls. The middle terms are doubled on
        // BOTH sides. Convexity of the second-order cone proves all t.
        for (h, j, upper) in [
            (dot(n, u), cross(n, u), p0 * c),
            (dot(n, v) + dot(m, u), sum(cross(n, v), cross(m, u)), p0 * d + p1 * c),
            (dot(m, v), cross(m, v), p1 * d),
        ] {
            // With |n|<10002, |u|<3.73e9 and |q|<20004 the largest
            // comparison (h²|q|²) is < 2.3e36 in signed i128.
            if h < 0 || norm2(j) * 1_000_000 > mu * mu * h * h || h * h * norm2(q) > upper * upper {
                return Ok(false);
            }
        }
        for (id, sign) in [(s.body, 1), (s.other, -1)] {
            if id == WORLD {
                continue;
            }
            let k = id as usize;
            let torque = sum(cross(s.arm(a.bodies[k].c), v), cross(t.arm(b.bodies[k].c), u));
            for j in 0..3 {
                mixed[k][j] += sign * torque[j];
            }
        }
    }
    // Force residual is affine. The two endpoint moment residuals have
    // passed already. The remaining quadratic control must also pass.
    for (i, row) in mixed[..a.nb].iter().enumerate() {
        for (k, &value) in row.iter().enumerate() {
            let goal = a.bodies[i].moment[k] as i128 + b.bodies[i].moment[k] as i128;
            if (value - goal).abs() > 2 * MOMENT_EPS {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
