//! Independent FIFO stores drop offers at the door and compare serials
//! directly to the spoil cutoff. No marginal bits drive their decisions.

use super::{expiry_word::Bounded, peak, Buffers, Carrier, Change, Event, Event::*, Fault, Layout};
use std::collections::VecDeque;

// Include both repeated cutoffs and whole batches of cancellations.
pub(super) fn market(n: usize) -> Vec<Event> {
    let (mut seed, mut offered, mut cutoff) = (0x1234_5678u32, 0u32, 0);
    (0..n)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            match seed % 100 {
                0..=54 => {
                    offered += 1;
                    Offer
                }
                55..=91 => Serve,
                _ => {
                    cutoff = cutoff.max(offered.saturating_sub((seed >> 8) % 192));
                    Expire(cutoff)
                }
            }
        })
        .collect()
}

// A, B, C are successive bands of m labels. Arrange the unbounded
// FIFO in order C B A. Serve C to orphan it. Expiring B clears C in
// descending order WHILE orphaning B. Expiring A then clears B.
pub(super) fn bands(m: u32) -> Vec<Event> {
    let mut events = Vec::with_capacity(8 * m as usize + 5);
    for (e, n) in [
        (Offer, 2 * m),
        (Serve, m),
        (Offer, 2 * m),
        (Expire(2 * m), 1),
        (Offer, m),
        (Expire(3 * m), 1),
        (Offer, m),
        (Serve, m),
        (Expire(4 * m), 1),
        (Expire(5 * m), 1),
        (Expire(6 * m), 1),
    ] {
        events.extend(std::iter::repeat_n(e, n as usize));
    }
    events
}

fn contents(q: &Carrier, k: u32, direct: &VecDeque<u32>) {
    assert_eq!(q.stock(k) as usize, direct.len());
    let eligible = (0..q.live)
        .rev()
        .filter(|&p| q.fifo[(q.head + p as usize) % q.fifo.len()] < k);
    let suffix = eligible
        .take(direct.len())
        .map(|p| q.offered - q.live + p + 1);
    assert!(suffix.eq(direct.iter().rev().copied()));
    if q.live != 0 {
        let oldest = q.offered - q.live + 1;
        let index = q.expiry_index(q.fifo[q.head] as usize);
        assert_eq!(direct.front() == Some(&oldest), index < k as usize);
    }
}

// Rebuild the live label histogram independently and test the ordered
// bit searches even at prefixes where no matching event follows.
fn inspect_masks(q: &Carrier, counts: &mut [u32]) {
    counts.fill(0);
    for p in 0..q.live as usize {
        counts[q.fifo[(q.head + p) % q.fifo.len()] as usize] += 1;
    }
    assert_eq!(counts, q.counts);
    let mut excess = 0;
    let mut last = 0;
    let mut first = [None, None];
    for (j, &n) in counts.iter().enumerate() {
        let w = q.words[j / 64];
        let mask = 1 << (j % 64);
        let occupied = w.occupied & mask != 0;
        let orphan = occupied && n == 0;
        first[usize::from(!occupied)].get_or_insert(j);
        excess += n;
        assert!(excess >= u32::from(occupied));
        excess -= u32::from(occupied);
        assert_eq!(w.orphan & mask != 0, orphan);
        if orphan {
            last = j;
        }
    }
    assert_eq!(excess, 0);
    for (vacancy, expected) in [false, true].into_iter().zip(first) {
        if let Some(j) = expected {
            assert_eq!(q.first(vacancy), j);
        }
    }
    if !counts.is_empty() {
        assert_eq!(q.expiry_index(0), last);
    }
}

