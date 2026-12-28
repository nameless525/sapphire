//! Compute the mass of every maximal safe bucket component. Integer volumes
//! count continuous boxes in units of 256^-8, including unused coordinates.
use crate::{cover, Check, Cuts, Layer, Sample, Weights, B, Q, UNIT};

pub fn unimodal(t: &[u16]) -> bool {
    let peak = peak(t);
    t[..=peak].is_sorted() && t[peak..].windows(2).all(|w| w[0] >= w[1])
}
fn peak(t: &[u16]) -> usize {
    let v = t.iter().max().unwrap();
    t.iter().position(|x| x == v).unwrap()
}

type Events = Vec<(u32, u128)>;

// Each slab gives one constant mask. An endpoint alone has zero volume.
fn slabs(t: &Cuts) -> Events {
    let mut sorted = [0u32; B];
    let mut mask = 0;
    for (i, &v) in t.iter().enumerate() {
        sorted[i] = (u32::from(v) << 8) | i as u32;
        mask |= u32::from(v != 0) << i;
    }
    sorted.sort_unstable();
    let mut out = Vec::with_capacity(B + 1);
    let mut prev = 0;
    for entry in sorted {
        let high = (entry >> 8) as u16;
        if prev < high {
            out.push((mask, u128::from(high - prev)));
            prev = high;
        }
        mask &= !(1 << (entry & 255));
    }
    if prev < Q {
        out.push((0, u128::from(Q - prev)));
    }
    out
}

fn visit(rows: &[Events], mask: u32, mass: u128, f: &mut impl FnMut(u32, u128)) {
    if let Some((first, rest)) = rows.split_first() {
        for &(cells, w) in first {
            visit(rest, mask | cells, mass * w, f);
        }
    } else {
        f(mask, mass);
    }
}

struct Profile<'a> {
    singles: Vec<Cuts>,
    pairs: Vec<(&'a Cuts, &'a Cuts)>,
    scale: u128,
}

impl<'a> Profile<'a> {
    fn new(s: &'a Sample) -> Self {
        let mut combined = [[0; B]; 8];
        let mut pairs = Vec::new();
        for layer in &s.layers {
            match layer {
                Layer::Single(a, t) => {
                    for (c, v) in combined[*a as usize].iter_mut().zip(t) {
                        *c = (*c).max(*v);
                    }
                }
                Layer::Pair(_, u, _, v) => pairs.push((u, v)),
            }
        }
        let singles: Vec<_> = combined.into_iter().filter(|t| *t != [0; B]).collect();
        let scale = UNIT >> (8 * (singles.len() + 2 * pairs.len()));
        Self {
            singles,
            pairs,
            scale,
        }
    }
}

fn merge(x: &Events, y: &Events, combine: impl Fn(u32, u32) -> u32) -> Events {
    let mut raw = Vec::with_capacity(x.len() * y.len());
    for &(l, w) in x {
        for &(r, v) in y {
            raw.push((combine(l, r), w * v));
        }
    }
    raw.sort_unstable_by_key(|p| p.0);
    raw.dedup_by(|later, earlier| {
        if later.0 == earlier.0 {
            earlier.1 += later.1;
            true
        } else {
            false
        }
    });
    raw
}

// Product control. Coalesce both identical x,y intersections and
// identical unions of the two smallest signature lists at each step.
fn product(s: &Sample, out: &mut Weights) -> Check<usize> {
    let profile = Profile::new(s);
    let mut rows: Vec<_> = profile.singles.iter().map(slabs).collect();
    for (a, b) in profile.pairs {
        rows.push(merge(&slabs(a), &slabs(b), |l, r| l & r));
    }
    while rows.len() > 2 {
        rows.sort_unstable_by_key(Vec::len);
        let y = rows.remove(1);
        let x = rows.remove(0);
        rows.push(merge(&x, &y, |l, r| l | r));
    }
    let mut count = 1;
    for row in &rows {
        if count > (1 << 24) / row.len() {
            return Err("product control limit");
        }
        count *= row.len();
    }
    let bounds = cover::Bounds::new(s);
    visit(&rows, 0, profile.scale, &mut |cells, mass| {
        cover::runs(bounds.safe(cells), |l, h| out[l][h] += mass);
    });
    Ok(count)
}

