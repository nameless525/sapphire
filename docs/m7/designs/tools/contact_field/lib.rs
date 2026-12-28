#![forbid(unsafe_code)]
#![no_std]

//! Independent presentation probes. A point sample is never sweep evidence.
use core::mem::size_of;

pub type Brick = [i8; 32 * 32 * 32];
pub type Vec3 = [i32; 3];
pub type Arc = [Vec3; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Revision,
    Footprint,
    Encoding,
    Transform,
    Medial,
    NoNormal,
    Envelope,
    Range,
    Outside,
    Gap,
}

/// One uninterrupted presented segment. Each endpoint gives the same ordered
/// triangle relative to its target witness, xyz in eighths of a millimetre.
#[derive(Debug, Clone, Copy)]
pub struct Support {
    pub revisions: [u64; 2],
    pub relative: [[Vec3; 3]; 2],
    pub tolerance: u8,
    pub error: Option<u8>,
}

// Nonnegative on the closed interval. For t = u/(1-u), test the sign of
// a + 3 b t + 3 c t² + d t³. A negative interior control and positive ends
// permit a negative interval iff there are two distinct positive roots.
#[inline(always)]
fn nonnegative([a, b, c, d]: [i64; 4]) -> bool {
    if a < 0 || d < 0 {
        return false;
    }
    if b >= 0 && c >= 0 {
        return true;
    }
    if a == 0 {
        return b >= 0 && 4 * b * d >= 3 * c * c;
    }
    if d == 0 {
        return c >= 0 && 4 * c * a >= 3 * b * b;
    }
    let x = i128::from(a * d - b * c);
    x * x >= 4 * i128::from(a * c - b * b) * i128::from(b * d - c * c)
}

pub fn support(s: &Support) -> Result<(), Failure> {
    if s.revisions[0] == 0 || s.revisions[0] != s.revisions[1] {
        return Err(Failure::Revision);
    }
    let error = s.error.ok_or(Failure::Envelope)?;
    if error > s.tolerance || s.tolerance > 16 {
        return Err(Failure::Envelope);
    }
    let allowance = i64::from(s.tolerance - error);
    for &[x, y, z] in s.relative.iter().flatten() {
        if x.unsigned_abs() > 320 || y.unsigned_abs() > 256 || z.unsigned_abs() > 320 {
            return Err(Failure::Range);
        }
    }
    let [p, q] = s.relative;
    let cross = |a: Vec3, b: Vec3| i64::from(a[0] * b[2] - a[2] * b[0]);
    let mut slack = [[0; 4]; 2];
    for (i, j, k) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
        // Twice the controls of vertex i's unnormalized barycentric weight.
        // Strict interior on XZ. A touch requires external seam arbitration.
        let a = 2 * cross(p[j], p[k]);
        let b = cross(p[j], q[k]) + cross(q[j], p[k]);
        let c = 2 * cross(q[j], q[k]);
        if a <= 0 || c <= 0 || (b < 0 && a * c <= b * b) {
            return Err(Failure::Outside);
        }
        for (sign, d) in [1, -1].into_iter().zip(&mut slack) {
            let left = allowance + sign * i64::from(p[i][1]);
            let right = allowance + sign * i64::from(q[i][1]);
            d[0] += 3 * a * left;
            d[1] += a * right + 2 * b * left;
            d[2] += 2 * b * right + c * left;
            d[3] += 3 * c * right;
        }
    }
    if !slack.into_iter().all(nonnegative) {
        return Err(Failure::Gap);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub enum Mode {
    Direct,
    // The base sample and derivative must be from this exact point and revision.
    Residual { base_um: i32, base_g_q16: Vec3 },
}

#[derive(Debug, Clone, Copy)]
pub struct Query {
    pub expected_revision: u64,
    pub p_q8: [u16; 3],
    pub pitch_eighth_mm: [u8; 3],
    pub scale_q12: [i16; 3],
    pub mode: Mode,
}

pub struct Layer<'a> {
    pub revision: u64,
    pub bytes: &'a Brick,
    // Inclusive bounds of the certified samples, including available halo.
    pub lo: [u8; 3],
    pub hi: [u8; 3],
}

pub const D_DEN: i64 = 127 << 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub d_um_num: i64, // denominator D_DEN
    pub g_num: [i64; 3],
    pub g_den: i64,
}

// Tensor product control and fused reconstruction return identical Q24,Q16 sums.
#[inline(always)]
fn tensor(c: [i32; 8], [x, y, z]: Vec3) -> [i32; 4] {
    let mut out = [0; 4];
    for (i, q) in c.into_iter().enumerate() {
        let weight = |mask, t| if i & mask == 0 { (256 - t, -1) } else { (t, 1) };
        let (a, dx) = weight(1, x);
        let (b, dy) = weight(2, y);
        let (d, dz) = weight(4, z);
        out[0] += q * a * b * d;
        out[1] += q * dx * b * d;
        out[2] += q * a * dy * d;
        out[3] += q * a * b * dz;
    }
    out
}

