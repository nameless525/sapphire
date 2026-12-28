use super::*;
use demo::{four, full, rider};
use motion::{CLEAR, HALF, LENGTH, Q, SCALE, STEP};
use plan::{Launch, Offer, Rider, Tick, CELLS, EMPTY, HORIZON, K, N};
use sweep::{check, replay, run, Event};

fn offer<'a>(a: &'a [Rider], b: &'a [Rider], holds: usize, duration: Tick) -> Offer<'a> {
    Offer {
        lines: [a, b],
        holds,
        duration,
    }
}

// Tiny event tree. Try both choices afresh after each interruption.
// No table, threshold arithmetic, or memoization. Python also considers
// every deliberate wait and every possible instant of interruption.
fn tree(lines: [&[Rider]; 2], now: Tick, last: Option<usize>, k: usize, c: Tick) -> bool {
    if lines.iter().all(|v| v.is_empty()) {
        return true;
    }
    for n in 0..2 {
        if let Some((head, tail)) = lines[n].split_first() {
            let t = head.release.max(
                now + match last {
                    None => 0,
                    Some(p) if p == n => 72 + head.lag,
                    _ => 504,
                },
            );
            if t > head.deadline {
                continue;
            }
            let mut next = lines;
            next[n] = tail;
            if !tree(next, t, Some(n), k, c) {
                continue;
            }
            let restart = if last.is_some() { t.max(now + 504) } else { t };
            if k == 0 || tree(lines, restart + c, None, k - 1, c) {
                return true;
            }
        }
    }
    false
}

#[test]
fn all_small_games() {
    let windows = [
        (0, 0),
        (0, 503),
        (1, 504),
        (80, 580),
        (505, 1200),
        (90, 1670),
    ];
    let mut scratch = [EMPTY; 27];
    let mut tested = 0;
    for word in 0..windows.len().pow(4) {
        let people: [Rider; 4] = std::array::from_fn(|i| {
            let w = word / windows.len().pow(i as u32) % windows.len();
            let (early, due) = windows[w];
            rider(i as u64 + 1, early, due, 8 + 2 * w as Tick)
        });
        let c = [1, 17, 100, 528][word % 4];
        let p = offer(&people[..2], &people[2..], 2, c)
            .compile(&mut scratch)
            .unwrap();
        if p.start().is_none() {
            assert!(explain::describe(&p).starts_with("DENY"));
        }
        for i in 0..=2 {
            for j in 0..=2 {
                for k in 0..=2 {
                    let bounds = p.bounds([i, j], k).unwrap();
                    let lines = [&people[i..2], &people[2 + j..]];
                    for (kind, bound) in bounds.into_iter().enumerate() {
                        tested += 1;
                        if i + j == 4 {
                            assert_eq!(bound, Tick::MAX);
                            continue;
                        }
                        if (kind == 1 && i == 0) || (kind == 2 && j == 0) {
                            assert_eq!(bound, -1);
                            continue;
                        }
                        let prev = kind.checked_sub(1);
                        if bound >= 0 {
                            assert!(tree(lines, bound, prev, k, c));
                        }
                        assert!(!tree(lines, bound + 1, prev, k, c));
                    }
                }
            }
        }
    }
    assert_eq!(tested, 104_976);
}

#[test]
fn deadline_traps() {
    let mut buf = [EMPTY; 27];
    // Launching the only ready person loses. Wait for the second head.
    let a = [rider(1, 0, 505, 10)];
    let b = [rider(2, 1, 1, 11)];
    let p = offer(&a, &b, 0, 1).compile(&mut buf).unwrap();
    let l = p.start().unwrap().peek().unwrap();
    assert_eq!((l.ticket, l.start), (2, 1));

    let [a, b] = four();
    let p = offer(&a, &b, 1, 528).compile(&mut buf).unwrap();
    for q in 0..=1861 {
        let log = run(&p, &[(q, 528)]).unwrap();
        assert_eq!(check(&p, &log).unwrap().launches, 4);
    }
    let p = offer(&a, &b, 1, 529).compile(&mut buf).unwrap();
    assert!(p.start().is_none());
    explain::counterchecks(&p);
    let text = explain::describe(&p);
    assert!(text.contains("largest supported duration 528"));
    assert!(text.contains("misses deadline 1800"));
    // A single launch can be feasible without interruption, or impossible
    // because a hold must drain the last body before a following head.
    let a = [rider(1, 0, 100, 10), rider(2, 0, 603, 8)];
    let p = offer(&a, &[], 1, 100).compile(&mut buf).unwrap();
    assert!(p.start().is_none());
    let p = offer(&a, &[], 0, 100).compile(&mut buf).unwrap();
    assert!(p.start().is_some());
}

