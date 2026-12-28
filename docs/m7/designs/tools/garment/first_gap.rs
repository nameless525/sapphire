//! Independent control. Partition failed coverage by its first uncovered
//! cell, then by the layers whose intervals are entirely to its left.
use crate::{Layer, Sample, B, Q, UNIT};

struct Law {
    left: [u32; B + 1],
    right: [[u32; B]; B + 1],
}

impl Law {
    fn new(layer: &Layer, n: usize) -> Self {
        let mut left = [0; B + 1];
        let mut right = [[0; B]; B + 1];
        let q = u32::from(Q);
        let total = if matches!(layer, Layer::Single(..)) {
            q
        } else {
            q * q
        };
        for h in 0..n {
            let mut suffix = 0;
            for l in (0..=h).rev() {
                // right[k][j] counts only j < low <= high < k.
                right[h + 1][l] = right[h][l] + suffix;
                let mass = match layer {
                    Layer::Single(_, t) => {
                        let a = if l == 0 { 0 } else { t[l - 1] };
                        let b = if h + 1 == n { 0 } else { t[h + 1] };
                        u32::from(t[l].min(t[h]).saturating_sub(a.max(b)))
                    }
                    Layer::Pair(_, u, _, v) => {
                        let a = if l == 0 { 0 } else { u[l - 1] };
                        let b = if h + 1 == n { 0 } else { v[h + 1] };
                        u32::from(u[l] - a) * u32::from(v[h] - b)
                    }
                };
                suffix += mass;
            }
            left[h + 1] = left[h] + suffix;
        }
        // Empty intervals are always assigned left, exactly once.
        let empty = total - left[n];
        for count in &mut left[..=n] {
            *count += empty;
        }
        Self { left, right }
    }
}

fn partition<const D: usize>(mut f: [u128; D], laws: &[Law], j: usize, k: usize) -> [u128; D] {
    for (a, law) in laws.iter().enumerate() {
        let w = u128::from(law.right[k][j]);
        if w > 0 {
            for i in 0..D {
                if i & (1 << a) != 0 {
                    f[i] += w * f[i ^ (1 << a)];
                }
            }
        }
    }
    f
}

type Table = [[i128; B]; B];

fn solve<const D: usize>(n: usize, laws: &[Law], fixed: u32, scale: u128, table: &mut Table) {
    let all = D - 1;
    let mut initial = [[1u128; D]; B + 1];
    for (k, entries) in initial[..=n].iter_mut().enumerate() {
        for (i, entry) in entries.iter_mut().enumerate() {
            for (a, law) in laws.iter().enumerate() {
                if i & (1 << a) != 0 {
                    *entry *= u128::from(law.left[k]);
                }
            }
        }
    }
    for (l, row) in table[..n].iter_mut().enumerate() {
        let mut ok = initial[n][all];
        let mut g = [[0u128; D]; B];
        for k in l..n {
            if fixed & (1 << k) == 0 {
                // g[k][S] counts S covering [l,k) with all ends < k.
                let mut v = initial[k];
                for (j, &gj) in g[..k].iter().enumerate().skip(l) {
                    if fixed & (1 << j) == 0 {
                        let bad = partition(gj, laws, j, k);
                        for (x, y) in v.iter_mut().zip(bad) {
                            *x -= y;
                        }
                    }
                }
                // With no restriction on the ends, subtract first
                // failures at k from all successes through k-1.
                ok -= partition(v, laws, k, n)[all];
                g[k] = v;
            }
            row[k] += (ok * scale) as i128;
        }
    }
}

pub fn full(s: &Sample) -> Table {
    let n = s.buckets.len();
    let mut counts = [0u8; 8];
    for layer in &s.layers {
        match layer {
            Layer::Single(a, _) => counts[*a as usize] += 1,
            Layer::Pair(a, _, b, _) => {
                counts[*a as usize] += 1;
                counts[*b as usize] += 1;
            }
        }
    }
    let mut laws = Vec::new();
    for layer in &s.layers {
        match layer {
            Layer::Single(a, _) if counts[*a as usize] > 1 => (),
            _ => laws.push(Law::new(layer, n)),
        }
    }
    let scale = UNIT >> (8 * counts.iter().filter(|&&v| v != 0).count());
    let mut cases = vec![(0, scale)];
    for (axis, &count) in counts.iter().enumerate() {
        if count < 2 {
            continue;
        }
        // Condition every shared coordinate by direct unit-cell scans.
        let mut slabs = Vec::new();
        let mut previous = None;
        let mut last = 0;
        for x in 1..=Q {
            let mut mask = 0;
            for layer in &s.layers {
                if let Layer::Single(a, t) = layer {
                    if *a as usize == axis {
                        for (i, &value) in t[..n].iter().enumerate() {
                            if value >= x {
                                mask |= 1 << i;
                            }
                        }
                    }
                }
            }
            if let Some(old) = previous.filter(|&p| p != mask) {
                slabs.push((old, x - 1 - last));
                last = x - 1;
            }
            previous = Some(mask);
        }
        slabs.push((previous.unwrap(), Q - last));
        let mut expanded = Vec::with_capacity(slabs.len() * cases.len());
        for (fixed, weight) in cases {
            for &(cells, length) in &slabs {
                expanded.push((fixed | cells, weight * u128::from(length)));
            }
        }
        cases = expanded;
    }
    let mut table = [[0; B]; B];
    let sum = match laws.len() {
        0 => solve::<1>,
        1 => solve::<2>,
        2 => solve::<4>,
        3 => solve::<8>,
        4 => solve::<16>,
        _ => unreachable!(),
    };
    for (fixed, scale) in cases {
        sum(n, &laws, fixed, scale, &mut table);
    }
    table
}
