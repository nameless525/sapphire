//! Independent Studio controls. No packed sums enter the proofs.

use super::scalar::{iterate, pairs, STEP, UNKNOWN};
use super::tape::{Answer, Error, Outcome, Tape};

// Prove necessity and sufficiency of the recurrence to arbitrary length.
// A live node retains a pair set, two visible signs, two T flags and F.
fn induction() -> usize {
    let mut states = vec![(15, UNKNOWN, UNKNOWN, false, false, false)];
    let mut index = 0;
    while index < states.len() {
        let (set, older, last, old_t, last_t, last_f) = states[index];
        for (report, row) in STEP.iter().enumerate() {
            let next = row[set] as usize;
            let a = report < 2 && last == 1 - report;
            let b = report < 2 && older == 1 - report;
            assert_eq!(next == 0, a && last_f);
            if next == 0 {
                continue;
            }
            let f = b && old_t;
            let t = a || f;
            // Last input 0 permits pairs 00 and 10. Only 00 alone
            // forces the next majority to 0. Likewise for 1.
            assert_eq!(next & 0b1010 == 0, t && report == 0);
            assert_eq!(next & 0b0101 == 0, t && report == 1);
            assert_eq!(next == 1, f && report == 0);
            assert_eq!(next == 8, f && report == 1);
            let node = (next, last, report, last_t, t, f);
            if !states.contains(&node) {
                states.push(node);
            }
        }
        index += 1;
    }
    assert_eq!(index, 21);
    index
}

fn compare(t: Tape, expected: Outcome) {
    assert_eq!(t.analyze(), expected, "{t:?}");
    assert_eq!(t.solve::<false>(), expected, "{t:?}");
    assert_eq!(iterate(t), expected, "{t:?}");
    assert_eq!(pairs(t), expected, "{t:?}");
    if t.length == 4 {
        assert_eq!(super::bench::four(t), expected, "{t:?}");
    }
}

fn subsets(word: u64) -> impl Iterator<Item = u64> {
    std::iter::successors(Some(word), move |&m| (m != 0).then(|| (m - 1) & word))
}

fn rank(mask: u64, heard: u64) -> (u32, u32, u64) {
    ((mask & !heard).count_ones(), mask.count_ones(), mask)
}

// For each prefix size enumerate every underlying word including the
// extra input for the forecast. Bit 0 means possible loop, bit 1 cross.
fn literal(n: u32) -> Vec<u8> {
    let mut table = vec![0; 1 << (2 * n)];
    for word in 0u64..1 << (n + 3) {
        let mut outputs = 0;
        for j in 0..=n {
            outputs |= u64::from(((word >> j) & 7).count_ones() >= 2) << j;
        }
        for r in 0..1 << n {
            table[((r << n) | (outputs & r)) as usize] |= 1 << (outputs >> n);
        }
    }
    table
}

fn exhaustive() -> (usize, usize) {
    const N: u32 = 7;
    let truth: Vec<_> = (0..=N).map(literal).collect();
    let mut stats = (0, 0, 0, 0);
    for length in 0..=N {
        let mut counts = (0, 0, 0, 0);
        for released in 0..1u64 << length {
            for cross in subsets(released) {
                counts.0 += 1;
                let result = |n, mask| {
                    let r = mask & ((1u64 << n) - 1);
                    truth[n as usize][((r << n) | (r & cross)) as usize]
                };
                let answer = result(length, released);
                counts.1 += usize::from(answer == 0);
                let mut forced = 0;
                for j in 1..=length {
                    let value = result(j, released);
                    if value == 1 || value == 2 {
                        assert_eq!(value, 1 << ((cross >> (j - 1)) & 1));
                        forced |= 1 << (j - 1);
                    }
                }
                let best = |heard| {
                    if answer == 3 {
                        return 0;
                    }
                    subsets(released)
                        .filter(|&mask| result(length, mask) == answer)
                        .min_by_key(|&p| rank(p, heard))
                        .unwrap()
                };
                let shortest = best(0);
                for heard in subsets(released) {
                    let t = Tape {
                        length,
                        released,
                        cross,
                        heard,
                    };
                    if answer == 0 {
                        compare(t, Err(Error::Contradiction));
                    } else {
                        let basis = best(heard);
                        counts.2 += 1;
                        counts.3 += usize::from(basis.count_ones() > shortest.count_ones());
                        compare(
                            t,
                            Ok(Answer {
                                forced,
                                basis,
                                needed: basis & !heard,
                            }),
                        );
                    }
                }
            }
        }
        stats = counts;
    }
    assert_eq!(stats, (2187, 156, 67085, 72));
    (stats.0, stats.2)
}

