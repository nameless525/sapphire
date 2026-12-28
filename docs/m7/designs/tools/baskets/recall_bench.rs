//! Prepared replays. One size scores changed events at K and the serial
//! picked there. All sizes score the total changes across k=1..K plus the
//! serial picked at one independently requested capacity per withdrawal.
use super::{words, Shelves};
use std::{collections::VecDeque, hint::black_box, time::Instant};

const N: usize = 32_768;
const ARMS: usize = 4;

#[derive(Clone, Copy)]
enum Event {
    Offer(u64),
    Serve(usize),
    Recall(u64),
}

fn prepare(name: &str, k: usize) -> Vec<Event> {
    let mut seed = 0x3141_5926u32;
    let mut draw = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    let mut q = VecDeque::with_capacity(k);
    let mut last = 0;
    let mut events = Vec::with_capacity(N);
    for i in 0..N {
        let mut offer = || {
            last += 2;
            Event::Offer(last)
        };
        let event = if i < k {
            offer()
        } else {
            match name {
                "mixed" => match draw() % 100 {
                    0..=49 => offer(),
                    50..=72 => Event::Serve(1 + draw() % k),
                    73..=74 => Event::Recall(last - 1),
                    _ if q.is_empty() => Event::Recall(last),
                    _ => Event::Recall(q[draw() % q.len()]),
                },
                "shuffle" if q.len() == k => Event::Recall(q[draw() % k]),
                "drain" if i % (4 * k) >= 3 * k => Event::Recall(q[draw() % q.len()]),
                "turnover" | "drain" if q.len() == k => Event::Serve(1 + draw() % k),
                _ => offer(),
            }
        };
        match event {
            Event::Offer(id) if q.len() < k => q.push_back(id),
            Event::Serve(_) => {
                q.pop_front();
            }
            Event::Recall(id) => {
                if let Ok(i) = q.binary_search(&id) {
                    q.remove(i);
                }
            }
            _ => {}
        }
        events.push(event);
    }
    events
}

type Score = (u64, u64);

// Give each capacity a fresh independent replay with one hot circular
// buffer. Serial order permits binary search even after arbitrary recalls.
fn direct<const ALL: bool>(events: &[Event], k: usize, q: &mut VecDeque<u64>) -> Score {
    let mut changed = 0;
    let mut picked = 0;
    let start = if ALL { 1 } else { k };
    for c in start..=k {
        q.clear();
        for &event in events {
            match event {
                Event::Offer(id) if q.len() < c => q.push_back(id),
                Event::Serve(watch) => {
                    let Some(id) = q.pop_front() else { continue };
                    if !ALL || watch == c {
                        picked += id;
                    }
                }
                Event::Recall(id) => {
                    if q.front().is_none_or(|&v| id < v) || id > *q.back().unwrap() {
                        continue;
                    }
                    let Ok(i) = q.binary_search(&id) else {
                        continue;
                    };
                    q.remove(i);
                }
                _ => continue,
            }
            changed += 1;
        }
    }
    (changed, picked)
}

fn indexed<const ALL: bool, const W: usize>(events: &[Event], s: &mut Shelves<W>) -> Score {
    let mut changed = 0;
    let mut picked = 0;
    for &event in events {
        let first = match event {
            Event::Offer(id) => s.offer(id).unwrap(),
            Event::Serve(watch) => {
                let pick = s.serve_at(if ALL { watch } else { s.limit }).unwrap();
                picked += pick.serial.unwrap_or(0);
                pick.first
            }
            Event::Recall(id) => s.recall(id).unwrap(),
        };
        if let Some(j) = first {
            changed += if ALL { (s.limit + 1 - j) as u64 } else { 1 };
        }
    }
    (changed, picked)
}

fn time<const W: usize>(arm: usize, events: &[Event], k: usize) -> (Score, u128) {
    let events = black_box(events);
    let mut q = black_box(VecDeque::with_capacity(k));
    let mut s = black_box(Shelves::<W>::new(k).unwrap());
    let start = Instant::now();
    let result = black_box(match arm {
        0 => direct::<false>(events, k, &mut q),
        1 => indexed::<false, W>(events, &mut s),
        2 => direct::<true>(events, k, &mut q),
        3 => indexed::<true, W>(events, &mut s),
        _ => unreachable!(),
    });
    (result, start.elapsed().as_nanos())
}

