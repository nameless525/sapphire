//! Four consecutive independent rows of a colour share one projection.
//! Positions remain in vertex order. Transpose just those four rows into
//! component vectors, then scatter. Each multiplier and residual retains
//! its original slot, even across a row boundary. No padded constraints.
use super::super::det_atan2_f32;
use super::{Row, Sweep, EDGE, H, LAYER, N, STEP, V, W};

// Fixed trip counts expose the independent arithmetic directly to SLP.
// Iterator-based array maps can leave out-of-line per-element calls.
#[inline(always)]
fn four<T, U>([a, b, c, d]: [T; 4], f: impl Fn(T) -> U) -> [U; 4] {
    [f(a), f(b), f(c), f(d)]
}
#[inline(always)]
fn three<T, U>([a, b, c]: [T; 3], f: impl Fn(T) -> U) -> [U; 3] {
    [f(a), f(b), f(c)]
}
const LANES: [usize; 4] = [0, 1, 2, 3];
type Id = [u16; 4];
#[derive(Clone, Copy)]
struct F([f32; 4]);
type P = [F; 3];

#[inline(always)]
fn splat(x: f32) -> F {
    // Keep the broadcast in registers even for nonconstant scales.
    F([x, x, x, x])
}

macro_rules! arithmetic {
    ($trait:ident, $method:ident, $op:tt) => {
        impl std::ops::$trait for F {
            type Output = F;
            #[inline(always)]
            fn $method(self, b: F) -> F {
                F(four(LANES, |k| self.0[k] $op b.0[k]))
            }
        }
    };
}
arithmetic!(Add, add, +);
arithmetic!(Sub, sub, -);
arithmetic!(Mul, mul, *);
arithmetic!(Div, div, /);

impl F {
    #[inline(always)]
    fn neg(self) -> Self {
        F(four(self.0, |v| -v))
    }

    #[inline(always)]
    fn above(self, threshold: f32) -> bool {
        let [a, b, c, d] = self.0;
        (a > threshold) & (b > threshold) & (c > threshold) & (d > threshold)
    }
}

