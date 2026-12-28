//! Two linear casts at fixed orientation. The projectile predicate operates on
//! the actual binary32 inputs. The character prototype uses local binary64
//! coordinates and stops at the first blocker, without a slide or step-up.
#[derive(Clone, Copy)]
pub(super) struct SweptProjectile {
    pub(super) p0: [f32; 3],
    pub(super) vel: [f32; 3],
    pub(super) tgt_p0: [f32; 3],
    pub(super) tgt_vel: [f32; 3],
    pub(super) rad_sum: f32,
}

type Vec3 = [f64; 3];

#[inline]
fn dot(a: Vec3, b: Vec3) -> f64 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

// For q(t) = a t² + 2 b t + c the small root c/(-b+sqrt(D))
// retains its accuracy when the ball is already close to the surface.
#[inline]
fn entry(c: f64, b: f64, disc: f64, at_end: f64, derivative_half_end: f64, dt: f64) -> Option<f64> {
    if c <= 0.0 {
        Some(0.0)
    } else if b >= 0.0 || disc < 0.0 || (derivative_half_end < 0.0 && at_end > 0.0) {
        None
    } else {
        Some((c / (-b + disc.sqrt())).min(dt))
    }
}

/// Both endpoints are closed. Reject invalid descriptors before the predicate.
/// For a positive initial gap and an approaching pair, the minimum is at
/// -b/a or at dt. Check the signs there *before* rounding the root to f32.
pub(super) fn projectile(pr: &SweptProjectile, dt: f32) -> Option<f32> {
    if !(dt >= 0.0 && dt.is_finite() && pr.rad_sum >= 0.0 && pr.rad_sum.is_finite()) {
        return None;
    }
    let p = [0, 1, 2].map(|k| f64::from(pr.p0[k]) - f64::from(pr.tgt_p0[k]));
    let v = [0, 1, 2].map(|k| f64::from(pr.vel[k]) - f64::from(pr.tgt_vel[k]));
    let (a, b, pp) = (dot(v, v), dot(p, v), dot(p, p));
    if !(a.is_finite() && pp.is_finite()) {
        return None;
    }
    let r2 = f64::from(pr.rad_sum).powi(2);
    let t = f64::from(dt);
    let c = pp - r2;
    let disc = b * b - a * c;
    let slope = b + a * t;
    let end = c + (2.0 * b + a * t) * t;

    // A binary32 difference rounded to binary64, product and 3-term dot
    // have at most 5 unit roundoffs per term. Cauchy bounds the absolute
    // sum for b by sqrt(a*pp). Allow 128 unit roundoffs for the longest
    // expression, including rounding the bound itself. No overflow or
    // underflow is possible in binary64 at this degree (even for f32
    // subnormals). Near a tie, never turn this estimate into a thickness.
    const ERR: f64 = 64.0 * f64::EPSILON;
    let norm2 = pp + r2;
    let scale = (a * pp).sqrt();
    let hit = if c.abs() <= ERR * norm2
        || b.abs() <= ERR * scale
        || disc.abs() <= ERR * a * norm2
        || slope.abs() <= ERR * (scale + a * t)
        || end.abs() <= ERR * (norm2 + (2.0 * scale + a * t) * t)
    {
        exact_entry(pr, dt)
    } else {
        entry(c, b, disc, end, slope, t)
    };
    hit.map(|time| time as f32)
}

// A finite f32 is a signed 24-bit integer times 2^(shift-149), shift
// in 0..=253. All terms needed below have degree <=4. Pad shorter ones
// with 1.0 so every accumulator uses the same unit 2^-596. Each term
// fits in 4*253 + 96 = 1108 bits. Even 300 terms need only 1117 bits.
// This fixed scratch is for ambiguous casts only, never per world pair.
#[derive(Default)]
struct Exact {
    positive: [u64; 18],
    negative: [u64; 18],
}

impl Exact {
    fn add(&mut self, factors: [f32; 4]) {
        let (mut product, mut shift, mut sign) = (1u128, 0usize, 0u32);
        for x in factors {
            let bits = x.to_bits();
            let exp = (bits >> 23) & 255;
            let mantissa = (bits & 0x7f_ffff) | (u32::from(exp != 0) << 23);
            if mantissa == 0 {
                return;
            }
            product *= u128::from(mantissa);
            shift += exp.saturating_sub(1) as usize;
            sign ^= bits;
        }
        let words = if sign >> 31 == 0 {
            &mut self.positive
        } else {
            &mut self.negative
        };
        let mut at = shift / 64;
        let offset = shift % 64;
        let (sum, carry) = words[at].overflowing_add((product as u64) << offset);
        words[at] = sum;
        let mut rest = (product >> (64 - offset)) + u128::from(carry);
        while rest != 0 {
            at += 1;
            let sum = u128::from(words[at]) + rest;
            words[at] = sum as u64;
            rest = sum >> 64;
        }
    }

