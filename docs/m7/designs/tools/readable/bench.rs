// Optional in-process arithmetic experiment. No timing is part of pass/fail.
use super::{blackout, direct, repair, solve, stream, watch, Panel, Scene, MAX};
use std::{fmt::Debug, hint::black_box, time::Instant};

fn corners(s: &Scene) -> Option<solve::Band> {
    assert!(s.valid());
    let mut result = None;
    for q in -127..=127 {
        if direct::guaranteed(s, q) {
            let row = result.get_or_insert((q, q));
            row.1 = q;
        }
    }
    result
}

// Stronger baseline than a two-dimensional material grid. Keep the exact
// geometric reduction and scan the first axis, taking the least possible
// widening on the second. Only feasible residual products need i64.
fn scan<const PERIOD: bool>(
    [a, b, k]: [i128; 3],
    [xmax, ymax]: [i128; 2],
    [p, q]: [i128; 2],
) -> Option<[i128; 2]> {
    if xmax < 0 || ymax < 0 || a * xmax + b * ymax < k {
        return None;
    }
    if k <= 0 {
        return Some([0, 0]);
    }
    let mut first = ((k - b * ymax).max(0) + a - 1) / a;
    let mut last = ((k - 1) / a).min(xmax);
    if PERIOD {
        // Shifting x by b/gcd(a,b) shifts the positive y requirement
        // down by a/gcd(a,b) exactly. Only the cheaper end period matters.
        let (mut u, mut v) = (a as i64, b as i64);
        while v != 0 {
            (u, v) = (v, u % v);
        }
        let period = b / i128::from(u);
        if p * b >= q * a {
            last = last.min(first + period - 1);
        } else {
            first = first.max(last + 1 - period);
        }
    }
    let axis = (k + a - 1) / a;
    let (a, b, k, p, q) = (a as i64, b as i64, k as i64, p as i64, q as i64);
    (first as i64..=last as i64)
        .map(|x| (x, (k - a * x + b - 1) / b))
        .chain((axis <= xmax).then_some((axis as i64, 0)))
        .min_by_key(|&(x, y)| (p * x + q * y, x))
        .map(|(x, y)| [i128::from(x), i128::from(y)])
}

fn prices() -> [repair::Edit; 2] {
    [
        repair::Edit {
            id: 2,
            cap: 16000,
            cost: 5,
        },
        repair::Edit {
            id: 4,
            cap: 16000,
            cost: 3,
        },
    ]
}

fn bank(name: &str) -> Vec<Scene> {
    let size = if name == "eight" { 4 } else { 16 };
    (0..size)
        .map(|j| {
            let mut s = watch();
            let delta = 2 * j - size + 1;
            s.slits[0].1.center[1] += delta;
            match name {
                "watch" => {}
                "closed" => s.slits[0].1.half[0] = 15,
                "miss" => s.slits[0].1.gear[1] = 72,
                "eight" => {
                    s.count = MAX;
                    s.board.center[0] -= 300;
                    s.board.velocity[0] = 10;
                    for i in 0..MAX {
                        s.slits[i] = (
                            2800 + 800 * i as u16,
                            Panel {
                                center: [1680, 2060 + delta],
                                half: [450, 640],
                                velocity: [-1, -2],
                                gear: [20, 30],
                            },
                        );
                    }
                }
                "wide" | "coprime" => {
                    s.horizon = 3600;
                    s.board.center[1] = -14000;
                    s.slits[0].1.center[1] = 10000 + delta;
                    s.slits[1].0 = 5200;
                    s.slits[1].1.center[1] = -2000;
                    if name == "coprime" {
                        s.slits[0].0 = 6181;
                        s.slits[1].0 = 8765;
                    }
                }
                _ => unreachable!(),
            }
            s
        })
        .collect()
}

type Arm<T> = (&'static str, usize, fn(&Scene) -> T);

fn compare<T: Debug + PartialEq, const N: usize>(task: &str, cases: &[Scene], arms: [Arm<T>; N]) {
    for s in cases {
        let expected = arms[0].2(s);
        for (_, _, f) in &arms[1..] {
            assert_eq!(expected, f(s));
        }
    }
    let mut observations = [[0.; 11]; N];
    for pass in 0..14 {
        for i in 0..N {
            let id = (pass + i) % N;
            let (_, repeats, f) = arms[id];
            let start = Instant::now();
            for _ in 0..repeats {
                for s in cases {
                    black_box(f(black_box(s)));
                }
            }
            let ns = start.elapsed().as_nanos() as f64;
            if pass >= 3 {
                observations[id][pass - 3] = ns / (cases.len() * repeats) as f64;
            }
        }
    }
    for (id, (label, repeats, _)) in arms.iter().enumerate() {
        let times = &mut observations[id];
        times.sort_by(f64::total_cmp);
        println!(
            "{task} {label} {} {:.2} {:.2} {:.2}",
            cases.len() * repeats,
            times[0],
            times[5],
            times[10]
        );
    }
}

pub fn run() {
    println!(
        "scene={} rows={} poses={}",
        std::mem::size_of::<Scene>(),
        solve::ROW_STORAGE,
        std::mem::size_of::<blackout::Poses>()
    );
    println!("input method queries min_ns median_ns max_ns");
    for name in ["watch", "miss", "closed", "eight"] {
        let cases = bank(name);
        let mut arms: [Arm<Option<solve::Band>>; 3] = [
            ("corners", 2, corners),
            ("stream", 128, stream::solve),
            ("pairs", 1024, solve),
        ];
        if name == "eight" {
            arms[0].1 = 1;
            arms[1].1 = 32;
            arms[2].1 = 256;
        }
        compare(name, &cases, arms);
    }
    for name in ["watch", "wide", "coprime"] {
        let cases = bank(name);
        compare(
            name,
            &cases,
            [
                ("scan", if name == "watch" { 256 } else { 4 }, |s| {
                    repair::optimize(s, (0, 0), prices(), scan::<false>)
                }),
                ("period", if name == "coprime" { 8 } else { 512 }, |s| {
                    repair::optimize(s, (0, 0), prices(), scan::<true>)
                }),
                ("euclid", 512, |s| repair::solve(s, (0, 0), prices())),
            ],
        );
    }
    let cases = bank("watch");
    compare(
        "watch",
        &cases,
        [("one_dark", 512, |s| blackout::solve(s, &[(31, 32)]))],
    );
    compare(
        "watch",
        &cases,
        [("one_view", 2048, |s| {
            direct::span(s, 47, &[0; MAX + 1]).map(|w| w.holds(s.dwell))
        })],
    );
}

#[cfg(test)]
#[test]
fn comparable_workloads() {
    for name in ["watch", "miss", "closed", "eight", "wide", "coprime"] {
        for s in bank(name) {
            let band = solve(&s);
            if name == "eight" {
                assert_eq!(band, Some((-127, 127)));
            }
            if matches!(name, "closed" | "miss") {
                assert_eq!(band, None);
            }
            assert_eq!(band, stream::solve(&s));
            let plan = repair::solve(&s, (0, 0), prices());
            assert_eq!(plan, repair::optimize(&s, (0, 0), prices(), scan::<false>));
            assert_eq!(plan, repair::optimize(&s, (0, 0), prices(), scan::<true>));
            if matches!(name, "wide" | "coprime") {
                assert!(plan.unwrap().cost > 10000);
            }
        }
    }
}