#[test]
fn preempt_launch_and_queue_holds() {
    let a = [rider(1, 0, 200, 8), rider(2, 0, 704, 8)];
    let mut buf = [EMPTY; 9];
    let p = offer(&a, &[], 2, 100).compile(&mut buf).unwrap();
    let mut g = p.start().unwrap();
    let l = g.peek().unwrap();
    assert!(g.request(1, 100).is_err()); // cannot skip an earlier launch
    g.commit(l).unwrap();
    let stale = g.peek().unwrap();
    assert_eq!(stale.start, 80);
    for bad in [(0, 1), (1, 0), (1, 101), (Tick::MIN, 1), (81, 1)] {
        assert!(g.request(bad.0, bad.1).is_err());
        assert_eq!(g.peek(), Some(stale));
    }
    let h = g.request(80, 100).unwrap();
    assert_eq!((h.begin, h.end), (504, 604));
    assert!(g.request(79, 1).is_err());
    assert!(g.commit(stale).is_err());
    let h = g.request(83, 5).unwrap();
    assert_eq!((h.begin, h.end), (604, 609));
    assert!(g.request(84, 1).is_err());
    assert_eq!(g.peek().unwrap().start, 609);
    for first in [1, 79, 80] {
        for second in first..=604 {
            let log = run(&p, &[(first, 100), (second, 100)]).unwrap();
            assert_eq!(check(&p, &log).unwrap().holds, 2);
            let Event::Start(last) = log[3] else { panic!() };
            assert_eq!(last.start, 704);
        }
    }
}

#[test]
fn holds_never_rewrite_motion() {
    let [a, b] = four();
    let mut buf = [EMPTY; 18];
    let p = offer(&a, &b, 1, 528).compile(&mut buf).unwrap();
    let normal = run(&p, &[]).unwrap();
    let paused = run(&p, &[(264, 528)]).unwrap();
    let normal = replay(&p, &normal).unwrap();
    let committed = replay(&p, &paused[..1]).unwrap();
    let drained = replay(&p, &paused[..2]).unwrap();
    let altered = replay(&p, &paused).unwrap();
    for t in 0..=2500 {
        assert_eq!(normal.position(1, 0, t), altered.position(1, 0, t));
        for n in 0..=1 {
            for j in 0..=1 {
                let pose = committed.position(n, j, t);
                assert_eq!(drained.position(n, j, t), pose);
                if t <= 1212 {
                    assert_eq!(altered.position(n, j, t), pose);
                }
                if t <= 264 {
                    assert_eq!(normal.position(n, j, t), pose);
                }
            }
        }
    }
    assert_ne!(altered.position(1, 1, 265), normal.position(1, 1, 265));
}

