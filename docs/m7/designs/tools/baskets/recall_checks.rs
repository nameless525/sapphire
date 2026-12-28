//! Independent physical queues and an exact high-capacity turnover case.
use super::{words, Fault, Pick, Shelves, MAX_CAPACITY};

#[derive(Clone, Copy)]
enum Event {
    Offer(u64),
    Serve,
    Recall(u64),
}

fn step<const W: usize>(s: &mut Shelves<W>, qs: &mut [Vec<u64>], event: Event, watch: usize) {
    let first = match event {
        Event::Offer(id) => s.offer(id).unwrap(),
        Event::Serve => {
            let Pick { first, serial } = s.serve_at(watch).unwrap();
            assert_eq!(serial, qs[watch].first().copied());
            first
        }
        Event::Recall(id) => {
            let before = s.retained(id).unwrap();
            assert_eq!(s.recall(id).unwrap(), before);
            before
        }
    };
    for (k, q) in qs.iter_mut().enumerate() {
        let n = q.len();
        match event {
            Event::Offer(id) if n < k => q.push(id),
            Event::Serve if n != 0 => {
                q.remove(0);
            }
            Event::Recall(id) => q.retain(|&v| v != id),
            _ => {}
        }
        assert_eq!(first.is_some_and(|j| j <= k), n != q.len());
        assert_eq!(s.stock(k), Ok(q.len()));
    }
}

fn inspect<const W: usize>(s: &Shelves<W>, qs: &[Vec<u64>]) {
    let mut heads = vec![None; s.limit + 1];
    let mut n = qs[s.limit].len();
    s.memberships(|m| {
        n -= 1;
        assert_eq!(qs[s.limit][n], m.serial);
        assert_eq!(qs.iter().position(|q| q.contains(&m.serial)), Some(m.first));
        if let Some(end) = m.head_through {
            assert!(m.first <= end);
            for p in &mut heads[m.first..=end] {
                assert!(p.replace(m.serial).is_none());
            }
        }
    });
    assert_eq!(n, 0);
    for (k, q) in qs.iter().enumerate() {
        assert_eq!(heads[k], q.first().copied());
        for (i, &id) in q.iter().enumerate() {
            assert_eq!(s.item(k, i), Ok(Some(id)));
            assert_eq!(s.position(k, id), Ok(Some(i)));
        }
        assert_eq!(s.item(k, q.len()), Ok(None));
    }
    for &id in &qs[s.limit] {
        let first = qs.iter().position(|q| q.contains(&id)).unwrap();
        assert_eq!(s.retained(id), Ok(Some(first)));
        assert_eq!(s.position(first - 1, id), Ok(None));
    }
}

// Include a recall of every past offer, even a refusal or an already
// departed one. Renumbering the serials in increasing order is immaterial.
fn visit(s: &Shelves<1>, qs: &[Vec<u64>], depth: usize) -> usize {
    if depth == 0 {
        return 1;
    }
    let events = [Event::Offer(s.last + 1), Event::Serve]
        .into_iter()
        .chain((1..=s.last).map(Event::Recall));
    let mut leaves = 0;
    for event in events {
        let (mut copy, mut direct) = (s.clone(), qs.to_vec());
        step(&mut copy, &mut direct, event, depth % qs.len());
        inspect(&copy, &direct);
        leaves += visit(&copy, &direct, depth - 1);
    }
    leaves
}

#[cfg_attr(test, test)]
fn every_history() {
    let s = Shelves::new(4).unwrap();
    assert_eq!(visit(&s, &vec![vec![]; 5], 8), 21_147);
}

#[cfg_attr(test, test)]
fn many_compactions() {
    let mut seed = 0x9e37_79b9u32;
    for k in [1, 2, 31, 32, 33, 63, 64, 65, 127, 256, 257] {
        let mut s = Shelves::<{ words(257) }>::new(k).unwrap();
        let mut qs = vec![vec![]; k + 1];
        let mut next = u64::MAX - 2 * 4096;
        for i in 0..4096 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let x = seed as usize;
            let event = if i < k || x % 100 < 52 {
                next += 2;
                Event::Offer(next)
            } else if x % 100 < 72 {
                Event::Serve
            } else if qs[k].is_empty() || x % 100 >= 98 {
                Event::Recall(next - 1)
            } else {
                Event::Recall(qs[k][(x / 100) % qs[k].len()])
            };
            let watch = (x / 65536) % (k + 1);
            step(&mut s, &mut qs, event, watch);
            assert_eq!(s.item(watch, 0), Ok(qs[watch].first().copied()));
            if i % 509 == 0 || i == 4095 {
                inspect(&s, &qs);
            }
        }
    }
}

