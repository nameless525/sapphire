// Included by run.py. All sorting, entry packing and reference audit code is shared.
impl<const M: usize> Table<M> {
    // For a positive spill the final c ranks land at positions [0, c).
    // Only use that prefix if disjoint from the sorted input beginning at base.
    fn settle(
        &mut self,
        rows: &[Hot],
        base: usize,
        c: usize,
        cap: u64,
        mut work: Work,
    ) -> Result<Work, Denied> {
        if c == 0 || c > base {
            return self.scatter(rows, base, c, cap, work);
        }
        for j in 0..c {
            let slot = self.get(M - c + j);
            let h = hash(Self::id(rows, slot));
            work.probes += (M + j + 1 - home::<M>(h)) as u64;
            self.put(j, Self::code(slot as usize - 1, h));
        }

        let mut next = c;
        let mut offset = 0;
        for i in base..M - c {
            let slot = self.get(i + offset);
            let h = hash(Self::id(rows, slot));
            let b = home::<M>(h);
            // No gap can advance a destination beyond i+c, since every
            // remaining row has a distinct, later unwrapped destination.
            // Move only the unread suffix the first time it would overlap.
            if b > i + offset {
                debug_assert_eq!(offset, 0);
                for q in (i + 1..M - c).rev() {
                    self.put(q + c, self.get(q));
                }
                offset = c;
            }
            while next < b {
                self.put(next, 0);
                next += 1;
            }
            debug_assert!(next <= i + offset);
            work.probes += (next + 1 - b) as u64;
            self.put(next, Self::code(slot as usize - 1, h));
            next += 1;
        }
        debug_assert_eq!(next, M);
        if work.probes > cap {
            Err(Denied::Cost)
        } else {
            Ok(work)
        }
    }
}

fn overlap_cases<const M: usize>() {
    let n = Table::<M>::CAP;
    let base = M - n;
    let cap = (n as u64).pow(2);
    let mut table = Table::<M>::new();
    for spill in [0, 1, 2, 3, 4, base - 1, base, base + 1] {
        for lead in [0, n / 2, n - spill - 1] {
            // Shift on the first row, halfway or on the final non-wrapped row.
            // Form pairs until the last bucket. Keep any excess at that home.
            let mut rows = vec![Hot::default(); n];
            for (i, row) in rows.iter_mut().enumerate() {
                row.id = if i < lead {
                    from_bucket::<M>(i, 0)
                } else {
                    let first = base + lead + spill;
                    let step = ((i - lead) / 2).min(M - first - 1);
                    from_bucket::<M>(first + step, i - lead - 2 * step)
                };
            }
            let old = table.radix(&rows, n, cap).unwrap();
            assert_eq!(audit(&table, &rows, old), spill);
            let bytes = table.0.clone();
            let current = table.compact_radix(&rows, n, old.probes).unwrap();
            assert!(bytes == table.0 && counters(old) == counters(current));
            assert_eq!(
                table.compact_radix(&rows, n, old.probes - 1).unwrap_err(),
                Denied::Cost
            );
        }
    }
    eprintln!("M={M} prefix and unread suffix boundaries exact");
}

fn compare() {
    edges::<30208>();
    edges::<120832>();
    overlap_cases::<30208>();
    overlap_cases::<120832>();
    let run = match std::env::args().nth(3).as_deref() {
        Some("1") => 0x5bea_2107,
        Some("2") => 0xbc34_e6d9,
        None => return,
        _ => panic!("invalid capture"),
    };
    println!(
        "m,case,pair,seed,n,route,probes,wrap,moves,prefix,split_ns,quad_ns,words_ns,parity_ns,radix_ns,compact_ns"
    );
    measure::<30208>(run);
    measure::<120832>(run);
}

fn measure<const M: usize>(run: u32) {
    let mut b = Bench::<M>::new();
    let mut phase = Phases::new();
    for case in CASES {
        for round in 0..2 * ORDERS.len() {
            let seed = run ^ (round as u32).wrapping_mul(0x7f4a7c15);
            let (rows, n) = fixture::<M>(case, seed);
            let cap = 16 * n as u64;
            let budget = black_box(Reservation::adaptive::<M>(n, cap));
            let control = b.table.by_id(&rows, &mut b.order, cap).unwrap();
            let expected = b.table.0.clone();
            let wraps = audit(&b.table, &rows, control);
            let mut times = [0; 6];
            let mut work = [Work::default(); 6];
            // The stride is coprime to 720. Use each order once per cycle.
            for arm in ORDERS[(37 * round + 7) % ORDERS.len()] {
                let input = black_box(rows.as_slice());
                let start = Instant::now();
                let outcome = match arm {
                    0 => b.original::<false>(input, n, cap, budget, &mut phase),
                    1 => b.group::<false>(input, n, cap, budget, &mut phase),
                    2 => b.words::<false>(input, n, cap, budget, &mut phase),
                    3 => b.candidate::<false>(input, n, cap, budget, &mut phase),
                    4 => b.table.radix(input, n, cap),
                    5 => b.table.compact_radix(input, n, cap),
                    _ => unreachable!(),
                };
                black_box((&b.table.0, &outcome));
                times[arm] = start.elapsed().as_nanos();
                let result = outcome.unwrap();
                assert!(b.table.0 == expected && result.probes == control.probes);
                if !result.route.is_empty() {
                    assert_eq!(result.c, wraps);
                }
                work[arm] = result;
            }
            assert_eq!(counters(work[0]), counters(work[1]));
            assert_eq!(counters(work[0]), counters(work[2]));
            assert_eq!(counters(work[0]), counters(work[3]));
            assert_eq!(counters(work[4]), counters(work[5]));
            if round >= ORDERS.len() {
                let [split, quad, words, parity, radix, compact] = times;
                let (route, probes, moves, _, prefix) = counters(work[1]);
                let route = if route.is_empty() { "direct" } else { route };
                let pair = round - ORDERS.len();
                println!(
                    "{M},{case},{pair},{seed},{n},{route},{probes},{wraps},{moves},{prefix},{split},{quad},{words},{parity},{radix},{compact}"
                );
            }
        }
    }
}
