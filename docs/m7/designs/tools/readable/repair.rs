// Accessible aperture design. Widen two selected half-extents in integer
// millimetres, charging an explicit cost for each. Keep every requested
// control feasible throughout the specified tolerance box.
use super::{constraints, Band, Scene, BASE};

#[derive(Clone, Copy, Debug)]
pub struct Edit {
    pub id: usize, // 1-based, Y then Z for each aperture
    pub cap: u16,  // maximum extra half-extent
    pub cost: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Repair {
    pub extra: [u16; 2],
    pub cost: u64,
}

pub fn valid(s: &Scene, (lo, hi): Band, edits: [Edit; 2]) -> bool {
    s.valid()
        && lo != -128
        && lo <= hi
        && edits[0].id != edits[1].id
        && edits.iter().all(|e| {
            if e.id == 0 || e.id > 2 * s.count || e.cost == 0 {
                return false;
            }
            let half = s.slits[(e.id - 1) / 2].1.half[(e.id - 1) % 2];
            i32::from(half) + i32::from(e.cap) <= i32::from(i16::MAX)
        })
}

// First x minimizing p*x + q*floor((a*x+b)/m) on 0..=n.
// Remove affine parts. Between consecutive jumps inspect only the cheaper
// endpoint. Their indices form another floor sequence with smaller divisor.
fn argmin(n: i128, p: i128, q: i128, a: i128, b: i128, m: i128) -> i128 {
    let p = p + q * (a / m);
    let a = a % m;
    let b = b.rem_euclid(m);
    // Adjacent differences are p and p+q after normalization.
    if p >= 0 && p + q >= 0 {
        return 0;
    }
    if p < 0 && p + q < 0 {
        return n;
    }
    let jumps = (a * n + b) / m;
    let edge = if p < 0 { n } else { 0 };
    if jumps == 0 {
        return edge;
    }
    // First x of run k+1 for p>=0, last of run k otherwise.
    let offset = m - b - 1 + if p < 0 { 0 } else { a };
    let run = argmin(jumps - 1, q, p, m, offset, a);
    let candidate = (m * run + offset) / a;
    let key = |x| (p * x + q * ((a * x + b) / m), x);
    key(edge).min(key(candidate)).1
}

fn ceil(n: i128, d: i128) -> i128 {
    -(-n).div_euclid(d)
}

// Minimize weighted widening with one coupled inequality A*x+B*y >= k.
// Ties favor the smaller change on the first requested axis.
fn cover([a, b, k]: [i128; 3], [xmax, ymax]: [i128; 2], [p, q]: [i128; 2]) -> Option<[i128; 2]> {
    if xmax < 0 || ymax < 0 || a * xmax + b * ymax < k {
        return None;
    }
    if k <= 0 {
        return Some([0, 0]);
    }
    let first = ceil(k - b * ymax, a).max(0);
    let last = ((k - 1) / a).min(xmax);
    let mut best = None;
    if first <= last {
        let x = first + argmin(last - first, p, -q, a, a * first - k, b);
        let y = ceil(k - a * x, b);
        best = Some((p * x + q * y, x, y));
    }
    let x = ceil(k, a);
    if x <= xmax {
        let no_second = (p * x, x, 0);
        best = Some(best.map_or(no_second, |row| row.min(no_second)));
    }
    best.map(|(_, x, y)| [x, y])
}

pub fn solve(s: &Scene, range: Band, edits: [Edit; 2]) -> Option<Repair> {
    optimize(s, range, edits, cover)
}

pub fn optimize(
    s: &Scene,
    range: Band,
    edits: [Edit; 2],
    finish: impl FnOnce([i128; 3], [i128; 2], [i128; 2]) -> Option<[i128; 2]>,
) -> Option<Repair> {
    assert!(valid(s, range, edits));
    let ends = [s.shift(range.0), s.shift(range.1)];
    let mut min = [0, 0];
    let mut joint = [0, 0, 0];
    let ok = constraints(s, 0, s.horizon, |c, i, j| {
        let demand = ends.map(|z| (127 * i128::from(c.a) + i128::from(c.b * z)).abs());
        let deficit = 127 * (i128::from(c.rate) * i128::from(s.dwell) - i128::from(c.width))
            + demand[0].max(demand[1]);
        if deficit < 0 {
            return true;
        }
        let need = deficit / (127 * i128::from(BASE)) + 1;
        let rates = edits.map(|e| {
            i128::from(i.id == e.id) * i128::from(j.speed)
                + i128::from(j.id == e.id) * i128::from(i.speed)
        });
        match rates {
            [0, 0] => return false,
            [a, 0] => min[0] = min[0].max(ceil(need, a)),
            [0, b] => min[1] = min[1].max(ceil(need, b)),
            [a, b] => joint = [a, b, need], // one unordered pair
        }
        true
    });
    if !ok {
        return None;
    }
    let [a, b, k] = joint;
    let rem = [
        i128::from(edits[0].cap) - min[0],
        i128::from(edits[1].cap) - min[1],
    ];
    let costs = edits.map(|e| i128::from(e.cost));
    let [dx, dy] = finish([a, b, k - a * min[0] - b * min[1]], rem, costs)?;
    let (x, y) = (min[0] + dx, min[1] + dy);
    Some(Repair {
        extra: [x as u16, y as u16],
        cost: (x * costs[0] + y * costs[1]) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_small_price_and_step() {
        for a in 1..=8 {
            for b in 1..=8 {
                for k in -1..=8 * (a + b) + 1 {
                    for p in 1..=6 {
                        for q in 1..=6 {
                            let best = (0..=8)
                                .flat_map(|x| (0..=8).map(move |y| (p * x + q * y, x, y)))
                                .filter(|&(_, x, y)| a * x + b * y >= k)
                                .min()
                                .map(|(_, x, y)| [x, y]);
                            assert_eq!(cover([a, b, k], [8, 8], [p, q]), best);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wide_fibonacci_prices() {
        for (a, b) in [(1, 524287999), (433494437, 267914296), (524287999, 1)] {
            for (p, q) in [(1, 65535), (65535, 1), (46368, 28657), (65535, 65535)] {
                let k = (a + b) * 15771 + 3;
                let best = (0..=32766)
                    .map(|x| (x, ceil(k - a * x, b).max(0)))
                    .filter(|&(_, y)| y <= 32766)
                    .min_by_key(|&(x, y)| (p * x + q * y, x))
                    .map(|(x, y)| [x, y]);
                assert_eq!(cover([a, b, k], [32766, 32766], [p, q]), best);
            }
        }
    }
}
