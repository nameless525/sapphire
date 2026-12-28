//! Independent P4 oracle for a vertical chain of unit boxes on a fixed base.
//! Full-step nonpenetration, zero restitution, no friction or rotation. The
//! timed soft-contact solver keeps its original law, including its failures.
//!
//! Let g_i=(y_i−(i+1))/dt and u_i=g_i+v_i. The end-of-step gaps require
//! u_i>=u_{i−1}, with u_base=0. Minimize Σ m_i (u_i−g_i−v_free_i)^2.
//! Pool adjacent violating means within each connected run. Each body is
//! pushed once and each merge pops once. Truncate the grounded run's means
//! below zero. Suffix momentum changes give the unilateral impulses.

use super::STACK_DT;

const N: usize = 15;

#[derive(Default)]
struct Projection {
    velocity: [f64; N],
    impulse: [f64; N], // from below
}

#[derive(Default, Clone, Copy)]
struct Pool {
    mass: f64,
    moment: f64,
    start: usize,
}

impl Pool {
    fn mean(self) -> f64 {
        self.moment / self.mass
    }
}

fn project(y: &[f64], free: &[f64], mass: &[f64], joined: &[bool]) -> Option<Projection> {
    let n = y.len();
    if n > N || [free.len(), mass.len(), joined.len()] != [n; 3] {
        return None;
    }
    let offset = |i: usize| (y[i] - (i + 1) as f64) / f64::from(STACK_DT);
    let mut result = Projection::default();
    let mut pool = [Pool::default(); N];
    let mut len = 0;
    let mut first = 0;
    for i in 0..n {
        let below = if i == 0 { 0. } else { y[i - 1] };
        // The free velocities already include external impulses. Do not
        // convert deep initial overlap into separation energy.
        if !(y[i].abs() <= 64.
            && free[i].abs() <= 256.
            && (0.01..=1000.).contains(&mass[i])
            && (!joined[i] || y[i] - below >= 1. - 1e-10))
        {
            return None;
        }
        pool[len] = Pool {
            mass: mass[i],
            moment: mass[i] * (free[i] + offset(i)),
            start: i,
        };
        len += 1;
        while len > 1 && pool[len - 2].mean() > pool[len - 1].mean() {
            len -= 1;
            pool[len - 1].mass += pool[len].mass;
            pool[len - 1].moment += pool[len].moment;
        }
        if i + 1 == n || !joined[i + 1] {
            let mut impulse = 0.;
            for j in (first..=i).rev() {
                let p = pool[len - 1];
                let u = if joined[first] {
                    p.mean().max(0.)
                } else {
                    p.mean()
                };
                let v = u - offset(j);
                impulse += mass[j] * (v - free[j]);
                result.velocity[j] = v;
                result.impulse[j] = if joined[j] { impulse.max(0.) } else { 0. };
                if j == p.start {
                    len -= 1;
                }
            }
            first = i + 1;
        }
    }
    Some(result)
}

/// Compare the top sag and individual gaps with P4's unmodified soft control.
pub(super) fn settle(top_mass: f64) -> (f64, f64) {
    let mut y = std::array::from_fn::<_, N, _>(|i| (i + 1) as f64);
    let mut v = [0.; N];
    let mut m = [1.; N];
    m[N - 1] = top_mass;
    let dt = f64::from(STACK_DT);
    let mut worst = 0.0_f64;
    for _ in 0..600 {
        let free = v.map(|vi| vi - 9.81 * dt);
        let out = project(&y, &free, &m, &[true; N]).expect("valid local column");
        v = out.velocity;
        let mut support = 0.;
        for i in (0..N).rev() {
            support += m[i] * 9.81 * dt;
            assert!((out.impulse[i] - support).abs() < 1e-9);
            y[i] += v[i] * dt;
            worst = worst.max((y[i] - (i + 1) as f64).abs());
        }
    }
    (worst, N as f64 - y[N - 1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SplitMix64, MASTER_SEED};

    #[test]
    fn p4_projection_matches_every_active_set_and_dual_balance() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x4c01);
        let dt = f64::from(STACK_DT);
        for rep in 0..2048 {
            let n = 1 + rep % 8;
            let mut y = [0.; 8];
            let mut m = [1.; 8];
            let mut free = [0.; 8];
            let mut link = [true; 8];
            let mut h = 0.;
            for i in 0..n {
                h += 1.
                    + if rng.next_u32() & 1 == 0 {
                        0.
                    } else {
                        rng.f64_range(0., 0.15)
                    };
                y[i] = h;
                m[i] = if rng.next_u32() & 7 == 0 {
                    100.
                } else {
                    rng.f64_range(0.25, 4.)
                };
                free[i] = rng.f64_range(-24., 12.);
                link[i] = rng.next_u32() & 3 != 0;
            }
            let got = project(&y[..n], &free[..n], &m[..n], &link[..n]).unwrap();
            let target = |i: usize| y[i] + dt * free[i] - (i + 1) as f64;
            let mut best = f64::INFINITY;
            // Enumerate tight edges, including the possible base contact.
            for mask in 0..(1usize << n) {
                let active = |i: usize| (mask >> i) & 1 != 0;
                if (0..n).any(|i| active(i) && !link[i]) {
                    continue;
                }
                let mut value = [0.; 8];
                let mut i = 0;
                while i < n {
                    let mut j = i + 1;
                    while j < n && active(j) {
                        j += 1;
                    }
                    let mean = if i == 0 && active(0) {
                        0.
                    } else {
                        (i..j).map(|b| m[b] * target(b)).sum::<f64>() / m[i..j].iter().sum::<f64>()
                    };
                    value[i..j].fill(mean);
                    i = j;
                }
                let previous = |i: usize| if i == 0 { 0. } else { value[i - 1] };
                if (0..n).any(|i| link[i] && value[i] < previous(i)) {
                    continue;
                }
                let objective = (0..n)
                    .map(|i| m[i] * (value[i] - target(i)) * (value[i] - target(i)))
                    .sum::<f64>();
                best = best.min(objective);
            }
            let mut cost = 0.;
            let mut below = 0.;
            let mut power = 0.;
            for i in 0..n {
                let v = got.velocity[i];
                let slope = m[i] * (v - free[i]);
                let impulse = got.impulse[i];
                let reaction = if i + 1 < n { got.impulse[i + 1] } else { 0. };
                assert!((slope - impulse + reaction).abs() < 1e-9);
                let next = y[i] + v * dt;
                let gap = next - below - 1.;
                assert!(impulse >= 0. && (link[i] || impulse == 0.));
                assert!(!link[i] || gap >= -1e-12);
                assert!((gap * impulse).abs() < 1e-9);
                cost += dt * dt * slope * (v - free[i]);
                power += m[i] * (v * v - free[i] * free[i]);
                below = next;
            }
            assert!(power <= 1e-8);
            assert!((best - cost).abs() < 1e-10);
        }
    }

    #[test]
    fn p4_static_load_launch_and_overlap_refusal() {
        for mass in [1., 100., 1000.] {
            assert_eq!(settle(mass), (0., 0.));
        }
        // A body leaving the stack carries its own momentum.
        let out = project(&[1., 2.], &[-1., 2.], &[2., 100.], &[true, true]).unwrap();
        assert_eq!(&out.velocity[..2], &[0., 2.]);
        assert_eq!(&out.impulse[..2], &[2., 0.]);
        assert!(project(&[0.8], &[0.], &[1.], &[true]).is_none());
        assert!(project(&[1.], &[f64::NAN], &[1.], &[true]).is_none());
        assert!(project(&[1.], &[0.], &[0.], &[true]).is_none());
    }
}
