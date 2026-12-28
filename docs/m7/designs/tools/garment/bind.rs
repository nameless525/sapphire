//! Maximize expected hidden triangles subject to a worst-case draw cap
//! and mandatory incumbent anchors. See proof.md for the equivalence.
use crate::{cover, moments, Actor, Check, Weights, B};
use std::ops::Add;

#[derive(Copy, Clone, Default, Debug, Eq, PartialEq, PartialOrd, Ord)]
struct Score {
    hits: u16,
    reward: u128,
}

impl Add for Score {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self {
            hits: self.hits + rhs.hits,
            reward: self.reward + rhs.reward,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan<'a> {
    pub actor: &'a Actor,
    pub anchors: Vec<u32>,
    pub reward: u128,
    pub available: u128,
    pub worst: usize,
    pub witness: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Prepared<'a> {
    actor: &'a Actor,
    pub weights: Vec<Weights>,
    pub states: u64,
}

#[derive(Clone, Copy)]
pub enum Method {
    Exact,
    Dense,
    Single,
    Greedy,
}

pub fn prepare(a: &Actor, law: moments::Law) -> Check<Prepared<'_>> {
    a.validate()?;
    let mut weights = Vec::with_capacity(a.rails.len());
    let mut states = 0;
    for r in &a.rails {
        let mut row = [[0; B]; B];
        for s in &r.samples {
            states += moments::add(s, &mut row, law)? as u64;
        }
        weights.push(row);
    }
    Ok(Prepared {
        actor: a,
        weights,
        states,
    })
}

type Location = (usize, usize); // rail, band
type Point = (Location, Location); // adjacent interior positions, or singleton
struct Term {
    lo: usize,
    hi: usize,
    value: Score,
}

struct Problem {
    anchors: Vec<u32>,
    points: Vec<Point>,
    terms: Vec<Term>,
    base: Score,
    required: u16,
    available: u128,
    k: usize,
}

fn mark(anchors: &mut [u32], (r, i): Location) {
    anchors[r] |= 1 << i;
}

fn chains(a: &Actor) -> Vec<Vec<Location>> {
    let mut chains = Vec::new();
    for (r, rail) in a.rails.iter().enumerate() {
        if rail.start {
            chains.push(Vec::new());
        }
        chains
            .last_mut()
            .unwrap()
            .extend((0..rail.samples[0].buckets.len()).map(|i| (r, i)));
    }
    chains
}

fn witness(a: &Actor, anchors: &[u32]) -> (usize, Vec<u32>) {
    let mut count = a.reserved;
    let mut masks = vec![0; a.rails.len()];
    for chain in chains(a) {
        count += 1;
        let mut i = 1;
        while i + 1 < chain.len() {
            let (r, b) = chain[i];
            if anchors[r] & (1 << b) != 0 {
                count += 1;
                masks[r] |= 1 << b;
                i += 2;
            } else {
                i += 1;
            }
        }
    }
    (count, masks)
}

impl Problem {
    fn build(a: &Actor, data: &Prepared, single: bool) -> Check<Self> {
        let paths = chains(a);
        let k = a
            .cap
            .checked_sub(a.reserved + paths.len())
            .ok_or("baseline draws")?;
        let mut p = Self {
            anchors: vec![0; a.rails.len()],
            points: Vec::new(),
            terms: Vec::new(),
            base: Score::default(),
            required: 0,
            available: 0,
            k,
        };
        for path in paths {
            let n = path.len();
            mark(&mut p.anchors, path[0]);
            mark(&mut p.anchors, path[n - 1]);
            let offset = p.points.len();
            let width = if single || n <= 3 { 1 } else { 2 };
            let last = n.saturating_sub(1 + width);
            for start in 1..=last {
                p.points.push((path[start], path[start + width - 1]));
            }
            let mut term = |l: usize, h: usize, value: Score| {
                p.required += value.hits;
                p.available += value.reward;
                if l == 0 || h == n - 1 {
                    p.base = p.base + value;
                } else {
                    // Columns are 1-based. The first legal domino starts
                    // one band before the component, except at the edge.
                    let lo = offset + (l + 1 - width).max(1);
                    let hi = offset + h.min(last);
                    p.terms.push(Term { lo, hi, value });
                }
            };
            for (x, &(r, i)) in path.iter().enumerate() {
                if a.rails[r].mandatory & (1 << i) != 0 {
                    term(x, x, Score { hits: 1, reward: 0 });
                }
                for (j, &reward) in data.weights[r][i].iter().enumerate().skip(i) {
                    if reward != 0 {
                        term(x, x + j - i, Score { hits: 0, reward });
                    }
                }
            }
        }
        p.k = k.min(p.points.len());
        Ok(p)
    }

