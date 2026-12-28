//! Closed-form producer for this geometry. Final acceptance belongs to certify.
use crate::certify::*;
use crate::math::{Wrench, V, Y, ZERO};
use crate::scene::*;

pub const CAP: i32 = 12_500_000;
const SOLE_X: f64 = 0.115;
const SOLE_Z: f64 = 0.05;
const SIGNS: [(f64, f64); 4] = [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidate {
    pub problem: Problem,
    pub field: Witness,
}
impl Candidate {
    fn add(&mut self, site: Site, f: V) -> Result<(), Fault> {
        let i = self.problem.ns;
        if i >= SITES || !f.bounded(2000.) {
            return Err(Fault::Domain);
        }
        self.problem.sites[i] = site;
        self.field[i] = f.quantize(1e6);
        self.problem.ns += 1;
        Ok(())
    }

    // The per-edge force split is an additional constraint. Internal exchanges
    // can conserve the group wrench while violating a sealed hand load.
    pub fn verify(&self, plan: &Schedule) -> Result<Closure, Fault> {
        let p = &self.problem;
        let result = p.verify(&self.field)?;
        if p.nb != 3 || plan.shares.iter().any(|&x| x > DEN) || plan.shares.iter().sum::<u64>() != DEN {
            return Err(Fault::Domain);
        }
        let mut sums = [[0i128; 3]; 3];
        let mut moments = [[0i128; 3]; 3];
        for (s, f) in p.sites[..p.ns].iter().zip(self.field.iter()) {
            if s.body != 2 {
                continue;
            }
            let i = if s.other == WORLD { 2 } else { s.other as usize };
            if plan.units[i] != FULL {
                return Err(Fault::Order);
            }
            for k in 0..3 {
                sums[i][k] += i128::from(f[k]);
                let j = (k + 1) % 3;
                let l = (k + 2) % 3;
                let arm = |x: usize| i128::from(s.p[x]) - i128::from(p.bodies[2].c[x]);
                moments[i][k] += arm(j) * i128::from(f[l]) - arm(l) * i128::from(f[j]);
            }
        }
        for i in 0..3 {
            if plan.shares[i] > 0 && plan.units[i] != FULL {
                return Err(Fault::Order);
            }
            for k in 0..3 {
                let residual = sums[i][k] * i128::from(DEN)
                    - i128::from(p.bodies[2].force[k]) * i128::from(plan.shares[i]);
                if residual.abs() > FORCE_EPS * i128::from(DEN) {
                    return Err(Fault::Force(2));
                }
                let residual = moments[i][k] * i128::from(DEN)
                    - i128::from(p.bodies[2].moment[k]) * i128::from(plan.shares[i]);
                if residual.abs() > MOMENT_EPS * i128::from(DEN) {
                    return Err(Fault::Torque(2));
                }
            }
        }
        Ok(result)
    }
}

// Coplanar support. First match the pressure point by blending the two
// translated rectangles. Then match the tangential resultant and the remaining
// yaw with a zero-sum couple around the pressure point. All axes are checked.
fn soles(out: &mut Candidate, actor: usize, feet: [V; 2], single: bool, target: Wrench) -> Result<(), Fault> {
    let n = target.f.1;
    if n < 30. {
        return Err(Fault::Force(actor as u8));
    }
    let cop = V(target.m.2 / n, 0., -target.m.0 / n);
    let share = if single {
        1.
    } else {
        let mut lo: f64 = 0.;
        let mut hi: f64 = 1.;
        for (r, d, width) in [
            (cop.0 - feet[1].0, feet[0].0 - feet[1].0, SOLE_X),
            (cop.2 - feet[1].2, feet[0].2 - feet[1].2, SOLE_Z),
        ] {
            if d == 0. {
                if r.abs() > width {
                    return Err(Fault::Torque(actor as u8));
                }
            } else {
                let a = (r - width) / d;
                let b = (r + width) / d;
                lo = lo.max(a.min(b));
                hi = hi.min(a.max(b));
            }
        }
        if lo > hi {
            return Err(Fault::Torque(actor as u8));
        }
        ((cop.2 - feet[1].2) / (feet[0].2 - feet[1].2)).clamp(lo, hi)
    };
    let off = cop - (feet[0] * share + feet[1] * (1. - share));
    if off.0.abs() > SOLE_X + 1e-12 || off.2.abs() > SOLE_Z + 1e-12 {
        return Err(Fault::Torque(actor as u8));
    }
    let mut rows = [(ZERO, 0.); 8];
    let mut variance = 0.;
    let count = if single { 4 } else { 8 };
    for i in 0..count {
        let (x, z) = SIGNS[i % 4];
        let r = feet[i / 4] + V(SOLE_X * x, 0., SOLE_Z * z);
        let weight = (if i < 4 { share } else { 1. - share })
            * ((1. + x * off.0 / SOLE_X) * (1. + z * off.2 / SOLE_Z) * 0.25).max(0.);
        variance += weight * (r - cop).norm2();
        rows[i] = (r, weight);
    }
    let yaw = target.m.1 - cop.cross(target.f).1;
    let rate = if variance > 1e-12 { yaw / variance } else { 0. };
    for (i, &(r, weight)) in rows[..count].iter().enumerate() {
        let f = (target.f + Y.cross(r - cop) * rate) * weight;
        let site = Site::new((actor * 8 + i + 1) as u16, actor as u8, WORLD, r, Y, 650, 800_000_000)?;
        out.add(site, f)?;
    }
    Ok(())
}

// Opposed pads on two vertical planar faces at z=±b. Split each pad at
// x=±a so a y-offset can also transmit the torque of a horizontal acceleration.
// Coordinates and normal signs are local, positive normal pushes on the item.
fn grip(cup: Transform, actor: usize, demand: Wrench, fraction: f64, mu: u16) -> [(V, V, V); 4] {
    let q = cup.inverse().rotate(demand.f) * fraction;
    let h = grip_offset(actor).1;
    let yaw = demand.m.1 * fraction;
    let mut t = [ZERO; 4];
    let mut preload: f64 = 1.;
    for (i, (x, z)) in SIGNS.into_iter().enumerate() {
        let fx = (q.0 + z * yaw / HALF.2) * 0.25;
        let fy = (q.1 + z * h * q.2 / HALF.2 + x * h * q.0 / PATCH) * 0.25;
        t[i] = V(fx, fy, 0.);
        preload = preload.max(1.08 * t[i].norm() * 1000. / f64::from(mu.max(1)) + z * q.2 / 4.);
    }
    // Limit the pair to 25 N per opposing face. The checker catches an
    // unattainable share. Never replace a failed share with a smaller one.
    preload = preload.min(12.499 - q.2.abs() / 4.);
    std::array::from_fn(|i| {
        let (x, z) = SIGNS[i];
        let n = V(0., 0., -z);
        let p = V(x * PATCH, h, z * HALF.2);
        let f = t[i] + n * (preload - z * q.2 / 4.);
        (cup.at(p), cup.rotate(n), cup.rotate(f))
    })
}

pub fn produce(samples: [Sample; 3], t: i32, plan: &Schedule, mu: [u16; 2]) -> Result<Candidate, Fault> {
    let [prev, now, next] = samples;
    let mut out = Candidate::default();
    out.problem.nb = 3;
    let item = now.item_demand(prev, next);
    out.problem.bodies[2] = Body::new(now.cup.p, item)?;
    let elbow = Y * (2. * 9.81);
    let mut grips = [[(ZERO, ZERO, ZERO); 4]; 2];
    for i in 0..2 {
        let c = now.actors[i].center();
        let mut goal = now.actors[i].demand(prev.actors[i], next.actors[i]);
        out.problem.bodies[i] = Body::new(c, goal)?;
        goal.m = goal.m + c.cross(goal.f);
        if i == 0 {
            goal.at(BRACE, -elbow);
        }
        if plan.units[i] == FULL {
            grips[i] = grip(now.cup, i, item, plan.shares[i] as f64 / DEN as f64, mu[i]);
            for (p, _, f) in grips[i] {
                goal.at(p, f);
            }
        }
        soles(&mut out, i, now.actors[i].soles(), i == 1 && t <= 30, goal)?;
    }
    out.add(Site::new(17, 0, WORLD, BRACE, Y, 450, 50_000_000)?, elbow)?;
    for i in 0..2 {
        if plan.units[i] != FULL {
            continue;
        }
        for (k, (p, n, f)) in grips[i].into_iter().enumerate() {
            out.add(Site::new((18 + i * 4 + k) as u16, 2, i as u8, p, n, mu[i], CAP)?, f)?;
        }
    }
    if plan.units[2] == FULL {
        out.add(
            Site::new(26, 2, WORLD, now.cup.p - Y * HALF.1, Y, 400, 250_000_000)?,
            item.f * (plan.shares[2] as f64 / DEN as f64),
        )?;
    }
    Ok(out)
}

// Universal solo overload control. Consider the receiver alone at the
// requested stationary pose, no other support. This is a different problem
// from the shared grip, even if the hand has exactly the same orientation.
pub fn solo(mu: u16) -> Result<i128, Fault> {
    let mut p = Problem { nb: 1, ns: 4, ..Problem::default() };
    p.bodies[0] = Body::new(ZERO, Wrench { f: Y * (9.81 * KG), m: ZERO })?;
    for (i, (x, z)) in SIGNS.into_iter().enumerate() {
        p.sites[i] =
            Site::new((i + 1) as u16, 0, WORLD, V(x * PATCH, -BAND, z * HALF.2), V(0., 0., -z), mu, CAP)?;
    }
    let mut axis = Dual::default();
    axis[0][1] = 1;
    p.gap(&axis)
}

// Bound a planned route before revealing its first sample. A failed proposed
// field is not a proof of impossibility. The solo bound applies only to this
// fixture's stationary intervals with exactly one allowed carrier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    SoloDenied { actor: u8, tick: u16, gap: i128 },
    Unresolved { tick: u16, fault: Fault },
}
pub fn preflight(route: Route, mu: [u16; 2]) -> Result<(), Review> {
    for (actor, tick) in [(0, 0), (1, 193)] {
        if actor == 1 && route != Route::Direct {
            continue;
        }
        let gap = solo(mu[actor]).map_err(|fault| Review::Unresolved { tick, fault })?;
        if gap > 0 {
            return Err(Review::SoloDenied { actor: actor as u8, tick, gap });
        }
    }
    let read = |t| {
        sample(t, route)
            .ok_or(Review::Unresolved { tick: t.clamp(0, LAST as i32) as u16, fault: Fault::Domain })
    };
    let mut a = read(-1)?;
    let mut b = read(0)?;
    for tick in 0..=LAST {
        let t = i32::from(tick);
        let c = read(t + 1)?;
        let plan = schedule(t, route);
        produce([a, b, c], t, &plan, mu)
            .and_then(|p| p.verify_motion(&plan, &[a, b, c], &LIMITS))
            .map_err(|fault| Review::Unresolved { tick, fault })?;
        (a, b) = (b, c);
    }
    Ok(())
}

