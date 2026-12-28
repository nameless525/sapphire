//! Off-step fallback. Projected accelerated least squares proposes either a
//! force distribution or a separating twist. Neither decides the result.

use crate::certify::*;
use crate::math::{Wrench, V, ZERO};

pub const LIMIT: usize = 512;
const LENGTH: f64 = 0.30; // condition translational and rotational errors in the objective

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proof {
    Feasible(Witness),
    Impossible(Dual),
    Unknown,
}

#[derive(Clone, Copy, Default)]
struct Column {
    inverse_length: f64,
    u: V,
    v: V,
}

// Closed form projection onto a friction disk with bounded normal.
// The normal coordinate minimizes (s-d)^2 + max(0,t-mu*s)^2 on [0,cap].
fn project(f: V, col: Column, site: &Site) -> V {
    let n = V::from(site.n) * col.inverse_length;
    let mu = f64::from(site.mu) * 0.001;
    let cap = (f64::from(site.cap) - 2.).max(0.) / 1e6;
    let d = n.dot(f);
    let tangent = f - n * d;
    let t = tangent.norm();
    let s = d.max((d + mu * t) / (1. + mu * mu)).clamp(0., cap);
    // Leave a small rounding reserve when possible. Losing boundary solutions
    // affects discovery only. A zero coefficient or non-axis direction may
    // have no nearby integer witness.
    let limit = (mu * s - 0.000_003).max(0.);
    n * s + if t > limit { tangent * (limit / t) } else { tangent }
}

#[derive(Clone)]
pub struct Scratch {
    columns: [Column; SITES],
    extrapolated: [V; SITES],
    prev: [V; SITES],
    metric: Metric,
}
impl Default for Scratch {
    fn default() -> Self {
        Self {
            columns: [Column::default(); SITES],
            extrapolated: [ZERO; SITES],
            prev: [ZERO; SITES],
            metric: Metric([0.; TRIANGLE]),
        }
    }
}

impl Scratch {
    pub fn solve(&mut self, p: &Problem, budget: usize) -> Result<(Proof, usize), Fault> {
        self.run(p, budget, true)
    }
    pub fn reference(&mut self, p: &Problem, budget: usize) -> Result<(Proof, usize), Fault> {
        self.run(p, budget, false)
    }
    fn run(&mut self, p: &Problem, budget: usize, condition: bool) -> Result<(Proof, usize), Fault> {
        p.check()?;
        let mut demand = [Wrench::default(); BODIES];
        for (i, b) in p.bodies[..p.nb].iter().enumerate() {
            demand[i] = b.demand();
            demand[i].m = demand[i].m / LENGTH;
        }
        // ||A||² <= sum_i ||A_i||². For one endpoint the squared block
        // norm of [I; [r/L]x] is 1 + ||r/L||². Sum over both endpoints.
        let mut upper = 0.;
        for (i, s) in p.sites[..p.ns].iter().enumerate() {
            let arm = |id: u8| (V::from(s.p) - V::from(p.bodies[id as usize].c)) / (1e9 * LENGTH);
            let u = arm(s.body);
            let mut v = ZERO;
            upper += 1. + u.norm2();
            if s.other != WORLD {
                v = arm(s.other);
                upper += 1. + v.norm2();
            }
            self.columns[i] = Column { inverse_length: 1. / V::from(s.n).norm(), u, v };
        }
        self.prev.fill(ZERO);
        self.extrapolated.fill(ZERO);
        let balanced = condition && self.metric.factor(p, &self.columns, upper.max(1.) * 1e-10);
        let gain = if balanced { 1. } else { 1. / upper.max(1.) };
        let mut t = 1.;
        let bound = budget.min(LIMIT);
        for step in 1..=bound {
            let mut r = demand;
            for (i, s) in p.sites[..p.ns].iter().enumerate() {
                let col = self.columns[i];
                let f = self.extrapolated[i];
                r[s.body as usize].at(col.u, -f);
                if s.other != WORLD {
                    r[s.other as usize].at(col.v, f);
                }
            }
            if balanced {
                self.metric.apply(&mut r[..p.nb]);
            }
            if step <= 2 || step % 8 == 0 || step == bound {
                let mut twist = r;
                let mut big: f64 = 0.;
                for z in &mut twist[..p.nb] {
                    z.m = z.m / LENGTH;
                    big = big.max(z.max_component());
                }
                if big > 0.000_001 {
                    let mut axis = Dual::default();
                    for (j, z) in twist[..p.nb].iter().enumerate() {
                        let q = |v: V| v.quantize(4096. / big).map(|x| x as i16);
                        axis[j][..3].copy_from_slice(&q(z.f));
                        axis[j][3..].copy_from_slice(&q(z.m));
                    }
                    if p.gap(&axis)? > 0 {
                        return Ok((Proof::Impossible(axis), step));
                    }
                }
            }
            let t2 = (1. + f64::sqrt(1. + 4. * t * t)) * 0.5;
            let blend = (t - 1.) / t2;
            t = t2;
            for (i, s) in p.sites[..p.ns].iter().enumerate() {
                let col = self.columns[i];
                let jt = |id: u8, arm: V| {
                    let z = r[id as usize];
                    z.f + z.m.cross(arm)
                };
                let mut g = jt(s.body, col.u);
                if s.other != WORLD {
                    g = g - jt(s.other, col.v);
                }
                let f = project(self.extrapolated[i] + g * gain, col, s);
                self.extrapolated[i] = f + (f - self.prev[i]) * blend;
                self.prev[i] = f;
            }
            if step <= 2 || step % 8 == 0 || step == bound {
                let mut forces = Witness::default();
                for (slot, f) in forces[..p.ns].iter_mut().zip(self.prev) {
                    *slot = f.quantize(1e6);
                }
                if p.verify(&forces).is_ok() {
                    return Ok((Proof::Feasible(forces), step));
                }
            }
        }
        Ok((Proof::Unknown, bound))
    }
}

