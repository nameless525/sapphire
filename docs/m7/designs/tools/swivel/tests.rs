use super::*;
use crate::pulse::rig;

fn plain() -> Tick<'static> {
    Tick {
        load: [Drive::default(); 2],
        obstacles: &[],
        legal_cells: !0,
    }
}

#[test]
fn inn_replay() {
    verify(false, false);
    let control = Inn::bind();
    // Same calibrated radius, inflated about the midpoint by half travel.
    let older = control.mapped_edges::<false, false>(|Ball { a, b, radius }| {
        let mid = [0, 1, 2].map(|i| (a[i] + b[i]) * 0.5);
        Ball {
            a: mid,
            b: mid,
            radius: radius + 0.5 * (math::V::from(a) - math::V::from(b)).norm(),
        }
    });
    let peak = |e| propose(e).unwrap().0.map(State::angle).into_iter().max();
    assert_eq!(greedy(&older), Some(106));
    assert_eq!(peak(&older), Some(14));
    assert_eq!(peak(&control.edges::<false, true>()), Some(12));
}

#[test]
fn invalid_inputs() {
    assert_eq!(pulse::branches::<false, true>(f64::NAN), Err(Error::Load));
    for bad in [f64::NAN, f64::INFINITY, -1., 0.] {
        for arm in [
            Arm { a: bad, ..rig() },
            Arm { d: bad, ..rig() },
            Arm {
                radii: [0.03, bad, 0.04],
                ..rig()
            },
            Arm {
                m: [bad, 1.],
                ..rig()
            },
            Arm {
                limit: [20., bad],
                ..rig()
            },
        ] {
            assert_eq!(arm.bind().unwrap_err(), Error::Rig)
        }
    }
    for d in [0.05, 0.051, 0.589999, 0.59, 0.61] {
        assert_eq!(Arm { d, ..rig() }.bind().unwrap_err(), Error::Rig)
    }
    let mut compiler = rig().bind().unwrap().compiler();
    let edge = compiler.compile::<false, true>(&plain()).unwrap();
    let ball = Ball {
        a: [0.2; 3],
        b: [0.4; 3],
        radius: 0.05,
    };
    for bad in [
        Ball {
            radius: -0.01,
            ..ball
        },
        Ball {
            a: [f64::NAN; 3],
            ..ball
        },
        Ball {
            b: [8.1; 3],
            ..ball
        },
    ] {
        assert_eq!(
            compiler.compile::<false, true>(&Tick {
                obstacles: &[bad],
                ..plain()
            }),
            Err(Error::Geometry)
        )
    }
    assert_eq!(
        compiler.compile::<false, true>(&Tick {
            obstacles: &[ball; 5],
            ..plain()
        }),
        Err(Error::Geometry)
    );
    // Validate every endpoint even if no angle remains.
    for bad in [
        Drive {
            g: [41.; 3],
            ..Drive::default()
        },
        Drive {
            f: [600.1; 3],
            ..Drive::default()
        },
        Drive {
            moment: [f64::NAN; 3],
            ..Drive::default()
        },
    ] {
        for i in 0..=1 {
            let mut tick = plain();
            tick.legal_cells = 0;
            tick.load[i] = bad;
            assert_eq!(compiler.compile::<false, true>(&tick), Err(Error::Load))
        }
    }
    assert_eq!(compiler.compile::<false, true>(&plain()).unwrap(), edge);
    assert_eq!(State::new(-33, 1), Err(Error::State));
    assert_eq!(State::new(31, -3), Err(Error::State));
    assert_eq!(Budget::rest(32), Err(Error::State));
    for u in [-0.1, 1.1, f64::NAN] {
        assert_eq!(HOME.interpolate(HOME, u), Err(Error::State))
    }
    assert_eq!(
        HOME.interpolate(State::new(2, 2).unwrap(), 0.5),
        Err(Error::State)
    );
    assert_eq!(
        backward(&[edge], Budget::default(), &mut []),
        Err(Error::Span)
    );
    assert_eq!(
        backward(&[edge; 65], Budget::default(), &mut [Budget::default(); 66]),
        Err(Error::Span)
    );
    assert_eq!(
        plan(
            &[edge],
            HOME,
            Budget::rest(0).unwrap(),
            &mut [Budget::default(); 2],
            &mut []
        ),
        Err(Error::Span)
    );
}

#[test]
fn fork_intersection() {
    let edge = rig()
        .bind()
        .unwrap()
        .compiler()
        .compile::<false, true>(&plain())
        .unwrap();
    let mut rows = [Budget::default(); 6];
    let mut suffix = |angle| {
        backward(&[edge; 2], Budget::rest(angle).unwrap(), &mut rows[..3]).unwrap();
        rows[0]
    };
    let (left, right) = (suffix(-4), suffix(4));
    // Both exits can start at 0 degrees, but at opposite speeds.
    assert!(left.cost(State::new(0, -2).unwrap()).is_some());
    assert!(right.cost(State::new(0, 2).unwrap()).is_some());
    assert_eq!(left.both(right), Budget::default());
    for tail in [left, right] {
        backward(&[edge; 5], tail, &mut rows).unwrap();
        assert!(rows[0].cost(HOME).is_some())
    }
    let loaded = pulse::branches::<false, true>(45.).unwrap();
    assert_eq!(loaded[0][..=10], loaded[1][..=10]);
    assert_ne!(loaded[0][11], loaded[1][11]);
    for path in loaded {
        assert_eq!(path.last(), Some(&HOME))
    }
    pulse::check();
}