#[inline(always)]
fn fused([a, b, c, d, e, f, g, h]: [i32; 8], [x, y, z]: Vec3) -> [i32; 4] {
    // In particular do not form (b-a)*t at the last lerp in i32.
    let mix = |a, b, t| a * (256 - t) + b * t;
    let (i, j, k, l) = (mix(a, b, x), mix(c, d, x), mix(e, f, x), mix(g, h, x));
    let (u, v) = (mix(i, j, y), mix(k, l, y));
    [
        mix(u, v, z),
        mix(mix(b - a, d - c, y), mix(f - e, h - g, y), z),
        mix(j - i, l - k, z),
        v - u,
    ]
}

pub fn sample<const REFERENCE: bool>(layer: &Layer, query: &Query) -> Result<Sample, Failure> {
    if layer.revision == 0 || query.expected_revision != layer.revision {
        return Err(Failure::Revision);
    }
    let mut t = [0; 3];
    let mut start = 0;
    for axis in 0..3 {
        if !(1024..=16384).contains(&query.scale_q12[axis].unsigned_abs())
            || query.pitch_eighth_mm[axis] == 0
        {
            return Err(Failure::Transform);
        }
        let p = query.p_q8[axis];
        let base = ((p >> 8).min(30)) as u8;
        if p > 31 * 256 || base < layer.lo[axis] || base + 1 > layer.hi[axis] || layer.hi[axis] > 31
        {
            return Err(Failure::Footprint);
        }
        start += (base as usize) << (5 * axis);
        t[axis] = p as i32 - 256 * base as i32;
    }
    // X-fast CPU mirror. At p=31 use base=30 and weight=256 on that axis.
    let mut c = [0; 8];
    for (i, offset) in [0, 1, 32, 33, 1024, 1025, 1056, 1057]
        .into_iter()
        .enumerate()
    {
        let q = layer.bytes[start + offset];
        if q == -128 {
            return Err(Failure::Encoding);
        }
        c[i] = i32::from(q);
    }
    let (band, base, dg) = match query.mode {
        Mode::Direct => (80, 0, [0; 3]),
        Mode::Residual {
            base_um,
            base_g_q16,
        } => {
            if base_um.unsigned_abs() > 1_000_000
                || base_g_q16.iter().any(|g| g.unsigned_abs() > 65536)
            {
                return Err(Failure::Range);
            }
            (12, i64::from(base_um), base_g_q16.map(i64::from))
        }
    };
    let raw = if REFERENCE { tensor(c, t) } else { fused(c, t) };
    let d = i64::from(raw[0]) * band * 1000 + base * D_DEN;
    let [x, y, z] = query.pitch_eighth_mm.map(i64::from);
    let den = x * y * z * (127 << 16);
    let g = core::array::from_fn(|i| {
        i64::from(raw[i + 1]) * band * 8 * [y * z, x * z, x * y][i] + dg[i] * (127 * x * y * z)
    });
    // Also decline an arbitrarily weak normal outside the 12 mm band.
    if g.iter().all(|v| v.abs() < den >> 16) {
        return Err(Failure::NoNormal);
    }
    if d.abs() < 12_000 * D_DEN {
        let sq = |n| i128::from(n) * i128::from(n);
        if 400 * (sq(g[0]) + sq(g[1]) + sq(g[2])) < 49 * sq(den) {
            return Err(Failure::Medial);
        }
    }
    Ok(Sample {
        d_um_num: d,
        g_num: g,
        g_den: den,
    })
}

// Analytic quadratic motion only. Q4 mm world coordinates, simultaneous controls.
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    pub revision: u64,
    pub finger: Arc,
    pub blocker: Arc,
    pub radii: [u16; 2],
    // Certified sum of both outward errors, over the ENTIRE common interval.
    pub margin: Option<u16>,
}

pub const SPLITS: usize = 8;
pub const END: u16 = 1 << SPLITS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proof {
    // None means even t=0 lacks strict clearance. Some(0) certifies just t=0.
    pub through: Option<u16>,
    pub splits: u8,
}

type Quartic = [i64; 5];

// Three times the Bernstein coefficients of |P(t)|^2 - R^2.
#[inline(always)]
fn coefficients([a, b, c]: Arc, radius: i32) -> Quartic {
    let mul = |x, y| i64::from(x) * i64::from(y);
    let q = |p: Vec3, r: Vec3| {
        mul(p[0], r[0]) + mul(p[1], r[1]) + mul(p[2], r[2]) - mul(radius, radius)
    };
    [
        3 * q(a, a),
        3 * q(a, b),
        q(a, c) + 2 * q(b, b),
        3 * q(b, c),
        3 * q(c, c),
    ]
}

