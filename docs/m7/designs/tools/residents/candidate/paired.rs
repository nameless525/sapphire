// Force a long occupied run over each quarter boundary. With one extra
// row at the start, a positive backlog persists across entire quarters.
// Larger collisions straddle the 4095/4096 gate during prefix repair.
fn edges<const M: usize>() {
    let mut b = Bench::<M>::new();
    let n = Table::<M>::CAP;
    let mut phase = Phases::new();
    for boundary in [0, M / 4, M / 2, 3 * M / 4] {
        for (ties, group) in [(1, 2), (4095, 2), (4096, 2), (1, 16), (1, 17)] {
            let start = boundary + M - (ties + 1) / 2;
            let mut rows = vec![Hot::default(); n];
            for (i, row) in rows.iter_mut().enumerate() {
                let (home, member) = if i < group * ties {
                    (i / group, i % group)
                } else {
                    (i, 0)
                };
                row.id = from_bucket::<M>((start + home) % M, member);
            }
            if ties == 1 && group == 2 {
                for (i, row) in rows.iter_mut().enumerate().skip(2) {
                    row.id = from_bucket::<M>((start + i - 1) % M, 0);
                }
            }
            let reference = b.table.radix(&rows, n, (n as u64).pow(2)).unwrap();
            let expected = b.table.0.clone();
            let p = reference.probes;
            let wraps = audit(&b.table, &rows, reference);
            let budget = Reservation::adaptive::<M>(n, p);
            let old = b
                .original::<false>(&rows, n, p, budget, &mut phase)
                .unwrap();
            assert_eq!(
                old.route,
                if ties > 4095 || group > 16 {
                    "radix"
                } else {
                    "cursor"
                }
            );
            assert!(b.table.0 == expected && old.probes == p && old.c == wraps);
            assert_eq!(
                b.candidate::<false>(&rows, n, p - 1, budget, &mut phase)
                    .unwrap_err(),
                Denied::Cost
            );
            let new = b
                .candidate::<false>(&rows, n, p, budget, &mut phase)
                .unwrap();
            assert!(b.table.0 == expected && counters(new) == counters(old));
        }
    }
    eprintln!("M={M} full-capacity lane boundaries exact");
    // Exercise arbitrary live counts directly, including sparsities where
    // adaptive normally chooses scalar. Randomize both IDs and vacancies.
    let mut rng = Rng(0x9af3bc11);
    for i in 0..32 {
        let (mut rows, _) = fixture::<M>("random", rng.next());
        let live = if i % 2 == 0 {
            n - rng.next() as usize % (n / 20)
        } else {
            rng.next() as usize % n
        };
        rows[live..].fill(Hot::default());
        rng.shuffle(&mut rows);
        let reference = b
            .table
            .by_id(&rows, &mut b.order, (n as u64).pow(2))
            .unwrap();
        let expected = b.table.0.clone();
        let p = reference.probes;
        let old = b
            .table
            .original_fast::<false>(&rows, live, &mut b.cursors, &mut b.flags, p, &mut phase)
            .unwrap();
        assert!(b.table.0 == expected && old.probes == p);
        let new = b
            .table
            .fast::<false>(&rows, live, &mut b.cursors, &mut b.flags, p, &mut phase)
            .unwrap();
        assert!(b.table.0 == expected && counters(new) == counters(old));
    }
    eprintln!("M={M} randomized cursor parity exact");
}
fn counters(w: Work) -> (&'static str, u64, u64, usize, u64) {
    (w.route, w.probes, w.moves, w.c, w.prefix)
}

fn paired() {
    println!("m,case,pair,seed,n,route,probes,wrap,moves,prefix,original_ns,split_ns,radix_ns");
    measure::<30208>();
    measure::<120832>();
}

fn measure<const M: usize>() {
    let mut b = Bench::<M>::new();
    let mut phase = Phases::new();
    let orders = [
        [0, 1, 2],
        [2, 1, 0],
        [1, 2, 0],
        [0, 2, 1],
        [2, 0, 1],
        [1, 0, 2],
    ];
    for case in CASES {
        for round in 0..42 {
            let seed = 0x1234_5678 ^ (round as u32).wrapping_mul(0x7f4a7c15);
            let (rows, n) = fixture::<M>(case, seed);
            let cap = 16 * n as u64;
            let budget = black_box(Reservation::adaptive::<M>(n, cap));
            let check = b.table.by_id(&rows, &mut b.order, cap).unwrap();
            let expected = b.table.0.clone();
            let wraps = audit(&b.table, &rows, check);
            let mut elapsed = [0u64; 3];
            let mut work = [Work::default(); 3];
            for k in orders[round % 6] {
                let input = black_box(rows.as_slice());
                let start = Instant::now();
                let result = match k {
                    0 => b.original::<false>(input, n, cap, budget, &mut phase),
                    1 => b.candidate::<false>(input, n, cap, budget, &mut phase),
                    _ => b.table.radix(input, n, cap),
                };
                black_box((&b.table.0, &result));
                elapsed[k] = start.elapsed().as_nanos() as u64;
                work[k] = result.unwrap();
                assert!(b.table.0 == expected && work[k].probes == check.probes);
                if !work[k].route.is_empty() {
                    assert_eq!(work[k].c, wraps);
                }
            }
            assert_eq!(counters(work[0]), counters(work[1]));
            if round >= 6 {
                let [original, split, radix] = elapsed;
                let (route, probes, moves, _, prefix) = counters(work[1]);
                let route = if route.is_empty() { "direct" } else { route };
                println!(
                    "{M},{case},{},{seed},{n},{route},{probes},{wraps},{moves},{prefix},{original},{split},{radix}",
                    round - 6
                );
            }
        }
    }
}
