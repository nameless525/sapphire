//! AK16b controls. Static bind and exact score ordering are separate from
//! the synthetic, continuous obstruction check. No L4 input is modified.
use crate::capture::V;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Axes {
    pub up: [i16; 3],
    pub fwd: [i16; 3],
}

impl Axes {
    pub fn valid(self) -> bool {
        let dot = |u: [i16; 3], v: [i16; 3]| -> i64 {
            (0..3).map(|i| i64::from(u[i]) * i64::from(v[i])).sum()
        };
        [self.up, self.fwd]
            .into_iter()
            .all(|v| (16383_i64.pow(2)..=16385_i64.pow(2)).contains(&dot(v, v)))
            && dot(self.up, self.fwd).abs() <= 30000
    }

    // Positive quarter turns preserve the exact lattice. No float yaw
    // equivalence or approximate angular equality is used to pair poses.
    fn turned(self, turns: u8) -> Self {
        let rot = |[x, y, z]: [i16; 3]| match turns % 4 {
            0 => [x, y, z],
            1 => [z, y, -x],
            2 => [-x, y, -z],
            _ => [-z, y, x],
        };
        Self {
            up: rot(self.up),
            fwd: rot(self.fwd),
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Pose {
    pub axes: Axes,
    pub id: u16,
    pub hand: u8, // one hot 1 left or 2 right
    pub turn: u8, // quarter turns from first in pair
}

pub type Bank = [Pose; 16];
const _: () = assert!(size_of::<Bank>() == 256);

pub fn fixture() -> Bank {
    let q = 16384;
    let d = 11585;
    // Eight yaw-inequivalent frames. The opposite brace may have its
    // own authored heading or exactly the same pelvis frame.
    let poses = [
        ([0, q, 0], [0, 0, q]),
        ([0, d, d], [0, -d, d]),
        ([0, 0, q], [0, -q, 0]),
        ([0, -d, d], [0, -d, -d]),
        ([0, -q, 0], [0, 0, -q]),
        ([0, 0, -q], [0, q, 0]),
        ([-q, 0, 0], [0, 0, q]),
        ([q, 0, 0], [0, 0, q]),
    ];
    std::array::from_fn(|i| {
        let (up, fwd) = poses[i / 2];
        let turn = if i % 2 == 0 { 0 } else { (i / 2 % 4) as u8 };
        Pose {
            axes: Axes { up, fwd }.turned(turn),
            id: (101 + i) as u16,
            hand: 1 << (i % 2),
            turn,
        }
    })
}

#[derive(Clone, Copy, Debug)]
pub struct Sphere {
    pub lateral: V, // (x,z) mm in recovery frame on this same deck
    pub height: f64,
    pub radius: f64, // includes elbow radius and declared uncertainty
}

#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    pub axes: Axes,
    pub allowed: u16, // eligibility within one D3 variant
    pub free: u8,     // unoccupied, qualified brace side(s)
    pub prior: u8,    // prior/default heading in quarter turns
    pub blockers: &'a [Sphere],
}

impl Context<'_> {
    fn valid(self) -> bool {
        self.axes.valid() && self.free <= 3 && self.prior <= 3 && valid_blockers(self.blockers)
    }
}

pub(super) fn valid_blockers(blockers: &[Sphere]) -> bool {
    blockers.len() <= 4
        && blockers.iter().all(|s| {
            s.lateral.norm() <= 2000.0
                && s.height.abs() <= 2000.0
                && (1.0..=500.0).contains(&s.radius)
        })
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Work {
    pub scores: u32,
    pub sweeps: u32,
    pub nodes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub index: u8,
    pub score: i64,
    pub a: i64,
    pub b: i64,
    pub(super) prior: u8,
}

impl Hit {
    pub fn yaw(self) -> V {
        if self.a == 0 && self.b == 0 {
            return [V(1., 0.), V(0., 1.), V(-1., 0.), V(0., -1.)][self.prior as usize];
        }
        let v = V(self.a as f64, self.b as f64);
        v * (1. / v.norm())
    }
}

// The radicand is < 2^59 for validated inputs. Rounding conversion and
// correctly rounded sqrt together move the root by less than one integer.
// Compare exact integer squares anyway, and correct in either direction.
fn exact_root(n: u64) -> i64 {
    let r = (n as f64).sqrt() as u64;
    (r - u64::from(r * r > n) + u64::from((r + 1) * (r + 1) <= n)) as i64
}

fn score<const COUNT: bool>(ctx: Context, p: Pose, i: usize, work: &mut Work) -> Hit {
    if COUNT {
        work.scores += 1;
    }
    let [x, y, z] = ctx.axes.up.map(i64::from);
    let [u, v, w] = ctx.axes.fwd.map(i64::from);
    let [tx, ty, tz] = p.axes.up.map(i64::from);
    let [tu, tv, tw] = p.axes.fwd.map(i64::from);
    let a = x * tx + z * tz + u * tu + w * tw;
    let b = x * tz - z * tx + u * tw - w * tu;
    let score = y * ty + v * tv + exact_root((a * a + b * b) as u64);
    Hit {
        index: i as u8,
        score,
        a,
        b,
        prior: ctx.prior,
    }
}

impl Hit {
    // Template rotated by k quarter turns. Optimum relative yaw
    // decreases by k. Re-evaluate the fallback at a = b = 0.
    fn partner(self, turn: u8) -> Self {
        let (a, b) = (self.a, self.b);
        let (a, b) = match turn {
            0 => (a, b),
            1 => (b, -a),
            2 => (-a, -b),
            _ => (-b, a),
        };
        Self {
            index: self.index + 1,
            a,
            b,
            ..self
        }
    }
}

// Exact elbow locus (±250, 450 - z²/640, z) mm, z∈[-400,400].
// Interval AABBs exclude space continuously. An uncertain leaf blocks.
// The 1 micrometre padding also covers quantization in this f64 fixture.
fn misses<const COUNT: bool>(
    x: f64,
    y: f64,
    z: f64,
    r2: f64,
    lo: f64,
    hi: f64,
    depth: u8,
    work: &mut Work,
) -> bool {
    if COUNT {
        work.nodes += 1;
    }
    let h = |t: f64| 450.0 - t * t / 640.0;
    let bot = h(lo).min(h(hi));
    let top = h(0f64.clamp(lo, hi));
    let dy = y - y.clamp(bot, top);
    let dz = z - z.clamp(lo, hi);
    if x * x + dy * dy + dz * dz > r2 {
        return true;
    }
    let m = (lo + hi) * 0.5;
    if depth == 0 || x * x + (h(m) - y).powi(2) + (z - m).powi(2) <= r2 {
        return false;
    }
    misses::<COUNT>(x, y, z, r2, lo, m, depth - 1, work)
        && misses::<COUNT>(x, y, z, r2, m, hi, depth - 1, work)
}

fn clear<const COUNT: bool>(ctx: Context, hit: Hit, hand: u8, work: &mut Work) -> bool {
    if ctx.blockers.is_empty() {
        return true;
    }
    if COUNT {
        work.sweeps += 1;
    }
    let V(c, s) = hit.yaw();
    for b in ctx.blockers {
        let V(x, z) = b.lateral;
        let dx = c * x - s * z - if hand == 1 { -250.0 } else { 250.0 };
        let z = s * x + c * z;
        let radius = b.radius + 0.001;
        if dx.abs() <= radius
            && !misses::<COUNT>(dx, b.height, z, radius * radius, -400., 400., 8, work)
        {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug)]
pub struct Bound<'a>(&'a Bank);

impl<'a> Bound<'a> {
    pub fn bind(bank: &'a Bank) -> Option<Self> {
        for (i, p) in bank.iter().enumerate() {
            if !p.axes.valid()
                || p.id == 0
                || bank[..i].iter().any(|r| p.id == r.id)
                || p.hand != 1 << (i % 2)
                || p.turn > 3
                || (i % 2 == 0 && p.turn != 0)
                || p.axes != bank[i & !1].axes.turned(p.turn)
            {
                return None;
            }
        }
        Some(Self(bank))
    }

    /// Direct forward scan with incumbent pruning. Compare a validated
    /// paired fold and, separately, deferring all sweeps until after ranking.
    pub fn select<const PAIRED: bool, const LAZY: bool, const COUNT: bool>(
        self,
        ctx: Context,
        work: &mut Work,
    ) -> Result<Option<Hit>, ()> {
        if !ctx.valid() {
            return Err(());
        }
        let mut mask = ctx.allowed & (u16::from(ctx.free) * 0x5555);
        if !PAIRED {
            // Ordinary ordered sparse scan. Drop one bit per iteration.
            let mut best = None;
            while mask != 0 {
                let i = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let h = score::<COUNT>(ctx, self.0[i], i, work);
                if best.is_none_or(|b: Hit| h.score > b.score)
                    && clear::<COUNT>(ctx, h, self.0[i].hand, work)
                {
                    best = Some(h);
                }
            }
            return Ok(best);
        }
        while mask != 0 {
            let mut best = None;
            let mut open = mask;
            while open != 0 {
                let first = open.trailing_zeros() as usize;
                let i = first & !1;
                let bits = 3_u16 << i;
                let mut active = open & bits;
                open &= !bits;
                let h = score::<COUNT>(ctx, self.0[i], i, work);
                if best.is_some_and(|b: Hit| h.score <= b.score) {
                    continue;
                }
                if LAZY {
                    best = Some(h);
                    continue;
                }
                while active != 0 {
                    let j = active.trailing_zeros() as usize;
                    active &= active - 1;
                    let pick = if j == i { h } else { h.partner(self.0[j].turn) };
                    if clear::<COUNT>(ctx, pick, self.0[j].hand, work) {
                        best = Some(pick);
                        break;
                    }
                }
            }
            if !LAZY {
                return Ok(best);
            }
            let h = best.unwrap();
            let i = h.index as usize;
            let bits = 3_u16 << i;
            let mut active = mask & bits;
            mask &= !bits;
            while active != 0 {
                let j = active.trailing_zeros() as usize;
                active &= active - 1;
                let pick = if j == i { h } else { h.partner(self.0[j].turn) };
                if clear::<COUNT>(ctx, pick, self.0[j].hand, work) {
                    return Ok(Some(pick));
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_root_seed_must_be_corrected() {
        let edge = 2 * 16_385_u64.pow(2);
        let n = edge * edge - 1;
        assert_eq!((n as f64).sqrt() as u64, edge);
        assert_eq!(exact_root(n), edge as i64 - 1);
        let mut seed = 1234567_u64;
        for _ in 0..10_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let root = 1 + seed % edge;
            for x in [
                root * root - 1,
                root * root,
                root * root + 1,
                seed % (edge * edge),
            ] {
                assert_eq!(exact_root(x), x.isqrt() as i64);
            }
        }
    }
}
