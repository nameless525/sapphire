use super::*;

fn expect(s: &Scene, band: Option<(i8, i8)>) {
    assert_eq!(solve(s), band);
    assert_eq!(stream::solve(s), band);
    for q in -127..=127 {
        assert_eq!(
            direct::guaranteed(s, q),
            band.is_some_and(|(a, b)| (a..=b).contains(&q)),
            "q={q}"
        );
    }
}

#[test]
fn bronze_watch() {
    let mut s = watch();
    expect(&s, Some((31, 62)));
    s.slits[0].1.half[1] = 156;
    expect(&s, Some((1, 127)));
    s.slits[0].1.half[1] = 157;
    expect(&s, Some((0, 127)));

    s = watch();
    s.slits[0].1.gear[1] = 61;
    expect(&s, Some((47, 47)));
    s.slits[0].1.gear[1] = 62;
    expect(&s, None);
}

#[test]
fn one_tick_short() {
    let mut s = watch();
    s.dwell = 18;
    expect(&s, Some((46, 47)));
    s.dwell = 19;
    expect(&s, None);
    let mut s = parse(
        &mut "12 12 380 380 1650 2000 60 60 0 0 0 0 1 6000 1650 2000 31 31 0 0 0 0"
            .split_whitespace(),
    )
    .unwrap();
    expect(&s, Some((0, 0))); // Both horizon endpoints included.
    s.slits[0].1.half[0] -= 1;
    expect(&s, None); // Exact static contact.
}

#[test]
fn clip_boundary() {
    let mut s = watch();
    for (stop, band) in [
        (92, None),
        (93, Some((31, 127))),
        (187, Some((31, 127))),
        (188, Some((31, 62))),
    ] {
        s.right = stop;
        expect(&s, band);
    }
    s.slits[0].1.center[1] += 1;
    s.right = 94;
    expect(&s, None);
    s.right = 95;
    expect(&s, Some((32, 127)));
    s.left = s.right;
    s.board.center[1] = 4000 - s.board.center[1];
    s.board.velocity[1] *= -1;
    for (_, p) in &mut s.slits[..s.count] {
        p.center[1] = 4000 - p.center[1];
    }
    expect(&s, Some((-127, -32)));
}

#[test]
fn axis_correlation() {
    let mut s = parse(
        &mut "60 8 230 230 1350 1700 60 60 10 10 0 0 1 6000 1650 2000 55 55 0 0 40 40"
            .split_whitespace(),
    )
    .unwrap();
    expect(&s, Some((-6, 6)));
    s.dwell = 10;
    expect(&s, None); // Root contacts exactly ten ticks apart.
    s.dwell = 8;
    s.slits[0].1.gear[1] = -40;
    expect(&s, None); // Same marginals on both axes.
}

#[test]
fn malformed() {
    for bad in [
        "",
        "60 12",
        "60 12 0 0 1 1 1 1 1 1 1 1 9",
        "12 0 0 0 1 1 1 1 1 1 1 1 0",
        "12 13 0 0 1 1 1 1 1 1 1 1 0",
    ] {
        assert!(answer("--batch", bad).is_none());
    }
    for bad in [
        WATCH.replace("4000", "2000"),
        WATCH.replace("8000", "10000"),
        WATCH.replace("4000", "8000"),
        WATCH.replace("4000", "9000"),
        WATCH.replace("100 95", "0 95"),
        WATCH.replace("2110", "32768"),
        WATCH.replace("230", "65536"),
        format!("{WATCH} trailing"),
    ] {
        assert!(answer("--batch", &bad).is_none());
    }
    for bad in ["-128 0 0 0", "1 -1001 0 0", "1 0 0", "1 0 0 0 0"] {
        assert!(answer("--actual", &format!("{WATCH} {bad}")).is_none());
    }
}

