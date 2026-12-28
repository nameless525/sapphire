use super::*;
use crate::{released, scalar, trials};

fn compare(tape: &Tape, t: Trial) -> bool {
    let p = Plan::new(tape, t).unwrap();
    let result = p.solve();
    assert_eq!(result, scalar::solve(&p), "{t:?}");
    if let Some((peak, path)) = result.solution {
        if peak > 0 {
            assert_eq!(p.cut(peak - 1).root, 0);
        }
        for branch in path {
            assert_eq!(branch[..=p.fork], path[0][..=p.fork]);
            assert!(branch.iter().all(|&k| usize::from(k) < t.n));
        }
        true
    } else {
        assert_eq!(result.root, 0);
        false
    }
}

#[test]
fn all_takes_and_cutoffs() {
    let (tape, _) = released();
    for t in trials() {
        compare(&tape, t);
    }
    let t = Trial::nominal(65, 32);
    let proof = Plan::new(&tape, t).unwrap().solve();
    let (peak, path) = proof.solution.unwrap();
    assert_eq!((peak, path.map(|p| p[9])), (13, [41, 23, 28]));
    for (reveal, feasible) in [(126, true), (127, true), (128, false), (129, false)] {
        assert_eq!(compare(&tape, Trial { reveal, ..t }), feasible);
    }
    let short = Plan::new(&tape, Trial { onset: 127, ..t }).unwrap().solve();
    assert_eq!(short.solution, None);
    assert!(short.split.iter().all(|&m| m != 0));
    assert_eq!(short.split[0] & short.split[1], 0);
    assert_eq!(short.split[0].trailing_zeros(), 33);
    assert_eq!(short.split[1], (1 << 32) - 1);
}

#[test]
fn terminal_holes_and_unreleased_trim() {
    let tape = [[3640; KNOTS]; 3];
    let end = Trial {
        reveal: 132,
        onset: 132,
        ..Trial::nominal(65, 30)
    };
    let p = Plan::new(&tape, end).unwrap();
    // Dry leaves q < -6 mm or q > 4 mm. Touching either edge fails.
    assert_eq!(
        p.terminal[0],
        ((1u128 << 8) - 1) | ((1u128 << 65) - (1u128 << 49))
    );
    assert!(compare(&tape, end));
    assert!(!compare(&tape, Trial { half_mm: 32, ..end }));
    let early = Trial {
        half_mm: 24,
        reveal: 130,
        onset: 126,
        ..end
    };
    let plan = Plan::new(&tape, early).unwrap();
    let (_, path) = plan.solve().solution.unwrap();
    for k in &path[0][6..=10] {
        assert!(plan.q(usize::from(*k)) < 0);
    }
    // No common continuation after both strips become active.
    assert!(!compare(
        &tape,
        Trial {
            half_mm: 32,
            ..early
        }
    ));
}

#[test]
fn corner_and_general_sweeps() {
    let t = Trial::nominal(65, 29);
    let p = Plan::new(&[[3640; KNOTS]; 3], t).unwrap();
    let depth = [19418, 19494];
    let k = 38;
    let l = 49;
    // For the +Z eye the homogeneous upper slacks are 78, -114, 36.
    // The midpoint just passes. At t=3/5 the slack is -48/25.
    let [a, b] = p.prepare(depth, &[]).base[k];
    assert!((a..b).contains(&l));
    assert_eq!(p.style(depth, 1, 56)[k].end, 49);
    assert!(p.style(depth, 1, 57)[k].end > 49);
    for n in [17, 33, 65] {
        let p = Plan::new(&[[3640; KNOTS]; 3], Trial { n, ..t }).unwrap();
        for z in [
            depth,
            [19494, 19418],
            [2000, 2000],
            [24000, 2000],
            [24000, 24000],
            [4000, 12000],
            [22900, 24000],
        ] {
            for i in [0, 1, 4, 7] {
                for d in [0, 1, 12, 56, 57, 80, 120, MAX] {
                    let got = p.style(z, i, d).map(bits);
                    let want = p.sweep(z, i, d).map(bits);
                    assert_eq!(got[..n], want[..n], "{z:?} {i} {d}");
                }
            }
        }
    }
}