#[test]
fn limits_and_scratch() {
    let [a, b] = full();
    let mut buf = vec![EMPTY; CELLS + 1];
    assert_eq!(
        offer(&a, &b, K, 528)
            .compile(&mut buf)
            .unwrap()
            .cell_count(),
        CELLS
    );
    assert_eq!(buf[CELLS], EMPTY);
    let old = buf.clone();
    assert!(offer(&a, &b, K, 528)
        .compile(&mut buf[..CELLS - 1])
        .is_err());
    assert_eq!(buf, old);
    let huge = [a[0]; N + 1];
    for invalid in [
        offer(&huge, &[], 1, 1),
        offer(&[], &huge, 1, 1),
        offer(&a, &b, 3, 1),
        offer(&a, &b, 1, 0),
        offer(&a, &b, 1, Tick::MAX),
        offer(&a, &a, 1, 1),
    ] {
        assert!(invalid.compile(&mut buf).is_err());
        assert_eq!(buf, old);
    }
    for bad in [
        Rider { id: 0, ..a[0] },
        Rider {
            id: b[0].id,
            ..a[0]
        },
        Rider { ticket: 0, ..a[0] },
        Rider {
            ticket: b[0].ticket,
            ..a[0]
        },
        Rider {
            deadline: HORIZON + 1,
            ..a[0]
        },
        Rider {
            deadline: -1,
            ..a[0]
        },
        Rider {
            release: Tick::MIN,
            ..a[0]
        },
        Rider {
            release: Tick::MAX,
            ..a[0]
        },
        Rider { lag: 7, ..a[0] },
        Rider { lag: 19, ..a[0] },
    ] {
        assert!(offer(&[bad], &b, 1, 1).compile(&mut buf).is_err());
        assert_eq!(buf, old);
    }
    assert!(offer(&[a[1], a[0]], &[], 1, 1).compile(&mut buf).is_err());
    let p = offer(&a, &b, 1, 1).compile(&mut buf).unwrap();
    assert!(p.bounds([usize::MAX, 0], 1).is_none());
    assert!(p.bounds([0, 0], 2).is_none());
}

#[test]
fn oracle_edges() {
    let line = wire::line;
    for bad in [
        "",
        "x",
        "65 0 0 1",
        "0 1 3 1 1 0 0 8",
        "1 0 0 1 0 0 0 12",
        "1 0 0 1 18446744073709551616 0 0 12",
        "0 0 0 1 0",
    ] {
        assert!(line("--oracle", bad).is_none());
    }
    assert_eq!(line("--trace", "0 0 0 1 0").unwrap(), "");
    assert_eq!(line("--trace", "1 0 1 1 17 0 0 8 0").unwrap(), "DENY");
    assert_eq!(
        line("--trace", "1 0 0 1 18446744073709551615 0 0 8 0").unwrap(),
        "18446744073709551615 0"
    );
    assert!(line("--trace", "0 0 2 3 2 2 1").is_none());
    assert!(line("--trace", "0 0 2 3 3 0 1 2").is_none());
    assert!(line("--trace", "0 0 1 3 1 21601").is_none());
    assert!(line("--sample", "0 0 0 1 0 257").is_none());
    assert!(line("--sample", "0 0 0 1 0 1 65536").is_none());
    assert_eq!(
        line("--sample", "1 0 0 1 1 0 0 8 0 1 65535").unwrap(),
        format!("{} {}", 13 * SCALE, 3 * SCALE / 4)
    );
}

#[test]
fn terminal_deadline_and_owner() {
    let a = [rider(u64::MAX, 0, HORIZON, 8)];
    let b = [rider(1, 0, HORIZON, 10)];
    let mut buf = [EMPTY; 8];
    let p = offer(&a, &b, 0, 1).compile(&mut buf).unwrap();
    let mut g = p.start().unwrap();
    let l = g.peek().unwrap();
    assert_eq!(l.ticket, 1);
    for bad in [
        Launch { id: l.id + 1, ..l },
        Launch {
            ticket: u64::MAX,
            ..l
        },
        Launch {
            rank: usize::MAX,
            ..l
        },
        Launch { finish: 0, ..l },
    ] {
        assert!(g.commit(bad).is_err());
        assert_eq!(g.peek(), Some(l));
    }
    let p = offer(&a, &[], 1, HORIZON).compile(&mut buf).unwrap();
    let mut g = p.start().unwrap();
    assert_eq!(g.request(0, HORIZON).unwrap().end, HORIZON);
    let l = g.peek().unwrap();
    assert_eq!((l.start, l.finish), (HORIZON, HORIZON + CLEAR));
    g.commit(l).unwrap();
    assert!(g.peek().is_none() && g.commit(l).is_err());
    assert!(g.request(HORIZON, 1).is_err());
    assert!(g.position(0, 0, -1).is_none() && g.position(2, 0, 0).is_none());
    assert_eq!(g.position(0, 0, Tick::MAX), g.position(0, 0, l.finish));
}

