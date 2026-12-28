use super::*;

// Literal formula, with no pruning or propagation between lag values.
fn literal(case: &Case) -> Vec<Score> {
    let [a, b] = &case.sides;
    (0..case.lags as u32)
        .map(|lag| {
            let mut worst = EMPTY;
            for x in a {
                for y in b {
                    let base = (0..case.k)
                        .filter(|&i| x.tick[i].abs_diff(y.tick[i]) > lag)
                        .map(|i| x.tick[i].min(y.tick[i]))
                        .min()
                        .unwrap_or(INF);
                    worst = worst.max((base, Reverse([x.id, y.id])));
                }
            }
            if worst == EMPTY {
                (0, Reverse([0, 0]))
            } else {
                worst
            }
        })
        .collect()
}

fn differential(case: &Case) {
    let expected = literal(case);
    for method in [Method::Sorted, Method::Flat, Method::Indexed, Method::Boxes] {
        let (actual, _) = solve(case, method, WORK).unwrap();
        assert_eq!(expected, actual);
    }
}

fn row(id: u32, a: u32, b: u32) -> Row {
    let mut tick = [0; WIDTH];
    tick[0] = a;
    tick[1] = b;
    Row { id, tick }
}

#[test]
fn exhaustive_small_postings() {
    // Omit, mark zero or mark one for each history on the 3 x 3 grid.
    for mut code in 1..3usize.pow(9) {
        let mut sides = [Vec::new(), Vec::new()];
        for i in 0..9 {
            if code % 3 != 0 {
                sides[code % 3 - 1].push(row(i + 1, i / 3, i % 3));
            }
            code /= 3;
        }
        differential(&Case {
            k: 2,
            lags: 4,
            sides,
        });
    }
}

#[test]
fn enumerate_arrivals_and_silence() {
    // No gap formula. Try every possible pair of arrival ticks on each
    // side. Silence is observable through the tested tick, inclusively.
    fn observations(r: &Row, lag: u32, time: u32) -> Vec<[Option<u32>; 2]> {
        let mut result = Vec::new();
        for a in r.tick[0]..=r.tick[0] + lag {
            for b in r.tick[1]..=r.tick[1] + lag {
                result.push([(a <= time).then_some(a), (b <= time).then_some(b)]);
            }
        }
        result
    }
    for x in 0..16 {
        for y in 0..16 {
            let case = Case {
                k: 2,
                lags: 4,
                sides: [vec![row(1, x / 4, x % 4)], vec![row(2, y / 4, y % 4)]],
            };
            let (rows, _) = solve(&case, Method::Boxes, WORK).unwrap();
            for lag in 0..4 {
                let time = (0..=3 + lag).find(|&t| {
                    let a = observations(&case.sides[0][0], lag, t);
                    let b = observations(&case.sides[1][0], lag, t);
                    !a.iter().any(|key| b.contains(key))
                });
                assert_eq!(
                    rows[lag as usize],
                    (time.map_or(INF, |t| t - lag), Reverse([1, 2]))
                );
            }
        }
    }
}

#[test]
fn many_splits_and_tied_witnesses() {
    let mut state = 71378237u32;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for trial in 0..512 {
        let k = trial % WIDTH + 1;
        let lags = 1 + random() as usize % 24;
        let mut sides = [Vec::new(), Vec::new()];
        for id in 1..=20 + random() % 64 {
            let mut tick = [0; WIDTH];
            for t in &mut tick[..k] {
                *t = match (trial / WIDTH) % 4 {
                    0 => random() % 7,
                    1 => u32::MAX - random() % 64,
                    2 => random(),
                    _ => id + random() % 3,
                };
            }
            sides[random() as usize % 2].push(Row { id, tick });
        }
        differential(&Case { k, lags, sides });
    }
    let sides = [
        (1..=100).map(|id| row(id, 7, 7)).collect(),
        (101..=200).map(|id| row(id, 7, 7)).collect(),
    ];
    differential(&Case {
        k: 2,
        lags: 2,
        sides,
    });
}