// Exact optimization at 64 dates, independent of the chain theorem.
// Keep the best premise set per reachable recognizer state. Appending
// identical later choices preserves the ranking of any two prefixes.
fn dynamic(t: Tape) -> Outcome {
    let mut costs = [None; 16];
    costs[15] = Some(0u64);
    let mut full = 15;
    let mut forced = 0;
    for j in 0..t.length {
        let bit = 1u64 << j;
        let sign = if t.released & bit != 0 {
            usize::from(t.cross & bit != 0)
        } else {
            UNKNOWN
        };
        full = STEP[sign][full] as usize;
        if full == 0 {
            return Err(Error::Contradiction);
        }
        if full == 1 || full == 8 {
            forced |= bit;
        }
        let mut next = [None; 16];
        for (state, prior) in costs.iter().enumerate() {
            if let Some(p) = prior {
                for (symbol, proof) in [(UNKNOWN, *p), (sign, p | bit)] {
                    let dest = STEP[symbol][state] as usize;
                    if next[dest].map_or(true, |q| rank(proof, t.heard) < rank(q, t.heard)) {
                        next[dest] = Some(proof);
                    }
                }
            }
        }
        costs = next;
    }
    let basis = if full == 1 || full == 8 {
        costs[full].unwrap()
    } else {
        0
    };
    Ok(Answer {
        forced,
        basis,
        needed: basis & !t.heard,
    })
}

fn boundaries() -> u32 {
    let mut t = Tape {
        length: 64,
        released: 0xaaaa_aaaa_aaaa_aaab,
        cross: 0x8888_8888_8888_8889,
        heard: 0,
    };
    compare(t, dynamic(t));
    assert_eq!(t.analyze().unwrap().needed, t.released);
    let essential = t.released.count_ones();
    for j in 0..64 {
        let bit = 1 << j;
        if t.released & bit != 0 {
            let less = Tape {
                released: t.released ^ bit,
                cross: t.cross & !bit,
                ..t
            };
            assert_eq!(less.analyze().unwrap().basis, 0);
            compare(less, dynamic(less));
        }
    }
    // Check both parity lanes, both signs, and a contradiction at bit 63.
    for length in 4..=64 {
        t.length = length;
        t.released = 0b1011 << (length - 4);
        t.cross = 0b0010 << (length - 4);
        for _ in 0..2 {
            compare(t, dynamic(t));
            assert_eq!(t.analyze().unwrap().basis, t.released);
            if length < 64 {
                let next = 1 << length;
                let cross = t.cross | if t.cross & (next >> 1) == 0 { next } else { 0 };
                compare(
                    Tape {
                        length: length + 1,
                        released: t.released | next,
                        cross,
                        heard: 0,
                    },
                    Err(Error::Contradiction),
                );
            }
            t.cross ^= t.released;
        }
    }
    for (length, released, cross, heard) in [
        (65, 0, 0, 0),
        (u32::MAX, 0, 0, 0),
        (0, 1, 0, 0),
        (63, 1 << 63, 0, 0),
        (64, 0, 1, 0),
        (64, 0, 0, 1),
        (3, 5, 2, 0),
    ] {
        compare(
            Tape {
                length,
                released,
                cross,
                heard,
            },
            Err(Error::InvalidTape),
        );
    }
    assert_eq!(essential, 33);
    essential
}

pub(super) fn run() {
    let states = induction();
    let (slates, deliveries) = exhaustive();
    let essential = boundaries();
    for length in 1..=64 {
        for t in super::bench::corpus(length, 128) {
            compare(t, dynamic(t));
        }
    }
    println!("D30 recollection passed {states} states, {slates} slates, {deliveries} deliveries, {essential} essential reports");
}
