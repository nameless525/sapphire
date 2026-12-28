//! Optional paired timings. Inputs, scratch and both output buffers exist
//! before each timer starts. Verify the complete outputs after every pair.
use super::*;
use std::{hint::black_box, time::Instant};

fn pairs<T: PartialEq>(name: &str, mut old: T, mut new: T, mut run: impl FnMut(bool, &mut T)) {
    run(false, &mut old);
    run(true, &mut new);
    assert!(old == new, "{name} warmup");
    if cfg!(test) {
        return;
    } // parity only under --test
    print!("{name}");
    for i in 0..12 {
        let mut time = [0; 2];
        for arm in [i % 2, 1 - i % 2] {
            let output = if arm == 0 { &mut old } else { &mut new };
            let start = Instant::now();
            run(arm == 1, black_box(output));
            black_box(&*output);
            time[arm] = start.elapsed().as_nanos();
        }
        assert!(old == new, "{name} pair {i}");
        print!(" {} {}", time[0], time[1]);
    }
    println!();
}

fn all_rows(name: &str, rows: &[Needs], size: usize, duration: u64, bands: [Band; 7]) {
    let output = vec![ZERO; rows.len()];
    pairs(name, output.clone(), output, |candidate, out| {
        let rows = black_box(rows);
        let bands = black_box(bands);
        let segments = black_box(&NIGHT[..]);
        let short = duration <= 5400;
        let mut first = 0;
        if candidate {
            let recipe = Recipe::new(segments, bands).unwrap();
            let plan = (!short).then(|| recipe.prepare());
            for (i, chunk) in groups(rows, size).enumerate() {
                let start = START + (i % 4) as u64;
                let g = Group::new(start, chunk).unwrap();
                let (answer, _) = match &plan {
                    Some(plan) => g.project_prepared(plan, start, start + duration),
                    None => g.project(&recipe, start, start + duration),
                }
                .unwrap();
                for j in 0..chunk.len() {
                    out[first + j] = answer.stop(j).unwrap();
                }
                first += chunk.len();
            }
        } else {
            let p = Pattern::new(segments, bands).unwrap();
            let plan = (!short).then(|| p.prepare());
            for (i, chunk) in groups(rows, size).enumerate() {
                let now = START + (i % 4) as u64;
                let q = Query {
                    origin: now,
                    now,
                    through: now + duration,
                    q: [0; 7],
                };
                let end = first + chunk.len();
                expanded(chunk, &p, plan.as_ref(), q, &mut out[first..end]);
                first = end;
            }
        }
    });
}

// All dates, all tied raw slots and every tied bit, without other rows' bars.
#[derive(Clone, PartialEq)]
struct Report {
    cuts: Vec<(u64, usize)>,
    ties: Vec<(usize, u8)>,
}

impl Report {
    fn new(cuts: usize, ties: usize) -> Self {
        Self {
            cuts: Vec::with_capacity(cuts),
            ties: Vec::with_capacity(ties),
        }
    }
    fn clear(&mut self) {
        self.cuts.clear();
        self.ties.clear();
    }
    fn cut(&mut self, at: u64) {
        self.cuts.push((at, self.ties.len()));
    }
}

fn alarms_only(rows: &[Needs]) {
    let report = || Report::new(99, rows.len());
    pairs("night-ties", report(), report(), |candidate, out| {
        out.clear();
        let rows = black_box(rows);
        let bands = black_box(ARMED);
        let segments = black_box(&NIGHT[..]);
        if candidate {
            let recipe = Recipe::new(segments, bands).unwrap();
            let plan = recipe.prepare();
            for (i, chunk) in groups(rows, LIMIT).enumerate() {
                let now = START + (i % 4) as u64;
                let g = Group::new(now, chunk).unwrap();
                let (next, e) = g.project_prepared(&plan, now, now + 43_200).unwrap();
                for tie in next.ties() {
                    out.ties.push(tie);
                }
                out.cut(e.at);
            }
        } else {
            let p = Pattern::new(segments, bands).unwrap();
            let plan = p.prepare();
            for (i, chunk) in groups(rows, LIMIT).enumerate() {
                let now = START + (i % 4) as u64;
                let mut through = now + 43_200;
                let first = out.ties.len();
                for (j, &q) in chunk.iter().enumerate() {
                    let stop = p
                        .project(
                            &plan,
                            Query {
                                origin: now,
                                now,
                                through,
                                q,
                            },
                        )
                        .unwrap()
                        .0;
                    if stop.at < through {
                        out.ties.truncate(first);
                        through = stop.at;
                    }
                    if stop.hit != 0 {
                        out.ties.push((j, stop.hit));
                    }
                }
                out.cut(through);
            }
        }
    });
}

fn edits(name: &str, turns: usize, width: usize, dense: bool) {
    let report = || Report::new(turns, turns * LIMIT);
    let base = [[if dense { 4100 } else { 24000 }; 7]; LIMIT];
    let mut scratch = base;
    // One turn clears the former alarm and writes width slots, one of them
    // triggering the unique next alarm in sparse cases. No projection commits.
    let mut changes = vec![];
    for turn in 0..turns {
        let slot = (turn * 173) % LIMIT;
        changes.push(((slot + LIMIT - 173) % LIMIT, base[0]));
        for j in 0..width {
            let mut q = base[0];
            q[5] += ((turn + j) % 1024) as u16;
            if j == 0 && !dense {
                q[0] = 5200 + (turn % 250) as u16;
            }
            changes.push(((slot + j) % LIMIT, q));
        }
    }
    pairs(name, report(), report(), |candidate, out| {
        let steps = [Segment {
            seconds: 4096,
            rate: [-1, 0, 0, 0, 0, 0, 0],
        }];
        let recipe = Recipe::new(black_box(&steps), black_box(ARMED)).unwrap();
        out.clear();
        scratch.copy_from_slice(black_box(&base));
        let edits = black_box(&changes).chunks_exact(width + 1);
        if candidate {
            let mut index = Index::new(START, 0, &mut scratch).unwrap();
            for batch in edits {
                for &(slot, q) in batch {
                    index.replace(index.revision(), slot, Some(q)).unwrap();
                }
                let f = index
                    .forecast(index.revision(), &recipe, START, START + 4096, false)
                    .unwrap();
                f.ties(|j, hit| out.ties.push((j, hit)));
                out.cut(f.event().at);
            }
        } else {
            for batch in edits {
                for &(slot, q) in batch {
                    scratch[slot] = q;
                }
                let group = Group::new(START, &scratch).unwrap();
                let (next, e) = group.project(&recipe, START, START + 4096).unwrap();
                for tie in next.ties() {
                    out.ties.push(tie);
                }
                out.cut(e.at);
            }
        }
    });
}

pub(super) fn run() {
    let rows = city();
    all_rows("night-all", &rows, LIMIT, 43_200, ARMED);
    alarms_only(&rows);
    all_rows("direct-183", &rows, LIMIT, 183, ARMED);
    all_rows(
        "opening-all",
        &rows,
        LIMIT,
        183,
        [Band {
            lo: 50000,
            hi: FULL,
        }; 7],
    );
    all_rows("singleton-183", &rows, 1, 183, ARMED);
    edits("two-edits", 256, 1, false);
    edits("dense-ties", 256, 1, true);
    edits("33-edits", 128, 32, false);
    edits("1025-edits", 16, 1024, false);
}