// Whiten the residual by (AAᵀ + δI)^(-1/2) with δ>0 even on a missing
// direction. Aᵀ(AAᵀ+δI)^(-1)A has eigenvalues σ²/(σ²+δ) in [0,1).
// Use unit gradient steps. Proposals still require exact verification in
// the ORIGINAL metric. Factor 18 rows, independent of the number of sites.
const ROWS: usize = BODIES * 6;
const TRIANGLE: usize = ROWS * (ROWS + 1) / 2;
#[derive(Clone)]
struct Metric([f64; TRIANGLE]);
fn packed(i: usize, j: usize) -> usize {
    i * (i + 1) / 2 + j
}
impl Metric {
    fn factor(&mut self, p: &Problem, cols: &[Column; SITES], shift: f64) -> bool {
        self.0.fill(0.);
        for (s, col) in p.sites[..p.ns].iter().zip(cols) {
            // A force axis produces only one force and two angular
            // components per endpoint. Accumulate each outer product once.
            for axis in 0..3 {
                let j = (axis + 1) % 3;
                let k = (axis + 2) % 3;
                let mut entries = [(0, 0.); 6];
                let mut used = 0;
                for (body, r, sign) in [(s.body, col.u, 1.), (s.other, col.v, -1.)] {
                    if body == WORLD {
                        continue;
                    }
                    let base = 6 * body as usize;
                    entries[used] = (base + axis, sign);
                    entries[used + 1] = (base + 3 + j, sign * r.array()[k]);
                    entries[used + 2] = (base + 3 + k, -sign * r.array()[j]);
                    used += 3;
                }
                for (i, &(a, x)) in entries[..used].iter().enumerate() {
                    for &(b, y) in &entries[..=i] {
                        self.0[packed(a.max(b), a.min(b))] += x * y;
                    }
                }
            }
        }
        // In-place lower Cholesky, storing reciprocal diagonal entries.
        for i in 0..6 * p.nb {
            self.0[packed(i, i)] += shift;
            for j in 0..=i {
                let mut a = self.0[packed(i, j)];
                for k in 0..j {
                    a -= self.0[packed(i, k)] * self.0[packed(j, k)];
                }
                let value = if i == j {
                    if !a.is_finite() || a <= 0. {
                        return false;
                    }
                    1. / a.sqrt()
                } else {
                    a * self.0[packed(j, j)]
                };
                self.0[packed(i, j)] = value;
            }
        }
        true
    }
    fn apply(&self, r: &mut [Wrench]) {
        let n = 6 * r.len();
        let mut x = [0.; ROWS];
        for (i, w) in r.iter().enumerate() {
            x[i * 6..i * 6 + 3].copy_from_slice(&w.f.array());
            x[i * 6 + 3..i * 6 + 6].copy_from_slice(&w.m.array());
        }
        for i in 0..n {
            let mut z = x[i];
            for j in 0..i {
                z -= self.0[packed(i, j)] * x[j];
            }
            x[i] = z * self.0[packed(i, i)];
        }
        for i in (0..n).rev() {
            let mut z = x[i];
            for j in i + 1..n {
                z -= self.0[packed(j, i)] * x[j];
            }
            x[i] = z * self.0[packed(i, i)];
        }
        for (w, block) in r.iter_mut().zip(x.chunks_exact(6)) {
            w.f = V(block[0], block[1], block[2]);
            w.m = V(block[3], block[4], block[5]);
        }
    }
}