// On short words check the signed output AND the entire live identity
// sequence, after every event. On long tapes sample expensive contents
// checks but still compare every single admission, service and expiration.
fn verify(
    events: &[Event],
    peak: u32,
    stores: &mut [(u32, VecDeque<u32>)],
    buffers: &mut Buffers,
    mut observe: impl FnMut(i64),
) {
    for (_, store) in stores.iter_mut() {
        store.clear();
    }
    let mut q = buffers.start(peak).unwrap();
    let mut bounded = Bounded::new();
    let mut counts = vec![0; peak as usize];
    let (mut offered, mut retired) = (0, 0);
    let mut out = Vec::new();
    let mut small = Vec::new();
    for (i, &e) in events.iter().enumerate() {
        out.clear();
        small.clear();
        bounded.step(e, |c| small.push(c)).unwrap();
        q.step(e, |c| {
            out.push(c);
            observe(c.threshold);
        })
        .unwrap();
        match e {
            Offer => {
                offered += 1;
                assert_eq!(out.len(), 1);
                assert_eq!(out[0].serial, offered);
                assert!(out[0].threshold > 0);
            }
            Serve => {
                assert_eq!(out.len(), 1);
                if offered == retired {
                    assert_eq!(out[0], Change::default());
                } else {
                    retired += 1;
                    assert_eq!(out[0].serial, retired);
                    assert!(out[0].threshold < 0);
                }
            }
            Expire(x) => {
                let after = retired.max(x);
                for c in &out {
                    retired += 1;
                    assert_eq!(c.serial, retired);
                    assert!(c.threshold < 0);
                }
                assert_eq!(q.through, x);
                assert_eq!(retired, after);
            }
        }
        match e {
            Expire(_) => assert!(small.iter().eq(out.iter().filter(|c| c.threshold >= -64))),
            Offer | Serve => {
                assert_eq!(small.len(), 1);
                if out[0].threshold.unsigned_abs() > 64 {
                    assert_eq!(small[0], Change::default());
                } else {
                    assert_eq!(small[0].threshold, out[0].threshold);
                    if matches!(e, Offer) {
                        assert_eq!(small[0].serial, offered);
                    }
                }
            }
        }
        assert_eq!(q.live, offered - retired);
        let inspect = events.len() <= 16 || i % 32768 == 0 || i + 1 == events.len();
        if inspect {
            inspect_masks(&q, &mut counts);
        }
        for (k, store) in stores.iter_mut() {
            let affects =
                |c: &Change| c.threshold != 0 && c.threshold.unsigned_abs() <= u64::from(*k);
            match e {
                Offer => {
                    let accepted = store.len() < *k as usize;
                    if accepted {
                        store.push_back(offered);
                    }
                    assert_eq!(accepted, affects(&out[0]));
                }
                Serve => {
                    let id = store.pop_front();
                    assert_eq!(id.is_some(), affects(&out[0]));
                    if *k == 64 {
                        assert_eq!(id.unwrap_or(0), small[0].serial);
                    }
                }
                Expire(x) => {
                    let mut ids = out.iter().filter(|c| affects(c)).map(|c| c.serial);
                    while store.front().is_some_and(|&id| id <= x) {
                        assert_eq!(store.pop_front(), ids.next());
                    }
                    assert_eq!(ids.next(), None);
                }
            }
            if inspect {
                contents(&q, *k, store);
                if *k == 64 {
                    assert!(bounded.items().eq(store.iter().copied()));
                }
            }
        }
    }
}

const DEPTH: usize = 9;

#[cfg_attr(test, test)]
fn all_words() {
    fn visit(
        word: &mut [Event; DEPTH],
        i: usize,
        offered: u32,
        cutoff: u32,
        stores: &mut [(u32, VecDeque<u32>)],
        buffers: &mut Buffers,
    ) -> usize {
        if i == DEPTH {
            verify(word, DEPTH as u32, stores, buffers, |_| {});
            return 1;
        }
        let mut paths = 0;
        for e in [Offer, Serve]
            .into_iter()
            .chain((cutoff..=offered).map(Expire))
        {
            word[i] = e;
            let more = offered + u32::from(matches!(e, Offer));
            let next = if let Expire(x) = e { x } else { cutoff };
            paths += visit(word, i + 1, more, next, stores, buffers);
        }
        paths
    }
    let mut stores = (0..=DEPTH as u32 + 1)
        .chain([64])
        .map(|k| (k, VecDeque::new()))
        .collect::<Vec<_>>();
    let mut buffers = Buffers::reserve(DEPTH as u32).unwrap();
    assert_eq!(
        visit(&mut [Serve; DEPTH], 0, 0, 0, &mut stores, &mut buffers),
        171_369
    );
}