#[test]
fn latest_ticks_and_wire_rows() {
    let case = parse("m7-clock 1 1 2 65535\n1 4294967295\n0 4294901759\n").unwrap();
    differential(&case);
    let (rows, _) = solve(&case, Method::Boxes, WORK).unwrap();
    let mut out = Vec::new();
    write_rows(&rows, &mut out).unwrap();
    assert!(out.ends_with(b"65535 4294967294 2 1\n"));

    for (text, expected) in [
        ("m7-clock 1 1 1 1\n1 2", "0 0 0 0\n1 0 0 0\n"),
        ("m7-clock 1 1 2 1\n1 1\n0 0\n", "0 0 2 1\n1 inf 2 1\n"),
        ("m7-clock 1 1 3 0\n0 0\n1 2\n0 2\n", "0 inf 3 2\n"),
    ] {
        let case = parse(text).unwrap();
        let mut out = Vec::new();
        let (rows, _) = solve(&case, Method::Boxes, WORK).unwrap();
        write_rows(&rows, &mut out).unwrap();
        assert_eq!(out, expected.as_bytes());
    }
}

#[test]
fn hard_limits() {
    for text in [
        "",
        "m7-clock 2 2 1 0\n0 1 2",
        "m7-clock 1 0 1 0\n0",
        "m7-clock 1 17 1 0",
        "m7-clock 1 1 0 0",
        "m7-clock 1 1 262145 0",
        "m7-clock 1 1 1 65536\n1 1",
        "m7-clock 1 1 1 0 0\n1 1",
        "m7-clock 1 1 1 0",
        "m7-clock 1 1 1 0\n2 1",
        "m7-clock 1 1 1 0\n0 -1",
        "m7-clock 1 1 1 0\n1 4294967296",
        "m7-clock 1 1 1 0\n1 +1",
        "m7-clock 1 1 1 0\n1 1 1",
        "m7-clock 1 1 1 0\n1 1\n\n",
        "m7-clock 1 1 1 0\n1 １",
        "m7-clock 1 2 1 0\n0 1",
    ] {
        assert!(parse(text).is_err(), "{text}");
    }
    let case = clock_bench::diagonal(128).unwrap();
    for method in [Method::Sorted, Method::Boxes, Method::Indexed, Method::Flat] {
        let (rows, work) = solve(&case, method, WORK).unwrap();
        assert_eq!(solve(&case, method, work.charged).unwrap().0, rows);
        assert_eq!(solve(&case, method, work.charged - 1).err(), Some(LIMIT));
    }
}

#[test]
fn billion_pair_diagonal() {
    let case = clock_bench::diagonal(65536).unwrap();
    let (rows, work) = solve(&case, Method::Boxes, WORK).unwrap();
    assert!(rows[..3]
        .iter()
        .all(|&s| s == (3 * 65534, Reverse([65535, 65536]))));
    assert!(rows[3..].iter().all(|&s| s == (INF, Reverse([1, 2]))));
    assert!(work.pairs < 32 * 65536);
}

#[test]
fn every_event_changes_the_answer() {
    let mut a = row(1, 0, 0);
    let mut b = row(2, 0, 0);
    for i in 0..WIDTH {
        let ordinal = ((i * 7) % WIDTH) as u32;
        a.tick[i] = 128 * ordinal;
        b.tick[i] = 129 * ordinal + 1;
    }
    let case = Case {
        k: WIDTH,
        lags: 20,
        sides: [vec![a], vec![b]],
    };
    differential(&case);
    let (rows, _) = solve(&case, Method::Boxes, WORK).unwrap();
    for (lag, &(base, _)) in rows.iter().enumerate() {
        assert_eq!(base, if lag < WIDTH { 128 * lag as u32 } else { INF });
    }
}
