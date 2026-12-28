//! M7 D16. Private optical authoring control over accepted load-transfer
//! frames. Only the adapter below uses the source model's floating point.
#![forbid(unsafe_code)]
#[rustfmt::skip]
#[path = "../load_transfer/certify.rs"]
pub mod certify;
#[rustfmt::skip]
#[path = "../load_transfer/dynamics.rs"]
pub mod dynamics;
#[rustfmt::skip]
#[path = "../load_transfer/episode.rs"]
pub mod episode;
#[rustfmt::skip]
#[path = "../load_transfer/math.rs"]
pub mod math;
#[rustfmt::skip]
#[path = "../load_transfer/scene.rs"]
pub mod scene;
mod bench;
mod rail;
mod scalar;
mod solve;

use solve::{open_bound, Plan, Proof, Tape, Trial, DRIFT, FIRST, KNOTS, LAST, MAX};

fn released() -> (Tape, [[i64; KNOTS]; 3]) {
    use scene::Route::{Cancel, Direct, Table};
    assert_eq!(scene::LAST, 256);
    assert_eq!(scene::JOINTS[2], "head");
    assert_eq!(scene::HALF.array(), [0.045, 0.09, 0.035]);
    let mut depths = [[0; KNOTS]; 3];
    let mut raw = [[0.; KNOTS]; 3];
    // Each pre-recorded alternative has its own binding and ledger.
    for (b, route) in [Direct, Table, Cancel].into_iter().enumerate() {
        let mut ledger = episode::Ledger::new(route);
        let mut stage = episode::Stage::bind(route).unwrap();
        for tick in 0..=scene::LAST {
            let receipt = ledger.confirm(route).unwrap();
            let binding = receipt.live.binding;
            assert_eq!((binding.object, binding.incarnation), (4294967345, 7));
            assert_eq!(receipt.decision, (tick == 126).then_some(route));
            let f = stage.advance(receipt).unwrap();
            assert_eq!(f.tick, tick);
            let t = usize::from(tick);
            if (FIRST..=LAST).contains(&t) {
                let action = if t < 126 {
                    "speech_hold"
                } else {
                    ["resume", "keep_shared", "reverse"][b]
                };
                assert_eq!(f.schedule.action, action);
                let [x, y, z] = f.pose.actors[1].joint[2].quantize(10000.);
                let cup = f.pose.cup;
                let center = cup.p.quantize(10000.);
                assert_eq!([y, z], [15320, 0]);
                assert_eq!(center, [0, 12050, 0]);
                assert_eq!(cup.p.0, 0.);
                assert!((cup.c - 312. / 313.).abs() < 1e-12 && (cup.s - 25. / 313.).abs() < 1e-12);
                depths[b][t - FIRST] = x - 300 - center[0] - 350;
                let depth = f.pose.actors[1].joint[2].0 - 0.065;
                assert!((depth * 20000. - 2. * f64::from(depths[b][t - FIRST])).abs() < 1.);
                raw[b][t - FIRST] = depth;
            }
        }
    }
    assert!(raw.iter().all(|route| route[..=6] == raw[0][..=6]));
    assert_ne!(raw[0][7], raw[1][7]);
    (depths, raw.map(|line| line.map(|v| math::nearest(v * 1e9))))
}

fn trials() -> Vec<Trial> {
    let mut rows = Vec::new();
    for n in [17, 65] {
        for half in [24, 32, 40] {
            rows.push(Trial::nominal(n, half));
        }
        for onset in [127, 128] {
            rows.push(Trial {
                onset,
                ..Trial::nominal(n, 32)
            });
        }
    }
    for reveal in [127, 128, 129] {
        rows.push(Trial {
            reveal,
            ..Trial::nominal(65, 32)
        });
    }
    rows.push(Trial {
        onset: 126,
        reveal: 129,
        ..Trial::nominal(65, 24)
    });
    rows.push(Trial {
        onset: 132,
        ..Trial::nominal(65, 30)
    });
    rows.push(Trial::nominal(33, 32));
    for (half, guard) in [(32, 7), (32, 8), (40, 10), (40, 11)] {
        rows.push(Trial {
            guard,
            ..Trial::nominal(65, half)
        });
    }
    for half in [24, 32, 40] {
        rows.push(Trial {
            depth_guard: true,
            ..Trial::nominal(65, half)
        });
    }
    rows
}

fn record(t: Trial, proof: Proof) -> String {
    let Trial {
        n,
        half_mm,
        reveal,
        onset,
        guard,
        depth_guard,
    } = t;
    let root = proof.root;
    let split = proof.split.map(|v| format!("{v:x}"));
    let (peak, path) = match proof.solution {
        Some((cost, path)) => (cost.to_string(), format!("{path:?}")),
        None => ("null".into(), "null".into()),
    };
    format!(
        r#"{{"n":{n},"half_mm":{half_mm},"reveal":{reveal},"onset":{onset},"guard8":{guard},"depth_guard":{depth_guard},"root":"{root:x}","split":{split:?},"peak":{peak},"path":{path}}}"#
    )
}

fn check(trace: bool) {
    let (depth, raw_nm) = released();
    let mut rows = Vec::new();
    for trial in trials() {
        let p = Plan::new(&depth, trial).unwrap();
        let proof = p.solve();
        assert_eq!(proof, scalar::solve(&p), "{trial:?}");
        rows.push(record(trial, proof));
    }
    let mut limits = Vec::new();
    for (peak, expected) in (12..=21)
        .chain([MAX])
        .zip([0, 1, 2, 3, 5, 6, 8, 9, 11, 11, 11])
    {
        let bound = open_bound(&depth, peak, false).unwrap();
        assert_eq!(bound, (expected != 0).then_some(expected));
        let protected = open_bound(&depth, peak, true).unwrap();
        let value = |x: Option<i64>| x.map_or_else(|| "null".into(), |x| x.to_string());
        limits.push(format!("[{peak},{},{}]", value(bound), value(protected)));
    }
    if trace {
        let cases = rows.join(",\n");
        let limits = limits.join(",");
        println!(
            r#"{{"schema":"sapphire.fixation.v1","hz":60,"first":{FIRST},"item":[4294967345,7],"takes":["dry","wet","cancel"],"depth":{depth:?},"raw_nm":{raw_nm:?},"drift":{DRIFT:?},"cases":[{cases}],"limits8":[{limits}]}}"#
        );
    } else {
        println!(
            "D16 fixation passed 771 source frames, 39 knots, {} trials, {} paired trim limits",
            rows.len(),
            limits.len()
        );
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None, None) => check(false),
        (Some("--trace"), None) => check(true),
        (Some("--benchmark"), None) => bench::run(),
        _ => std::process::exit(2),
    }
}