#[cfg_attr(test, test)]
fn distinct_heads() {
    // Fill, then K times take one and replace it. Every new offer has
    // gate 1. At k the last k offers remain and the next picks all differ.
    const K: usize = MAX_CAPACITY;
    let mut s = Shelves::<{ words(K) }>::new(K).unwrap();
    let base = u64::MAX - 2 * K as u64;
    for i in 1..=K {
        assert_eq!(s.offer(base + i as u64), Ok(Some(i)));
    }
    for i in 1..=K {
        assert_eq!(s.serve(), Some(1));
        assert_eq!(s.offer(base + (K + i) as u64), Ok(Some(1)));
    }
    for k in 1..=K {
        assert_eq!(s.item(k, 0), Ok(Some(u64::MAX - (k - 1) as u64)));
    }
    // In this state each serial's membership threshold is its original
    // rank from newest. Recalls alone never change any survivor's rank.
    for i in 0..K {
        let r = (i * 2053) % K;
        let id = u64::MAX - r as u64;
        assert_eq!(s.recall(id), Ok(Some(r + 1)));
        assert_eq!(s.recall(id), Ok(None));
    }
    assert_eq!(s.serve(), None);
}

#[cfg_attr(test, test)]
fn refusal_and_limits() {
    use Fault::*;
    for k in [0, MAX_CAPACITY + 1, usize::MAX] {
        assert!(matches!(Shelves::<1>::new(k), Err(Capacity)));
    }
    assert!(matches!(Shelves::<1>::new(33), Err(Workspace)));
    let mut s = Shelves::<1>::new(2).unwrap();
    assert_eq!(
        s.serve_at(0),
        Ok(Pick {
            first: None,
            serial: None
        })
    );
    assert_eq!(s.offer(0), Err(Serial));
    assert_eq!(s.offer(3), Ok(Some(1)));
    assert_eq!(s.offer(7), Ok(Some(2)));
    assert_eq!(s.offer(10), Ok(None)); // consumed even though full
    let before = s.clone();
    assert_eq!(s.offer(10), Err(Serial));
    assert_eq!(s.offer(9), Err(Serial));
    assert_eq!(s.recall(11), Err(Serial));
    assert_eq!(s.recall(0), Err(Serial));
    assert_eq!(s.recall(6), Ok(None));
    assert_eq!(s.recall(10), Ok(None));
    assert_eq!(s.position(1, 10), Ok(None));
    assert_eq!(s.position(1, 11), Err(Serial));
    assert_eq!(s.serve_at(usize::MAX), Err(Capacity));
    assert_eq!(s.item(1, 3), Err(Index));
    assert!(s == before);
    assert_eq!(
        s.serve_at(0),
        Ok(Pick {
            first: Some(1),
            serial: None
        })
    );
    assert_eq!(s.offer(u64::MAX), Ok(Some(1)));
    assert_eq!(s.item(2, 0), Ok(Some(7)));
    assert_eq!(
        s.serve_at(1),
        Ok(Pick {
            first: Some(1),
            serial: Some(u64::MAX)
        })
    );
    assert_eq!(s.recall(u64::MAX), Ok(Some(2)));
    assert_eq!(s.offer(u64::MAX), Err(Serial));
}

pub(super) fn check() {
    every_history();
    many_compactions();
    distinct_heads();
    refusal_and_limits();
    continuation_and_bulk_heads();
    impossible_images();
    exact_image_language();
    println!("recall ok histories=21147 max={MAX_CAPACITY}");
}

// Trusted continuations can discard original admission thresholds once
// the surviving rank of every serial is known. Compare even future mutations.
#[cfg_attr(test, test)]
fn continuation_and_bulk_heads() {
    const K: usize = MAX_CAPACITY;
    for k in [1, 7, 63, 64, 65, 257, K] {
        let mut a = Shelves::<{ words(K) }>::new(k).unwrap();
        let mut id = 0u64;
        for _ in 0..k {
            id += 3;
            a.offer(id).unwrap();
        }
        for _ in 0..k {
            a.serve();
            id += 3;
            a.offer(id).unwrap();
        }
        // Every rank must be recoverable, even if every original
        // admission is one and every positive size has a different head.
        let mut n = 0;
        a.memberships(|m| {
            n += 1;
            assert_eq!(m.serial, id - (n - 1) as u64 * 3);
            assert_eq!(m.first, n);
            assert_eq!(m.head_through, Some(n));
        });
        assert_eq!(n, k);
        let mut words = vec![0; k + 1];
        a.image(&mut words).unwrap();
        let mut b = Shelves::<{ super::words(K) }>::from_image(k, &words).unwrap();
        let mut copy = words.clone();
        let mut seed = 0xd9c6_9377u32;
        for i in 0..(4 * k + 100) {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let x = seed as usize;
            match x % 10 {
                0..=4 => {
                    id += 3;
                    assert_eq!(a.offer(id), b.offer(id));
                }
                5..=7 => {
                    let q = (x / 256) % (k + 1);
                    assert_eq!(a.serve_at(q), b.serve_at(q));
                }
                _ => {
                    let p = id - 3 * ((x / 256) % k) as u64;
                    assert_eq!(a.recall(p), b.recall(p));
                }
            }
            if i % 251 == 0 {
                a.image(&mut words).unwrap();
                b.image(&mut copy).unwrap();
                assert_eq!(words, copy);
                b = Shelves::from_image(k, &words).unwrap();
                assert_eq!(b.last, id);
                assert_eq!(a.serve_at(0), b.serve_at(0));
            }
        }
        a.image(&mut words).unwrap();
        b.image(&mut copy).unwrap();
        assert_eq!(words, copy);
        assert_eq!(a.offer(u64::MAX), b.offer(u64::MAX));
        a.image(&mut words).unwrap();
        assert!(Shelves::<{ super::words(K) }>::from_image(k, &words).is_ok());
    }
}