// Twelve ideal ball joints per actor. An isotropic synthetic limit bounds
// the net actuator moment about the joint, not individual muscle tension.
pub const AXES: [usize; 12] = [3, 4, 5, 7, 8, 9, 11, 12, 13, 15, 16, 17];
pub const LIMITS: [[f64; 12]; 2] = [[30., 15., 3., 30., 15., 3., 150., 150., 80., 150., 150., 80.]; 2];
pub type Moments = [[V; 12]; 2];

/// Offline audit of rows from an earlier pose or a different solver. Accept
/// forces only, never a proposal's Problem. The caller must supply the current
/// validated clip and binding. Geometry, attachment and custody remain in Stage.
pub fn verify_witness(
    route: Route,
    tick: u16,
    clip: &[Sample; 3],
    mu: [u16; 2],
    rows: &Witness,
    limits: &[[f64; 12]; 2],
) -> Result<(Closure, Moments), Fault> {
    if tick > LAST || mu.iter().any(|&v| v > 1500) {
        return Err(Fault::Domain);
    }
    let t = i32::from(tick);
    let plan = schedule(t, route);
    let mut current = produce(*clip, t, &plan, mu)?;
    current.field = *rows;
    current.verify_motion(&plan, clip, limits)
}

impl Candidate {
    /// Fast path for a problem freshly built from this clip. Force demands,
    /// sites and limits on pressure come from self.problem. Only the joint
    /// calculation reads clip again. Use verify_witness for external rows.
    pub fn verify_motion(
        &self,
        plan: &Schedule,
        clip: &[Sample; 3],
        limits: &[[f64; 12]; 2],
    ) -> Result<(Closure, Moments), Fault> {
        let closure = self.verify(plan)?;
        let mut moments = [[ZERO; 12]; 2];
        for (actor, row) in moments.iter_mut().enumerate() {
            let now = clip[1].actors[actor];
            let p = now.points();
            let prev = clip[0].actors[actor].points();
            let next = clip[2].actors[actor].points();
            // Fold from wrist/ankle inward. Each distal segment contributes
            // once to each ancestor. Shoulder mass at the joint has zero arm.
            for (limb, first) in [6, 10, 13, 16].into_iter().enumerate() {
                let mut net = Wrench::default();
                for level in (0..3).rev() {
                    let k = first + level;
                    let j = 3 * limb + level;
                    let a = ((prev[k] - p[k]) + (next[k] - p[k])) * 3600.;
                    net.at(p[k], (a + Y * 9.81) * (f64::from(GRAMS[k]) / 1000.));
                    row[j] = net.m - now.joint[AXES[j]].cross(net.f);
                }
            }
        }
        // Subtract actual quantized external loads, changing sign for the
        // opposite force on a hand. The brace acts on the left forearm.
        for (site, f) in self.problem.sites[..self.problem.ns].iter().zip(&self.field) {
            let (a, first, last, sign) = match site.id {
                1..=16 => (((site.id - 1) / 8) as usize, 6 + ((site.id - 1) / 4 % 2) as usize * 3, 3, -1.),
                17 => (0, 0, 2, -1.),
                18..=25 => (((site.id - 18) / 4) as usize, 3, 3, 1.),
                26 => continue,
                _ => return Err(Fault::Order),
            };
            let point = V::from(site.p) / 1e9;
            let reaction = V::from(*f) * (sign / 1e6);
            for k in first..first + last {
                let arm = point - clip[1].actors[a].joint[AXES[k]];
                moments[a][k] = moments[a][k] + arm.cross(reaction);
            }
        }
        for (i, row) in moments.iter().enumerate() {
            for (k, tau) in row.iter().enumerate() {
                let cap = limits[i][k];
                if !(0.0001..=1000.).contains(&cap) {
                    return Err(Fault::Domain);
                }
                let guarded = cap - 0.0001;
                if !tau.bounded(guarded) || tau.norm2() > guarded * guarded {
                    return Err(Fault::Joint(i as u8, k as u8));
                }
            }
        }
        Ok((closure, moments))
    }
}
