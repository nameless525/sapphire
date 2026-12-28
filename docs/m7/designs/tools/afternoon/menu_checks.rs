//! Synthetic menus and independent Boolean acceptance queries.

use super::*;

impl Dag {
    fn empty(bits: u32) -> Self {
        Self {
            bits,
            gates: Vec::new(),
            arcs: Vec::new(),
        }
    }

    fn add(&mut self, gate: Gate) -> u32 {
        let i = self.gates.len();
        self.gates.push(gate);
        i as u32
    }

    fn fork(&mut self, op: Join, children: &[u32]) -> u32 {
        assert!(!children.is_empty());
        let start = self.arcs.len();
        self.arcs.extend_from_slice(children);
        self.add(Gate::Fork(op, start..self.arcs.len()))
    }
}

struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn dag(&mut self, bits: u32, n: u32) -> Dag {
        let mut dag = Dag::empty(bits);
        let full = domain(bits);
        dag.add(Gate::Closed);
        dag.add(Gate::Exit(0));
        dag.add(Gate::Exit(full));
        for i in 3..n {
            let pick = self.next() % 10;
            if i <= 6 || pick < 4 {
                dag.add(Gate::Exit(self.next() & full));
            } else {
                let op = if pick < 7 { Join::All } else { Join::Pick };
                let mut ids = [0; 5];
                let len = 1 + self.next() as usize % ids.len();
                for x in &mut ids[..len] {
                    *x = self.next() % i;
                }
                dag.fork(op, &ids[..len]);
            }
        }
        dag
    }
}

pub(super) fn markets(bits: u32, count: usize, power: usize) -> Dag {
    let mut dag = Dag::empty(bits);
    let mut rng = Draw(0x197a_5943_ef38_001d);
    for _ in 0..count {
        let weather = [(); 4].map(|_| {
            let preparations = [(); 6].map(|_| {
                let mask = (0..power).fold(domain(bits), |m, _| m & rng.next());
                dag.add(Gate::Exit(mask))
            });
            dag.fork(Join::Pick, &preparations)
        });
        dag.fork(Join::All, &weather);
    }
    dag
}

// Weather selects one of two matchings. A single shortage in one announced
// pair lets the visitor keep only one of its two stalls. The combined
// conflicts form a cycle. Edits vary unrelated free options.
pub(super) fn cycle(pairs: u32, apart: bool, edits: u32) -> Dag {
    let n = 2 * pairs;
    let mut dag = Dag::empty(n + (32 - (edits - 1).leading_zeros()));
    let axis = |j: u32| {
        let k = j % n;
        if apart {
            k / 2 + pairs * (k % 2)
        } else {
            k
        }
    };
    for edit in 0..edits {
        let all = domain(n) | edit.checked_shl(n).unwrap_or(0);
        let outcomes = [0, 1].map(|offset| {
            let mut resources = Vec::new();
            for k in 0..pairs {
                let ends =
                    [0, 1].map(|p| dag.add(Gate::Exit(all ^ (1 << axis(2 * k + offset + p)))));
                resources.push(dag.fork(Join::Pick, &ends));
            }
            dag.fork(Join::All, &resources)
        });
        dag.fork(Join::All, &outcomes);
    }
    dag
}

pub(super) fn same(a: &Report, b: &Report) {
    assert_eq!(a.rows.len(), b.rows.len());
    assert_eq!(a.emitted, b.emitted);
    for (i, row) in a.rows.iter().enumerate() {
        assert_eq!(row.adaptive, b.rows[i].adaptive, "adaptive row {i}");
        assert!(a.at(i).eq(b.at(i)), "maximal masks at row {i}");
    }
}

// Re-evaluate the original game for a single yes/no question. This oracle
// has no set intersection, dominance pruning, diagrams, or integer minimax.
fn query(dag: &Dag, result: &Report, value: u32, size: bool, truth: &mut Vec<bool>) {
    truth.clear();
    for (i, gate) in dag.gates.iter().enumerate() {
        let yes = match *gate {
            Gate::Closed => false,
            Gate::Exit(mask) if size => mask.count_ones() >= value,
            Gate::Exit(mask) => mask & value == value,
            Gate::Fork(op, ref range) => {
                let mut replies = dag.arcs[range.clone()].iter().map(|&id| truth[id as usize]);
                match op {
                    Join::Pick => replies.any(|x| x),
                    Join::All => replies.all(|x| x),
                }
            }
        };
        let decoded = if size {
            result.rows[i].adaptive >= value as i32
        } else {
            result.at(i).any(|mask| value & mask == value)
        };
        assert_eq!(yes, decoded, "{gate:?} gate {i} query {value} size {size}");
        truth.push(yes);
    }
}