#[test]
fn wide_and_thin() {
    let [a, b] = full();
    let mut buf = vec![EMPTY; CELLS];
    for n in [0, 1, 2, 63, 64] {
        for m in [0, 1, 2, 63, 64] {
            for k in 0..=K {
                let p = offer(&a[..n], &b[..m], k, 528).compile(&mut buf).unwrap();
                let log = run(&p, &[(0, 528), (0, 528)][..k]).unwrap();
                assert_eq!(check(&p, &log).unwrap().launches, n + m);
            }
        }
    }
}

#[test]
fn opposite_clearance_and_unload() {
    let a = [rider(1, 0, 0, 8)];
    let b = [rider(2, 0, CLEAR, 8)];
    let mut buf = [EMPTY; 4];
    let p = offer(&a, &b, 0, 1).compile(&mut buf).unwrap();
    let log = run(&p, &[]).unwrap();
    let g = replay(&p, &log).unwrap();
    assert_eq!(check(&p, &log).unwrap().rest, 2 * CLEAR);
    for t in 0..=2 * CLEAR {
        let (x, z) = g.position(0, 0, t).unwrap();
        let (y, w) = g.position(1, 0, t).unwrap();
        assert!(i128::from(x - y).pow(2) + i128::from(z - w).pow(2) >= i128::from(SCALE).pow(2));
    }
    assert_eq!(g.position(0, 0, CLEAR), Some((13 * SCALE, 3 * SCALE / 4)));
    assert_eq!(g.position(1, 0, CLEAR), Some((12 * SCALE, -3 * SCALE / 4)));
    assert_eq!(g.position(1, 0, 2 * CLEAR), Some((-SCALE, -3 * SCALE / 4)));
    let mut early = log;
    let Event::Start(ref mut l) = early[1] else {
        panic!()
    };
    l.start -= 1;
    assert!(check(&p, &early).is_err());
}

#[test]
fn traveling_reaction() {
    let [a, b] = full();
    let mut buf = vec![EMPTY; CELLS];
    let p = offer(&a, &b, 2, 528).compile(&mut buf).unwrap();
    let log = run(&p, &[(84, 528), (5040, 528)]).unwrap();
    let g = replay(&p, &log).unwrap();
    for side in [0, 1] {
        let starts = log
            .iter()
            .filter_map(|&e| match e {
                Event::Start(l) if l.side == side => Some(l.start),
                _ => None,
            })
            .collect::<Vec<_>>();
        let line = p.offer().lines[side];
        let mut delay = [0; N];
        for j in 1..N {
            delay[j] = delay[j - 1] + line[j].lag;
        }
        for j in 0..N {
            let mut probes = vec![0, starts[j] - 1, starts[j]];
            for i in 0..j {
                let t = starts[i] + delay[j] - delay[i];
                probes.extend([t - 1, t, t + 1, t + HALF, t + STEP - 1, t + STEP]);
            }
            for t in probes.into_iter().filter(|&t| t >= 0) {
                let mut expected = -(j as Tick) * Q;
                for i in 0..j {
                    let age = (t - starts[i] - delay[j] + delay[i]).clamp(0, STEP);
                    expected += if age <= HALF {
                        age.pow(2)
                    } else {
                        Q - (STEP - age).pow(2)
                    };
                }
                let (x, _) = g.position(side, j, t).unwrap();
                let target = if side == 0 {
                    expected
                } else {
                    LENGTH * Q - expected
                };
                assert_eq!(x, i64::from(target) * (SCALE / i64::from(Q)));
            }
        }
    }
}

#[test]
fn continuous_sweep() {
    sweep::interior_counterexample();
    demo::control();
}

