//! Offline, level deck only. Horizontal pairs are (x,z) with +Y up.
//! All derivatives use physical seconds unless explicitly marked otherwise.
use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V(pub f64, pub f64);
impl Add for V {
    type Output = Self;
    fn add(self, v: Self) -> Self {
        V(self.0 + v.0, self.1 + v.1)
    }
}
impl Sub for V {
    type Output = Self;
    fn sub(self, v: Self) -> Self {
        V(self.0 - v.0, self.1 - v.1)
    }
}
impl Mul<f64> for V {
    type Output = Self;
    fn mul(self, s: f64) -> Self {
        V(self.0 * s, self.1 * s)
    }
}
impl V {
    pub fn j(self) -> Self {
        V(self.1, -self.0)
    }
    pub fn norm(self) -> f64 {
        (self.0 * self.0 + self.1 * self.1).sqrt()
    }
    // A + B J as two scalars. J v = +Y cross v.
    fn apply(self, v: V) -> V {
        v * self.0 + v.j() * self.1
    }
    fn compose(self, op: V) -> V {
        V(self.0 * op.0 - self.1 * op.1, self.0 * op.1 + self.1 * op.0)
    }
    fn inv(self) -> V {
        V(self.0, -self.1) * (1.0 / (self.0 * self.0 + self.1 * self.1))
    }
    fn rotation(theta: f64) -> V {
        // |theta| <= 10. Reduce to <= 5/8 before the fixed Taylor sum.
        let halves = if theta.abs() <= 0.625 { 0 } else { 4 };
        let t = theta / f64::from(1 << halves);
        let mut r = V(1., 0.);
        for k in (1..=18).rev() {
            r = V(1., 0.) + V(-r.1, r.0) * (t / f64::from(k));
        }
        for _ in 0..halves {
            r = r.compose(r);
        }
        r
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Jet {
    pub v: V,
    pub a: V,
}

/// Current support translation, rotation and owner-clock derivatives.
/// Sampling selects the correct side of each discontinuity before this call.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub origin: Jet,
    pub yaw: f64,
    pub spin: f64,
    pub turn_accel: f64,
    pub rate: f64,
    pub rate_accel: f64,
}

impl Frame {
    pub fn inertial(self, q: V, owner: Jet) -> Option<Jet> {
        if !(q.norm() <= 10.0
            && owner.v.norm() <= 20.0
            && owner.a.norm() <= 200.0
            && self.origin.v.norm() <= 100.0
            && self.origin.a.norm() <= 50.0
            && self.yaw.abs() <= 10.0
            && self.spin.abs() <= 5.0
            && self.turn_accel.abs() <= 20.0
            && (0.0..=4.0).contains(&self.rate)
            && self.rate_accel.abs() <= 100.0)
        {
            return None;
        }
        let r = V::rotation(self.yaw);
        let x = r.apply(q);
        let v = r.apply(owner.v);
        Some(Jet {
            v: self.origin.v + x.j() * self.spin + v * self.rate,
            a: self.origin.a + x.j() * self.turn_accel - x * (self.spin * self.spin)
                + v.j() * (2.0 * self.spin * self.rate)
                + r.apply(owner.a) * (self.rate * self.rate)
                + v * self.rate_accel,
        })
    }
}

pub const G: f64 = 9.81;
pub const B: u32 = 16_384_000;
pub const TRANSFER: f64 = 6.0 / 60.0;
pub const LOAD: f64 = 0.75;
const GUARD: f64 = 1e-8;

fn growth(x: f64) -> f64 {
    // x in [0, 0.937]. Degree 18, exact-arithmetic remainder < 3/19!.
    let mut y = 1.;
    for i in (1..=18).rev() {
        y = 1. + y * (x / f64::from(i));
    }
    y
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    pub h: f64,
    pub spin: f64,
    pub ticks: u8, // through full qualification, before the load shift
    pub mu: f64,
    pub p: V,  // first center of pressure
    pub q: V,  // opening center of mass
    pub dq: V, // its support-relative velocity
    pub a: V,  // constant translation acceleration in opening world axes
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proposal {
    pub foot: V,       // required second center of pressure, deck frame
    pub y1: V,         // center relative to translating origin at ramp start
    pub y2: V,         // at ramp end
    pub force: [V; 3], // horizontal reaction per unit mass at opening and joins
    pub bound: f64,    // all-time upper bound on horizontal acceleration
    pub verdict: Verdict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Fits,
    Slip,
    Review,
}

/// On each affine-pressure segment f'' = w² (f - b), |b| <= b_max.
/// At an interior maximum of |f|², f·f'' <= 0, so |f| <= b_max.
/// The chord bound often beats this during a moving pressure ramp.
fn enclose(f0: V, f1: V, b_max: f64, wd: f64) -> f64 {
    let e = f0.norm().max(f1.norm());
    let k = wd * wd / 8.0;
    e.max(b_max).min((e + k * b_max) / (1.0 - k))
}

impl Input {
    pub fn propose(self) -> Option<Proposal> {
        self.plan().map(|m| m.proposal)
    }

    pub fn plan(self) -> Option<Motion> {
        let Self {
            h,
            spin: s,
            ticks,
            mu,
            p,
            q,
            dq,
            a,
        } = self;
        if !((0.70..=1.40).contains(&h)
            && s.abs() <= 1.5
            && (7..=15).contains(&ticks)
            && (0.0..=1.5).contains(&mu)
            && p.norm() <= 5.0
            && (q - p).norm() <= 0.5
            && dq.norm() <= 2.0
            && a.norm() <= 5.0)
        {
            return None;
        }
        let t = f64::from(ticks) / 60.0;
        let w2 = G / h;
        let w = w2.sqrt();
        let b = w2 / (w2 + s * s);
        let d = V(b, b * s / w);
        let d2 = d.compose(d);
        let off = a * (1.0 / w2);
        let rt = V::rotation(s * t);
        let rd = V::rotation(s * TRANSFER);
        let ru = rt.compose(rd);
        let et = growth(w * t);
        let ed = growth(w * TRANSFER);

        // y = world center minus translating origin. ξ = y + y'/w.
        // Subtract the bounded response Dp + offset, then carry only the
        // doubled divergent coefficient to the first join.
        let excess = q - off + (dq + q.j() * s) * (1.0 / w) - d.apply(p);
        let gain = rt.compose(d2.compose(V(1.0, 0.0) - rd * (1.0 / ed)));
        let delta = gain.inv().apply(excess) * (et * w * TRANSFER);
        let next = p + delta;
        let foot = p + delta * (1.0 / LOAD);

        // Exact particular solution of the pressure ramp, plus its two
        // exponentials. No time stepping, no differencing through a join.
        let up = excess * 0.5;
        let down = q - off - p * b - up;
        let y1 = off + rt.apply(p * b) + up * et + down * (1.0 / et);
        let slope = delta * (1.0 / TRANSFER);
        let bias = slope.j() * (2.0 * s * b / (w2 + s * s));
        let up2 = up * et - rt.apply(d2.apply(slope)) * (0.5 / w);
        let down2 = y1 - off - rt.apply(p * b + bias) - up2;
        let y2 = off + ru.apply(next * b + bias) + up2 * ed + down2 * (1.0 / ed);
        let tail = y2 - off - ru.apply(next * b);

        let force = [
            (q - p) * w2,
            (y1 - rt.apply(p)) * w2,
            (y2 - ru.apply(next)) * w2,
        ];
        let [f0, f1, f2] = force;
        let c = a.norm() + s * s * p.norm();
        let c2 = a.norm() + s * s * p.norm().max(next.norm()) + 2.0 * s.abs() * slope.norm();
        let steady = a.norm() + w2 * (1.0 - b) * next.norm();
        let mut bound = enclose(f0, f1, c, w * t)
            .max(enclose(f1, f2, c2, w * TRANSFER))
            .max(steady + w2 * tail.norm());
        let cap = mu * G;
        // Steady term reaches its supremum in the limit over complete
        // turns. For s=0 the rotational term vanishes identically.
        let mut lower = f0.norm().max(f1.norm()).max(f2.norm()).max(steady);
        // The decaying component can align with the rotating one late.
        // On an unresolved tail, tighten eight continuous subintervals
        // and enclose everything thereafter by the diminished triangle.
        if lower <= cap + GUARD && steady + w2 * tail.norm() + GUARD >= cap {
            const DT: f64 = 1.0 / 16.0;
            let rot = V::rotation(s * DT);
            let decay = 1. / growth(w * DT);
            let mut drift = tail * w2;
            let mut circle = ru.apply(next) * (w2 * (b - 1.));
            let mut prev = f2;
            let mut tight = 0.0_f64;
            for _ in 0..8 {
                drift = drift * decay;
                circle = rot.apply(circle);
                let f = a + circle + drift;
                lower = lower.max(f.norm());
                tight = tight.max(enclose(prev, f, a.norm() + s * s * next.norm(), w * DT));
                prev = f;
            }
            bound = enclose(f0, f1, c, w * t)
                .max(enclose(f1, f2, c2, w * TRANSFER))
                .max((steady + w2 * tail.norm()).min(tight.max(steady + drift.norm())));
        }
        let verdict = if lower > cap + GUARD {
            Verdict::Slip
        } else if bound + GUARD < cap {
            Verdict::Fits
        } else {
            Verdict::Review
        };
        let proposal = Proposal {
            foot,
            y1,
            y2,
            force,
            bound,
            verdict,
        };
        Some(Motion {
            source: self,
            proposal,
            up,
            down,
            up2,
            down2,
            tail,
            delta,
        })
    }
}

/// Analytical loading proposal. The second site only receives load after
/// the accepted engagement. The old site stays fully engaged.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    source: Input,
    proposal: Proposal,
    up: V,
    down: V,
    up2: V,
    down2: V,
    tail: V,
    delta: V,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    pub point: V,
    pub rider: [f64; 3],
    pub deck: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub center: V,
    pub velocity: V,
    pub accel: V,
    pub sites: [Site; 2],
}

impl Motion {
    /// In opening inertial coordinates with zero initial carrier velocity.
    /// Expose only the step and the first 250 ms of the steady tail.
    pub fn at(&self, elapsed: u32, kg: f64) -> Option<Reading> {
        let Self {
            source:
                Input {
                    h,
                    spin: s,
                    ticks,
                    p,
                    a,
                    ..
                },
            proposal,
            up,
            down,
            up2,
            down2,
            tail,
            delta,
        } = *self;
        let opening = u32::from(ticks) * B;
        let end = opening + 6 * B;
        if !(elapsed <= end + 15 * B
            && (1.0..=200.0).contains(&kg)
            && proposal.verdict == Verdict::Fits)
        {
            return None;
        }
        let seconds = |u: u32| f64::from(u) / f64::from(B * 60);
        let time = seconds(elapsed);
        let w2 = G / h;
        let w = w2.sqrt();
        let b = w2 / (w2 + s * s);
        let r = V::rotation(s * time);
        let zero = V(0., 0.);
        let (dt, part, slope, rising, falling) = if elapsed < opening {
            (time, 0.0, zero, up, down)
        } else if elapsed < end {
            (
                seconds(elapsed - opening),
                f64::from(elapsed - opening) / f64::from(6 * B),
                delta * (1. / TRANSFER),
                up2,
                down2,
            )
        } else {
            (seconds(elapsed - end), 1.0, zero, zero, tail)
        };
        let e = growth(w * dt);
        let sum = rising * e + falling * (1. / e);
        let diff = rising * e - falling * (1. / e);
        let pressure = p + delta * part;
        let base = r.apply(pressure * b + slope.j() * (2. * s * b / (w2 + s * s)));
        let origin = a * (0.5 * time * time);
        let center = origin + a * (1. / w2) + base + sum;
        let velocity = a * time + base.j() * s + r.apply(slope * b) + diff * w;
        // Differentiate directly. Independent checks reconstruct this
        // acceleration from contact geometry and both applied reactions.
        let accel = a - base * (s * s) + r.apply(slope.j()) * (2. * s * b) + sum * w2;
        let site = |point: V, share: f64| {
            let m = kg * share;
            let rider = [m * accel.0, m * G, m * accel.1];
            Site {
                point: origin + r.apply(point),
                rider,
                deck: rider.map(|x| -x),
            }
        };
        let sites = [site(p, 1. - part * LOAD), site(proposal.foot, part * LOAD)];
        Some(Reading {
            center,
            velocity,
            accel,
            sites,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub start: V, // unloaded foot at start of swing
    pub plant: V, // center of authored sole
    pub side: i8, // sign of free foot relative to old plant
}

impl Step {
    /// Narrow synthetic stance envelope. Inset patches, no cross-overs.
    /// The first foot is centered at p. The last six ticks only engage
    /// the settled second contact. A horizontal quintic plus a sixth degree
    /// arch starts and ends at rest, with zero endpoint acceleration.
    pub fn swing(self, u: f64) -> (V, f64) {
        let t = u.clamp(0., 1.);
        let s = t * t * t * (10. + t * (6. * t - 15.));
        (
            self.start + (self.plant - self.start) * s,
            0.04 * 64. * (t * (1. - t)).powi(3),
        )
    }

    /// Horizontal coordinates are monotone, height peaks at u = 1/2.
    /// Each relative sphere encloses a blocker plus the moving proxy.
    fn clear(self, offset: V, b: crate::matcher::Sphere, lo: f64, hi: f64, depth: u8) -> bool {
        let (a, y) = self.swing(lo);
        let (c, z) = self.swing(hi);
        let d = |p: f64, a: f64, c: f64| (p - p.clamp(a.min(c), a.max(c))).powi(2);
        let total = d(offset.0, a.0, c.0)
            + d(offset.1, a.1, c.1)
            + d(
                b.height * 0.001,
                y.min(z),
                self.swing(0.5f64.clamp(lo, hi)).1,
            );
        if total > ((b.radius + 0.001) * 0.001).powi(2) {
            return true;
        }
        let mid = (lo + hi) * 0.5;
        depth > 0
            && self.clear(offset, b, lo, mid, depth - 1)
            && self.clear(offset, b, mid, hi, depth - 1)
    }

    pub(super) fn unobstructed(self, p: V, blockers: &[crate::matcher::Sphere]) -> bool {
        blockers.iter().all(|&b| {
            let center = p + b.lateral * 0.001;
            b.lateral.norm().powi(2) + b.height.powi(2) > (b.radius + 0.001).powi(2)
                && self.clear(center, b, 0., 1., 8)
        })
    }

    pub(super) fn fits(self, source: Input, proof: Proposal) -> bool {
        let dx = proof.foot - self.plant;
        let side = f64::from(self.side);
        let span = f64::from(source.ticks.saturating_sub(6)) / 60.0;
        let speed = (self.plant - self.start).norm() * 1.875;
        proof.verdict == Verdict::Fits && matches!(self.side,-1|1)
            && dx.0.abs() < 0.045-GUARD && dx.1.abs() < 0.090-GUARD
            && (self.start-source.p).0*side >= 0.12
            && (self.plant-source.p).0*side >= 0.12
            && (self.start-source.p).norm() <= 0.52
            && (self.plant-source.p).norm() <= 0.52
            // max vertical |dy/du| = .04*192/(25*sqrt(5)) < .138
            && speed*speed+0.138_f64.powi(2) <= (2.5*span).powi(2)
    }
}
