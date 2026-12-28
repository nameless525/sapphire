//! Optional paired host measurements. Verification has no time limit gate.
#![forbid(unsafe_code)]
use commute::booking::{exchange, Layout, Positions};
use commute::cohorts::Anchors;
use commute::history::{self, Choice};
use commute::index::{Census, Reads, JOBS};
use commute::panel::{self, Place, REQUESTS};
use std::hint::black_box;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Posting {
    roles: Positions,
    layout: [Layout; JOBS],
    cursor: u64,
}
fn post(index: &Census, opening: &Posting) -> Posting {
    let mut next = *opening;
    next.roles = exchange(index, &opening.roles, &mut next.layout, opening.cursor).unwrap();
    next
}

fn panel(
    index: &Census,
    roles: &Positions,
    ids: &[u32; REQUESTS],
    together: bool,
) -> [Place; REQUESTS] {
    if together {
        let reply = panel::together(index, roles, ids, 100_000).unwrap();
        reply.entries().try_into().unwrap()
    } else {
        std::array::from_fn(|i| Place::from_pair(roles.locate(index, ids[i]).unwrap()))
    }
}

fn delta(old: Reads, new: Reads) -> [u64; 5] {
    [
        new.calls - old.calls,
        new.labels - old.labels,
        new.words - old.words,
        new.probes - old.probes,
        new.hits - old.hits,
    ]
}

fn orders(count: usize) -> Vec<Vec<usize>> {
    fn append(count: usize, prefix: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if prefix.len() == count {
            out.push(prefix.clone());
            return;
        }
        for j in 0..count {
            if !prefix.contains(&j) {
                prefix.push(j);
                append(count, prefix, out);
                prefix.pop();
            }
        }
    }
    let mut all = Vec::new();
    append(count, &mut Vec::new(), &mut all);
    assert!(all.len() == 6 || all.len() == 24);
    all
}

// One complete comparison precedes any timing. Record each variant in
// every order. The black box consumes full outputs in the timed loop.
fn run<T: Eq>(
    name: &str,
    indexes: &[&Census],
    repetitions: usize,
    timed: bool,
    operation: impl Fn(usize, &Census) -> T,
) {
    let all = orders(indexes.len());
    let reference = operation(0, indexes[0]);
    let mut prices = Vec::new();
    for (j, &source) in indexes.iter().enumerate() {
        let before = source.meter();
        assert!(operation(j, source) == reference);
        let price = delta(before, source.meter());
        println!(
            "cost {name} {j} {} {} {} {} {}",
            price[0], price[1], price[2], price[3], price[4]
        );
        prices.push(price);
    }
    if !timed {
        return;
    }
    for round in 0..24 {
        let mut ns = [0u128; 4];
        for &j in &all[round % all.len()] {
            let index = indexes[j];
            let before = index.meter();
            let start = Instant::now();
            for _ in 0..repetitions {
                black_box(operation(black_box(j), black_box(index)));
            }
            ns[j] = start.elapsed().as_nanos();
            assert_eq!(
                delta(before, index.meter()),
                prices[j].map(|n| n * repetitions as u64)
            );
        }
        print!("time {name} {round} {repetitions}");
        for n in &ns[..indexes.len()] {
            print!(" {n}");
        }
        println!();
    }
}

fn main() {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    assert!(args.len() == 2 && (args[0] == "--bench" || args[0] == "--check"));
    let timed = args[0] == "--bench";
    let cut = std::fs::read(&args[1]).unwrap();
    let prefix = Census::compact();
    let planes = Census::build();
    let (sparse, anchors) = Anchors::fused();
    let indexes = [&prefix, &planes, &sparse, &sparse];
    for source in &indexes[..3] {
        assert!(source.check());
    }

    // Pin the actual opening and closing the appointment history produced.
    let mut open = None;
    let mut closed = None;
    let final_state = history::replay(&planes, &anchors, Choice::Sell, &cut, |state, n, slot| {
        if (n, slot) == (17, 23) {
            open = Some(Posting {
                roles: state.roles,
                layout: state.layout,
                cursor: state.cursor,
            });
        }
        if (n, slot) == (18, 0) {
            closed = Some((state.roles, state.layout));
        }
    });
    let opening = open.unwrap();
    let result = post(&sparse, &opening);
    assert_eq!((result.roles, result.layout), closed.unwrap());
    assert_eq!(result.roles, final_state.roles);
    run("exchange", &indexes[..3], 2, timed, |_, index| {
        post(index, black_box(&opening))
    });
    run("month", &indexes[..3], 1, timed, |_, index| {
        history::replay(index, &anchors, Choice::Sell, black_box(&cut), |_, _, _| {})
    });

    for ((name, repeat), ids) in [("named", 64), ("near", 16), ("far", 16)]
        .into_iter()
        .zip(panel::controls())
    {
        let work = panel::together(&sparse, &result.roles, &ids, 100_000)
            .unwrap()
            .cost;
        println!(
            "scan {name} {} {} {} {}",
            work.misses, work.pages, work.labels, work.comparisons
        );
        run(name, &indexes, repeat, timed, |j, index| {
            panel(index, black_box(&result.roles), black_box(&ids), j == 3)
        });
    }
}