#[inline(always)]
fn add(a: P, b: P) -> P {
    three([0, 1, 2], |k| a[k] + b[k])
}
#[inline(always)]
fn sub(a: P, b: P) -> P {
    three([0, 1, 2], |k| a[k] - b[k])
}
#[inline(always)]
fn scale(a: P, s: F) -> P {
    three(a, |x| x * s)
}
#[inline(always)]
fn dot(a: P, b: P) -> F {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
#[inline(always)]
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
#[inline(always)]
fn gather(x: &[V; N], ids: Id) -> P {
    let v = four(ids, |i| x[i as usize]);
    three([0, 1, 2], |k| F(four(LANES, |j| v[j][k])))
}
#[inline(always)]
fn scatter(x: &mut [V; N], ids: Id, v: P) {
    for j in LANES {
        x[ids[j] as usize] = three(v, |c| c.0[j]);
    }
}

/// In the positive-x sector with |y/x| <= 1 the scalar deterministic
/// atan2 never swaps the ratio or corrects the quadrant. The polynomial
/// is odd, so applying it directly to signed t preserves all rounding.
/// Canonicalize -0 as in det_atan_f32. Other sectors use the original.
#[inline]
fn angle(y: F, x: F) -> F {
    if x.above(0.0) {
        let t = y / x;
        let [a, b, c, d] = four(t.0, f32::abs);
        if (a <= 1.0) & (b <= 1.0) & (c <= 1.0) & (d <= 1.0) {
            // Same coefficients, signs and rounding as det_atan_f32.
            let z = t * t;
            let p = splat(0.02186123) + z * splat(-0.004054058);
            let p = splat(-0.05590989) + z * p;
            let p = splat(0.09642004) + z * p;
            let p = splat(-0.13908534) + z * p;
            let p = splat(0.19946536) + z * p;
            let p = splat(-0.33329856) + z * p;
            let p = splat(0.99999933) + z * p;
            return t * p + splat(0.0);
        }
    }
    full_angle(y, x)
}

#[inline(never)]
fn full_angle(y: F, x: F) -> F {
    F(four(LANES, |k| det_atan2_f32(y.0[k], x.0[k])))
}

// All four corners are mobile. Defer exceptional rows to the original
// scalar path before committing *any* part of a packet.
#[inline(always)]
fn hinge([a, b, c, d]: [P; 4], old: F, second: bool) -> Option<([P; 4], F, F)> {
    let lever = splat(EDGE * 0.5);
    let (e, u, v) = (sub(b, a), sub(c, a), sub(d, a));
    let (nc, nd) = (cross(e, u), cross(v, e));
    let (e2, c2, d2) = (dot(e, e), dot(nc, nc), dot(nd, nd));
    if !(e2.above(1e-12) & c2.above(1e-18) & d2.above(1e-18)) {
        return None;
    }
    let len = F(four(e2.0, f32::sqrt));
    let residual = angle(dot(e, cross(nc, nd)) / len, dot(nc, nd)) * lever;
    let factor = lever.neg() * len;
    let gc = scale(nc, factor / c2);
    let gd = scale(nd, factor / d2);
    let gb = add(
        scale(gc, dot(e, u).neg() / e2),
        scale(gd, dot(e, v).neg() / e2),
    );
    let ga = scale(add(gb, add(gc, gd)), splat(-1.0));
    let inv = ((dot(ga, ga) + dot(gb, gb)) + dot(gc, gc)) + dot(gd, gd);
    if !inv.above(0.0) {
        return None;
    }
    let alpha = splat(2e-5 / (STEP * STEP));
    let change =
        (residual.neg() - alpha * old) / (inv + alpha) * splat(if second { 0.5 } else { 1.0 });
    let next = [
        add(a, scale(ga, change)),
        add(b, scale(gb, change)),
        add(c, scale(gc, change)),
        add(d, scale(gd, change)),
    ];
    Some((next, residual, change))
}

#[derive(Clone, Copy)]
enum Shape {
    Link(u8, u8, f32),
    Hinge([u8; 4]),
    Tether,
}

impl Shape {
    #[inline]
    fn row(self, a: usize) -> Row {
        match self {
            Self::Link(i, j, rest) => Row::Link(a + i as usize, a + j as usize, rest),
            Self::Hinge(v) => Row::Hinge(four(v, |d| a + d as usize)),
            Self::Tether => Row::Tether(
                a,
                a / LAYER * LAYER + a % W,
                (a % LAYER / W) as f32 * EDGE * 1.002,
            ),
        }
    }
}

/// The stencil origins fit in a byte on one sheet. Bake that sheet once
/// in exact colour order. Both layers consume the same immutable plan.
/// Store no expanded endpoint lists, lane padding or tail constraints.
struct Plan {
    origins: [u8; super::ROWS / 2],
    // (stencil kind, number of constraints in this colour on one sheet)
    colours: [(u8, u8); 2 + 2 + 4 + 4 + 6 + 6 + 1],
}

pub(super) const PLAN_BYTES: usize = std::mem::size_of::<Plan>();

const fn cook() -> Plan {
    assert!(LAYER <= u8::MAX as usize && W * 2 <= u8::MAX as usize);
    let mut plan = Plan {
        origins: [0; super::ROWS / 2],
        colours: [(0, 0); 25],
    };
    let mut count = 0;
    let mut colour = 0;
    let mut kind = 0;
    // x/y colour strides, first valid x/y, exclusive x/y limits
    let bands = [
        (2, 1, 0, 0, W - 1, H),
        (1, 2, 0, 0, W, H - 1),
        (2, 2, 0, 0, W - 1, H - 1),
        (2, 2, 0, 0, W - 1, H - 1),
        (2, 3, 0, 1, W - 1, H - 1),
        (3, 2, 1, 0, W - 1, H - 1),
        (1, 1, 0, 1, W, H),
    ];
    while kind < bands.len() {
        let (sx, sy, x0, y0, x1, y1) = bands[kind];
        let mut cy = 0;
        while cy < sy {
            let mut cx = 0;
            while cx < sx {
                let first = count;
                let mut y = if cy < y0 { cy + sy } else { cy };
                while y < y1 {
                    // For the horizontal hinge use the row above the edge
                    // as the origin. The colour still belongs to the edge.
                    let origin = if kind == 4 { y - 1 } else { y };
                    let mut x = if cx < x0 { cx + sx } else { cx };
                    while x < x1 {
                        plan.origins[count] = (origin * W + x) as u8;
                        count += 1;
                        x += sx;
                    }
                    y += sy;
                }
                assert!(count - first <= u8::MAX as usize);
                plan.colours[colour] = (kind as u8, (count - first) as u8);
                colour += 1;
                cx += 1;
            }
            cy += 1;
        }
        kind += 1;
    }
    assert!(count == plan.origins.len() && colour == plan.colours.len());
    plan
}
static PLAN: Plan = cook();

#[inline(always)]
fn schedule(mut emit: impl FnMut(Shape, Id, usize)) {
    use Shape::{Hinge, Link, Tether};
    let mut rest = &PLAN.origins[..];
    for &(kind, n) in &PLAN.colours {
        let w = W as u8;
        let shape = match kind {
            0 => Link(0, 1, EDGE),
            1 => Link(0, w, EDGE),
            2 => Link(1, w, EDGE * std::f32::consts::SQRT_2),
            3 => Hinge([1, w, 0, w + 1]),
            4 => Hinge([w, w + 1, 2 * w, 1]),
            5 => Hinge([0, w, 1, w - 1]),
            6 => Tether,
            _ => unreachable!(),
        };
        let (origins, next) = rest.split_at(n as usize);
        rest = next;
        let (whole, tail) = origins.as_chunks::<4>();
        for base in [0, LAYER] {
            for &group in whole {
                emit(shape, four(group, |i| base as u16 + i as u16), 4);
            }
            for &i in tail {
                emit(shape, [base as u16 + i as u16; 4], 1);
            }
        }
    }
}

#[inline(never)]
fn project(s: &mut Sweep<'_>, shape: Shape, ids: Id) -> bool {
    // The eight guard lanes are striped by the original scalar slot.
    // A packet can straddle lane seven, so apply the mask per entry.
    let data = &mut s.lambda[s.slot..][..4];
    let old = if s.second {
        F([data[0], data[1], data[2], data[3]])
    } else {
        splat(0.0)
    };
    let (residual, change) = match shape {
        Shape::Hinge(offsets) => {
            let corners = four(offsets, |d| four(ids, |i| i + d as u16));
            let points = four(corners, |i| gather(s.x, i));
            let Some((next, c, dl)) = hinge(points, old, s.second) else {
                return false;
            };
            for k in LANES {
                scatter(s.x, corners[k], next[k]);
            }
            (c, dl)
        }
        Shape::Link(..) | Shape::Tether => {
            let tether = matches!(shape, Shape::Tether);
            let (i, j, rest) = if let Shape::Link(a, b, r) = shape {
                (
                    four(ids, |i| i + a as u16),
                    four(ids, |i| i + b as u16),
                    splat(r),
                )
            } else {
                (
                    ids,
                    four(ids, |i| i / LAYER as u16 * LAYER as u16 + i % W as u16),
                    F(four(ids, |i| {
                        (i as usize % LAYER / W) as f32 * EDGE * 1.002
                    })),
                )
            };
            let (a, b) = (gather(s.x, i), gather(s.x, j));
            let d = sub(a, b);
            let len = F(four(dot(d, d).0, f32::sqrt));
            if !len.above(1e-8) {
                return false;
            }
            let c = len - rest;
            let dl = if tether {
                let dl = c.neg() - splat(0.0) * old;
                F(four(LANES, |k| dl.0[k].min(-old.0[k])))
            } else {
                let alpha = splat(2e-8 / (STEP * STEP));
                (c.neg() - alpha * old) / (splat(2.0) + alpha)
            };
            let step = scale(d, dl / len);
            scatter(s.x, i, add(a, step));
            if !tether {
                scatter(s.x, j, sub(b, step));
            }
            (if tether { splat(0.0) } else { c }, dl)
        }
    };
    let squared = residual * residual;
    for k in LANES {
        s.sums[(s.slot + k) & 7] += squared.0[k];
        data[k] = if s.second { 0.0 } else { 0.0 + change.0[k] };
    }
    s.slot += 4;
    true
}

#[inline(never)]
fn partial(s: &mut Sweep<'_>, shape: Shape, ids: Id, n: usize) {
    for &i in &ids[..n] {
        s.scalar(shape.row(i as usize));
    }
}

/// The plan emits increasing origins within one sheet and colour.
/// The first origin gives the lowest possible endpoint, except for a
/// tether's read-only anchor. Route packets near the pins to scalar.
/// The caller has checked that only the top rows are pinned.
#[inline(always)]
pub(super) fn sweep(s: &mut Sweep<'_>) {
    schedule(|shape, ids, n| {
        if n == 4 && ids[0] as usize % LAYER >= W && project(s, shape, ids) {
            return;
        }
        partial(s, shape, ids, n);
    });
}

#[cfg(test)]
mod tests {
    use super::super::super::SplitMix64;
    use super::super::{visit, ROWS};
    use super::*;

    #[test]
    fn p10_packet_schedule_matches_scalar_without_padding_or_colour_crossing() {
        let mut expected = Vec::new();
        visit(|row, color| expected.push((row, color)));
        let mut slot = 0;
        let mut packed = 0;
        schedule(|shape, ids, n| {
            assert!((1..=4).contains(&n));
            let color = expected[slot].1;
            let batch = n == 4 && ids[0] as usize % LAYER >= W;
            if batch {
                assert!(ids
                    .windows(2)
                    .all(|p| p[0] < p[1] && p[0] as usize / LAYER == p[1] as usize / LAYER));
                packed += n;
            }
            for &i in &ids[..n] {
                let row = shape.row(i as usize);
                assert_eq!(expected[slot], (row, color));
                if batch {
                    let free = |v: usize| v % LAYER >= W;
                    assert!(match row {
                        Row::Link(i, j, _) => free(i) && free(j),
                        Row::Hinge(v) => v.into_iter().all(free),
                        Row::Tether(i, j, _) => free(i) && !free(j),
                    });
                }
                slot += 1;
            }
        });
        assert_eq!(slot, ROWS);
        assert_eq!(packed, 1528);
        assert!(hinge([[splat(0.0); 3]; 4], splat(0.0), false).is_none());
    }

    #[test]
    fn p10_packet_angles_match_atan2_at_quadrants_crossover_and_signed_zero() {
        let check = |x: F, y: F| {
            let got = angle(y, x);
            for k in LANES {
                assert_eq!(got.0[k].to_bits(), det_atan2_f32(y.0[k], x.0[k]).to_bits());
            }
        };
        let cutoff = 1.0f32.to_bits();
        for bits in [
            0,
            1,
            2,
            0x007fffff,
            0x00800000,
            cutoff - 1,
            cutoff,
            cutoff + 1,
        ] {
            let t = f32::from_bits(bits);
            check(splat(1.0), F([t, -t, 0.0, -0.0]));
            check(F([-1.0, 0.0, -0.0, 1.0]), F([t, -t, 0.0, -0.0]));
        }
        let mut rng = SplitMix64::new(640777);
        for _ in 0..4096 {
            let t = F(LANES.map(|_| {
                f32::from_bits((rng.next_u32() % (cutoff + 1)) | (rng.next_u32() & 0x8000_0000))
            }));
            check(splat(1.0), t);
            let x = F(LANES.map(|_| f32::from_bits((rng.next_u32() % 0x7f7f_ffff) + 1)));
            check(x, x * t);
            let normal = F(LANES.map(|_| rng.f32_range(-1.0, 1.0)));
            check(splat(1.0), normal);
            // Trigger mixed quadrant, reciprocal and singular lanes.
            check(F([-1.0, 0.0, 1.0, 1.0]), F([normal.0[0], 0.0, -2.0, 2.0]));
        }
    }
}