#[inline(always)]
fn halves([a, b, c, d, e]: Quartic) -> (Quartic, Quartic) {
    // Half-interval de Casteljau updated by sums. Both children scaled by 16.
    let (p, q, r, s) = (a + b, b + c, c + d, d + e);
    let (u, v, w) = (p + q, q + r, r + s);
    let (l, h) = (u + v, v + w);
    (
        [16 * a, 8 * p, 4 * u, 2 * l, l + h],
        [l + h, 2 * h, 4 * w, 8 * s, 16 * e],
    )
}

// Scalar comparator. Bisect the relative quadratic then re-form the quartic
// independently at each node. Coordinates and radius share a factor 4 per split.
#[derive(Clone, Copy)]
struct Curve(Arc, i32);

trait Piece: Copy {
    fn bounds(self) -> Quartic;
    fn split(self) -> (Self, Self);
}
impl Piece for Quartic {
    #[inline(always)]
    fn bounds(self) -> Quartic {
        self
    }
    #[inline(always)]
    fn split(self) -> (Self, Self) {
        halves(self)
    }
}
impl Piece for Curve {
    #[inline(always)]
    fn bounds(self) -> Quartic {
        coefficients(self.0, self.1)
    }
    #[inline(always)]
    fn split(self) -> (Self, Self) {
        let [a, b, c] = self.0;
        let left = core::array::from_fn(|i| 2 * (a[i] + b[i]));
        let right = core::array::from_fn(|i| 2 * (b[i] + c[i]));
        let mid = core::array::from_fn(|i| a[i] + 2 * b[i] + c[i]);
        (
            Curve([a.map(|x| 4 * x), left, mid], 4 * self.1),
            Curve([mid, right, c.map(|x| 4 * x)], 4 * self.1),
        )
    }
}

fn clear([a, b, c, d, e]: Quartic) -> bool {
    a > 0 && e > 0 && b >= 0 && c >= 0 && d >= 0
}

fn subdivide<T: Piece>(mut piece: T, available: u8) -> Proof {
    // Only the eight pending right siblings need storage. Never skip an
    // unresolved left interval, even if a later node contains a known hit.
    let mut pending = [(piece, END); SPLITS];
    let (mut count, mut begin, mut end) = (0, 0, END);
    for splits in 1..=available {
        let (left, right) = piece.split();
        pending[count] = (right, end);
        count += 1;
        piece = left;
        end = (begin + end) / 2;
        while clear(piece.bounds()) {
            begin = end;
            if count == 0 {
                return Proof {
                    through: Some(END),
                    splits,
                };
            }
            count -= 1;
            (piece, end) = pending[count];
        }
    }
    Proof {
        through: Some(begin),
        splits: available,
    }
}

pub fn sweep<const REFERENCE: bool>(
    s: &Sweep,
    expected_revision: u64,
    available: u8,
) -> Result<Proof, Failure> {
    if expected_revision == 0 || s.revision != expected_revision {
        return Err(Failure::Revision);
    }
    let r = i32::from(s.radii[0])
        + i32::from(s.radii[1])
        + i32::from(s.margin.ok_or(Failure::Envelope)?);
    if r > 4096 || usize::from(available) > SPLITS {
        return Err(Failure::Range);
    }
    let mut p = [[0; 3]; 3];
    for j in 0..3 {
        for i in 0..3 {
            let (a, b) = (s.finger[j][i], s.blocker[j][i]);
            if a.unsigned_abs() > 800_000_000
                || b.unsigned_abs() > 800_000_000
                || (a - b).abs() > 14000
            {
                return Err(Failure::Range);
            }
            p[j][i] = a - b;
        }
    }
    let root = coefficients(p, r);
    Ok(if root[0] <= 0 {
        Proof {
            through: None,
            splits: 0,
        }
    } else if clear(root) {
        Proof {
            through: Some(END),
            splits: 0,
        }
    } else if REFERENCE {
        subdivide(Curve(p, r), available)
    } else {
        subdivide(root, available)
    })
}

const _: () = {
    assert!(3_i64 * 3 * 4 * 320 * 320 * (256 + 16) < 1 << 30);
    assert!(size_of::<Support>() <= 96);
    assert!(size_of::<Query>() <= 48);
    assert!(size_of::<Sweep>() <= 88);
    assert!(size_of::<Proof>() <= 6);
    assert!(size_of::<Brick>() == 32768);
    assert!(size_of::<Quartic>() == 40);
    assert!(size_of::<[(Quartic, u16); SPLITS]>() <= 384);
    assert!(size_of::<[(Curve, u16); SPLITS]>() <= 384);
    assert!(size_of::<Sample>() == 40);
    assert!(3_i64 * (3 * 14000 * 14000 + 4096 * 4096) <= i64::MAX >> (4 * SPLITS));
    assert!(14000_i64 << (2 * SPLITS) <= i32::MAX as i64);
};
