//! Explicit opt-in only. Warm repeated host batches, interleaved in a
//! reproducible order. No timing assertion or claim about a whole frame.
use crate::age::{apply, Dense, Overflow, Plan, Stage};
use crate::fixture::{dense, draw, far_masks, near_masks, sample, scalar, straight, Trace};
use crate::masked::{Masked, Patch};
use crate::reservation::{assess, Capture, Change, Route};
use crate::resident::{Map, Work};
use crate::roster::bind;
use crate::snapshot::{Cut, Frozen, Stream, WINDOW};
use crate::{BASE, EDGES, EXT, K, LOG, MAX, MICRO, STRIPE, WIDE};
use std::hint::black_box;
use std::mem::size_of;
use std::time::Instant;

fn samples<const N: usize>(
    title: &str,
    labels: [&str; N],
    loops: [usize; N],
    mut run: impl FnMut(usize, usize) -> f64,
) {
    let mut seed = 1729;
    let mut times = [[0.0; 45]; N];
    for round in 0..49 {
        let mut order: [usize; N] = std::array::from_fn(|i| i);
        for i in (1..N).rev() {
            order.swap(i, draw(&mut seed) % (i + 1));
        }
        for arm in order {
            let ns = run(arm, loops[arm]);
            if round >= 4 {
                times[arm][round - 4] = ns / loops[arm] as f64;
            }
        }
    }
    println!("{title}");
    for ((name, mut row), count) in labels.into_iter().zip(times).zip(loops) {
        row.sort_by(f64::total_cmp);
        println!(
            "  {name:23} batch={count:3} median_ns={:.0} p95_ns={:.0}",
            row[22], row[42]
        );
    }
}

/// Favorable preimage control. Charge only the exact destination intervals
/// and old sparse rows. No framing, directory, validation or decode.
fn preimage(d: &Dense, p: &Plan, saved: &mut Dense) {
    for s in p.shifts() {
        let r = s.dst as usize..(s.dst + s.n) as usize;
        saved.ext[r.clone()].copy_from_slice(&d.ext[r]);
    }
    for q in p.pairs() {
        let i = q.gain as usize;
        saved.ext[i] = d.ext[i];
        let j = usize::from(q.slot) - 1;
        saved.base[j] = d.base[j];
    }
    saved.wide[..d.used].copy_from_slice(&d.wide[..d.used]);
}

fn roundtrip(d: &mut Dense, p: &Plan, stage: &mut Stage, log: &mut [u8; LOG]) {
    let n = p.encode(log).unwrap();
    apply(d, p, stage, None).unwrap();
    black_box(&*d);
    let checked = Plan::decode(black_box(&log[..n]), black_box(p)).unwrap();
    apply(d, &checked.reversed(), stage, None).unwrap();
    black_box(&*d);
}