#[cfg_attr(test, test)]
fn impossible_images() {
    let s = Shelves::<1>::new(3).unwrap();
    let mut short = [123; 3];
    assert_eq!(s.image(&mut short), Err(Fault::Image));
    assert_eq!(short, [123; 3]);
    for image in [
        &[6, 1, 2, 3][..],   // short
        &[6, 1, 2, 3, 4, 5], // long
        &[4, 3, 0, 0, 4],    // both id >= rank, but 3 spent a prefix extension
        &[4, 0, 1, 2, 4],    // serial one cannot begin at rank two
        &[7, 0, 4, 0, 4],    // duplicate
        &[7, 8, 0, 0, 0],    // watermark mismatch
        &[0, 0, 0, 0, 1],
    ] {
        assert!(matches!(
            Shelves::<1>::from_image(4, image),
            Err(Fault::Image)
        ));
    }
    for src in [
        [4, 3, 0, 4, 0],
        [5, 3, 0, 0, 5],
        [u64::MAX, u64::MAX, 4, 7, 98],
    ] {
        let q = Shelves::<1>::from_image(4, &src).unwrap();
        let mut copy = [0; 5];
        q.image(&mut copy).unwrap();
        assert_eq!(copy, src);
    }
}

// Physical reachability oracle. Cell k is the set of serials in an
// independent FIFO of capacity k. Its head is the lowest occupied bit.
#[cfg_attr(test, test)]
fn exact_image_language() {
    use std::collections::BTreeSet;
    type Queues = [u16; 7];
    fn enumerate(
        feasible: &BTreeSet<Queues>,
        image: &mut [u64],
        rank: usize,
        used: u16,
        counts: &mut [usize; 2],
    ) {
        if rank < image.len() {
            image[rank] = 0;
            enumerate(feasible, image, rank + 1, used, counts);
            for id in 1..=image[0] {
                if used & (1 << id) == 0 {
                    image[rank] = id;
                    enumerate(feasible, image, rank + 1, used | (1 << id), counts);
                }
            }
            return;
        }
        let mut want = [0; 7];
        for j in 1..image.len() {
            want[j] = want[j - 1] | if image[j] == 0 { 0 } else { 1 << image[j] };
        }
        let result = Shelves::<1>::from_image(image.len() - 1, image);
        assert_eq!(result.is_ok(), feasible.contains(&want), "{image:?}");
        counts[0] += 1;
        if let Ok(q) = result {
            counts[1] += 1;
            let mut copy = [0; 7];
            q.image(&mut copy[..image.len()]).unwrap();
            assert_eq!(image, &copy[..image.len()]);
        }
    }
    let mut counts = [0; 2];
    for limit in 1..=6 {
        let mut previous = BTreeSet::from([[0u16; 7]]);
        for last in 1..=8 {
            let mut next = BTreeSet::new();
            for opening in &previous {
                let mut q = *opening;
                for (k, lane) in q.iter_mut().enumerate().take(limit + 1) {
                    if lane.count_ones() < k as u32 {
                        *lane |= 1 << last;
                    }
                }
                next.insert(q);
            }
            let mut pending: Vec<_> = next.iter().copied().collect();
            while let Some(q) = pending.pop() {
                let mut push = |row| {
                    if next.insert(row) {
                        pending.push(row);
                    }
                };
                push(q.map(|bits| bits & bits.wrapping_sub(1)));
                for id in 1..=last {
                    push(q.map(|bits| bits & !(1 << id)));
                }
            }
            let mut image = [0; 7];
            image[0] = last;
            let old = counts[1];
            enumerate(&next, &mut image[..=limit], 1, 0, &mut counts);
            assert_eq!(counts[1] - old, next.len());
            // The next actual offer may skip any number of positive IDs.
            previous.extend(next);
        }
    }
    assert_eq!(counts, [193_128, 18_098]);
}
