//! Host-only differential runner. Input here consists of trusted test vectors.
#![forbid(unsafe_code)]
use deck_recovery::{
    capture::{Frame, Input, Jet, Motion, Proposal, Reading, V},
    matcher::{self, Axes, Bound, Context, Hit, Sphere, Work},
    Check, Fall, Report, Takes, Variant,
};
use std::{
    hint::black_box,
    io::{stdin, BufRead},
    time::Instant,
};

type Words<'a> = std::str::SplitWhitespace<'a>;
fn val<T: std::str::FromStr>(it: &mut Words) -> T {
    it.next()
        .expect("missing field")
        .parse()
        .ok()
        .expect("numeric test field")
}
fn vector(it: &mut Words) -> V {
    V(val(it), val(it))
}

fn probe(bank: Bound, line: &str) {
    let mut it = line.split_whitespace();
    match it.next() {
        Some(mode @ ("force" | "sample")) => {
            let c = Input {
                h: val(&mut it),
                spin: val(&mut it),
                ticks: val(&mut it),
                mu: val(&mut it),
                p: vector(&mut it),
                q: vector(&mut it),
                dq: vector(&mut it),
                a: vector(&mut it),
            };
            if mode == "sample" {
                let t = val(&mut it);
                let kg = val(&mut it);
                if let Some(r) = c.plan().and_then(|m| m.at(t, kg)) {
                    print!("ok");
                    for V(x, z) in [r.center, r.velocity, r.accel] {
                        print!(" {x:e} {z:e}");
                    }
                    for s in r.sites {
                        print!(" {:e} {:e}", s.point.0, s.point.1);
                        for x in s.rider.into_iter().chain(s.deck) {
                            print!(" {x:e}");
                        }
                    }
                    println!();
                } else {
                    println!("invalid");
                }
            } else if let Some(p) = c.propose() {
                print!("{:?}", p.verdict);
                for V(x, z) in [p.foot, p.y1, p.y2, p.force[0], p.force[1], p.force[2]] {
                    print!(" {x:e} {z:e}");
                }
                println!(" {:e}", p.bound);
            } else {
                println!("invalid");
            }
        }
        Some("jet") => {
            let frame = Frame {
                origin: Jet {
                    v: vector(&mut it),
                    a: vector(&mut it),
                },
                yaw: val(&mut it),
                spin: val(&mut it),
                turn_accel: val(&mut it),
                rate: val(&mut it),
                rate_accel: val(&mut it),
            };
            let q = vector(&mut it);
            let local = Jet {
                v: vector(&mut it),
                a: vector(&mut it),
            };
            if let Some(Jet {
                v: V(v, w),
                a: V(x, y),
            }) = frame.inertial(q, local)
            {
                println!("{v:e} {w:e} {x:e} {y:e}");
            } else {
                println!("invalid");
            }
        }
        Some("match") => {
            let axes = Axes {
                up: std::array::from_fn(|_| val(&mut it)),
                fwd: std::array::from_fn(|_| val(&mut it)),
            };
            let allowed = val(&mut it);
            let free = val(&mut it);
            let prior = val(&mut it);
            let n: usize = val(&mut it);
            let blockers: [Sphere; 4] = std::array::from_fn(|i| {
                if i < n {
                    Sphere {
                        lateral: vector(&mut it),
                        height: val(&mut it),
                        radius: val(&mut it),
                    }
                } else {
                    Sphere {
                        lateral: V(0., 0.),
                        height: 0.,
                        radius: 0.,
                    }
                }
            });
            let ctx = Context {
                axes,
                allowed,
                free,
                prior,
                blockers: &blockers[..n],
            };
            let mut work = Work::default();
            let h = bank.select::<false, false, false>(ctx, &mut work);
            assert_eq!(h, bank.select::<true, false, false>(ctx, &mut work));
            assert_eq!(h, bank.select::<true, true, false>(ctx, &mut work));
            match h {
                Err(()) => println!("invalid"),
                Ok(None) => println!("unfit"),
                Ok(Some(h)) => {
                    let V(c, s) = h.yaw();
                    println!("{} {} {} {} {c:e} {s:e}", h.index, h.score, h.a, h.b);
                }
            }
        }
        _ => panic!("unknown fixture"),
    }
    assert!(it.next().is_none(), "unexpected fields");
}

