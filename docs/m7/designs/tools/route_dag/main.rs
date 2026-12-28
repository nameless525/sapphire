//! Detached native control for test_m7_valley_routes.py. All fixtures and
//! storage, including the incumbent's incoming CSR, are built before timing.
#![forbid(unsafe_code)]

use kernel::{Catalog, Cut, Identity, Label, Ranking, Seller, Table, UNREACHABLE};
use route_dag as kernel;
use std::{cmp::Reverse, collections::BinaryHeap, hint::black_box, io::Read, time::Instant};

#[derive(Clone, Copy)]
struct Arc {
    other: u16,
    weight: u32,
    edge: u16,
    gate: u16,
}

struct Rows<T> {
    offsets: Vec<u16>,
    data: Vec<T>,
}

impl<T> Rows<T> {
    fn build(mut rows: Vec<Vec<T>>) -> Self {
        let mut data = Vec::new();
        let mut offsets = vec![0];
        for row in &mut rows {
            data.append(row);
            offsets.push(u16::try_from(data.len()).unwrap());
        }
        Self { data, offsets }
    }

    fn at(&self, i: usize) -> &[T] {
        &self.data[usize::from(self.offsets[i])..usize::from(self.offsets[i + 1])]
    }
}

struct Search {
    incoming: Rows<Arc>,
    sellers: Rows<usize>,
    labels: Vec<Label>,
    heap: BinaryHeap<Reverse<(Label, u16)>>,
    unit: bool,
    packed: Vec<u32>,
    fifo: Vec<u16>,
    direct: Option<Arc>,
}

impl Search {
    fn new(roads: &[Vec<Arc>], sellers: &[Seller]) -> Self {
        let mut incoming = vec![Vec::new(); roads.len()];
        let mut count = 0;
        for (u, row) in roads.iter().enumerate() {
            for &a in row {
                incoming[a.other as usize].push(Arc {
                    other: u as u16,
                    ..a
                });
                count += 1;
            }
        }
        let mut index = vec![Vec::new(); roads.len()];
        for (i, s) in sellers.iter().enumerate() {
            index[s.node as usize].push(i);
        }
        // Strong adverse control: a lone seller on a sole direct road.
        let direct = match sellers {
            [s] if s.node != 0 => match roads[s.node as usize].as_slice() {
                [a] if a.other == 0 => Some(*a),
                _ => None,
            },
            _ => None,
        };
        Self {
            incoming: Rows::build(incoming),
            sellers: Rows::build(index),
            labels: vec![UNREACHABLE; roads.len()],
            heap: BinaryHeap::with_capacity(count + 1),
            unit: roads.iter().flatten().all(|a| a.weight == 1),
            packed: vec![u32::MAX; roads.len()],
            fifo: Vec::with_capacity(roads.len()),
            direct,
        }
    }

    // Reverse Dijkstra, including exact equal-label candidates. No per-query
    // allocations. Suffixes settle before prefixes, including at weight zero.
    fn run(&mut self, cut: &Cut<'_>, gates: &[u16], full: bool) -> Ranking {
        let mut mask = 0;
        for e in cut.closed {
            mask |= 1 << gates.iter().position(|x| x == e).unwrap();
        }
        let mut best = Ranking::empty();
        let limit = cut.dusk.saturating_sub(cut.now);
        if let (false, Some(a)) = (full, self.direct) {
            let s = cut.sellers[0];
            if a.gate & mask == 0
                && s.release <= cut.now
                && s.stock > 0
                && u64::from(a.weight) < limit
            {
                best.consider(((u64::from(a.weight), 1, a.edge), s.owner));
            }
            return best;
        }
        // At unit weight a FIFO settles all predecessor proposals before
        // their children. Equal depths update first-edge ties in place in
        // a compact (hops:16 | first:16) label. Distances equal hop counts.
        // Keep the binary heap for the independent all-label check.
        if !full && self.unit {
            self.packed.fill(u32::MAX);
            self.packed[0] = 0;
            self.fifo.clear();
            self.fifo.push(0);
            let mut pos = 0;
            while pos < self.fifo.len() {
                let i = usize::from(self.fifo[pos]);
                pos += 1;
                let hops = self.packed[i] >> 16;
                let key = (u64::from(hops), hops as u16, self.packed[i] as u16);
                let (fourth, _) = best.0[3];
                if key.0 >= limit || key.0 > fourth.0 {
                    break;
                }
                for &j in self.sellers.at(i) {
                    let s = cut.sellers[j];
                    if s.release <= cut.now && s.stock > 0 {
                        best.consider((key, s.owner));
                    }
                }
                for a in self.incoming.at(i) {
                    let u = usize::from(a.other);
                    let next = ((hops + 1) << 16) | u32::from(a.edge);
                    if a.gate & mask == 0 && next < self.packed[u] {
                        if self.packed[u] == u32::MAX {
                            self.fifo.push(a.other);
                        }
                        self.packed[u] = next;
                    }
                }
            }
            return best;
        }
        self.labels.fill(UNREACHABLE);
        self.heap.clear();
        self.labels[0] = (0, 0, 0);
        self.heap.push(Reverse((self.labels[0], 0)));
        while let Some(Reverse((key, v))) = self.heap.pop() {
            if !full && (key.0 >= limit || key > best.0[3].0) {
                break;
            }
            let i = usize::from(v);
            if self.labels[i] != key {
                continue;
            }
            if key.0 < limit {
                for &j in self.sellers.at(i) {
                    let s = cut.sellers[j];
                    if s.release <= cut.now && s.stock > 0 {
                        best.consider((key, s.owner));
                    }
                }
            }
            for a in self.incoming.at(i) {
                let next = (key.0 + u64::from(a.weight), key.1 + 1, a.edge);
                let u = usize::from(a.other);
                if a.gate & mask == 0 && next < self.labels[u] {
                    self.labels[u] = next;
                    self.heap.push(Reverse((next, a.other)));
                }
            }
        }
        best
    }
}

