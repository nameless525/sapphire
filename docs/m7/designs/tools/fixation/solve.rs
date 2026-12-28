//! Private minimax preflight. One fixed rail, one disclosure and three
//! alternatives. No realized outcome is an input to the search.
use crate::rail::{Band, Refusal, Row, ONE, ZERO};

pub const FIRST: usize = 120;
pub const LAST: usize = 132;
pub const KNOTS: usize = LAST - FIRST + 1;
pub const S: usize = 65;
pub const MAX: i64 = 256;
pub const DRIFT: [i64; KNOTS] = [-6, -3, 0, 3, 6, 3, 0, -3, -6, -3, 0, 3, 6];
pub const SCALE: i64 = 1024;
const LIMIT: i64 = 120;
const SPEED: i64 = 6;
const WIDTH: i64 = 320; // 16 mm at 1/20 mm per unit
const LOW: i64 = -WIDTH / 2;
const STRIPS: [[i64; 2]; 2] = [[12, 17], [15, 20]]; // millimetres
pub const EDGES: usize = 24; // six fixed, then at most three times six
pub type Tape = [[i32; KNOTS]; 3]; // depth in 0.1 mm, dry / wet / cancel
pub type Path = [[u8; KNOTS]; 3]; // ordinals, including the repeated prefix

struct Cut {
    root: u128,
    split: [u128; 3],
    child: [u128; EDGES],
}

#[derive(Clone, Copy, Debug)]
pub struct Trial {
    pub n: usize,
    pub half_mm: i64,
    pub reveal: usize,     // inclusive last common knot, absolute tick
    pub onset: usize,      // first opaque instant, absolute tick
    pub guard: i64,        // added to each edge of the trim in eighths of a mm
    pub depth_guard: bool, // cover independent ±0.05 mm depth errors at the knots
}

