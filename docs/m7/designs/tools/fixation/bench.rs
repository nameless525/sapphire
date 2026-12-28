//! Optional paired elapsed times. Include fresh geometry and reconstruction.
use crate::{released, scalar, trials, Plan, Proof, Tape, Trial};
use std::{hint::black_box, time::Instant};

const BATCH: usize = 64;
type Batch = [(Tape, Trial); BATCH];

fn compare(name: &str, batch: &Batch) {
    let mut solved = 0;
    for &(ref tape, t) in batch {
        let plan = Plan::new(tape, t).unwrap();
        let answer = plan.solve();
        assert_eq!(answer, scalar::solve(&plan));
        solved += usize::from(answer.solution.is_some());
    }
    let solvers: [fn(&Plan) -> Proof; 2] = [scalar::solve, Plan::solve];
    let mut elapsed = [[0; 16]; 2];
    for pass in 0..20 {
        for arm in [pass % 2, 1 - pass % 2] {
            let solve = solvers[arm];
            let start = Instant::now();
            for (tape, t) in batch {
                let plan = Plan::new(black_box(tape), black_box(*t)).unwrap();
                black_box(solve(&plan));
            }
            if pass >= 4 {
                elapsed[arm][pass - 4] = start.elapsed().as_nanos();
            }
        }
    }
    let [scalar, band] = elapsed;
    let bytes = std::mem::size_of::<Plan>();
    println!(
        r#"{{"name":"{name}","plans":{BATCH},"solved":{solved},"plan_bytes":{bytes},"scalar_ns":{scalar:?},"band_ns":{band:?}}}"#
    );
}

fn mixed(tape: Tape) -> Batch {
    let profiles = trials();
    let mut seed = 120u32;
    let mut roll = |n| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 8) % n) as i32
    };
    std::array::from_fn(|i| {
        let mut frame = tape;
        let shift = roll(401) - 200;
        for index in 0..frame[0].len() {
            let offset = shift + roll(17) - 8;
            for line in &mut frame {
                line[index] += offset;
            }
        }
        (frame, profiles[i % profiles.len()])
    })
}

pub fn run() {
    let (tape, _) = released();
    let fine = Trial::nominal(65, 32);
    for (name, trial) in [
        ("coarse", Trial::nominal(17, 32)),
        ("fine", fine),
        (
            "guarded",
            Trial {
                depth_guard: true,
                ..fine
            },
        ),
        ("blocked", Trial { onset: 127, ..fine }),
    ] {
        compare(name, &[(tape, trial); BATCH]);
    }
    compare("mixed", &mixed(tape));
}

#[cfg(test)]
#[test]
fn varied_cases() {
    for (tape, t) in mixed(released().0) {
        let p = Plan::new(&tape, t).unwrap();
        assert_eq!(p.solve(), scalar::solve(&p));
    }
}