    // Cancellation is entirely in integers. Reconstruct only the two
    // leading nonzero-width words. The sign and zero are exact, while
    // the magnitude used for root interpolation is rounded.
    fn value(mut self) -> f64 {
        let sign = if self
            .positive
            .iter()
            .rev()
            .cmp(self.negative.iter().rev())
            .is_lt()
        {
            std::mem::swap(&mut self.positive, &mut self.negative);
            -1.0
        } else {
            1.0
        };
        let mut borrow = false;
        for (p, n) in self.positive.iter_mut().zip(self.negative) {
            let (lo, b1) = p.overflowing_sub(n);
            let (lo, b2) = lo.overflowing_sub(u64::from(borrow));
            *p = lo;
            borrow = b1 || b2;
        }
        let Some(i) = self.positive.iter().rposition(|&w| w != 0) else {
            return 0.0;
        };
        let scale = f64::from_bits(((1023 + 64 * i - 596) as u64) << 52);
        let low = if i == 0 {
            0.0
        } else {
            self.positive[i - 1] as f64 / 18446744073709551616.0
        };
        sign * (self.positive[i] as f64 + low) * scale
    }
}

#[cold]
fn exact_entry(pr: &SweptProjectile, dt: f32) -> Option<f64> {
    // Keep each difference symbolic. Even subtracting two f32s in f64
    // need not be exact when they differ greatly in magnitude.
    let mut a = [[0.0; 2]; 12];
    let mut b = a;
    let mut c = [[0.0; 2]; 13];
    for k in 0..3 {
        let p = [pr.p0[k], -pr.tgt_p0[k]];
        let v = [pr.vel[k], -pr.tgt_vel[k]];
        for i in 0..2 {
            for j in 0..2 {
                let n = 4 * k + 2 * i + j;
                a[n] = [v[i], v[j]];
                b[n] = [p[i], v[j]];
                c[n] = [p[i], p[j]];
            }
        }
    }
    c[12] = [-pr.rad_sum, pr.rad_sum];
    let mut initial = Exact::default();
    let mut endpoint = Exact::default();
    for [x, y] in c {
        initial.add([x, y, 1.0, 1.0]);
        endpoint.add([x, y, 1.0, 1.0]);
    }
    let initial = initial.value();
    if initial <= 0.0 {
        return Some(0.0);
    }
    let mut dot = Exact::default();
    let mut slope = Exact::default();
    for [x, y] in b {
        dot.add([x, y, 1.0, 1.0]);
        slope.add([x, y, 1.0, 1.0]);
        endpoint.add([x, y, dt, 2.0]);
    }
    let dot = dot.value();
    if dot >= 0.0 {
        return None;
    }
    let mut disc = Exact::default();
    for [x, y] in a {
        slope.add([x, y, dt, 1.0]);
        endpoint.add([x, y, dt, dt]);
        for [u, w] in c {
            disc.add([-x, y, u, w]);
        }
    }
    for [x, y] in b {
        for [u, w] in b {
            disc.add([x, y, u, w]);
        }
    }
    entry(
        initial,
        dot,
        disc.value(),
        endpoint.value(),
        slope.value(),
        f64::from(dt),
    )
}

/// Cast an upright capsule's centre by delta against a stationary sphere.
/// The Minkowski sum is the union of the two end balls and the cylinder.
/// A first entry into the cylinder through its flat face is already in
/// an end ball. Only a radial root in the slab remains to be checked.
/// Inputs are finite, local to a bounded cell. Return a fraction in [0,1].
pub(super) fn upright(p: Vec3, delta: Vec3, half: f64, radius_sum: f64) -> Option<f64> {
    let r2 = radius_sum * radius_sum;
    let cast = |p: Vec3, v: Vec3| {
        let (a, b, c) = (dot(v, v), dot(p, v), dot(p, p) - r2);
        let cross = [
            p[1] * v[2] - p[2] * v[1],
            p[2] * v[0] - p[0] * v[2],
            p[0] * v[1] - p[1] * v[0],
        ];
        let end = [0, 1, 2].map(|k| p[k] + v[k]);
        entry(
            c,
            b,
            a * r2 - dot(cross, cross),
            dot(end, end) - r2,
            b + a,
            1.0,
        )
    };
    let [x, y, z] = p;
    let [dx, dy, dz] = delta;
    // Horizontal movement stays on a single closest feature.
    if dy == 0.0 {
        return cast([x, y - y.clamp(-half, half), z], delta);
    }
    let mut best = cast([x, 0.0, z], [dx, 0.0, dz]).filter(|t| (y + dy * t).abs() <= half);
    for y_end in [y - half, y + half] {
        if let Some(t) = cast([x, y_end, z], delta) {
            best = Some(best.map_or(t, |old| old.min(t)));
        }
    }
    best
}
