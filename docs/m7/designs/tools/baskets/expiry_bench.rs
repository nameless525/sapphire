//! Warm, prepared tapes. Compare one FIFO at 64, eight at 8,16,..64 and
//! 64 at 1..64. The bounded control also covers 1..64. The carrier computes
//! unbounded thresholds throughout. Clip only its score. Allocation, tape
//! generation, peak discovery and I/O are outside the timer. All controls
//! reset their state inside it.

use super::{
    expiry_checks::{bands, market, replacements},
    expiry_word::Bounded,
    peak, Buffers, Change, Event,
    Event::*,
    Layout,
};
use std::{hint::black_box, mem::size_of_val, time::Instant};

const K: usize = 64;
const ARMS: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Score {
    accepted: u64,
    served: u64,
    spoiled: u64,
}

impl Score {
    #[inline]
    fn add<const N: usize>(&mut self, e: Event, c: Change) {
        if c.threshold != 0 {
            let stride = (K / N) as u64;
            let weight = (K as u64 + stride).saturating_sub(c.threshold.unsigned_abs()) / stride;
            match e {
                Offer => self.accepted += weight,
                Serve => self.served += weight,
                Expire(_) => self.spoiled += weight,
            }
        }
    }
}

// Event-major direct baseline. No shifting or allocator calls. Reads
// and writes are monotone and bounded by the prepared offer count.
#[derive(Clone, Copy)]
struct Queue {
    ids: [u32; K],
    read: u32,
    write: u32,
}

const EMPTY: Queue = Queue {
    ids: [0; K],
    read: 0,
    write: 0,
};

fn direct<const N: usize>(events: &[Event], queues: &mut [Queue; K]) -> Score {
    let queues = &mut queues[..N];
    for q in queues.iter_mut() {
        q.read = 0;
        q.write = 0;
    }
    let (mut serial, mut served) = (0u32, 0u64);
    for &event in events {
        match event {
            Offer => {
                serial += 1;
                for (i, q) in queues.iter_mut().enumerate() {
                    if (q.write - q.read) < ((i + 1) * (K / N)) as u32 {
                        q.ids[q.write as usize % K] = serial;
                        q.write += 1;
                    }
                }
            }
            Serve => {
                for q in queues.iter_mut() {
                    let hit = u32::from(q.read != q.write);
                    q.read += hit;
                    served += u64::from(hit);
                }
            }
            Expire(x) => {
                for q in queues.iter_mut() {
                    while q.read < q.write && q.ids[q.read as usize % K] <= x {
                        q.read += 1;
                    }
                }
            }
        }
    }
    let accepted = queues.iter().map(|q| u64::from(q.write)).sum();
    let retired: u64 = queues.iter().map(|q| u64::from(q.read)).sum();
    Score {
        accepted,
        served,
        spoiled: retired - served,
    }
}

fn projected<const N: usize>(events: &[Event], buffers: &mut Buffers, peak: u32) -> Score {
    let mut q = buffers.start(peak).unwrap();
    let mut score = Score::default();
    for &e in events {
        q.step(e, |c| score.add::<N>(e, c)).unwrap();
    }
    score
}

fn bounded(events: &[Event]) -> Score {
    let mut q = Bounded::new();
    let mut score = Score::default();
    for &e in events {
        q.step(e, |c| score.add::<K>(e, c)).unwrap();
    }
    score
}

fn measure(name: &str, events: &[Event]) {
    let bound = peak(events).unwrap();
    let mut buffers = Buffers::reserve(bound).unwrap();
    let mut queues = [EMPTY; K];
    let one = projected::<1>(events, &mut buffers, bound);
    let eight = projected::<8>(events, &mut buffers, bound);
    let all = projected::<K>(events, &mut buffers, bound);
    let expected = [one, eight, all, all, all];
    let mut replay = |arm, events: &[Event]| match arm {
        0 => direct::<1>(events, &mut queues),
        1 => direct::<8>(events, &mut queues),
        2 => direct::<K>(events, &mut queues),
        3 => bounded(events),
        4 => projected::<K>(events, &mut buffers, bound),
        _ => unreachable!(),
    };
    for (arm, score) in expected.into_iter().enumerate() {
        assert_eq!(replay(arm, events), score);
    }
    // Each arm runs in each position twice, once per rotation direction.
    for round in 0..2 * ARMS {
        let mut times = [0; ARMS];
        for i in 0..ARMS {
            let arm = (round + if round < ARMS { i } else { ARMS - 1 - i }) % ARMS;
            let start = Instant::now();
            let score = black_box(replay(arm, black_box(events)));
            times[arm] = start.elapsed().as_nanos();
            assert_eq!(score, expected[arm]);
        }
        print!(
            "{name} {} {} {bound} {} {} {} {} {round}",
            events.len(),
            size_of_val(events),
            Layout::new(bound).bytes(),
            all.accepted,
            all.served,
            all.spoiled
        );
        for ns in times {
            print!(" {ns}");
        }
        println!();
    }
}

pub(super) fn bench() {
    println!("case events input_bytes peak carrier_bytes accepted_sum served_sum spoiled_sum round direct_one_ns direct_eight_ns direct_all_ns bounded_ns carrier_ns");
    measure("mixed", &market(250_000));
    let stale = (1..=62_500)
        .flat_map(|i| [Offer, Serve, Expire(i), Serve])
        .collect::<Vec<_>>();
    measure("stale", &stale);
    drop(stale);
    let rolling = std::iter::repeat_n(Offer, 4097)
        .chain((1..=125_000).flat_map(|i| [Expire(i), Offer]))
        .collect::<Vec<_>>();
    measure("rolling", &rolling);
    drop(rolling);
    measure("replace", &replacements(100_000));
    measure("bands", &bands(87_383));
}