#[test]
fn depth_perturbations() {
    let (tape, raw) = released();
    assert_eq!(raw[1][12], 367039753);
    let t = Trial {
        depth_guard: true,
        ..Trial::nominal(65, 32)
    };
    let guarded = Plan::new(&tape, t).unwrap().solve();
    assert_eq!(guarded.solution.unwrap().0, 14);
    assert_eq!(
        Plan::new(&tape, Trial { reveal: 127, ..t }).err(),
        Some(Refusal::Prefix)
    );
    assert_eq!(open_bound(&tape, 13, false), Ok(Some(1)));
    assert_eq!(open_bound(&tape, 13, true), Ok(None));
    for half_mm in [20, 32, 44] {
        let p = Plan::new(&tape, Trial { half_mm, ..t }).unwrap();
        for depth in [
            [2000, 2000],
            [4000, 4098],
            [7300, 7312],
            [24000, 22298],
            [24000, 24000],
        ] {
            let edge = p.prepare(depth, &[]);
            for k in 0..p.n {
                let [a, b] = edge.base[k].map(usize::from);
                for l in 0..p.n {
                    let mut valid = true;
                    for eye in [-p.half, p.half] {
                        let x = SCALE * (p.q(k) - eye);
                        let y = SCALE * (p.q(l) - eye);
                        for z in depth[0] - 1..=depth[0] + 1 {
                            for d in depth[1] - 1..=depth[1] + 1 {
                                valid &= x.abs() <= LIMIT * z
                                    && y.abs() <= LIMIT * d
                                    && (x * d - y * z).abs() <= SPEED * z.min(d).pow(2);
                            }
                        }
                    }
                    assert_eq!(valid, (a..b).contains(&l));
                }
            }
        }
    }
}

#[test]
fn ordinal_ties_and_holes() {
    for n in [17, 33, 65] {
        let p = Plan::new(&[[3640; KNOTS]; 3], Trial::nominal(n, 32)).unwrap();
        for a in 0..n {
            for b in a..n {
                let live = (1 << a) | (1 << b);
                let mid = (p.q(a) + p.q(b)) * SCALE / 2;
                assert_eq!(p.best(live, mid), a);
                assert_eq!(p.best(live, mid + 1), b);
                assert_eq!(p.best(live, -500000), a);
                assert_eq!(p.best(live, 500000), b);
            }
        }
    }
}

#[test]
fn mixed_minimax() {
    let mut state = 3627u32;
    let mut roll = |n: u32| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) % n
    };
    let mut yes = 0;
    for j in 0..192 {
        let t = Trial {
            n: [17, 33, 65][j % 3],
            half_mm: 20 + i64::from(roll(25)),
            onset: 126 + roll(7) as usize,
            reveal: if j % 2 == 0 {
                126
            } else {
                126 + roll(7) as usize
            },
            guard: i64::from(roll(33)),
            depth_guard: j % 2 == 0,
        };
        let center = 3500 + roll(8101) as i32;
        let mut tape = [[0; KNOTS]; 3];
        for b in 0..3 {
            for i in 0..KNOTS {
                tape[b][i] = if b > 0 && FIRST + i <= t.reveal {
                    tape[0][i]
                } else if j % 4 == 0 {
                    1000 + roll(11001) as i32
                } else {
                    center - 400 + roll(801) as i32
                };
            }
        }
        yes += usize::from(compare(&tape, t));
    }
    assert!(yes > 20 && yes < 150);
}

#[test]
fn refuse_without_a_plan() {
    let (tape, _) = released();
    let t = Trial::nominal(65, 32);
    for bad in [
        Trial { n: 0, ..t },
        Trial { n: 64, ..t },
        Trial { n: usize::MAX, ..t },
        Trial {
            half_mm: i64::MIN,
            ..t
        },
        Trial { half_mm: 45, ..t },
        Trial { reveal: 125, ..t },
        Trial {
            reveal: usize::MAX,
            ..t
        },
        Trial { onset: 125, ..t },
        Trial { onset: 133, ..t },
        Trial { guard: -1, ..t },
        Trial {
            guard: i64::MAX,
            ..t
        },
    ] {
        assert_eq!(Plan::new(&tape, bad).err(), Some(Refusal::Range));
    }
    for bad in [i32::MIN, 0, 999, 12001, i32::MAX] {
        let mut altered = tape;
        altered[2][12] = bad;
        assert_eq!(Plan::new(&altered, t).err(), Some(Refusal::Range));
    }
    for d in [i64::MIN, MAX + 1, i64::MAX] {
        assert_eq!(open_bound(&tape, d, false), Err(Refusal::Range));
    }
    let mut stale = tape;
    stale[1][6] += 1;
    assert_eq!(Plan::new(&stale, t).err(), Some(Refusal::Prefix));
    assert_eq!(
        Plan::new(&tape, Trial { reveal: 130, ..t }).err(),
        Some(Refusal::Prefix)
    );
}