#[test]
fn extreme_ranges() {
    let mut s = watch();
    s.left = u16::MAX;
    s.right = u16::MAX;
    s.horizon = u16::MAX;
    s.dwell = s.horizon;
    s.board.velocity = [i16::MIN, i16::MAX];
    s.board.gear = [i16::MAX, i16::MIN];
    s.board.center = [i16::MIN, i16::MAX];
    s.board.half = [i16::MAX; 2];
    s.slits[0] = (
        9998,
        Panel {
            velocity: [i16::MAX, i16::MIN],
            gear: s.board.gear,
            ..s.board
        },
    );
    s.slits[1] = (9999, s.slits[0].1);
    expect(&s, None);
    s.count = 0;
    expect(&s, Some((-127, 127)));
    for i in 0..MAX {
        s.slits[i] = (
            2001 + i as u16,
            Panel {
                center: [1650, 2000],
                half: [32767, 32767],
                ..Panel::default()
            },
        );
    }
    s.count = MAX;
    s.board = Panel {
        center: [1650, 2000],
        half: [1, 1],
        ..Panel::default()
    };
    expect(&s, Some((-127, 127)));
}

#[test]
fn order_of_choices() {
    let mut s = watch();
    s.right = 260;
    s.slits[0].1.gear[1] = 70;
    expect(&s, None);
    for mask in 0..8 {
        let mut g = [0; MAX + 1];
        for (i, play) in g[..3].iter_mut().enumerate() {
            *play = if mask & (1 << i) == 0 { -1000 } else { 1000 };
        }
        assert!((-127..=127).any(|q| direct::span(&s, q, &g).is_some_and(|w| w.holds(s.dwell))));
    }
}

#[test]
fn rational_witness() {
    let s = watch();
    for (q, n, plays) in [(31, 4585, [0, 1, -1]), (47, 6953, [0, -1, 1])] {
        let l = limit(&s, q);
        assert_eq!(l.num * 381, n * 127 * l.den);
        assert!(l.strict);
        assert_eq!(l.pair, [4, 2]);
        assert_eq!(l.gear[..3], plays);
    }
    let mut gear = [0; MAX + 1];
    gear[1] = 1000;
    gear[2] = -1000;
    let w = direct::span(&s, 31, &gear).unwrap();
    assert_eq!(127 * w.lo.num, 3567 * w.lo.den);
    assert_eq!(381 * w.hi.num, 15286 * w.hi.den);
    assert!(w.holds(12) && !w.holds(13));
    assert!(!w.lo.closed && !w.hi.closed);
}

#[test]
fn interrupted() {
    let slit = "60 12 230 230 1650 1400 60 60 0 20 0 150 1 6000 1650 2000 100 155 0 0 0 0";
    let s = parse(&mut slit.split_whitespace()).unwrap();
    let times = [(30, 31)];
    assert_eq!(
        answer("--blackout", &format!("{slit} 1 30 31")).as_deref(),
        Some("-127 -54 47 127")
    );
    assert_eq!(
        answer(
            "--blackout",
            &format!("{} 1 30 31", slit.replace("155", "156"))
        )
        .as_deref(),
        Some("-127 127")
    );
    // Every per-mille grid sample passes. The exact culprit is -1/15.
    let mut g = [0; MAX + 1];
    for k in -1000..=1000 {
        g[0] = k;
        assert!(direct::lit(&s, 0, &g, &times));
    }
    let mut exact = s;
    exact.board.center[1] -= 10;
    assert!(!direct::lit(&exact, 0, &[0; MAX + 1], &times));

    // Each gear corner succeeds at q=47 around this interruption. The
    // interior setting where every gear is neutral has no 12-tick read.
    let times = [(31, 32)];
    for mask in 0..8 {
        let g = std::array::from_fn(|k| if mask & (1 << k) != 0 { 1000 } else { -1000 });
        assert!(direct::lit(&watch(), 47, &g, &times));
    }
    assert!(!direct::lit(&watch(), 47, &[0; MAX + 1], &times));
    assert_eq!(
        blackout::solve(&watch(), &times).unwrap(),
        blackout::Poses::default()
    );
}

