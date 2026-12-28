//! Optional local cost comparison, never part of deterministic checks.
use crate::demo::full;
use crate::plan::{Gate, Offer, Plan, Rider, Source, Tick, CELLS, EMPTY, N};
use crate::strips::{Strip, Work};
use crate::sweep::{self, Event};
use std::hint::black_box;
use std::mem::size_of;
use std::time::Instant;

const REQUESTS: [(Tick, Tick); 2] = [(84, 528), (5040, 528)];

fn decisions<S: Source>(mut gate: Gate<S>) {
    let mut interrupt = black_box(REQUESTS).into_iter().peekable();
    while let Some(proposal) = gate.peek() {
        if let Some((at, ticks)) = interrupt.next_if(|&(t, _)| t <= proposal.start) {
            black_box(gate.request(at, ticks).unwrap());
        } else {
            gate.commit(black_box(proposal)).unwrap();
        }
    }
    black_box(&gate);
}

pub fn benchmark() {
    let [a, b] = full();
    let offer = Offer {
        lines: [&a, &b],
        holds: 2,
        duration: 528,
    };
    let mut fixed = vec![EMPTY; CELLS];
    let p = offer.compile(&mut fixed).unwrap();
    let events = sweep::run(&p, &REQUESTS).unwrap();
    let gate = sweep::replay(&p, &events).unwrap();
    let audit = sweep::check(&p, &events).unwrap();
    println!("single-thread synthetic 64+64 {audit:?}");
    println!(
        "Rider={} Plan={} Gate<&Plan>={} Gate<Strip>={} Work={} Event={}",
        size_of::<Rider>(),
        size_of::<Plan>(),
        size_of::<Gate<&Plan>>(),
        size_of::<Gate<Strip>>(),
        size_of::<Work>(),
        size_of::<Event>()
    );

    let mut table = vec![EMPTY; CELLS];
    let mut work = Work::new();
    let mut out = [(0, 0); 2 * N];
    let arms = [
        ("dense open", 64),
        ("strip open", 32),
        ("prepared dense decisions", 1024),
        ("dense open + decisions", 64),
        ("strip open + decisions", 32),
        ("binary frame", 4096),
        ("cursor frame", 4096),
        ("replay + sweep", 8),
    ];
    let mut ns = vec![Vec::new(); arms.len()];
    for round in 0..28 {
        for i in 0..arms.len() {
            let arm = (i + round) % arms.len();
            let (_, reps) = arms[arm];
            let started = Instant::now();
            match arm {
                0 => {
                    for _ in 0..reps {
                        let plan = black_box(offer).compile(black_box(&mut table)).unwrap();
                        black_box(&plan.start().unwrap());
                    }
                }
                1 => {
                    for _ in 0..reps {
                        black_box(
                            &black_box(&mut work)
                                .open(black_box(offer))
                                .unwrap()
                                .unwrap(),
                        );
                    }
                }
                2 => {
                    for _ in 0..reps {
                        decisions(black_box(&p).start().unwrap());
                    }
                }
                3 => {
                    for _ in 0..reps {
                        let plan = black_box(offer).compile(black_box(&mut table)).unwrap();
                        decisions(plan.start().unwrap());
                    }
                }
                4 => {
                    for _ in 0..reps {
                        decisions(
                            black_box(&mut work)
                                .open(black_box(offer))
                                .unwrap()
                                .unwrap(),
                        );
                    }
                }
                5 => {
                    for k in 0..reps {
                        let t = black_box(k * 97 % audit.rest);
                        for (j, x) in out.iter_mut().enumerate() {
                            *x = gate.position(j / N, j % N, t).unwrap();
                        }
                        black_box(&out);
                    }
                }
                6 => {
                    for k in 0..reps {
                        let t = black_box(k * 97 % audit.rest);
                        gate.frame(t, &mut out).unwrap();
                        black_box(&out);
                    }
                }
                7 => {
                    for _ in 0..reps {
                        black_box(sweep::check(black_box(&p), black_box(&events)).unwrap());
                    }
                }
                _ => unreachable!(),
            }
            let elapsed = started.elapsed().as_nanos();
            if round >= 4 {
                ns[arm].push(elapsed as f64 / f64::from(reps));
            }
        }
    }
    println!("24 batches after 4 warmups. ns per operation, min / median / max");
    for ((name, reps), mut samples) in arms.into_iter().zip(ns) {
        samples.sort_by(f64::total_cmp);
        println!(
            "{name}, {reps}/batch {:.1} {:.1} {:.1}",
            samples[0],
            (samples[11] + samples[12]) / 2.0,
            samples[23]
        );
    }
}