fn verify(dag: &Dag, result: &Report) {
    let full = domain(dag.bits);
    for (i, row) in result.rows.iter().enumerate() {
        assert!((-1..=dag.bits as i32).contains(&row.adaptive));
        assert_eq!(row.adaptive == -1, row.span.len == 0);
        for (j, x) in result.at(i).enumerate() {
            assert!(x <= full && x.count_ones() as i32 <= row.adaptive);
            assert!(result.at(i).skip(j + 1).all(|y| x < y && x & y != x));
        }
    }
    let mut truth = Vec::with_capacity(dag.gates.len());
    for k in 0..=dag.bits {
        query(dag, result, k, true, &mut truth);
    }
    if dag.bits <= 12 {
        for subset in 0..=full {
            query(dag, result, subset, false, &mut truth);
        }
    } else {
        for k in 0..dag.bits {
            for subset in [1 << k, full ^ (1 << k)] {
                query(dag, result, subset, false, &mut truth);
            }
        }
    }
}

pub(super) fn small_dags() {
    let mut rng = Draw(0x99ae_f044_eb29_654c);
    for i in 0..2048 {
        let dag = rng.dag(1 + i % 10, 32);
        let (report, _) = evaluate(&dag).unwrap();
        verify(&dag, &report);
        same(&report, &diagram(&dag).unwrap().0);
        same(&report, &menu_bench::explicit(&dag).unwrap().0);
        same(&report, &menu_bench::dense(&dag).unwrap().0);
        // Force all keys in each table to collide.
        same(&report, &solve::<false>(&dag, LIMITS, 1).unwrap().0);
    }
}

pub(super) fn wide_dags() {
    let mut rng = Draw(0x1671_b31e_4f89_912e);
    for _ in 0..512 {
        let dag = rng.dag(32, 48);
        let (report, _) = evaluate(&dag).unwrap();
        verify(&dag, &report);
        same(&report, &menu_bench::explicit(&dag).unwrap().0);
        same(
            &report,
            &solve::<false>(&dag, LIMITS, slots(&dag)).unwrap().0,
        );
    }
}

pub(super) fn all_pairs() {
    let mut dag = Dag::empty(4);
    for mask in 0..16 {
        dag.add(Gate::Exit(mask));
    }
    let mut roots = vec![dag.add(Gate::Closed)];
    for bits in 1u32..=65535 {
        let in_set = |i: u32| bits & (1 << i) != 0;
        let members: Vec<_> = (0..16).filter(|&i| in_set(i)).collect();
        if members
            .iter()
            .all(|&i| (0..4).all(|j| in_set(i & !(1 << j))))
        {
            roots.push(dag.fork(Join::Pick, &members));
        }
    }
    assert_eq!(roots.len(), 168);
    for &x in &roots {
        for &y in &roots {
            for op in [Join::All, Join::Pick] {
                dag.fork(op, &[x, y]);
            }
        }
    }
    let (report, _) = evaluate(&dag).unwrap();
    verify(&dag, &report);
    same(&report, &diagram(&dag).unwrap().0);
    same(&report, &menu_bench::explicit(&dag).unwrap().0);
    same(&report, &menu_bench::dense(&dag).unwrap().0);
    // Embed the four axes across both six-bit blocks. Force the trial
    // even though this graph has unusually many shared child references.
    let spread = |x: u32| (x & 1) | ((x & 6) << 4) | ((x & 8) << 8);
    dag.bits = 12;
    for gate in &mut dag.gates {
        if let Gate::Exit(m) = gate {
            *m = spread(*m);
        }
    }
    let (trial, _) = small(&dag, ARCS).unwrap().unwrap();
    for (i, row) in report.rows.iter().enumerate() {
        assert_eq!(row.adaptive, trial.rows[i].adaptive);
        assert!(report.at(i).map(spread).eq(trial.at(i)));
    }
}

pub(super) fn independent_axes() {
    let mut d = Diagram::new(4, LIMITS).unwrap();
    for (x, &wx) in DOWN.iter().enumerate() {
        for (y, &wy) in DOWN.iter().enumerate() {
            assert_eq!(wx & (1 << y) != 0, y & x == y);
            if x & y == 0 {
                assert_eq!(wx * wy, DOWN[x | y]);
            }
            let e = d.factor_word(wx | wy).unwrap();
            let common = if x & y == x || x & y == y {
                x | y
            } else {
                x & y
            };
            assert_eq!(e.free, common as u32);
            assert_eq!(d.word(e), wx | wy);
        }
    }
    let dag = cycle(4, false, 16);
    let (report, stats) = diagram(&dag).unwrap();
    let (other, raw) = solve::<false>(&dag, LIMITS, slots(&dag)).unwrap();
    assert!(stats.calls < raw.calls);
    same(&report, &other);
    verify(&dag, &report);
}