fn sizes() {
    macro_rules! show {
        ($($t:ty),*) => {$(
            println!("{} {} align {}",stringify!($t),size_of::<$t>(),align_of::<$t>());
        )*};
    }
    show!(
        matcher::Bank,
        Bound,
        Context,
        Work,
        Sphere,
        Hit,
        Input,
        Proposal,
        Motion,
        Reading,
        Fall,
        Report,
        deck_recovery::pins::Pair,
        deck_recovery::pins::Trace,
        Variant,
        Takes,
        Check
    );
}

const N: usize = 256;
const RUNS: usize = 128;
fn batch<const PAIR: bool, const LAZY: bool, const COUNT: bool>(
    bank: Bound,
    rows: &[Context; N],
    out: &mut [Option<Hit>; N],
) -> Work {
    let mut work = Work::default();
    for (r, c) in out.iter_mut().zip(rows) {
        *r = bank.select::<PAIR, LAZY, COUNT>(*c, &mut work).unwrap();
    }
    work
}

fn time<const PAIR: bool, const LAZY: bool>(
    bank: Bound,
    rows: &[Context; N],
    out: &mut [Option<Hit>; N],
) -> u128 {
    let start = Instant::now();
    for _ in 0..RUNS {
        batch::<PAIR, LAZY, false>(black_box(bank), black_box(rows), out);
        black_box(&*out);
    }
    start.elapsed().as_nanos()
}

fn bench(bank: Bound, child: Option<(String, usize)>) {
    let source = matcher::fixture();
    let all = [Sphere {
        lateral: V(0., 0.),
        height: 450.,
        radius: 300.,
    }];
    let one = [Sphere {
        lateral: V(-250., 0.),
        height: 450.,
        radius: 100.,
    }];
    println!("rows {N} repeats {RUNS}");
    for name in ["open", "rail", "one_hand", "mixed", "blocked", "sparse"] {
        if child.as_ref().is_some_and(|(wanted, _)| wanted != name) {
            continue;
        }
        let rows = std::array::from_fn(|i| {
            let u = (i as u32).wrapping_mul(2654435761).rotate_left(7);
            let (allowed, free, blockers): (u16, u8, &[Sphere]) = match name {
                "open" => (65535, 3, &[]),
                "rail" => (65535, 3, &one),
                "one_hand" => (65535, 1, &one),
                "blocked" => (65535, 3, &all),
                "sparse" => (1 << (u % 16), 3, &[]),
                _ => (
                    (u >> 16) as u16,
                    1 + (u % 3) as u8,
                    match i % 8 {
                        0 => &all,
                        1..=4 => &one,
                        _ => &[],
                    },
                ),
            };
            Context {
                axes: source[((u >> 4) % 16) as usize].axes,
                allowed,
                free,
                prior: (i % 4) as u8,
                blockers,
            }
        });
        let mut reference = [None; N];
        let mut out = [None; N];
        let base = batch::<false, false, true>(bank, &rows, &mut reference);
        let paired = batch::<true, false, true>(bank, &rows, &mut out);
        assert_eq!(reference, out);
        let lazy = batch::<true, true, true>(bank, &rows, &mut out);
        assert_eq!(reference, out);
        println!(
            "{name} wins {} direct {base:?} paired {paired:?} lazy {lazy:?}",
            out.iter().flatten().count()
        );
        if let Some((_, arm)) = child {
            for _ in 0..32 {
                match arm {
                    0 => time::<false, false>(bank, &rows, &mut out),
                    1 => time::<true, false>(bank, &rows, &mut out),
                    2 => time::<true, true>(bank, &rows, &mut out),
                    _ => panic!("invalid arm"),
                };
                assert_eq!(reference, out);
            }
            println!("queries {}", 32 * RUNS * N);
            return;
        }
        let mut samples = [[0; 15]; 3];
        for i in 0..18 {
            for j in 0..3 {
                let arm = (i + if i % 2 == 0 { j } else { 2 - j }) % 3;
                let ns = match arm {
                    0 => time::<false, false>(bank, &rows, &mut out),
                    1 => time::<true, false>(bank, &rows, &mut out),
                    _ => time::<true, true>(bank, &rows, &mut out),
                };
                assert_eq!(reference, out);
                if i >= 3 {
                    samples[arm][i - 3] = ns;
                }
            }
        }
        for (arm, mut v) in samples.into_iter().enumerate() {
            println!("{name} {arm} elapsed_ns {v:?}");
            v.sort();
            let per = |i: usize| v[i] as f64 / (RUNS * N) as f64;
            println!(
                "{name} {arm} ns/query {:.2} {:.2} {:.2}",
                per(0),
                per(7),
                per(14)
            );
        }
    }
    assert!(child.is_none(), "unknown case");
}