#[test]
fn dark_singletons() {
    let mut s = watch();
    s.horizon = 24;
    s.count = 0;
    let none = Some(blackout::Poses::default());
    let all = Some(blackout::Poses::from((-127, 127)));
    assert_eq!(blackout::solve(&s, &[(12, 13)]), none); // [0,12) not closed
    assert_eq!(blackout::solve(&s, &[(11, 12)]), all); // [12,24] closed
    assert_eq!(blackout::solve(&s, &[(10, 11), (11, 12)]), all);
    assert_eq!(blackout::solve(&s, &[(0, 24)]), none);
    for blocked in [
        &[(1, 1)][..],
        &[(0, 25)],
        &[(3, 5), (4, 7)],
        &[(3, 5), (2, 3)],
    ] {
        assert_eq!(blackout::solve(&s, blocked), None);
    }
    for extra in ["1", "2 3 5", "65536", "-1", "0 0 1"] {
        assert!(answer("--blackout", &format!("{WATCH} {extra}")).is_none());
    }
    s.horizon = u16::MAX;
    s.dwell = 1;
    let dark: Vec<_> = (2..s.horizon).step_by(3).map(|i| (i, i + 1)).collect();
    assert_eq!(blackout::solve(&s, &dark), all);
}

#[test]
fn all_raw_masks() {
    for a in -127..=127 {
        for b in a..=127 {
            let poses = blackout::Poses::from((a, b));
            for q in -127..=127 {
                assert_eq!(poses.has(q), (a..=b).contains(&q));
            }
        }
    }
}

#[test]
fn accessible_repairs() {
    for (params, expected) in [
        ("0 0 2 80 1 4 0 1", "62 0 62"),
        ("0 0 2 20 1 4 200 1", "20 126 146"),
        ("0 0 2 20 1 4 125 1", "NONE"),
        ("0 0 2 62 4 4 200 1", "8 162 194"),
        ("-127 127 2 300 1 4 300 1", "215 1 216"),
        ("-127 127 2 300 4 4 300 1", "181 103 827"),
        ("31 62 2 0 1 4 0 1", "0 0 0"),
        ("10 0 2 5 1 4 5 1", "INVALID"),
        ("0 0 2 5 1 2 5 1", "INVALID"),
        ("0 0 2 5 0 4 5 1", "INVALID"),
        ("0 0 2 5 1 5 5 1", "INVALID"),
        ("0 0 2 65535 1 4 5 1", "INVALID"),
    ] {
        assert_eq!(
            answer("--repair", &format!("{WATCH} {params}"))
                .as_deref()
                .unwrap_or("INVALID"),
            expected
        );
    }
    let mut changed = 0;
    for case in 0..2048 {
        let s = trial(case);
        let n = 2 * s.count;
        let i = if case < 1024 { 2 } else { 1 + case % n };
        let j = if case < 1024 {
            4
        } else {
            1 + (i + case % (n - 1)) % n
        };
        let edits = [
            repair::Edit {
                id: i,
                cap: 12,
                cost: 1 + (case % 7) as u16,
            },
            repair::Edit {
                id: j,
                cap: 10,
                cost: 1 + (case % 5) as u16,
            },
        ];
        let lo = (case % 230) as i16 - 127;
        let range = (lo as i8, (lo + (case % 25) as i16) as i8);
        let mut best = None;
        for x in 0..=edits[0].cap {
            for y in 0..=edits[1].cap {
                let mut altered = s;
                for (axis, add) in [(i - 1, x), (j - 1, y)] {
                    altered.slits[axis / 2].1.half[axis % 2] += add as i16;
                }
                // For any fixed play, the intersection over all controls
                // follows from the extreme two clipped displacements.
                if direct::guaranteed(&altered, range.0) && direct::guaranteed(&altered, range.1) {
                    let key = (u64::from(x * edits[0].cost + y * edits[1].cost), [x, y]);
                    best = Some(best.map_or(key, |old| key.min(old)));
                }
            }
        }
        let actual = repair::solve(&s, range, edits).map(|r| (r.cost, r.extra));
        assert_eq!(actual, best, "scene {case}");
        if best.is_some_and(|(cost, _)| cost > 0) {
            changed += 1;
        }
    }
    assert!(changed > 5);
}
