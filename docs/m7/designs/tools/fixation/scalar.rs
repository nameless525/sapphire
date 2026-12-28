//! Single-pass minimax control. Reuse the same hard geometry. Price only
//! successors that can improve the current best. No threshold search,
//! style corner pruning, monotone sweeps for style or ordinal bit probes.
use crate::solve::{Plan, Proof, DRIFT, EDGES, KNOTS, MAX, S, SCALE};

const FAIL: u16 = MAX as u16 + 1;
type Costs = [u16; S];

fn node(p: &Plan, i: usize, z: i64, k: usize) -> u16 {
    p.offsets()
        .iter()
        .map(|r| {
            let z = z + r;
            let miss =
                (SCALE * p.q(k) - DRIFT[i] * z).abs() + (SCALE * p.half - p.inward * z).abs();
            (miss + z - 1) / z
        })
        .max()
        .unwrap() as u16
}

// Both endpoint bills have been included. For each signed error polynomial
// require homogeneous copositivity on the nonnegative quadrant.
fn price(p: &Plan, i: usize, [z, d]: [i64; 2], k: usize, l: usize, mut cost: i64) -> i64 {
    for eye in [-1, 1] {
        let x = SCALE * (p.q(k) - eye * p.half);
        let y = SCALE * (p.q(l) - eye * p.half);
        let u = DRIFT[i] - eye * p.inward;
        let v = DRIFT[i + 1] - eye * p.inward;
        for &r in p.offsets() {
            let (z, d) = (z + r, d + r);
            let h = x + y - u * d - v * z;
            let sign = -h.signum();
            while h.abs() > cost * (z + d) {
                let a = cost * z + sign * (x - u * z);
                let b = cost * (z + d) + sign * h;
                let c = cost * d + sign * (y - v * d);
                if 4 * a * c >= b * b {
                    break;
                }
                cost += 1;
            }
        }
    }
    cost
}

pub fn solve(p: &Plan) -> Proof {
    let mut child = [[FAIL; S]; EDGES];
    let mut previous = |i: usize, branch, line: Costs| {
        let slot = p.slot(i, branch);
        let e = &p.edges[slot];
        child[slot] = line;
        let mut out = [FAIL; S];
        for (k, best) in out.iter_mut().take(p.n).enumerate() {
            let [a, b] = e.base[k].map(usize::from);
            if a >= b {
                continue;
            }
            let floor = node(p, i, e.depth[0], k);
            // Try the lowest child bill first. The lower bound usually
            // closes immediately. Only a failing interior can force a scan.
            let mut cheap = a;
            for l in a + 1..b {
                if line[cheap] <= floor {
                    break;
                }
                if line[l] < line[cheap] {
                    cheap = l;
                }
            }
            let bound = floor.max(line[cheap]);
            if bound == FAIL {
                continue;
            }
            let bill = |l| price(p, i, e.depth, k, l, i64::from(floor.max(line[l]))) as u16;
            *best = bill(cheap);
            if *best > bound {
                for l in a..b {
                    if line[l] < *best {
                        *best = (*best).min(bill(l));
                    }
                }
            }
        }
        out
    };
    let mut fork = [[FAIL; S]; 3];
    for (branch, line) in fork.iter_mut().enumerate() {
        let d = p.edges[p.slot(KNOTS - 2, branch)].depth[1];
        for (k, cost) in line.iter_mut().enumerate().take(p.n) {
            if p.terminal[branch] & (1 << k) != 0 {
                *cost = node(p, KNOTS - 1, d, k);
            }
        }
        for i in (p.fork..KNOTS - 1).rev() {
            *line = previous(i, branch, *line);
        }
    }
    let mut root = std::array::from_fn(|k| fork[0][k].max(fork[1][k]).max(fork[2][k]));
    for i in (0..p.fork).rev() {
        root = previous(i, 0, root);
    }
    let peak = (*root.iter().min().unwrap()).min(MAX as u16);
    let mask = |line: Costs| {
        line.iter()
            .enumerate()
            .fold(0, |set, (k, &cost)| set | (u128::from(cost <= peak) << k))
    };
    let mut proof = Proof {
        root: mask(root),
        split: fork.map(mask),
        solution: None,
    };
    if proof.root != 0 {
        let rank = |l: usize, i: usize, z: i64| ((SCALE * p.q(l) - DRIFT[i] * z).abs(), l);
        let first = (0..p.n)
            .filter(|&k| root[k] <= peak)
            .min_by_key(|&k| rank(k, 0, p.edges[0].depth[0]))
            .unwrap();
        let mut path = [[first as u8; KNOTS]; 3];
        for (branch, line) in path.iter_mut().enumerate() {
            for i in 0..KNOTS - 1 {
                let slot = p.slot(i, branch);
                let e = &p.edges[slot];
                let k = usize::from(line[i]);
                let [a, b] = e.base[k].map(usize::from);
                line[i + 1] = (a..b)
                    .filter(|&l| {
                        child[slot][l] <= peak
                            && price(p, i, e.depth, k, l, i64::from(peak)) == i64::from(peak)
                    })
                    .min_by_key(|&l| rank(l, i + 1, e.depth[1]))
                    .unwrap() as u8;
            }
        }
        proof.solution = Some((i64::from(peak), path));
    }
    proof
}