fn trial(t: Trace, title: &str) {
    let plan = t.bind();
    let (a, b) = t.books();
    let mut d = t.d.clone();
    let mut saved = d.clone();
    let mut log = [0; LOG];
    let mut stage = [Overflow::default(); WIDE];
    let mut expected = d.clone();
    apply(&mut expected, &plan, &mut stage, None).unwrap();
    assert!(expected == scalar(&d, MAX, plan.pairs()));
    let changed = d
        .ext
        .iter()
        .zip(&expected.ext)
        .filter(|(x, y)| x != y)
        .count();
    let label = format!(
        "{title} rows={}/{} swaps={} moves={} remote_writes={} changed={changed} wide={} log={}",
        t.a.len(),
        t.b.len(),
        plan.pairs().len(),
        plan.shifts().len(),
        plan.bytes(),
        d.used,
        plan.encode(&mut log).unwrap()
    );
    samples(
        &label,
        ["bind", "preimage_rt", "script_rt", "bind_mark_script_rt"],
        [if t.a.len() > 1000 { 128 } else { 512 }, 512, 512, 128],
        |arm, loops| {
            let start = Instant::now();
            for _ in 0..loops {
                let p = black_box(&plan);
                match arm {
                    0 => {
                        black_box(bind(black_box(a), black_box(b), black_box(&t.ops), &d).unwrap());
                    }
                    1 => {
                        preimage(black_box(&d), p, &mut saved);
                        black_box(&saved);
                        apply(&mut d, p, &mut stage, None).unwrap();
                        black_box(&d);
                        preimage(&saved, p, &mut d);
                        black_box(&d);
                    }
                    2 => roundtrip(&mut d, p, &mut stage, &mut log),
                    3 => {
                        let p = bind(black_box(a), black_box(b), black_box(&t.ops), &d).unwrap();
                        black_box(p.writes(d.used).unwrap());
                        roundtrip(&mut d, &p, &mut stage, &mut log);
                    }
                    _ => unreachable!(),
                }
            }
            let elapsed = start.elapsed().as_nanos();
            assert!(d == t.d);
            elapsed as f64
        },
    );
    if t.ma.is_empty() {
        return;
    }
    let mut masks = t.ma.clone();
    let mut prefix = crate::masked::Prefix::empty();
    let mut owner = Masked::new(&t.a, &mut masks, 1, &mut prefix).unwrap();
    let edit = owner.prepare(1, &t.ops, &d).unwrap();
    assert_eq!(edit.plan().pairs(), plan.pairs());
    let closed = edit.install();
    assert_eq!(closed.owner().masks(), t.mb);
    closed.undo();
    samples(
        &format!("{title} private writer"),
        ["build", "patch_rt", "patch_mark_script_rt"],
        [128, 256, 256],
        |arm, loops| {
            let mut spare = crate::masked::Prefix::empty();
            let mut buffer = [[0; 16]; 64];
            buffer.copy_from_slice(&t.ma);
            let start = Instant::now();
            for _ in 0..loops {
                if arm == 0 {
                    black_box(
                        Masked::new(black_box(&t.a), black_box(&mut buffer), 1, &mut spare)
                            .unwrap(),
                    );
                    continue;
                }
                let edit = owner
                    .prepare(owner.frontier(), black_box(&t.ops), black_box(&d))
                    .unwrap();
                black_box(edit.plan());
                let p = edit.plan().clone();
                if arm == 2 {
                    black_box(p.writes(d.used).unwrap());
                    let n = p.encode(&mut log).unwrap();
                    apply(&mut d, &p, &mut stage, None).unwrap();
                    let installed = edit.install();
                    black_box((&d, installed.owner()));
                    let inverse = Plan::decode(black_box(&log[..n]), black_box(&p))
                        .unwrap()
                        .reversed();
                    apply(&mut d, &inverse, &mut stage, None).unwrap();
                    installed.undo();
                } else {
                    let installed = edit.install();
                    black_box(installed.owner());
                    installed.undo();
                }
                black_box((&d, &owner));
            }
            let elapsed = start.elapsed().as_nanos();
            assert!(d == t.d && owner.masks() == t.ma);
            elapsed as f64
        },
    );
}

/// The actual two swaps after the day-seven issue. The full owner audit,
/// W15 approval, WS5 queue and service transactions remain outside timing.
fn exchange() {
    let mut case = crate::career::trial();
    let open = case.owners.clone();
    let mut map = Map::rebuild(&open).unwrap();
    let opening = map.clone();
    let target = Map::rebuild(&case.expected).unwrap();
    let t = &case.trace;
    let (a, b) = t.books();
    let mut d = t.d.clone();
    let mut stage = [Overflow::default(); WIDE];
    let mut log = [0; LOG];
    let mut save = Frozen::empty();
    let mut cut = Cut::start(&mut d, MAX, 7, &mut save).unwrap();
    let mut cost = Work::default();
    let check = map
        .prepare(&mut case.owners, &t.ops, &mut cost, target.search)
        .unwrap()
        .install();
    assert_eq!(check.view(), (&target, case.expected.as_slice()));
    check.undo();
    let title = format!(
        "day_seven map P={}/{} forward={:?} inverse={:?} edit={} work={}",
        opening.search,
        target.search,
        cost.used[0],
        cost.used[1],
        size_of::<crate::resident::Edit>(),
        size_of::<Work>()
    );
    samples(&title, ["map_rt", "joint_rt"], [512, 128], |arm, loops| {
        let start = Instant::now();
        for _ in 0..loops {
            let mut work = Work {
                limits: cost.used,
                ..Work::default()
            };
            let edit = black_box(&mut map)
                .prepare(
                    &mut case.owners,
                    black_box(&t.ops),
                    &mut work,
                    target.search,
                )
                .unwrap();
            black_box(&work);
            if arm == 0 {
                let committed = edit.install();
                black_box(committed.view());
                committed.undo();
            } else {
                let p = bind(black_box(a), black_box(b), black_box(&t.ops), cut.live()).unwrap();
                let save = Capture::Dedicated {
                    depth: cut.validate(7).unwrap(),
                    other: 8,
                };
                let quote = assess(Change::Paired(&p), cut.live().used, 7168, None, save).unwrap();
                let Route::Inverse { record, writes } = quote else {
                    panic!("fixture route")
                };
                black_box(writes);
                let len = p.encode(&mut log).unwrap();
                assert_eq!(record, len);
                cut.advance(&p, 7, 1, &mut stage, None).unwrap();
                let committed = edit.install();
                black_box((committed.view(), &cut));
                let receipt = Plan::decode(black_box(&log[..len]), black_box(&p)).unwrap();
                cut.retreat(&receipt, 7, 1, &mut stage).unwrap();
                committed.undo();
            }
            black_box((&map, &case.owners, &cut));
        }
        let elapsed = start.elapsed().as_nanos();
        assert!(map == opening && case.owners == open && cut.live() == &t.d);
        elapsed as f64
    });
    trial(case.trace, "day_seven");
}