pub(super) fn cycle_orders() {
    for pairs in 2..=6 {
        for apart in [true, false] {
            let dag = cycle(pairs, apart, 1);
            let (report, _) = evaluate(&dag).unwrap();
            verify(&dag, &report);
            same(&report, &menu_bench::explicit(&dag).unwrap().0);
            same(&report, &menu_bench::dense(&dag).unwrap().0);
            // Directly enumerate maximal independent sets of the cycle.
            let n = 2 * pairs;
            let mut count = 0;
            for m in 0..=domain(n) {
                let left = ((m << 1) & domain(n)) | (m >> (n - 1));
                let right = (m >> 1) | ((m & 1) << (n - 1));
                if m & left == 0 && (left | m | right) == domain(n) {
                    count += 1;
                }
            }
            let last = report.rows.last().unwrap();
            assert_eq!(last.span.len, count);
            assert_eq!(last.adaptive, (n - 1) as i32);
        }
    }
    // One selected vertex per gap of length two or three. With k selected
    // there are 32 * choose(k, 32 - 2k) / k possible labelled rings.
    let dag = cycle(16, false, 1);
    let (report, _) = evaluate(&dag).unwrap();
    let last = report.rows.len() - 1;
    let mut ranks = [0; 6];
    let mut before = 0;
    for mask in report.at(last) {
        assert!(mask > before);
        before = mask;
        assert_eq!(mask & mask.rotate_left(1), 0);
        assert_eq!(mask | mask.rotate_left(1) | mask.rotate_right(1), u32::MAX);
        ranks[(mask.count_ones() - 11) as usize] += 1;
    }
    assert_eq!(ranks, [32, 1320, 4224, 2288, 224, 2]);
    assert_eq!(report.rows[last].adaptive, 31);
    assert_eq!(report.emitted, 139290);
}

pub(super) fn hidden_signal() {
    // Three possible prepayments and three worlds. Each payment loses
    // one different option in its corresponding world. The binary signal
    // groups the first two worlds and singles out the last.
    let dag = parse(
        "m7-menu 1 3 23
E 7
E 6
E 5
E 3
A 2 1 1
A 1 3 1
A 1 1 4
P 5 6 7
A 2 1
A 1 3
A 1 1
P 9 10 11
P 1 1 4
A 12 13
A 2 3
X
E 0
A 1 16
P 16 17
A 9 1
A 10 1
A 11 4
P 20 21 22
",
    )
    .unwrap();
    let (report, _) = evaluate(&dag).unwrap();
    verify(&dag, &report);
    let mut text = Vec::new();
    report.write(&mut text).unwrap();
    let raw = String::from_utf8(text).unwrap();
    let lines: Vec<_> = raw.lines().collect();
    for (gate, expected) in [
        (8, "8 2 3 3 5 6"),   // no signal
        (14, "14 3 1 7"),     // before prepayment
        (15, "15 2 1 4"),     // adaptive two, common one
        (18, "18 -1 0"),      // one world has no refuge
        (19, "19 0 1 0"),     // rest alone still works
        (23, "23 2 3 3 5 6"), // signal too late
    ] {
        assert_eq!(lines[gate - 1], expected);
    }
}

