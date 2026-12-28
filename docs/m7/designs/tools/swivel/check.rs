#![forbid(unsafe_code)]
//! Host-only differential check. Original load-transfer sources in the
//! same crate give access to the verified private draft and clip controls.
#[rustfmt::skip]
#[path = "../load_transfer/certify.rs"]
pub mod certify;
#[rustfmt::skip]
#[path = "../load_transfer/dynamics.rs"]
pub mod dynamics;
#[rustfmt::skip]
#[path = "../load_transfer/episode.rs"]
pub mod episode;
mod inn;
#[rustfmt::skip]
#[path = "../load_transfer/math.rs"]
pub mod math;
#[cfg(swivel_packed)]
mod packed;
mod pulse;
mod reference;
#[rustfmt::skip]
#[path = "../load_transfer/scene.rs"]
pub mod scene;
pub mod solve;

use inn::{greedy, propose, Inn, ROUTES};
use solve::*;
use std::hint::black_box;
use std::time::Instant;

fn verify(audit: bool, trace: bool) {
    let control = Inn::bind();
    let edges = control.edges::<false, true>();
    assert_eq!(control.edges::<false, false>(), edges);
    assert_eq!(control.edges::<true, true>(), edges);
    assert_eq!(control.edges::<true, false>(), edges);
    let blocked = greedy(&edges).unwrap();
    let (path, changes) = propose(&edges).unwrap();
    // Do not admit the unattainable wet solo carry as a fourth route.
    use scene::Route;
    assert!(matches!(
        dynamics::preflight(Route::Direct, episode::fixture(Route::Table).mu),
        Err(dynamics::Review::SoloDenied {
            actor: 1,
            tick: 193,
            ..
        })
    ));
    let mut stats = [0; 3];
    for route in ROUTES {
        let row = control.replay(route, &path, |_| {});
        assert_eq!(row, [257, 18, 20]);
        for (sum, n) in stats.iter_mut().zip(row) {
            *sum += n
        }
    }
    assert_eq!((blocked, changes), (107, 4));
    let [frames, poses, fields] = stats;
    if trace {
        control.trace(&path, blocked, changes)
    } else if audit {
        control.audit(&path)
    } else {
        pulse::check();
        println!("D1 swivel {frames} frames, {poses} elbow changes, {fields} support updates, greedy blocked at {blocked}, {changes} speed changes");
    }
}

fn work<const SEARCH: bool, const REUSE: bool>(fork: bool) {
    if fork {
        black_box(pulse::branches::<SEARCH, REUSE>(black_box(45.)).unwrap());
    } else {
        let control = black_box(Inn::bind());
        black_box(propose(&control.edges::<SEARCH, REUSE>()).unwrap());
    }
}

fn benchmark() {
    const REPS: usize = 256;
    // Rotate four treatments. Only proposal generation, including bind,
    // interval masks, suffix tables and path extraction. No contact replay.
    let runs: [fn(bool); 4] = [
        work::<false, false>,
        work::<true, false>,
        work::<true, true>,
        work::<false, true>,
    ];
    for fork in [false, true] {
        let mut ns = [[0; 16]; 4];
        for pass in 0..20 {
            for offset in 0..4 {
                let i = (pass + offset) % 4;
                let start = Instant::now();
                for _ in 0..REPS {
                    runs[i](fork)
                }
                if pass >= 4 {
                    ns[i][pass - 4] = start.elapsed().as_nanos()
                }
            }
        }
        println!(
            concat!(
                "{{\"fork\":{},\"plans\":{},\"scan\":{:?},\"search\":{:?},",
                "\"search_reuse\":{:?},\"scan_reuse\":{:?},\"compiler_bytes\":{}}}"
            ),
            fork,
            REPS,
            ns[0],
            ns[1],
            ns[2],
            ns[3],
            std::mem::size_of::<Compiler>()
        );
    }
}

fn tables() {
    const REPS: usize = 512;
    use reference::{compare, table, MISS};
    let mut masks = [Budget::default(); inn::N + 1];
    let mut direct = [[[MISS; 64]; 5]; inn::N + 1];
    for blocked in [false, true] {
        let edges = if blocked {
            [Edges::default(); inn::N]
        } else {
            Inn::bind().edges::<false, true>()
        };
        let end = Budget::rest(0).unwrap();
        let mut ns = [[0; 16]; 2];
        for pass in 0..20 {
            for i in [pass % 2, 1 - pass % 2] {
                let start = Instant::now();
                if i == 0 {
                    for _ in 0..REPS {
                        table(black_box(&edges), 0, &mut direct);
                        black_box(&direct);
                    }
                } else {
                    for _ in 0..REPS {
                        backward(black_box(&edges), end, &mut masks).unwrap();
                        black_box(&masks);
                    }
                }
                if pass >= 4 {
                    ns[i][pass - 4] = start.elapsed().as_nanos()
                }
            }
        }
        compare(&masks, &direct);
        println!(
            "{{\"blocked\":{blocked},\"plans\":{REPS},\"direct\":{:?},\"packed\":{:?}}}",
            ns[0], ns[1]
        );
    }
}

// Full paired validation cost, including ledger and three independently
// sampled poses per tick. Neither arm times JSON, diagnostics or K5.
fn playback() {
    let control = Inn::bind();
    let (path, _) = propose(&control.edges::<false, true>()).unwrap();
    let mut ns = [[0; 16]; 2];
    for pass in 0..20 {
        for i in [pass % 2, 1 - pass % 2] {
            let selected = black_box((i == 1).then_some(&path));
            let start = Instant::now();
            for route in ROUTES {
                control.play(route, selected, |_, stage, frame| {
                    black_box((stage, frame));
                });
            }
            if pass >= 4 {
                ns[i][pass - 4] = start.elapsed().as_nanos()
            }
        }
    }
    println!(
        "{{\"frames\":771,\"original\":{:?},\"swivel\":{:?}}}",
        ns[0], ns[1]
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None, None) => verify(false, false),
        (Some("--trace"), None) => verify(false, true),
        (Some("--audit"), None) => verify(true, false),
        #[cfg(swivel_packed)]
        (Some("--packed"), None) => packed::check(),
        (Some("--pulse"), None) => println!("{:?}", pulse::check()),
        (Some("--benchmark"), None) => {
            benchmark();
            tables();
            playback()
        }
        _ => std::process::exit(2),
    }
}

#[cfg(test)]
mod tests;