fn save() {
    let mut seed = 579;
    let mut d = dense(MAX);
    let old = d.clone();
    let mut save = crate::snapshot::Frozen::empty();
    let mut cut = Cut::start(&mut d, MAX, 22, &mut save).unwrap();
    let mut stage = [Overflow::default(); WIDE];
    for i in 1..=EDGES {
        let mut slots = sample(MICRO, K, &mut seed);
        slots.sort_unstable();
        let drop = sample(MAX, K, &mut seed);
        let gain = sample(MAX, K, &mut seed);
        let d = cut.live();
        let pairs = crate::fixture::pairs_for(d, &slots, &drop, &gain);
        let p = Plan::new(MAX, &pairs).unwrap();
        cut.advance(&p, 22, i as u64, &mut stage, None).unwrap();
    }
    let mut out = vec![0; BASE + EXT];
    let mut stream = Stream::default();
    let mut window = [0; WINDOW];
    stream.emit(&cut, 22, &mut out).unwrap();
    let title = format!("save bytes={} pieces={}", out.len(), stream.parts);
    samples(
        &title,
        ["stripe_reader", "stream", "already_held_copy"],
        [8, 128, 512],
        |arm, loops| {
            out.fill(99);
            let start = Instant::now();
            for _ in 0..loops {
                match arm {
                    0 => {
                        for (i, v) in out.as_chunks_mut::<STRIPE>().0.iter_mut().enumerate() {
                            black_box(&cut).stripe(22, i, &mut window, v).unwrap();
                        }
                    }
                    1 => stream.emit(black_box(&cut), 22, &mut out).unwrap(),
                    2 => {
                        out[..BASE].copy_from_slice(black_box(&old.base));
                        out[BASE..].copy_from_slice(black_box(&old.ext));
                    }
                    _ => unreachable!(),
                }
                black_box(&out);
            }
            let elapsed = start.elapsed().as_nanos();
            assert!(out[..BASE] == old.base && out[BASE..] == old.ext);
            elapsed as f64
        },
    );
}

pub(crate) fn run() {
    println!(
        "{} host, median/p95 of 45 interleaved batch means after 4 warmups. No device gate.",
        std::env::consts::ARCH
    );
    println!(
        "bytes plan={} stage={} index={} patch={} frozen={} stream={} window={}",
        size_of::<Plan>(),
        size_of::<Stage>(),
        crate::masked::INDEX,
        size_of::<Patch>(),
        size_of::<Frozen>(),
        size_of::<Stream>(),
        WINDOW
    );
    trial(straight(false, false), "first_last");
    trial(straight(true, false), "ten_dispersed");
    trial(straight(true, true), "overflow_128");
    trial(crate::fixture::valley_trace(), "valley");
    trial(near_masks(43), "near_masks");
    trial(far_masks(44), "far_masks");
    exchange();
    save();
}