#[derive(Copy, Clone, Default)]
struct Edge {
    single: u64,    // <= 256^4
    twin: [u32; 4], // <= 256^2
}

impl Edge {
    // For each still-unassigned twin, choose its contribution on this
    // gap or leave it for a later gap. One update per missing bit.
    #[inline]
    fn send<const D: usize>(&self, mut v: [i128; D]) -> [i128; D] {
        let mut bit = 1;
        while bit < D {
            let factor = self.twin[bit.trailing_zeros() as usize];
            if factor != 0 {
                for j in 0..D {
                    if j & bit == 0 {
                        v[j | bit] += v[j] * i128::from(factor);
                    }
                }
            }
            bit *= 2;
        }
        for value in &mut v {
            *value *= i128::from(self.single);
        }
        v
    }
}

type Table = [[i128; B]; B];

/// Gap i→j has i,j in 0..=n+1. Real cells use 1-based ordinals here.
/// For each unimodal coordinate only the gap bracketing its peak matters.
fn gaps(n: usize, profile: &Profile<'_>) -> Vec<Edge> {
    let mut edges = Vec::with_capacity((n + 1) * (n + 2) / 2);
    let peaks: Vec<_> = profile.singles.iter().map(|t| peak(&t[..n]) + 1).collect();
    for j in 1..=n + 1 {
        for i in 0..j {
            let mut e = Edge {
                single: 1,
                ..Edge::default()
            };
            for (t, &p) in profile.singles.iter().zip(&peaks) {
                if i < p && p <= j {
                    let left = if i == 0 { 0 } else { t[i - 1] };
                    let right = if j > n { 0 } else { t[j - 1] };
                    e.single *= u64::from(Q - left.max(right));
                }
            }
            for (a, &(u, v)) in profile.pairs.iter().enumerate() {
                let left = if i == 0 { 0 } else { u[i - 1] };
                let (right, top) = if j > n { (Q, 0) } else { (u[j - 1], v[j - 1]) };
                e.twin[a] = u32::from(right - left) * u32::from(Q - top);
            }
            edges.push(e);
        }
    }
    edges
}

// Sum signed nonempty subsets by first and last uncovered cell. Summing
// over every subset separately would require up to 2^32 terms per row.
fn endpoints<const D: usize>(n: usize, edges: &[Edge], skip: u32, scale: i128, out: &mut Table) {
    let edge = |p: usize, q: usize| edges[q * (q - 1) / 2 + p];
    let mut src = [0i128; D];
    src[0] = -scale;
    for (i, dest) in out[..n].iter_mut().enumerate() {
        if (skip >> i) & 1 != 0 {
            continue;
        }
        let mut h = [[0i128; D]; B];
        h[i] = edge(0, i + 1).send(src);
        for j in i..n {
            if (skip >> j) & 1 != 0 {
                continue;
            }
            if j != i {
                let mut v = [0i128; D];
                for (k, &prior) in h[..j].iter().enumerate().skip(i) {
                    let e = edge(k + 1, j + 1);
                    if e.single != 0 && prior != [0; D] {
                        for (a, value) in v.iter_mut().zip(e.send(prior)) {
                            *a -= value;
                        }
                    }
                }
                h[j] = v;
            }
            dest[j] += edge(j + 1, n + 1).send(h[j])[D - 1];
        }
    }
}

fn full(s: &Sample) -> Table {
    let mut profile = Profile::new(s);
    let n = s.buckets.len();
    let mut split = Vec::new();
    profile.singles.retain(|t| {
        if unimodal(&t[..n]) {
            true
        } else {
            // Multiple layers share an axis and have different peaks.
            split.push(slabs(t));
            false
        }
    });
    let edges = gaps(n, &profile);
    let mut table = [[0; B]; B];
    visit(&split, 0, profile.scale, &mut |skip, weight| {
        let solve = match profile.pairs.len() {
            0 => endpoints::<1>,
            1 => endpoints::<2>,
            2 => endpoints::<4>,
            3 => endpoints::<8>,
            4 => endpoints::<16>,
            _ => unreachable!(),
        };
        solve(n, &edges, skip, weight as i128, &mut table);
    });
    // Include the empty subset exactly once, then sum the triangular
    // rectangle of endpoints contained in each interval.
    let mut below = [UNIT as i128; B];
    for (l, cells) in table[..n].iter_mut().enumerate().rev() {
        let mut row = 0;
        for (value, base) in cells[l..n].iter_mut().zip(&mut below[l..n]) {
            row += *value;
            *base += row;
            *value = *base;
        }
    }
    table
}