    fn best<const SKIP: bool>(&self) -> (Vec<usize>, Score) {
        const WIDTH: usize = B + 1;
        const RING: usize = WIDTH + 1;
        let n = self.points.len();
        let k = self.k;
        if k == 0 {
            return (Vec::new(), self.base);
        }
        // Column j, slot d-1 accumulates intervals hit at j whose
        // left endpoint is strictly after the previous column j-d.
        // Terms were emitted in nondecreasing order of their first
        // column. Add them once when they open. Even a 32-bucket
        // component can touch at most 33 pair starts.
        let mut gains = vec![[Score::default(); WIDTH]; n.min(WIDTH)];
        let mut occupied = [0u64; WIDTH];
        let mut steps = [(0usize, Score::default()); WIDTH];
        let mut terms = self.terms.iter().peekable();
        let mut ring = vec![[Score::default(); RING]; k + 1];
        let mut trace = vec![0u8; (n + 1) * (k + 1)];
        for col in 0..n {
            let j = col + 1;
            while let Some(t) = terms.next_if(|t| t.lo == j) {
                for x in j..=t.hi {
                    let target = &mut gains[(x - 1) % WIDTH][x - j];
                    *target = *target + t.value;
                    if SKIP {
                        occupied[(x - 1) % WIDTH] |= 1 << (x - j);
                    }
                }
            }
            let gain = &mut gains[col % WIDTH];
            let width = j.min(WIDTH);
            // Between two gain changes, taking the latest prefix
            // dominates every earlier prefix. Equal scores carry the
            // same traceback because equal updates prefer skipping.
            let mut count = 0;
            if SKIP {
                let mut live = std::mem::take(&mut occupied[col % WIDTH]);
                let mut sum = Score::default();
                while live != 0 {
                    let slot = live.trailing_zeros() as usize;
                    live &= live - 1;
                    sum = sum + std::mem::take(&mut gain[slot]);
                    steps[count] = (slot + 1, sum);
                    count += 1;
                }
            } else {
                for d in 1..width {
                    gain[d] = gain[d] + gain[d - 1];
                }
            }
            for b in 1..=k {
                let mut best = ring[b][col % RING];
                let mut from = 0;
                let mut consider = |d: usize, add: Score| {
                    let v = ring[b - 1][(j - d) % RING] + add;
                    if v > best {
                        best = v;
                        from = d as u8;
                    }
                };
                if SKIP {
                    for &(d, add) in steps[..count].iter().rev() {
                        consider(d, add);
                    }
                } else {
                    for d in (1..=width).rev() {
                        consider(d, gain[d - 1]);
                    }
                }
                trace[b * (n + 1) + j] = from;
                ring[b][j % RING] = best;
            }
            if !SKIP {
                gain.fill(Score::default());
            }
        }
        assert!(terms.next().is_none());
        let (mut j, mut b) = (n, k);
        let mut selected = Vec::with_capacity(k);
        while j > 0 && b > 0 {
            let d = trace[b * (n + 1) + j];
            if d == 0 {
                j -= 1;
            } else {
                selected.push(j);
                j -= d as usize;
                b -= 1;
            }
        }
        (selected, self.base + ring[k][n % RING])
    }

    /// Recompute exact marginal scores each round. Tie by earlier point.
    fn greedy(&self) -> Vec<usize> {
        let mut terms: Vec<_> = self.terms.iter().collect();
        let mut selected = Vec::new();
        let mut delta = vec![0i128; self.points.len() + 2];
        for _ in 0..self.k {
            delta.fill(0);
            for t in &terms {
                delta[t.lo] += t.value.reward as i128;
                delta[t.hi + 1] -= t.value.reward as i128;
            }
            let (mut cur, mut best, mut point) = (0, 0, 0);
            for (j, &change) in delta.iter().enumerate() {
                cur += change;
                if cur > best {
                    best = cur;
                    point = j;
                }
            }
            if point == 0 {
                break;
            }
            selected.push(point);
            terms.retain(|t| !(t.lo..=t.hi).contains(&point));
        }
        selected
    }
}

pub fn solve<'a>(prepared: &Prepared<'a>, method: Method) -> Check<Plan<'a>> {
    let a = prepared.actor;
    let mut p = Problem::build(a, prepared, matches!(method, Method::Single))?;
    let (selected, target) = match method {
        Method::Greedy if p.required > 0 => return Err("greedy has no incumbent guarantee"),
        Method::Greedy => (p.greedy(), Score::default()),
        Method::Dense => p.best::<false>(),
        _ => p.best::<true>(),
    };
    for &x in &selected {
        let (l, r) = p.points[x - 1];
        mark(&mut p.anchors, l);
        mark(&mut p.anchors, r);
    }
    let mut reward = 0;
    for (r, row) in prepared.weights.iter().enumerate() {
        let mask = p.anchors[r];
        if mask & a.rails[r].mandatory != a.rails[r].mandatory {
            return Err("incumbent draws");
        }
        for (l, weights) in row.iter().enumerate() {
            for (h, &w) in weights.iter().enumerate().skip(l) {
                if mask & cover::interval(l, h) != 0 {
                    reward += w;
                }
            }
        }
    }
    if !matches!(method, Method::Greedy) {
        assert_eq!(
            target,
            Score {
                hits: p.required,
                reward
            }
        );
    }
    let (worst, witness) = witness(a, &p.anchors);
    assert!(worst <= a.cap);
    Ok(Plan {
        actor: a,
        anchors: p.anchors,
        reward,
        available: p.available,
        worst,
        witness,
    })
}

#[cfg(not(test))]
pub fn report_storage() {
    println!(
        "bytes prepared={} plan={} weights={} score={} point={} term={}",
        size_of::<Prepared<'_>>(),
        size_of::<Plan<'_>>(),
        size_of::<Weights>(),
        size_of::<Score>(),
        size_of::<Point>(),
        size_of::<Term>()
    );
}