pub(super) fn malformed() {
    for bad in [
        "",
        "m7-menu 0 1 1\nX",
        "m7-menu 1 0 1\nX",
        "m7-menu 1 33 1\nX",
        "m7-menu 1 8 0",
        "m7-menu 1 8 65537",
        "m7-menu 1 1 1 x\nX",
        "m7-menu 1 1 1\nX\nX",
        "m7-menu 1 1 2\nX",
        "m7-menu 1 1 1\nX\n\n",
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
    for bad in [
        "X 0",
        "E 2",
        "E -1",
        "E +1",
        "E",
        "E 1 1",
        "E 0x1",
        "E 4294967296",
        "P",
        "A",
        "A 0",
        "P 1 2",
        "R 1",
        "A 1 b",
        "é",
        "X\0",
    ] {
        assert!(parse(&format!("m7-menu 1 1 2\nX\n{bad}\n")).is_err());
    }
    let dag = parse("m7-menu 1 32 3\r\nE 4294967295\r\nX\r\nP 2 1 1").unwrap();
    let (report, _) = evaluate(&dag).unwrap();
    assert!(report.at(2).eq([u32::MAX]));
}

pub(super) fn limits() {
    let dag = cycle(5, false, 1);
    let (answer, work) = diagram(&dag).unwrap();
    let exact = Limits {
        cells: work.cells,
        calls: work.calls,
        decode: work.decode,
        output: answer.emitted,
    };
    same(&answer, &solve::<true>(&dag, exact, slots(&dag)).unwrap().0);
    for (limit, why) in [
        (
            Limits {
                cells: exact.cells - 1,
                ..exact
            },
            "cell limit",
        ),
        (
            Limits {
                calls: exact.calls - 1,
                ..exact
            },
            "apply limit",
        ),
        (
            Limits {
                decode: exact.decode - 1,
                ..exact
            },
            "decode limit",
        ),
        (
            Limits {
                output: exact.output - 1,
                ..exact
            },
            "output limit",
        ),
    ] {
        assert_eq!(solve::<true>(&dag, limit, slots(&dag)).err(), Some(why));
    }
    // A shared span still has to be emitted for every requested row.
    let mut repeated = cycle(16, false, 1);
    let matching = *repeated.arcs.last().unwrap();
    for _ in 0..64 {
        repeated.fork(Join::Pick, &[matching]);
    }
    assert_eq!(evaluate(&repeated).err(), Some("output limit"));
}

// A low-only free bit guarantees separation. A shared bit and one
// covered low maximum still require the ordinary cancellation merge.
pub(super) fn span_merges() {
    let mut dag = Dag::empty(8);
    for m in [5, 6, 129, 130, 133] {
        dag.add(Gate::Exit(m));
    }
    let disjoint = dag.fork(Join::Pick, &[0, 1, 2, 3]);
    let overlap = dag.fork(Join::Pick, &[0, 1, 4]);
    let (report, _) = diagram(&dag).unwrap();
    assert!(report.at(disjoint as usize).eq([5, 6, 129, 130]));
    assert!(report.at(overlap as usize).eq([6, 133]));
    same(&report, &menu_bench::explicit(&dag).unwrap().0);
    verify(&dag, &report);
}

pub(super) fn small_frontiers() {
    // A compare-exchange commutes with thresholding. Any inversion would
    // survive some threshold, so binary inputs certify the whole network.
    for mask in 0..256u32 {
        let mut a = std::array::from_fn(|i| (mask >> i) & 1);
        sort_eight(&mut a);
        assert!(a.is_sorted());
        assert_eq!(a.iter().sum::<u32>(), mask.count_ones());
    }
    // Exercise both sides of the six-bit split and every width threshold.
    for bits in 7..=12 {
        for power in [1, 3] {
            let dag = markets(bits, 8, power);
            let (report, work) = evaluate(&dag).unwrap();
            assert_eq!(work.cells, 0);
            verify(&dag, &report);
            same(&report, &diagram(&dag).unwrap().0);
            same(&report, &menu_bench::explicit(&dag).unwrap().0);
            same(&report, &menu_bench::dense(&dag).unwrap().0);
        }
    }
    // Rank-three masks are incomparable. Fill both the union and
    // intersection buffer exactly, then require one more slot.
    let mut dag = Dag::empty(12);
    let exits: Vec<_> = (0u32..4096)
        .filter(|m| m.count_ones() == 3)
        .take(FRONTIER + 1)
        .map(|m| dag.add(Gate::Exit(m)))
        .collect();
    let full = dag.fork(Join::Pick, &exits[..FRONTIER]);
    dag.fork(Join::All, &[full, full]);
    let budget = 3 * FRONTIER;
    let (report, work) = small(&dag, budget).unwrap().unwrap();
    assert_eq!(work.calls, budget);
    assert_eq!(report.rows.last().unwrap().span.len as usize, FRONTIER);
    same(&report, &diagram(&dag).unwrap().0);
    assert!(small(&dag, budget - 1).unwrap().is_none());
    dag.fork(Join::Pick, &exits);
    assert!(small(&dag, ARCS).unwrap().is_none());
    assert!(!dense_exits(&dag) && dag.arcs.len() <= 2 * dag.gates.len());
    let (report, work) = evaluate(&dag).unwrap();
    assert!(work.cells > 0);
    same(&report, &menu_bench::explicit(&dag).unwrap().0);
    // An intersection itself can overflow, even with binary picks.
    let ring = cycle(6, false, 1);
    assert!(dense_exits(&ring));
    assert!(small(&ring, ARCS).unwrap().is_none());
    same(&evaluate(&ring).unwrap().0, &diagram(&ring).unwrap().0);
}

pub(super) fn check() {
    hidden_signal();
    malformed();
    limits();
    independent_axes();
    span_merges();
    cycle_orders();
    small_frontiers();
    small_dags();
    wide_dags();
    all_pairs();
    println!("D44 menu passed 2048 small DAGs, 512 wide DAGs, 28224 pairs");
}