fn main() {
    let poses = matcher::fixture();
    let bank = Bound::bind(&poses).unwrap();
    match std::env::args().nth(1).as_deref() {
        Some("--bench") => {
            bench(bank, None);
            catch_costs(&poses);
        }
        Some("--sizes") => sizes(),
        Some("--child") => bench(
            bank,
            Some((
                std::env::args().nth(2).unwrap(),
                std::env::args().nth(3).unwrap().parse().unwrap(),
            )),
        ),
        None => {
            for line in stdin().lock().lines() {
                probe(bank, &line.unwrap());
            }
        }
        _ => panic!("expected stdin vectors or --bench / --sizes"),
    }
}

fn catch_costs(bank: &matcher::Bank) {
    use deck_recovery::{
        capture::{Step, B},
        pins::{Foot, Pair, Trace, FULL, INCREMENT},
        Key, Sample, Take,
    };
    let key = Key {
        run: 1,
        actor: 2,
        occurrence: 3,
        impact: 4,
        support: 5,
        actor_gen: 6,
        support_gen: 7,
        path: 8,
        geometry: 9,
        binding: 10,
        mass_set: 11,
        takes: 12,
        cut_serial: 13,
    };
    let input = Input {
        h: 1.09,
        spin: 0.65,
        ticks: 12,
        mu: 0.5,
        p: V(2., 0.),
        q: V(2., 0.),
        dq: V(0., 0.),
        a: V(0., 0.),
    };
    let step = Step {
        start: V(2.16, 0.),
        plant: V(2.24, 0.04),
        side: 1,
    };
    let fall = Fall {
        key,
        sample: Sample::Catch(input),
    };
    let frames: [Pair; 34] = std::array::from_fn(|i| {
        let (point, h) = step.swing(i as f64 / 6.);
        Pair {
            binding: key.binding,
            planted: Foot {
                xyz: [2000000, 0, 0],
                weight: FULL,
                side: -1,
                met: true,
            },
            moving: Foot {
                xyz: [point.0, h, point.1].map(|x| (x * 1e6).round() as i32),
                side: 1,
                weight: (i.saturating_sub(6).min(6) as u16) * INCREMENT,
                met: i >= 6,
            },
        }
    });
    let mut bad = frames;
    bad[33].moving.met = false;
    let rows = [Variant {
        begin: 0,
        end: 10,
        directions: 511,
        take: Take::Step(step),
    }; 32];
    let traces: [Trace; 32] = std::array::from_fn(|i| Trace {
        key,
        ordinal: i as u8,
        frames: if i == 31 { &frames } else { &bad },
    });
    let pack = Takes::bind(bank, 12, &rows).unwrap();
    let valid = Trace {
        key,
        ordinal: 0,
        frames: &frames,
    };
    let simple = Check {
        current: key,
        phase: 9,
        accepted: 8,
        free: 3,
        prior: 0,
        blockers: &[],
        pins: &[valid],
    };
    let late = Check {
        pins: &traces,
        ..simple
    };
    assert_eq!(pack.choose(fall, simple).unwrap().ordinal, 0);
    assert_eq!(pack.choose(fall, late).unwrap().ordinal, 31);
    fn measure<T>(name: &str, n: u32, op: impl Fn() -> T) {
        let mut samples = [0; 15];
        for i in 0..18 {
            let start = Instant::now();
            for _ in 0..n {
                black_box(op());
            }
            let ns = start.elapsed().as_nanos();
            if i >= 3 {
                samples[i - 3] = ns;
            }
        }
        println!("{name} n={n} elapsed_ns {samples:?}");
        samples.sort();
        let per = |i: usize| samples[i] as f64 / f64::from(n);
        println!("{name} ns/op {:.2} {:.2} {:.2}", per(0), per(7), per(14));
    }
    measure("bind_bank", 16384, || Bound::bind(black_box(bank)).unwrap());
    measure("bind_32", 16384, || {
        Takes::bind(black_box(bank), 12, black_box(&rows)).unwrap()
    });
    measure("turn_plan", 16384, || black_box(input).plan().unwrap());
    measure("first", 4096, || {
        black_box(&pack)
            .choose(black_box(fall), black_box(simple))
            .unwrap()
    });
    measure("last", 256, || {
        black_box(&pack)
            .choose(black_box(fall), black_box(late))
            .unwrap()
    });
    measure("plan_plus_34", 1024, || {
        let m = black_box(input).plan().unwrap();
        for tick in 0..34 {
            black_box(m.at(tick * B, 60.).unwrap());
        }
    });
}