#[test]
fn checkpoint_coverage() {
    let [a, b] = full();
    let mut table = vec![EMPTY; CELLS];
    let mut work = strips::Work::new();
    let sizes = [0, 1, 7, 15, 16, 17, 31, 32, 33, 47, 48, 49, 63, 64];
    let mut probes = 0;
    for i in sizes {
        for j in sizes.into_iter().rev() {
            let c = if (i + j) % 3 == 1 { 21600 } else { 528 };
            let o = offer(&a[..i], &b[..j], (i + j) % 3, c);
            let dense = o.compile(&mut table).unwrap();
            probes += strips::compare(&mut work, &dense);
        }
    }
    assert_eq!(probes, 2_351_755);
    let o = offer(&a, &b, K, 528);
    let dense = o.compile(&mut table).unwrap();
    // Interrupt just before and at every launch. Especially the last
    // decision before a checkpoint and the first decision rebuilt after it.
    for event in run(&dense, &[]).unwrap() {
        let Event::Start(l) = event else { panic!() };
        for at in [(l.start - 1).max(0), l.start] {
            let q = [(at, 528), (at, 528)];
            let gate = work.open(o).unwrap().unwrap();
            assert_eq!(sweep::drive(gate, &q).unwrap(), run(&dense, &q).unwrap());
        }
    }
    assert!(work.open(offer(&a, &a, 0, 1)).is_err());
    assert_eq!(std::mem::size_of::<strips::Work>(), 4788);
}

#[test]
fn frame_cursor() {
    let [a, b] = full();
    let mut buf = vec![EMPTY; CELLS];
    let p = offer(&a, &b, 2, 528).compile(&mut buf).unwrap();
    let log = run(&p, &[(84, 528), (5040, 528)]).unwrap();
    let expected = check(&p, &log).unwrap();
    let mut frame = [(-1, -1); 2 * N + 1];
    let g = replay(&p, &log).unwrap();
    let old = frame;
    assert_eq!(g.frame(0, &mut frame[..2 * N - 1]), None);
    assert_eq!(g.frame(-1, &mut frame), None);
    assert_eq!(old, frame);
    for t in (0..=expected.rest).chain([Tick::MAX]) {
        assert_eq!(g.frame(t, &mut frame), Some(2 * N));
        for (j, pose) in frame[..2 * N].iter().enumerate() {
            assert_eq!(g.position(j / N, j % N, t), Some(*pose));
        }
        assert_eq!(frame[2 * N], (-1, -1));
    }
    let mut compact = strips::Work::new();
    let mut live = compact.open(p.offer()).unwrap().unwrap();
    for e in log {
        let t = match e {
            Event::Start(l) => {
                live.commit(l).unwrap();
                l.start
            }
            Event::Stop(h) => {
                live.request(h.request, h.end - h.begin).unwrap();
                h.begin
            }
        };
        let mut partial = old;
        assert_eq!(live.frame(t, &mut partial), g.frame(t, &mut frame));
        assert_eq!(partial, frame);
    }
}

#[test]
fn proof_replay() {
    let [a, b] = four();
    let mut buf = [EMPTY; 18];
    let p = offer(&a, &b, 1, 528).compile(&mut buf).unwrap();
    let log = run(&p, &[(264, 528)]).unwrap();
    for n in 0..=log.len() {
        let mut gate = replay(&p, &log[..n]).unwrap();
        for &event in &log[n..] {
            match event {
                Event::Start(l) => gate.commit(l).unwrap(),
                Event::Stop(h) => assert_eq!(gate.request(h.request, h.end - h.begin).unwrap(), h),
            }
        }
        assert!(gate.peek().is_none());
    }
    for n in 0..log.len() {
        let mut missing = log.clone();
        missing.remove(n);
        assert!(check(&p, &missing).is_err());
        let mut moved = log.clone();
        moved.swap(n, (n + 1) % log.len());
        assert!(check(&p, &moved).is_err());
    }
    for (begin, end) in [(685, 1213), (Tick::MIN, Tick::MAX), (684, 684)] {
        let mut bad = log.clone();
        let Event::Stop(ref mut h) = bad[1] else {
            panic!()
        };
        (h.begin, h.end) = (begin, end);
        assert!(check(&p, &bad).is_err());
    }
}
