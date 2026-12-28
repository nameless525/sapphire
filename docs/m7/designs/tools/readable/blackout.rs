// Continuous through the dark. A different lit spell can work for each
// setting. Intersecting the answers at the gear-box corners is unsound here.
use super::{inside, Band, Row, Scene, MAX};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Poses([u64; 4]);

impl Poses {
    fn prefix(n: usize) -> Self {
        Self(std::array::from_fn(|i| {
            let k = n.saturating_sub(64 * i).min(64);
            if k == 64 {
                u64::MAX
            } else {
                (1u64 << k) - 1
            }
        }))
    }

    pub fn from((lo, hi): Band) -> Self {
        let mut out = Self::prefix((i16::from(hi) + 128) as usize);
        out.remove(Self::prefix((i16::from(lo) + 127) as usize));
        out
    }

    fn remove(&mut self, mask: Self) {
        for (word, bits) in self.0.iter_mut().zip(mask.0) {
            *word &= !bits;
        }
    }

    pub fn has(self, q: i8) -> bool {
        let idx = (i16::from(q) + 127) as usize;
        self.0[idx / 64] & (1u64 << (idx % 64)) != 0
    }
}

// Non-strict support test a + b*u >= 0. A trap may be just a single
// tangent gear setting. Solve the preimage on the raw clipped lattice.
fn clip(s: &Scene, (lo, hi): &mut Band, a: i128, b: i64) -> bool {
    let left = -b * s.shift(*lo);
    let right = -b * s.shift(*hi);
    let n = 127 * a;
    if n < i128::from(left.min(right)) {
        return false;
    }
    if n >= i128::from(left.max(right)) {
        return true;
    }
    // n lies between the two finite stops, so it fits a signed machine word.
    if b > 0 {
        *lo = (-(n as i64).div_euclid(380 * b)) as i8;
    } else {
        *hi = (n as i64).div_euclid(-380 * b) as i8;
    }
    lo <= hi
}

// R = a + i.b*u + Gi, S = c - j.b*u - Gj. The coordinate rays have
// already passed. For shared gears where coefficients have opposite sign,
// the positive cancelling direction is a further necessary support test.
fn joint(s: &Scene, band: &mut Band, i: Row, j: Row, a: i64, c: i64) -> bool {
    let mut ray = |p: i64, q: i64| {
        if p * q <= 0 {
            return true;
        }
        let (x, y) = (q.abs(), p.abs());
        let support = (x * i.board - y * j.board).abs()
            + if i.owner() == j.owner() {
                (x * i.slit - y * j.slit).abs()
            } else {
                x * i.slit.abs() + y * j.slit.abs()
            };
        let constant =
            i128::from(x) * i128::from(a) + i128::from(y) * i128::from(c) + i128::from(support);
        clip(s, band, constant, x * i.b - y * j.b)
    };
    ray(i.board, j.board) && (i.owner() != j.owner() || ray(i.slit, j.slit))
}

fn exclude(s: &Scene, rows: &[Row], before: u16, after: u16, base: Band, poses: &mut Poses) {
    // A forbidden pose has some joint play where the geometric start
    // interval fits entirely in [before,after]. Find its two bounding rows.
    for &i in rows {
        let a = i.a - i.m - i64::from(before) * i.speed;
        let mut low = base;
        if !clip(
            s,
            &mut low,
            i128::from(a + i.board.abs() + i.slit.abs()),
            i.b,
        ) {
            continue;
        }
        for &j in rows {
            let c = i64::from(after + s.dwell) * j.speed - j.m - j.a;
            let mut trap = low;
            if clip(
                s,
                &mut trap,
                i128::from(c + j.board.abs() + j.slit.abs()),
                -j.b,
            ) && joint(s, &mut trap, i, j, a, c)
            {
                poses.remove(Poses::from(trap));
                if *poses == Poses::default() {
                    return;
                }
            }
        }
    }
}

// Closures of nonempty start sets. A time exactly D ticks before the
// blackout cannot start a closed dwell. The terminal endpoint does count.
fn slots<'a>(s: &'a Scene, dark: &'a [(u16, u16)]) -> impl Iterator<Item = (u16, u16)> + 'a {
    let mut cursor = 0;
    dark.iter()
        .copied()
        .chain([(s.horizon, s.horizon)])
        .filter_map(move |(off, on)| {
            let a = cursor;
            cursor = on;
            if off - a > s.dwell || (off == on && off - a == s.dwell) {
                Some((a, off - s.dwell))
            } else {
                None
            }
        })
}

// None denotes malformed input, distinct from a valid empty answer.
pub fn solve(s: &Scene, dark: &[(u16, u16)]) -> Option<Poses> {
    let mut cursor = 0;
    for &(off, on) in dark {
        if off < cursor || on <= off || on > s.horizon {
            return None;
        }
        cursor = on;
    }
    let mut lit = slots(s, dark);
    let Some((first, mut before)) = lit.next() else {
        return Some(Poses::default());
    };
    let last = lit.last().map_or(before, |(_, b)| b);
    let Some(base) = inside(s, first, last + s.dwell) else {
        return Some(Poses::default());
    };
    let mut accepted = Poses::from(base);
    if before == last {
        return Some(accepted);
    }
    let mut moving = [Row::default(); MAX * 2];
    let mut n = 0;
    for (i, &(x, slit)) in s.slits[..s.count].iter().enumerate() {
        for k in 0..2 {
            let r = Row::project(s.board, i, x, slit, k);
            if r.speed != 0 {
                moving[n] = r;
                n += 1;
            }
        }
    }
    for (a, b) in slots(s, dark).skip(1) {
        exclude(s, &moving[..n], before, a, base, &mut accepted);
        if accepted == Poses::default() {
            break;
        }
        before = b;
    }
    Some(accepted)
}