#[cfg_attr(test, test)]
fn mixed() {
    let tape = market(200_000);
    let n = peak(&tape).unwrap();
    assert!(n > 64);
    let mut stores = (0..=n + 1)
        .map(|k| (k, VecDeque::new()))
        .collect::<Vec<_>>();
    let mut buffers = Buffers::reserve(n).unwrap();
    verify(&tape, n, &mut stores, &mut buffers, |_| {});
}

pub(super) fn replacements(n: u32) -> Vec<Event> {
    std::iter::repeat_n(Offer, n as usize)
        .chain((0..n).flat_map(|_| [Serve, Offer]))
        .chain([Expire(n), Expire(2 * n)])
        .collect()
}

#[cfg_attr(test, test)]
fn repeated_label() {
    // After n replacements every stock bit is still set but all n
    // labels are 1. This exceeds a u16 counter. The first cutoff is
    // entirely stale and the second clears every bit in reverse order.
    let n = 100_000;
    let tape = replacements(n);
    assert_eq!(peak(&tape), Ok(n));
    let mut buffers = Buffers::reserve(n).unwrap();
    let mut stores =
        [0, 1, 63, 64, 65, 65535, 65536, n - 1, n, n + 1].map(|k| (k, VecDeque::new()));
    let mut expected = (1..=i64::from(n))
        .chain((0..n).flat_map(|_| [-1, 1]))
        .chain(-i64::from(n)..0);
    verify(&tape, n, &mut stores, &mut buffers, |j| {
        assert_eq!(expected.next(), Some(j));
    });
    assert_eq!(expected.next(), None);
}

#[cfg_attr(test, test)]
fn accepted_gaps() {
    // After losing 2..64 to age, the unbounded FIFO serves 65 while
    // capacity 64 serves 67. Then nothing expires at any k <= 64.
    let mut tape = vec![Offer; 66];
    tape.extend([Serve, Offer, Expire(64), Serve, Expire(67)]);
    let mut stores = (0..=67).map(|k| (k, VecDeque::new())).collect::<Vec<_>>();
    let mut buffers = Buffers::reserve(66).unwrap();
    let mut signed = Vec::new();
    verify(&tape, 66, &mut stores, &mut buffers, |v| signed.push(v));
    assert_eq!(&signed[signed.len() - 3..], &[-1, -66, -65]);

    // A short carrier can refuse before output. Replay the fixed tape
    // from empty in bounded mode only when 1..64 is the entire question.
    let mut q = buffers.start(64).unwrap();
    for &e in &tape[..64] {
        q.step(e, |_| {}).unwrap();
    }
    assert_eq!(q.step(tape[64], |_| unreachable!()), Err(Fault::Workspace));
    let mut bounded = Bounded::new();
    let mut served = Vec::new();
    for e in tape {
        bounded
            .step(e, |c| {
                if matches!(e, Serve) {
                    served.push(c.serial);
                }
            })
            .unwrap();
    }
    assert_eq!(served, [1, 67]);
    for x in [66, 68] {
        assert_eq!(
            bounded.step(Expire(x), |_| unreachable!()),
            Err(Fault::Cutoff)
        );
    }
}

#[cfg_attr(test, test)]
fn orphan_transfer() {
    for m in [1, 21, 64, 1366, 87_383] {
        let tape = bands(m);
        let n = 3 * m;
        assert_eq!(peak(&tape), Ok(n));
        let mut stores = [
            0,
            1,
            63,
            64,
            65,
            4095,
            4096,
            4097,
            m - 1,
            m,
            m + 1,
            2 * m - 1,
            2 * m,
            2 * m + 1,
            n - 1,
            n,
            n + 1,
            u32::MAX,
        ]
        .map(|k| (k, VecDeque::new()));
        let mut buffers = Buffers::reserve(n).unwrap();
        let m = i64::from(m);
        let minus = |v: i64| -v;
        let mut expected = (1..=2 * m)
            .chain((1..=m).map(minus))
            .chain(1..=m)
            .chain(2 * m + 1..=3 * m)
            .chain((m + 1..=2 * m).map(minus))
            .chain(m + 1..=2 * m)
            .chain((1..=m).map(minus))
            .chain(1..=m)
            .chain((1..=m).map(minus))
            .chain((m + 1..=3 * m).rev().map(minus));
        verify(&tape, n, &mut stores, &mut buffers, |v| {
            assert_eq!(expected.next(), Some(v));
        });
        assert_eq!(expected.next(), None);
    }
}

