//! Run only with --bench. The unit tests execute comparison checks only.
use crate::{
    bind::{self, Method},
    cases,
    moments::Law,
    Actor, Q,
};
use std::{hint::black_box, time::Instant};

fn orders(n: usize) -> Vec<Vec<usize>> {
    fn extend(all: &mut Vec<Vec<usize>>, row: &mut Vec<usize>, n: usize) {
        if row.len() == n {
            all.push(row.clone());
        } else {
            for next in 0..n {
                if !row.contains(&next) {
                    row.push(next);
                    extend(all, row, n);
                    row.pop();
                }
            }
        }
    }
    let mut rows = Vec::new();
    extend(&mut rows, &mut Vec::new(), n);
    rows
}

fn batches(task: &str, name: &str, iterations: usize, arms: usize, mut run: impl FnMut(usize)) {
    let orders = orders(arms);
    for arm in 0..arms {
        run(arm);
    }
    for index in 0..orders.len().max(12) {
        let order = &orders[index % orders.len()];
        let mut ns = [0u128; 4];
        for &arm in order {
            let start = Instant::now();
            run(arm);
            ns[arm] = start.elapsed().as_nanos();
        }
        let order: String = order.iter().map(|&j| (b'a' + j as u8) as char).collect();
        print!("{task},{name},{},{iterations},{order}", index + 1);
        for (arm, value) in ns.iter().enumerate() {
            if arm < arms {
                print!(",{value}");
            } else {
                print!(",");
            }
        }
        println!();
    }
}

fn bind(name: &str, a: &Actor, measure: bool) {
    let laws = [Law::Peaks, Law::FirstGap, Law::Adaptive, Law::Product];
    let arms = if name == "twins" { 3 } else { 4 };
    let rounds = match name {
        "cuff" | "sleeves" => 512,
        "mobile" => 32,
        "primary" | "street" => 4,
        "coat" | "steps" => 1,
        _ => 4,
    };
    let exact = cases::compare(a, arms == 4);
    let prepared = bind::prepare(a, Law::Peaks).unwrap();
    let methods = [Method::Exact, Method::Single, Method::Greedy, Method::Dense];
    for method in methods {
        let other = bind::solve(&prepared, method).unwrap();
        assert!(other.reward <= exact.reward && other.worst <= a.cap);
    }
    if !measure {
        return;
    }
    let choices = match name {
        "coat" => 4,
        "street" => 16,
        "cuff" | "sleeves" => 512,
        _ => 64,
    };
    batches("choose", name, choices, methods.len(), |arm| {
        for _ in 0..choices {
            black_box(bind::solve(black_box(&prepared), methods[arm]).unwrap());
        }
    });
    batches("bind", name, rounds, arms, |arm| {
        for _ in 0..rounds {
            let input = bind::prepare(black_box(a), laws[arm]).unwrap();
            black_box(bind::solve(&input, Method::Exact).unwrap());
        }
    });
}

fn render(a: &Actor, measure: bool) {
    let input = bind::prepare(a, Law::Peaks).unwrap();
    let plan = bind::solve(&input, Method::Exact).unwrap();
    let kit = cases::Kit::new(&plan, 0).unwrap();
    let mut state = 0x43a8_7c16u32;
    for (name, low, width) in [("varied", 1, Q), ("lift", 196, 61), ("worn", 1, 48)] {
        let n = if measure { 2048 } else { 64 };
        let exposures: Vec<[u16; 8]> = (0..n)
            .map(|_| {
                std::array::from_fn(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    low + (state >> 16) as u16 % width
                })
            })
            .collect();
        for x in &exposures {
            let reference = kit.scalar(x);
            let direct = kit.render::<false, false>(x);
            assert_eq!(reference, direct.spans[..direct.used]);
            assert_eq!(direct, kit.render::<false, true>(x));
            assert_eq!(direct, kit.render::<true, false>(x));
            assert_eq!(direct, kit.render::<true, true>(x));
        }
        if measure {
            batches("resolve", name, n, 4, |arm| {
                let k = black_box(&kit);
                let list = black_box(&exposures);
                macro_rules! render {
                    ($bounds:literal, $carry:literal) => {
                        for x in list {
                            black_box(k.render::<$bounds, $carry>(x));
                        }
                    };
                }
                match arm {
                    0 => render!(false, false),
                    1 => render!(false, true),
                    2 => render!(true, false),
                    3 => render!(true, true),
                    _ => unreachable!(),
                }
            });
        }
    }
}

pub fn run(measure: bool) {
    for (name, a) in cases::fixtures() {
        bind(name, &a, measure);
        if name == "coat" {
            render(&a, measure);
        }
    }
}