#[test]
fn no_move_does_not_publish_a_partial_path() {
    let mut c = rig().bind().unwrap().compiler();
    let free = c.compile::<false, true>(&plain()).unwrap();
    let ball = Ball {
        a: [0.; 3],
        b: [0.; 3],
        radius: 0.017,
    };
    let blocked = c
        .compile::<false, true>(&Tick {
            obstacles: &[ball],
            ..plain()
        })
        .unwrap();
    assert_eq!(blocked, Edges::default());
    assert_eq!(blocked.step(HOME, None), None);
    let old = [State::new(5, 1).unwrap(); 4];
    let mut path = old;
    assert_eq!(
        plan(
            &[free, blocked, free],
            HOME,
            Budget::rest(0).unwrap(),
            &mut [Budget::default(); 4],
            &mut path
        ),
        Err(Error::Unknown)
    );
    assert_eq!(path, old);
}

#[test]
fn moving_obstacle_and_conservative_miss() {
    let model = rig().bind().unwrap();
    let [h, r] = model.shape();
    let mut c = model.compiler();
    let open = |c: &mut Compiler, a, b| {
        c.compile::<false, true>(&Tick {
            obstacles: &[Ball {
                a,
                b,
                radius: 0.017,
            }],
            ..plain()
        })
        .unwrap()
        .step(HOME, None)
            == Some(HOME)
    };
    let left = [r, -0.1, h];
    let right = [r, 0.1, h];
    assert!(open(&mut c, left, left) && open(&mut c, right, right));
    assert!(!open(&mut c, left, right)); // pierces the elbow at u=1/2
                                         // A sphere travels parallel to the upper arm at y=.085. Every arm
                                         // center has y=0, and 85 mm > 60+17 mm, even on the longer sweep.
    let p = |f: f64| [r * f, 0.085, h * f];
    assert!(open(&mut c, p(0.3), p(0.7)));
    assert!(!open(&mut c, p(0.125), p(0.875)));
}

#[test]
fn every_budget_against_scalar_minimax() {
    use reference::*;
    assert_eq!(std::mem::size_of::<Budget>(), 168);
    let mut seed = 2117_u64;
    let mut bits = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut maxed = 0;
    for case in 0..128 {
        let mut draw = || {
            Edges(std::array::from_fn(|_| {
                if case % 2 == 0 {
                    bits() | bits()
                } else {
                    bits()
                }
            }))
        };
        let mut a = [[[MISS; 64]; 5]; 17];
        let mut b = a;
        let mut left = [Budget::default(); 17];
        let mut right = left;
        for (angle, sheet, rows) in [(-4, &mut a, &mut left), (4, &mut b, &mut right)] {
            let edges: [Edges; 16] = std::array::from_fn(|_| draw());
            table(&edges, angle, sheet);
            backward(&edges, Budget::rest(angle).unwrap(), rows).unwrap();
            compare(rows, sheet);
            for (i, edge) in edges.iter().enumerate() {
                for speed in -2..=2 {
                    for angle in -32..=31 {
                        let state = State::new(angle, speed).unwrap();
                        let cost = rows[i].cost(state);
                        let chosen = edge.step(state, Some(&rows[i + 1]));
                        assert_eq!(cost.is_some(), chosen.is_some());
                        if let Some(to) = chosen {
                            let step = usize::from(to.speed() != speed);
                            assert_eq!(cost.unwrap(), step + rows[i + 1].cost(to).unwrap());
                            maxed += usize::from(cost == Some(MAX_CHANGES));
                        }
                    }
                }
            }
        }
        for i in 0..17 {
            left[i] = left[i].both(right[i]);
            for (x, y) in a[i].iter_mut().flatten().zip(b[i].iter().flatten()) {
                *x = (*x).max(*y)
            }
        }
        compare(&left, &a);
    }
    assert!(maxed > 100);
}

#[test]
fn endpoint_reuse_never_reuses_the_obstacle_or_a_changed_load() {
    let mut warm = rig().bind().unwrap().compiler();
    let mut prev = Drive::default();
    for i in 0..256 {
        let mut current = prev;
        current.f[0] = 20. + (i % 50) as f64;
        current.moment[2] = if i & 1 == 0 { 1.5 } else { -1.5 };
        let obstacle = Ball {
            a: [0.; 3],
            b: [0.; 3],
            radius: 0.1,
        };
        let tick = Tick {
            load: [prev, current],
            obstacles: if i % 7 == 0 {
                std::slice::from_ref(&obstacle)
            } else {
                &[]
            },
            legal_cells: !0u64 << (i % 32),
        };
        assert_eq!(
            warm.compile::<false, true>(&tick),
            rig()
                .bind()
                .unwrap()
                .compiler()
                .compile::<false, false>(&tick)
        );
        prev = current;
    }
}

#[test]
fn clear_endpoints_can_cross_a_forbidden_cell() {
    // At +240 deg/s the next knot is +3 or +4 degrees. Both endpoint
    // cells remain valid. The +2 degree cell between them is forbidden.
    let mut c = rig().bind().unwrap().compiler();
    let fast = State::new(0, 2).unwrap();
    let allowed = c.compile::<false, true>(&plain()).unwrap();
    assert_eq!(allowed.step(fast, None).unwrap().angle(), 3);
    let gap = c
        .compile::<false, true>(&Tick {
            legal_cells: !(1 << 34),
            ..plain()
        })
        .unwrap();
    assert_eq!(gap.step(fast, None), None);
}