#[cfg_attr(test, test)]
fn layout_and_faults() {
    assert_eq!(peak(&[Serve, Expire(0)]), Ok(0));
    assert_eq!(peak(&[Expire(1)]), Err(Fault::Cutoff));
    assert_eq!(peak(&[Offer, Expire(1), Expire(0)]), Err(Fault::Cutoff));
    for (peak, words, nodes, bytes) in [
        (0, 0, 0, 0),
        (1, 1, 0, 24),
        (64, 1, 0, 528),
        (65, 2, 1, 576),
        (4096, 64, 1, 33_816),
        (4097, 65, 3, 33_888),
        (1_000_000, 15625, 250, 8_256_000),
        (u32::MAX, 67_108_864, 1_065_221, 35_459_045_488),
    ] {
        let l = Layout::new(peak);
        assert_eq!((l.words, l.nodes, l.bytes()), (words, nodes, bytes));
    }
    for which in 0..4 {
        let mut b = Buffers::reserve(65).unwrap();
        let mut q = b.start(65).unwrap();
        q.step(Offer, |_| {}).unwrap();
        match which {
            0 => {
                b.fifo.pop();
            }
            1 => {
                b.counts.pop();
            }
            2 => {
                b.words.pop();
            }
            _ => {
                b.nodes.pop();
            }
        }
        let before = b.clone();
        assert_eq!(b.start(65).unwrap_err(), Fault::Workspace);
        assert_eq!(b, before);
    }

    let mut b = Buffers::reserve(2).unwrap();
    let silent = |_: Change| panic!("unexpected output");
    let mut empty = b.start(0).unwrap();
    empty.step(Expire(0), silent).unwrap();
    empty
        .step(Serve, |c| assert_eq!(c, Change::default()))
        .unwrap();
    assert_eq!(empty.step(Offer, silent), Err(Fault::Workspace));

    let mut q = b.start(2).unwrap();
    for e in [Offer, Expire(1), Offer, Offer] {
        q.step(e, |_| {}).unwrap();
    }
    let before = format!("{q:?}");
    assert_eq!(q.step(Offer, silent), Err(Fault::Workspace));
    assert_eq!(q.step(Expire(0), silent), Err(Fault::Cutoff));
    assert_eq!(q.step(Expire(4), silent), Err(Fault::Cutoff));
    assert_eq!(format!("{q:?}"), before);
    q.step(Serve, |_| {}).unwrap();
    q.step(Offer, |c| {
        assert_eq!(
            c,
            Change {
                serial: 4,
                threshold: 1
            }
        )
    })
    .unwrap();

    // Start after a long, completely drained prefix. The final serial
    // remains usable even when there can be no next offer.
    let mut q = b.start(1).unwrap();
    q.offered = u32::MAX - 1;
    q.step(Offer, |_| {}).unwrap();
    let before = format!("{q:?}");
    assert_eq!(q.step(Offer, silent), Err(Fault::Serial));
    assert_eq!(format!("{q:?}"), before);
    q.step(Expire(u32::MAX), |c| {
        assert_eq!(
            c,
            Change {
                serial: u32::MAX,
                threshold: -1
            }
        )
    })
    .unwrap();
    q.step(Expire(u32::MAX), silent).unwrap();
}

pub(super) fn check() {
    all_words();
    mixed();
    accepted_gaps();
    repeated_label();
    orphan_transfer();
    layout_and_faults();
    println!(
        "expiry ok histories=171369 peak=262149 scratch={}",
        Layout::new(262_149).bytes()
    );
}