impl Trial {
    pub fn nominal(n: usize, half_mm: i64) -> Self {
        Self {
            n,
            half_mm,
            reveal: 126,
            onset: 129,
            guard: 0,
            depth_guard: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Proof {
    // At the winning threshold, or at MAX for an impossible take.
    pub split: [u128; 3],
    pub root: u128,
    pub solution: Option<(i64, Path)>,
}

#[derive(Clone, Copy)]
pub struct Edge {
    pub depth: [i64; 2],
    pub base: [[u8; 2]; S],
}

impl Edge {
    fn successors(&self, k: usize, mut style: Band, child: u128) -> u128 {
        let [begin, end] = self.base[k].map(u16::from);
        intersect(&mut style, Band { begin, end });
        child & bits(style)
    }
}

pub struct Plan {
    pub n: usize,
    pub fork: usize,
    pub half: i64,
    pub inward: i64,
    step: i64,
    depth_guard: bool,
    pub terminal: [u128; 3],
    pub edges: [Edge; EDGES],
}

fn bits(band: Band) -> u128 {
    if band.begin >= band.end {
        0
    } else {
        (1u128 << band.end) - (1u128 << band.begin)
    }
}

fn ceil(x: i64, step: i64) -> i64 {
    -(-x).div_euclid(step)
}

fn intersect(row: &mut Band, other: Band) {
    row.begin = row.begin.max(other.begin);
    row.end = row.end.min(other.end);
}

impl Plan {
    pub fn new(tape: &Tape, trial: Trial) -> Result<Self, Refusal> {
        let Trial {
            n,
            half_mm,
            reveal,
            onset,
            guard,
            depth_guard,
        } = trial;
        if !matches!(n, 17 | 33 | 65)
            || !(20..=44).contains(&half_mm)
            || !(126..=LAST).contains(&reveal)
            || !(126..=LAST).contains(&onset)
            || !(0..=32).contains(&guard)
            || tape.iter().flatten().any(|d| !(1000..=12000).contains(d))
        {
            return Err(Refusal::Range);
        }
        let fork = reveal - FIRST;
        // Same ordinal alone cannot preserve the pupil channels at
        // different depths. The projected head and mark must still agree.
        // The original (unrounded) controls separate at 127.
        if (depth_guard && reveal > 126)
            || tape.iter().any(|line| line[..=fork] != tape[0][..=fork])
        {
            return Err(Refusal::Prefix);
        }
        let half = 20 * half_mm;
        let mut p = Plan {
            n,
            fork,
            half,
            inward: (SCALE * half + 3640) / 7280,
            step: WIDTH / (n as i64 - 1),
            depth_guard,
            terminal: [(1u128 << n) - 1; 3],
            edges: [Edge {
                depth: [0; 2],
                base: [[0; 2]; S],
            }; EDGES],
        };
        // The projected midpoint in 1/40 mm is eye + q, both in 1/20 mm.
        let [dry, wet] = STRIPS.map(|[a, b]| p.blocker(40 * a - 5 * guard, 40 * b + 5 * guard));
        let strips = [dry?, wet?];
        // Include a blocker first activated at the very last instant.
        // The survivors at a single knot can have a hole.
        for (branch, line) in tape.iter().enumerate() {
            let depth = 2 * i64::from(line[KNOTS - 1]) - i64::from(depth_guard);
            p.terminal[branch] &= bits(p.window(0, LIMIT * depth - SCALE * half, 1));
        }
        for (branch, strip) in strips.iter().enumerate() {
            for (k, &row) in strip.iter().enumerate().take(n) {
                // A stationary segment tests this point alone.
                if bits(row) & (1 << k) == 0 {
                    p.terminal[branch] &= !(1 << k);
                }
            }
        }
        for i in 0..KNOTS - 1 {
            let shared = i < fork;
            for (branch, line) in tape.iter().enumerate().take(if shared { 1 } else { 3 }) {
                let slot = p.slot(i, branch);
                let depth = [line[i], line[i + 1]].map(|d| 2 * i64::from(d));
                let active = if FIRST + i < onset || branch == 2 {
                    &strips[..0]
                } else if shared {
                    // Intersect alternatives BEFORE choosing the successor.
                    &strips[..]
                } else {
                    &strips[branch..=branch]
                };
                p.edges[slot] = p.prepare(depth, active);
            }
        }
        Ok(p)
    }

    pub fn q(&self, k: usize) -> i64 {
        LOW + self.step * k as i64
    }

    pub fn offsets(&self) -> &'static [i64] {
        if self.depth_guard {
            &[-1, 1]
        } else {
            &[0]
        }
    }

    pub fn slot(&self, i: usize, branch: usize) -> usize {
        if i < self.fork {
            i
        } else {
            i + 6 * branch
        }
    }

    // Solve |SCALE * q(k) * factor - center| <= radius.
    fn window(&self, center: i64, radius: i64, factor: i64) -> Band {
        let x = center - SCALE * LOW * factor;
        let a = SCALE * self.step * factor;
        let index = |v: i64| v.clamp(0, self.n as i64) as u16;
        Band {
            begin: index(ceil(x - radius, a)),
            end: index((x + radius).div_euclid(a) + 1),
        }
    }

    fn prepare(&self, depth: [i64; 2], active: &[[Band; S]]) -> Edge {
        // For the symmetric pair max(|x-a|, |x+a|) = |x| + |a|.
        // The derivative numerator is constant. Its denominator is depth².
        let [from, to] = depth.map(|v| {
            self.window(
                0,
                LIMIT * (v - i64::from(self.depth_guard)) - SCALE * self.half,
                1,
            )
        });
        let mut rows = [Band { begin: 0, end: 0 }; S];
        if from.begin < from.end {
            rows[usize::from(from.begin)..usize::from(from.end)].fill(to);
        }
        // Only opposite depth corners can bind speed in this profile.
        // See the monotonicity proof in the study.
        for &offset in self.offsets() {
            let (z, d) = (depth[0] + offset, depth[1] - offset);
            let cap = SPEED * z.min(d).pow(2) - SCALE * self.half * (z - d).abs();
            for k in from.begin..from.end {
                let k = usize::from(k);
                intersect(&mut rows[k], self.window(SCALE * self.q(k) * d, cap, z));
            }
        }
        for strip in active {
            for k in 0..self.n {
                intersect(&mut rows[k], strip[k]);
            }
        }
        Edge {
            depth,
            base: rows.map(|r| [r.begin as u8, r.end as u8]),
        }
    }

    fn blocker(&self, left: i64, right: i64) -> Result<[Band; S], Refusal> {
        let mut rows = [Band {
            begin: 0,
            end: self.n as u16,
        }; S];
        for eye in [-self.half, self.half] {
            let mut sides = [[Band {
                begin: 0,
                end: self.n as u16,
            }; S]; 2];
            for (side, (sign, edge)) in sides.iter_mut().zip([(-1, left), (1, right)]) {
                let c = sign * (LOW + eye - edge);
                let axis = [sign * self.step; 2];
                Row {
                    w: [c, 2 * c, c],
                    a: axis,
                    b: axis,
                    strict: true,
                }
                .clip(ZERO, ONE, &mut side[..self.n])?;
            }
            // For a whole-edge strip the starting ordinal fixes the
            // only possible side. Refuse an unsupported disjunction.
            for k in 0..self.n {
                let [a, b] = sides.each_ref().map(|side| side[k]);
                if a.begin < a.end && b.begin < b.end {
                    return Err(Refusal::Range);
                }
                intersect(&mut rows[k], if a.begin < a.end { a } else { b });
            }
        }
        Ok(rows)
    }

    // At fixed time every signed style test is affine in depth. Check
    // both bounding tracks to cover the entire uncertainty interval.
    fn style(&self, depth: [i64; 2], i: usize, delta: i64) -> [Band; S] {
        if !self.depth_guard {
            return self.style_at(depth, i, delta);
        }
        let mut rows = self.style_at(depth.map(|z| z - 1), i, delta);
        let other = self.style_at(depth.map(|z| z + 1), i, delta);
        for k in 0..self.n {
            intersect(&mut rows[k], other[k]);
        }
        rows
    }

    // A possible interior dip is confined to one corner when the
    // curvature is at most one column step.
    fn style_at(&self, depth: [i64; 2], i: usize, delta: i64) -> [Band; S] {
        let [z, d] = depth;
        let [u, v] = [DRIFT[i], DRIFT[i + 1]];
        let bend = (v - u) * (d - z);
        if bend.abs() > SCALE * self.step {
            return self.sweep(depth, i, delta);
        }
        let endpoint = |z: i64, u| {
            self.window(
                u * z,
                delta * z - (self.inward * z - SCALE * self.half).abs(),
                1,
            )
        };
        let (from, to) = (endpoint(z, u), endpoint(d, v));
        let mut rows = [Band { begin: 0, end: 0 }; S];
        if from.begin >= from.end || to.begin >= to.end {
            return rows;
        }
        rows[usize::from(from.begin)..usize::from(from.end)].fill(to);
        if bend != 0 {
            let sign = -bend.signum();
            let near = |b: Band| usize::from(if sign > 0 { b.begin } else { b.end - 1 });
            let (k, l) = (near(from), near(to));
            for eye in [-1, 1] {
                let slack = |q, z, u| {
                    delta * z + sign * (SCALE * (q - eye * self.half) - (u - eye * self.inward) * z)
                };
                let p: i64 = slack(self.q(k), z, u);
                let r: i64 = slack(self.q(l), d, v);
                let h = p + r - bend.abs();
                if h < 0 && h * h > 4 * p * r {
                    if sign > 0 {
                        rows[k].begin += 1;
                    } else {
                        rows[k].end -= 1;
                    }
                    break;
                }
            }
        }
        rows
    }

    // Full continuous fallback for arbitrary admitted depth changes.
    fn sweep(&self, [z, d]: [i64; 2], i: usize, delta: i64) -> [Band; S] {
        let mut rows = [Band {
            begin: 0,
            end: self.n as u16,
        }; S];
        for eye in [-1, 1] {
            for sign in [-1, 1] {
                let [c, e] =
                    [DRIFT[i], DRIFT[i + 1]].map(|u| delta - sign * (u - eye * self.inward));
                let b = sign * SCALE * (LOW - eye * self.half);
                let axis = [sign * SCALE * self.step; 2];
                Row {
                    w: [b + c * z, 2 * b + c * d + e * z, b + e * d],
                    a: axis,
                    b: axis,
                    strict: false,
                }
                .clip(ZERO, ONE, &mut rows[..self.n])
                .expect("validated coefficient bounds");
            }
        }
        rows
    }

    // Nearest viable ordinal to the authored central pupil request.
    // A gap in the live set needs at most two probes. Lower wins ties.
    fn best(&self, live: u128, desired: i64) -> usize {
        assert!(live != 0 && live >> self.n == 0);
        let pivot = ceil(desired - SCALE * LOW, SCALE * self.step).clamp(0, self.n as i64);
        let lower = (1u128 << pivot) - 1;
        let (a, b) = (live & lower, live & !lower);
        if a == 0 {
            return b.trailing_zeros() as usize;
        }
        let l = 127 - a.leading_zeros() as usize;
        if b == 0 {
            return l;
        }
        let r = b.trailing_zeros() as usize;
        if desired - SCALE * self.q(l) <= SCALE * self.q(r) - desired {
            l
        } else {
            r
        }
    }

    fn cut(&self, delta: i64) -> Cut {
        let mut next = [0; EDGES];
        let mut previous = |i: usize, branch, child| {
            if child == 0 {
                return 0u128;
            }
            let slot = self.slot(i, branch);
            next[slot] = child;
            let e = &self.edges[slot];
            let style = self.style(e.depth, i, delta);
            let mut out = 0;
            for (k, row) in style.into_iter().enumerate().take(self.n) {
                if e.successors(k, row, child) != 0 {
                    out |= 1 << k;
                }
            }
            out
        };
        let mut split = self.terminal;
        for (b, set) in split.iter_mut().enumerate() {
            for &offset in self.offsets() {
                let d = self.edges[self.slot(KNOTS - 2, b)].depth[1] + offset;
                *set &= bits(self.window(
                    DRIFT[KNOTS - 1] * d,
                    delta * d - (self.inward * d - SCALE * self.half).abs(),
                    1,
                ));
            }
            for i in (self.fork..KNOTS - 1).rev() {
                *set = previous(i, b, *set);
            }
        }
        let mut root = split[0] & split[1] & split[2];
        for i in (0..self.fork).rev() {
            root = previous(i, 0, root);
        }
        Cut {
            root,
            split,
            child: next,
        }
    }

    pub fn solve(&self) -> Proof {
        let (mut lo, mut hi) = (-1, MAX);
        let mut winning = self.cut(hi);
        if winning.root == 0 {
            return Proof {
                root: 0,
                split: winning.split,
                solution: None,
            };
        }
        while hi - lo > 1 {
            let d = (hi + lo) / 2;
            let probe = self.cut(d);
            if probe.root == 0 {
                lo = d;
            } else {
                hi = d;
                winning = probe;
            }
        }
        // Retain one viable child set per edge. Resolve the tie only
        // along the selected path once the optimum is known.
        let Cut { root, split, child } = winning;
        let first = self.best(root, DRIFT[0] * self.edges[0].depth[0]);
        let advance = |line: &mut [u8; KNOTS], i: usize, branch| {
            let slot = self.slot(i, branch);
            let e = &self.edges[slot];
            let k = usize::from(line[i]);
            let allowed = self.style(e.depth, i, hi)[k];
            let live = e.successors(k, allowed, child[slot]);
            line[i + 1] = self.best(live, DRIFT[i + 1] * e.depth[1]) as u8;
        };
        let mut common = [first as u8; KNOTS];
        for i in 0..self.fork {
            advance(&mut common, i, 0);
        }
        let mut path = [common; 3];
        for (branch, line) in path.iter_mut().enumerate() {
            for i in self.fork..KNOTS - 1 {
                advance(line, i, branch);
            }
        }
        Proof {
            root,
            split,
            solution: Some((hi, path)),
        }
    }
}

/// First excluded expansion on the midpoint plane in eighths of a mm.
pub fn open_bound(tape: &Tape, peak: i64, depth_guard: bool) -> Result<Option<i64>, Refusal> {
    if !(0..=MAX).contains(&peak) {
        return Err(Refusal::Range);
    }
    let passes = |guard| -> Result<bool, Refusal> {
        for half_mm in [24, 32, 40] {
            let t = Trial {
                guard,
                depth_guard,
                ..Trial::nominal(65, half_mm)
            };
            if Plan::new(tape, t)?.cut(peak).root == 0 {
                return Ok(false);
            }
        }
        Ok(true)
    };
    if !passes(0)? {
        return Ok(None);
    }
    // At 32 eighths the 64 mm dry strip covers every +Z eye ray.
    let (mut pass, mut fail) = (0, 32);
    while fail - pass > 1 {
        let mid = (fail + pass) / 2;
        if passes(mid)? {
            pass = mid;
        } else {
            fail = mid;
        }
    }
    Ok(Some(fail))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