// Test transport only. The actual QRY1 decoder lives in kernel.rs.
struct Feed<'a>(&'a [u8]);
impl<'a> Feed<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn ids(&mut self) -> Vec<u16> {
        (0..self.u16()).map(|_| self.u16()).collect()
    }
}

fn main() {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    let mut f = Feed(&input);
    let n = f.u32() as usize;
    let (wire, canonical) = (f.take(n), f.take(n));
    let m = f.u32() as usize;
    let (dense, expected_dense) = (f.take(m), f.take(m));
    let pins: &Identity = f.take(80).try_into().unwrap();
    let gates = f.ids();
    let roads: Vec<Vec<_>> = (0..f.u16())
        .map(|_| {
            (0..f.u16())
                .map(|_| {
                    let (other, weight, edge) = (f.u16(), f.u32(), f.u16());
                    let gate = gates.iter().position(|e| *e == edge).map_or(0, |i| 1 << i);
                    Arc {
                        other,
                        weight,
                        edge,
                        gate,
                    }
                })
                .collect()
        })
        .collect();
    let sellers: Vec<_> = (0..f.u16())
        .map(|_| Seller {
            owner: f.u64(),
            node: f.u16(),
            release: f.u64(),
            stock: f.u64(),
        })
        .collect();
    let mut search = Search::new(&roads, &sellers);
    let capacity = search.heap.capacity();
    let queue_size = search.fifo.capacity();
    let trace: Vec<_> = (0..f.u16())
        .map(|_| {
            let (now, dusk, closed) = (f.u64(), f.u64(), f.ids());
            let mut expected = Ranking::empty();
            for i in 0..usize::from(f.u16()) {
                expected.0[i] = ((f.u64(), f.u16(), f.u16()), f.u64());
            }
            (now, dusk, closed, expected)
        })
        .collect();
    assert!(f.0.is_empty());
    let cuts: Vec<_> = trace
        .iter()
        .map(|(now, dusk, closed, _)| Cut {
            identity: pins,
            closed,
            now: *now,
            dusk: *dusk,
            sellers: &sellers,
        })
        .collect();
    let dag = Catalog::restore(wire, canonical, pins).unwrap();
    let table = Table::restore(dense, expected_dense, pins).unwrap();
    assert!(Catalog::restore(dense, expected_dense, pins).is_none());
    assert!(Table::restore(wire, canonical, pins).is_none());
    let mut damaged = wire.to_vec();
    for i in 0..n {
        damaged[i] ^= 1;
        assert!(Catalog::restore(&damaged, canonical, pins).is_none());
        damaged[i] ^= 1;
    }
    // Exercise the structural checks even if the comparison input itself
    // has been damaged. Arbitrary bytes are never an authority for optimality.
    let leaves = usize::from(u16::from_le_bytes([wire[10], wire[11]]));
    for i in [0, 4, 6, 8, 10, 12, 14, 124, 112 + 16 * leaves] {
        damaged[i..i + 2].fill(255);
        assert!(Catalog::restore(&damaged, &damaged, pins).is_none());
        damaged[i..i + 2].copy_from_slice(&wire[i..i + 2]);
    }
    for i in (0..80).step_by(8) {
        let mut wrong = *pins;
        wrong[i] ^= 1;
        assert!(Catalog::restore(wire, canonical, &wrong).is_none());
        assert!(dag
            .rank(&Cut {
                identity: &wrong,
                ..cuts[0]
            })
            .is_none());
    }
    assert!(dag
        .rank(&Cut {
            closed: &[u16::MAX],
            ..cuts[0]
        })
        .is_none());
    assert!(dag.lookup(&cuts[0], 4096).is_none());
    let mut paths = 0;
    for (cut, (_, _, _, expected)) in cuts.iter().zip(&trace) {
        assert_eq!(&search.run(cut, &gates, false), expected);
        assert_eq!(&search.run(cut, &gates, true), expected);
        assert_eq!(&dag.rank(cut).unwrap(), expected);
        assert_eq!(&table.rank(cut).unwrap(), expected);
        for s in &sellers {
            let route = dag.lookup(cut, s.node).unwrap();
            let other = table.lookup(cut, s.node).unwrap();
            assert_eq!(route.label, other.label);
            assert!(route.path().eq(other.path()));
            let mut here = usize::from(s.node);
            assert_eq!(route.label, search.labels[here]);
            let mut sum = 0;
            for e in route.path() {
                assert_eq!(e, search.labels[here].2);
                assert!(!cut.closed.contains(&e));
                let a = roads[here].iter().find(|a| a.edge == e).unwrap();
                sum += u64::from(a.weight);
                here = usize::from(a.other);
            }
            if route.label != UNREACHABLE {
                assert_eq!((here, sum), (0, route.label.0));
            }
            paths += 1;
        }
    }
    println!(
        "checked {paths} {} {} {}",
        size_of::<Catalog>(),
        size_of::<Ranking>(),
        size_of::<Option<(u16, kernel::Route)>>()
    );
    if std::env::args().nth(1).as_deref() == Some("--bench") {
        // Time equal batches in rotating order. A rebind includes comparing
        // the independent pinned bytes, framing and validating all spans.
        let repeat = if roads.len() < 4096 {
            8192 / cuts.len()
        } else {
            1
        };
        let mut measure = |mode, input: &[Cut<'_>], repetitions| {
            let start = Instant::now();
            for _ in 0..repetitions {
                for cut in input {
                    let q = black_box(cut);
                    let result = match mode {
                        0 => search.run(q, black_box(&gates), false),
                        1 => black_box(&dag).rank(q).unwrap(),
                        2 => {
                            Catalog::restore(black_box(wire), black_box(canonical), black_box(pins))
                                .unwrap()
                                .rank(q)
                                .unwrap()
                        }
                        3 => black_box(&table).rank(q).unwrap(),
                        _ => Table::restore(
                            black_box(dense),
                            black_box(expected_dense),
                            black_box(pins),
                        )
                        .unwrap()
                        .rank(q)
                        .unwrap(),
                    };
                    black_box(result);
                }
            }
            start.elapsed().as_nanos()
        };
        for trial in 0..25 {
            let mut ns = [0u128; 5];
            for offset in 0..5 {
                let mode = (trial + offset) % 5;
                ns[mode] = measure(mode, &cuts, repeat);
            }
            println!(
                "batch {} {} {} {} {} {}",
                repeat * cuts.len(),
                ns[0],
                ns[1],
                ns[2],
                ns[3],
                ns[4]
            );
        }
        // A distinct single query after equal unrelated traffic. This is
        // pressure, not a claim about eviction or device page faults.
        let mut wash = vec![0u8; 64 << 20];
        for trial in 0..25 {
            let mut ns = [0u128; 5];
            let i = trial % cuts.len();
            for offset in 0..5 {
                let mode = (trial + offset) % 5;
                for byte in wash.iter_mut().step_by(64) {
                    *byte = byte.wrapping_add(1);
                }
                black_box(&wash);
                ns[mode] = measure(mode, &cuts[i..i + 1], 1);
            }
            println!(
                "pressure 1 {} {} {} {} {}",
                ns[0], ns[1], ns[2], ns[3], ns[4]
            );
        }
    }
    assert_eq!(search.heap.capacity(), capacity);
    assert_eq!(search.fifo.capacity(), queue_size);
}