fn analytic(s: &Sample, out: &mut Weights, cells: &Table) {
    let mut buckets = [[0; B]; B];
    let n = s.buckets.len();
    for (i, row) in buckets[..n].iter_mut().enumerate() {
        let (mut lo, mut hi) = (i, i);
        for (j, b) in s.buckets.iter().enumerate().skip(i) {
            let Some((l, r)) = b.extent else { break };
            lo = lo.min(l as usize);
            hi = hi.max(r as usize);
            row[j] = cells[lo][hi];
        }
    }
    // Remove both possible one-bucket extensions, restoring their overlap.
    for (i, dest) in out[..n].iter_mut().enumerate() {
        for (j, cell) in dest[..n].iter_mut().enumerate().skip(i) {
            let mut p = buckets[i][j];
            if i > 0 {
                p -= buckets[i - 1][j];
            }
            if j + 1 < n {
                p -= buckets[i][j + 1];
                if i > 0 {
                    p += buckets[i - 1][j + 1];
                }
            }
            *cell = u128::try_from(p).expect("component volume");
        }
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Law {
    Peaks,
    Product,
    FirstGap,
    Adaptive,
}

/// A work estimate, independent of timing. The product of axis slab
/// counts bounds all directly enumerated leaves before duplicate removal.
/// Compare that with potential predecessor and terminal transfers.
pub fn choose(s: &Sample) -> Law {
    let n = s.buckets.len();
    let mut axes = [[0u64; 4]; 8];
    let mut uses = [0; 8];
    let mut paired = 0;
    let mut observe = |a: u8, t: &Cuts| {
        uses[a as usize] += 1;
        for &x in &t[..n] {
            if x > 0 && x < Q {
                axes[a as usize][usize::from(x / 64)] |= 1 << (x % 64);
            }
        }
    };
    for layer in &s.layers {
        match layer {
            Layer::Single(a, t) => observe(*a, t),
            Layer::Pair(a, u, b, v) => {
                paired += 1;
                observe(*a, u);
                observe(*b, v);
            }
        }
    }
    let mut boxes = 1u128;
    let mut shared = 1u128;
    for (axis, count) in axes.iter().zip(uses) {
        let slabs = u128::from(1 + axis.iter().map(|v| v.count_ones()).sum::<u32>());
        boxes *= slabs;
        if count > 1 {
            shared *= slabs;
        }
    }
    let transfers = n * (n + 1) * (n + 2) / 6;
    let estimate = (transfers * (paired + 1) * (1 << paired)) as u128 * shared;
    if boxes <= estimate.min(1 << 24) {
        Law::Product
    } else {
        Law::Peaks
    }
}

/// A weight is the exact expected number of triangles in the component
/// times the sample's exposure weight and the common denominator UNIT.
pub fn add(s: &Sample, weights: &mut Weights, law: Law) -> Check<usize> {
    let law = if law == Law::Adaptive { choose(s) } else { law };
    let mut masses = [[0; B]; B];
    let count = if law == Law::Product {
        product(s, &mut masses)?
    } else {
        let cells = if law == Law::Peaks {
            full(s)
        } else {
            crate::first_gap::full(s)
        };
        analytic(s, &mut masses, &cells);
        0
    };
    for (l, row) in weights[..s.buckets.len()].iter_mut().enumerate() {
        let mut sum = 0u128;
        for (r, b) in s.buckets.iter().enumerate().skip(l) {
            sum += u128::from(b.triangles);
            row[r] += sum * masses[l][r] * u128::from(s.weight);
        }
    }
    Ok(count)
}