fn measure<const W: usize>(k: usize) {
    for name in ["mixed", "shuffle", "turnover", "drain"] {
        let events = prepare(name, k);
        let run = |arm| time::<W>(arm, &events, k);
        let one = run(0).0;
        assert_eq!(one, run(1).0);
        let all = run(2).0;
        assert_eq!(all, run(3).0);
        // Rotate in both directions. Each arm occupies each slot twice.
        for round in 0..2 * ARMS {
            let mut ns = [0; ARMS];
            for i in 0..ARMS {
                let arm = (round + if round < ARMS { i } else { ARMS - 1 - i }) % ARMS;
                let (score, elapsed) = run(arm);
                assert_eq!(score, if arm < 2 { one } else { all });
                ns[arm] = elapsed;
            }
            let state = std::mem::size_of::<Shelves<W>>();
            let temp = std::mem::size_of::<[u64; W]>();
            print!(
                "{name} {k} {N} {state} {temp} {} {} {} {} {round}",
                one.0, one.1, all.0, all.1
            );
            for t in ns {
                print!(" {t}");
            }
            println!();
        }
    }
}

pub(super) fn bench() {
    println!("case k n bytes rank_tmp changes_k picked_k changes_all picked_watch round direct_k_ns index_k_ns direct_all_ns index_all_ns");
    measure::<{ words(64) }>(64);
    measure::<{ words(256) }>(256);
    measure::<{ words(1024) }>(1024);
}

// Produce the exact same logical image via the existing single-ID
// operation. Give this arm a prebuilt contiguous list of all live IDs.
fn by_id<const W: usize>(s: &Shelves<W>, ids: &[u64], dst: &mut [u64]) {
    dst[0] = s.last;
    dst[1..].fill(0);
    for &id in ids {
        let rank = s.retained(id).unwrap().unwrap();
        dst[rank] = id;
    }
}

fn image_case<const W: usize>(k: usize, name: &str) {
    let mut s = Shelves::<W>::new(k).unwrap();
    let mut ids = Vec::with_capacity(k);
    for j in 1..=k as u64 {
        s.offer(j).unwrap();
        ids.push(j);
    }
    if name == "turnover" || name == "holes" {
        for j in 1..=k as u64 {
            s.serve().unwrap();
            s.offer(k as u64 + j).unwrap();
        }
        for id in &mut ids {
            *id += k as u64;
        }
    }
    if name == "holes" || name == "sparse" {
        let stride = if name == "holes" { 2 } else { k / 4 };
        ids.retain(|&id| {
            if id % stride as u64 != 0 {
                s.recall(id).unwrap().unwrap();
                false
            } else {
                true
            }
        });
    }
    let mut dst = vec![0u64; k + 1];
    let mut expected = dst.clone();
    by_id(&s, &ids, &mut expected);
    s.image(&mut dst).unwrap();
    assert_eq!(dst, expected);
    let mut rebuilt = Shelves::<W>::from_image(k, &dst).unwrap();
    rebuilt.image(&mut dst).unwrap();
    assert_eq!(dst, expected);
    // Keep slow point queries out of the time for the two bulk arms.
    // Each arm gets the same number of samples, with a separate batch size.
    let batch = [
        if ids.len() < 16 {
            256
        } else {
            (2048 / k).max(1)
        },
        (131_072 / k).max(8),
        (32_768 / k).max(4),
    ];
    for sample in 0..=6 {
        let mut measured = [0u128; 3];
        for slot in 0..3 {
            let arm = if sample <= 3 {
                (sample + slot) % 3
            } else {
                (sample + 3 - slot) % 3
            };
            let begin = Instant::now();
            for _ in 0..batch[arm] {
                match arm {
                    0 => by_id(black_box(&s), black_box(&ids), &mut dst),
                    1 => black_box(&s).image(&mut dst).unwrap(),
                    _ => {
                        rebuilt = Shelves::<W>::from_image(k, black_box(&expected)).unwrap();
                        black_box(&rebuilt);
                    }
                }
                black_box(&dst);
            }
            measured[arm] = begin.elapsed().as_nanos();
            if arm == 2 {
                rebuilt.image(&mut dst).unwrap();
            }
            assert_eq!(dst, expected);
        }
        if sample != 0 {
            println!(
                "{name} {k} {} {sample} {} {} {} {} {} {}",
                ids.len(),
                batch[0],
                measured[0],
                batch[1],
                measured[1],
                batch[2],
                measured[2]
            );
        }
    }
}

pub(super) fn images() {
    println!("case k live round point_n point_ns bulk_n bulk_ns load_n load_ns");
    for name in ["fresh", "turnover", "holes", "sparse"] {
        image_case::<{ words(64) }>(64, name);
        image_case::<{ words(1024) }>(1024, name);
        image_case::<{ words(4096) }>(4096, name);
    }
}
