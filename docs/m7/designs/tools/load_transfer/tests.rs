use crate::{
    certify::*,
    dynamics,
    episode::*,
    math::{Wrench, V, X, Y, ZERO},
    scene::*,
    search::*,
};

const ROUTES: [Route; 3] = [Route::Direct, Route::Table, Route::Cancel];

fn staged(route: Route, tick: u16) -> (Ledger, Stage) {
    let mut book = Ledger::new(route);
    let mut stage = Stage::bind(route).unwrap();
    for _ in 0..tick {
        stage.advance(book.confirm(route).unwrap()).unwrap();
    }
    (book, stage)
}
fn controls(route: Route, tick: u16) -> [Sample; 3] {
    [-1, 0, 1].map(|d| sample(i32::from(tick) + d, route).unwrap())
}

#[test]
fn planned_cuts_keep_three_authorities_separate() {
    for route in ROUTES {
        let (mut book, mut s) = staged(route, 0);
        let mut events = 0;
        for t in 0..=LAST {
            let before = s;
            let r = book.confirm(route).unwrap();
            let f = s.advance(r).unwrap();
            assert_eq!(book.inventory, r.inventory);
            assert_eq!(f.surface, before.pending);
            assert_eq!(f.pending.iter().sum::<u64>(), 122000 * LOAD_DEN);
            assert_eq!(s.previous, before.current);
            assert!(s.current.matches(f.pose.cup));
            assert_eq!(s.shares.iter().sum::<u64>(), DEN);
            for i in 0..3 {
                assert!(s.units[i].abs_diff(before.units[i]) <= STEP);
                if s.shares[i] != 0 {
                    assert_eq!(s.units[i], FULL);
                    assert_eq!(before.units[i], FULL);
                }
            }
            if t == 131 && route == Route::Direct {
                assert_eq!(
                    (s.inventory.custodian, s.owner, s.shares),
                    (Owner::Resident, Owner::Maren, [0, DEN, 0])
                );
            }
            if t == 209 && route != Route::Cancel {
                assert_eq!(s.inventory.place, Owner::Counter);
                assert_ne!(s.owner, Owner::Counter);
            }
            if s.owner != before.owner {
                events += 1;
            }
        }
        let expected = match route {
            Route::Direct => (2, Owner::Resident, Owner::Counter),
            Route::Table => (1, Owner::Maren, Owner::Counter),
            Route::Cancel => (0, Owner::Maren, Owner::Maren),
        };
        assert_eq!((events, s.inventory.custodian, s.owner), expected);
    }
}

#[test]
fn all_restore_boundaries_and_owed_partitions() {
    for route in ROUTES {
        for chunk in 1..=4 {
            let (mut ledger, mut s) = staged(route, 0);
            let mut w = Window::default();
            while s.next <= LAST {
                for _ in 0..chunk {
                    if s.next > LAST {
                        break;
                    }
                    let mut restored = s;
                    let mut authority = ledger;
                    let r = ledger.confirm(route).unwrap();
                    let expected = restored.advance(authority.confirm(route).unwrap()).unwrap();
                    assert_eq!(s.refresh(r.live), Ok(())); // no crossing
                    let f = w.advance(&mut s, r).unwrap();
                    assert_eq!(f, expected);
                    assert_eq!(s, restored);
                    assert_eq!(ledger, authority);
                    let redraw = s;
                    s.refresh(r.live).unwrap();
                    assert_eq!(s, redraw);
                }
            }
        }
    }
}

#[test]
fn abort_every_shared_tick_retries_from_committed_state() {
    for route in ROUTES {
        let (mut book, mut s) = staged(route, 88);
        for t in 88..=220 {
            let r = book.confirm(route).unwrap();
            let before = s;
            let expected = s.draft(r, controls(route, t)).unwrap();
            assert_eq!(s, before);
            let f = s.advance(r).unwrap();
            assert_eq!((s, f), expected);
        }
    }
}

#[test]
fn invalidation_during_pause_cannot_resurface() {
    let route = Route::Direct;
    let (mut book, s) = staged(route, 113);
    let valid = book.confirm(route).unwrap();
    for i in 0..15 {
        let mut live = valid.live;
        let b = &mut live.binding;
        match i {
            0 => live.granted = false,
            1 => live.evidence_complete = false,
            2 => live.broken_slot = Some(5),
            3 => b.incarnation += 1,
            4 => b.mass_g -= 1,
            5 => b.object += 1,
            6 => b.mu[1] = 250,
            7 => b.group += 1,
            8 => b.members[0] += 1,
            9 => b.rig[1] += 1,
            10 => b.floor += 1,
            11 => b.counter += 1,
            12 => b.geometry += 1,
            13 => b.slots[2] += 1,
            _ => b.permit += 1,
        }
        let mut cut = s;
        assert!(cut.refresh(live).is_err());
        assert!(!cut.visible && cut.cut);
        assert_eq!(cut.next, s.next);
        assert!(cut.advance(valid).is_err());
        assert!(!cut.visible);
    }
}

#[test]
fn stale_nonce_wrong_location_and_duplicate_ownership() {
    let b = fixture(Route::Direct);
    let mut cmd = Transfer {
        item: b.object,
        incarnation: b.incarnation,
        from: Owner::Maren,
        to: Owner::Resident,
        sequence: 1,
    };
    let start = Inventory::START;
    let end = start.move_one(b, cmd).unwrap();
    assert!(end.move_one(b, cmd).is_err());
    cmd.incarnation += 1;
    assert!(start.move_one(b, cmd).is_err());
    cmd.incarnation -= 1;
    let mut bad = start;
    bad.count = [1, 0, 1];
    assert!(bad.move_one(b, cmd).is_err());
    cmd.sequence = 2;
    assert!(start.move_one(b, cmd).is_err());
    let (mut book, s) = staged(Route::Direct, 131);
    let mut r = book.confirm(Route::Direct).unwrap();
    r.inventory = start;
    let mut fail = s;
    assert_eq!(fail.advance(r), Err(Stop::Inventory));
    assert_eq!(fail.next, s.next);
    assert!(!fail.visible);
    assert_eq!(book.inventory, end);
    r.inventory = end;
    let mut restored = s;
    restored.advance(r).unwrap();
    assert_eq!(restored.advance(r), Err(Stop::Order));
}

#[test]
fn stale_future_window_cannot_follow_rollback_or_branch() {
    let route = Route::Direct;
    let (mut book, mut s) = staged(route, 118);
    let saved = (book, s);
    let mut cache = Window::default();
    for _ in 0..14 {
        cache.advance(&mut s, book.confirm(route).unwrap()).unwrap();
    }
    let (mut book, mut s) = saved;
    let r = book.confirm(route).unwrap();
    let mut reference = s;
    assert_eq!(cache.advance(&mut s, r), reference.advance(r));
    let (mut book, mut s) = staged(Route::Cancel, 119);
    let mut reference = s;
    let r = book.confirm(Route::Cancel).unwrap();
    assert_eq!(cache.advance(&mut s, r), reference.advance(r));
    assert_eq!(s, reference);
}

#[test]
fn bad_final_socket_same_tick_rejected() {
    let route = Route::Direct;
    let (mut book, s) = staged(route, 132);
    let r = book.confirm(route).unwrap();
    for i in 0..7 {
        let mut a = controls(route, 132);
        let q = &mut a[1].actors[1];
        match i {
            0 => q.socket.p.0 += 0.012, // early inverse
            1 => q.socket.c = f64::NAN,
            2 => q.socket.s = 0.,
            3 => q.joint[9].0 += 0.012,
            4 => a[1].actors[0].joint[4].1 += 0.012,
            5 => a[1].cup.p.1 += 0.001,
            _ => a[2].actors[1].socket.p.0 += 0.008, // same pose, wrong tangent
        }
        assert!(s.draft(r, a).is_err());
    }
    assert_eq!(s.owner, Owner::Maren);
    assert_eq!(s.draft(r, controls(route, 132)).unwrap().0.owner, Owner::Resident);
}

#[test]
fn slot_qualification_does_not_imply_a_feasible_share() {
    assert!(dynamics::solo(250).unwrap() > 0);
    assert!(dynamics::solo(500).unwrap() < 0);
    let t = 130;
    let plan = schedule(t, Route::Direct);
    let proof = dynamics::produce(controls(Route::Direct, t as u16), t, &plan, [500, 250]).unwrap();
    assert!(matches!(proof.verify(&plan), Err(Fault::Slip(_))));
    let plan = schedule(110, Route::Direct);
    let proof = dynamics::produce(controls(Route::Direct, 110), 110, &plan, [500, 250]).unwrap();
    assert!(proof.verify(&plan).is_ok());
    let mut other = plan;
    other.shares.swap(0, 1);
    assert_eq!(proof.verify(&other), Err(Fault::Force(2)));
}

fn one(point: V, normal: V, f: V, mu: u16, cap: i32) -> (Problem, Witness) {
    let mut p = Problem { nb: 1, ns: 1, ..Problem::default() };
    p.bodies[0] = Body::new(ZERO, Wrench { f, m: point.cross(f) }).unwrap();
    p.sites[0] = Site::new(1, 0, WORLD, point, normal, mu, cap).unwrap();
    let mut w = Witness::default();
    w[0] = f.quantize(1e6);
    (p, w)
}

#[test]
fn inclusive_circle_cap_and_per_axis_residual_boundary() {
    let (mut p, mut w) = one(ZERO, Y, V(3., 10., 4.), 500, 10_000_000);
    assert!(p.verify(&w).is_ok());
    w[0][2] += 1;
    assert_eq!(p.verify(&w), Err(Fault::Slip(1)));
    w[0][2] -= 1;
    w[0][1] += 1;
    assert_eq!(p.verify(&w), Err(Fault::Cap(1)));
    w[0][1] = -1;
    assert_eq!(p.verify(&w), Err(Fault::Normal(1)));
    w[0][1] = 10_000_000;
    p.bodies[0].force[0] += 100;
    p.bodies[0].moment[2] += 100_000_000_000;
    assert!(p.verify(&w).is_ok());
    p.bodies[0].moment[2] += 1;
    assert_eq!(p.verify(&w), Err(Fault::Torque(0)));
}

#[test]
fn internal_force_closes_both_bodies_exactly_once() {
    let (mut p, w) = one(X * 0.35, Y, Y * 15., 500, 20_000_000);
    p.nb = 2;
    p.sites[0].other = 1;
    p.bodies[1] = Body::new(X * 0.35, Wrench { f: Y * (-15.), m: ZERO }).unwrap();
    assert!(p.verify(&w).is_ok());
    p.bodies[1].force[1] = 0;
    assert_eq!(p.verify(&w), Err(Fault::Force(1)));
    let mut y = Dual::default();
    y[0][1] = 1;
    y[1][1] = 1;
    assert!(p.gap(&y).unwrap() > 0);
    p.bodies[1].force[1] = -15_000_000;
    assert!(p.gap(&y).unwrap() <= 0);
    p.sites[0].other = 0;
    assert_eq!(p.verify(&w), Err(Fault::Domain));
}

#[test]
fn affine_endpoint_torque_trap() {
    let (a, f) = one(ZERO, Y, Y * 10., 500, 60_000_000);
    let (b, g) = one(X * 0.04, Y, Y * 50., 500, 60_000_000);
    // At the midpoint, 0.02 m * 30 N gives 0.6 Nm, not 1 Nm.
    assert_eq!(affine_bridge(&a, &f, &b, &g), Ok(false));
    let (a, f) = one(ZERO, Y, Y * 50., 500, 60_000_000);
    assert_eq!(affine_bridge(&a, &f, &b, &g), Ok(true));
}

#[test]
fn affine_normalization_exposes_interior_pressure_excess() {
    let (a, f) = one(ZERO, V(-0.6, 0.8, 0.), Y * 100., 800, 90_000_000);
    let (b, g) = one(ZERO, V(0.6, 0.8, 0.), Y * 100., 800, 90_000_000);
    assert_eq!(affine_bridge(&a, &f, &b, &g), Ok(false)); // 100 N at the midpoint
    let (a, f) = one(ZERO, V(-0.6, 0.8, 0.), Y * 60., 800, 90_000_000);
    let (b, g) = one(ZERO, V(0.6, 0.8, 0.), Y * 60., 800, 90_000_000);
    assert_eq!(affine_bridge(&a, &f, &b, &g), Ok(true));
}

fn rectangle() -> Problem {
    let mut p = Problem { nb: 1, ns: 4, ..Problem::default() };
    p.bodies[0] = Body::new(ZERO, Wrench { f: Y * 600., m: ZERO }).unwrap();
    for i in 0..4 {
        let at = V(if i & 1 == 0 { -0.05 } else { 0.05 }, 0., if i < 2 { -0.1 } else { 0.1 });
        p.sites[i] = Site::new(i as u16 + 1, 0, WORLD, at, Y, 500, 800_000_000).unwrap();
    }
    p
}

#[test]
fn centered_zmp_still_twists() {
    let mut p = rectangle();
    let mut y = Dual::default();
    p.bodies[0].moment[1] = 40_000_000_000_000_000;
    y[0] = [0, -229, 0, 0, 4096, 0];
    assert!(p.gap(&y).unwrap() > 0);
    // A much smaller torque also fails at saturated translation. A separate
    // bound on yaw and a bound on resultant friction both pass this case.
    p.bodies[0].moment[1] = 2_000_000_000_000_000;
    p.bodies[0].force[0] = 300_000_000;
    y[0] = [4096, -2049, 0, 256, 512, 0];
    assert!(p.gap(&y).unwrap() > 0);
}

#[test]
fn searches_are_proposals_not_verdicts() {
    let mut p = rectangle();
    let mut scratch = Scratch::default();
    assert_eq!(scratch.solve(&p, 0), Ok((Proof::Unknown, 0)));
    let (found, n) = scratch.solve(&p, usize::MAX).unwrap();
    assert!(n <= LIMIT);
    match found {
        Proof::Feasible(w) => {
            p.verify(&w).unwrap();
        }
        _ => panic!("missing simple solution"),
    }
    p.bodies[0].moment[1] = 40_000_000_000_000_000;
    let (found, n) = scratch.solve(&p, usize::MAX).unwrap();
    assert!(n <= LIMIT);
    match found {
        Proof::Impossible(y) => assert!(p.gap(&y).unwrap() > 0),
        _ => panic!("missing separation"),
    }
}

#[test]
fn boundary_inputs_never_overflow() {
    let mut p = rectangle();
    p.nb = 2;
    p.bodies[0].c = [-2_000_000_000; 3];
    p.bodies[1].c = [2_000_000_000; 3];
    for s in &mut p.sites[..4] {
        s.other = 1;
        s.p = [2_000_000_000; 3];
        s.n = [6000, 8000, 0];
        s.mu = 1500;
        s.cap = 1_500_000_000;
    }
    let mut y = Dual::default();
    y[0] = [4096, -4096, 4096, -4096, 4096, -4096];
    y[1] = y[0].map(|x| -x);
    assert!(p.gap(&y).is_ok());
    let mut w = Witness::default();
    w[0] = [i32::MAX, i32::MAX, i32::MIN];
    assert_eq!(p.verify(&w), Err(Fault::Cap(1)));
    y[0][2] = i16::MIN;
    assert_eq!(p.gap(&y), Err(Fault::Domain));
    p.sites[1].id = p.sites[0].id;
    assert_eq!(p.check(), Err(Fault::Order));
    p.ns = SITES + 1;
    assert_eq!(p.check(), Err(Fault::Domain));
}

#[test]
fn reject_nonfinite_and_bad_domain_before_integer_conversion() {
    assert_eq!(Body::new(V(f64::NAN, 0., 0.), Wrench::default()), Err(Fault::Domain));
    assert_eq!(Site::new(1, 0, WORLD, ZERO, V(f64::INFINITY, 0., 0.), 500, 1000), Err(Fault::Domain));
    let (mut p, mut f) = one(ZERO, Y, Y, 500, 1_000_000);
    f[1][1] = 1;
    assert_eq!(p.verify(&f), Err(Fault::Domain));
    p.bodies[0].moment[2] = i64::MIN;
    assert_eq!(p.check(), Err(Fault::Domain));
}

#[test]
fn ties_even_is_symmetric_and_large_integrals_are_exact() {
    for i in -2048_i64..=2048 {
        assert_eq!(crate::math::nearest(i as f64 + 0.5), i + (i & 1));
        assert_eq!(crate::math::nearest(i as f64 - 0.5), i - (i & 1));
    }
    for n in [1_i64 << 52, 1_i64 << 53, 8_000_000_000_000_000_000] {
        assert_eq!(crate::math::nearest(n as f64), n);
        assert_eq!(crate::math::nearest(-(n as f64)), -n);
    }
}

#[test]
fn branch_only_after_released_choice_no_anticipatory_leak() {
    let (mut book, mut stage) = staged(Route::Direct, 0);
    let (mut cancel, mut expected) = staged(Route::Cancel, 0);
    let mut window = Window::default();
    for _ in 0..126 {
        let original = book.confirm(Route::Direct).unwrap();
        let alt = cancel.confirm(Route::Cancel).unwrap();
        assert_eq!(original, alt);
        assert_eq!(window.advance(&mut stage, original).unwrap(), expected.advance(alt).unwrap());
    }
    let mut faulty = stage;
    let mut r = book.confirm(Route::Cancel).unwrap();
    r.decision = None;
    assert_eq!(faulty.advance(r), Err(Stop::Order));
    r.decision = Some(Route::Cancel);
    for i in 126..=LAST {
        if i > 126 {
            r = book.confirm(Route::Cancel).unwrap();
        }
        assert_eq!(
            window.advance(&mut stage, r).unwrap(),
            expected.advance(cancel.confirm(Route::Cancel).unwrap()).unwrap()
        );
    }
    assert_eq!(book.inventory, Inventory::START);
}

#[test]
fn wet_direct_proven_impossible_before_mutation() {
    use dynamics::{preflight, Review::*};
    match preflight(Route::Direct, [500, 250]) {
        Err(SoloDenied { actor: 1, tick: 193, gap }) => assert_eq!(gap, 7_119_900_000_000_000),
        other => panic!("{other:?}"),
    }
    assert_eq!(preflight(Route::Table, [500, 250]), Ok(()));
    assert_eq!(preflight(Route::Direct, [500, 500]), Ok(()));
    assert!(matches!(preflight(Route::Direct, [500, 393]), Err(Unresolved { .. })));
    assert!(matches!(preflight(Route::Table, [200, 250]), Err(SoloDenied { actor: 0, .. })));
    assert!(matches!(preflight(Route::Direct, [500, 2000]), Err(Unresolved { .. })));
}

#[test]
fn a_lost_plant_never_keeps_a_stale_render_or_advances_the_ledger() {
    for route in ROUTES {
        let (mut book, mut stage) = staged(route, 0);
        for t in 0..=LAST {
            let r = book.confirm(route).unwrap();
            let snapshot = book;
            let mut cut = stage;
            let before = (cut.current, cut.shares, cut.pending, cut.owner);
            let mut loss = r;
            loss.live.broken_slot = Some(0);
            assert_eq!(cut.advance(loss), Err(Stop::Support));
            assert_eq!(before, (cut.current, cut.shares, cut.pending, cut.owner));
            assert_eq!(cut.next, t);
            assert!(!cut.visible && cut.cut);
            assert_eq!(snapshot, book);
            stage.advance(r).unwrap();
        }
    }
}

#[test]
fn reducing_wrist_limit_refuses_a_friction_feasible_hold() {
    let samples = controls(Route::Direct, 130);
    let plan = schedule(130, Route::Direct);
    let output = dynamics::produce(samples, 130, &plan, [500, 500]).unwrap();
    let mut limits = dynamics::LIMITS;
    assert!(output.verify(&plan).is_ok());
    let (_, torque) = output.verify_motion(&plan, &samples, &limits).unwrap();
    let expected = 9.81 * (2. * 0.095 + 0.45 * 0.05);
    assert!((torque[1][5].norm() - expected).abs() < 1e-8);
    limits[1][5] = 2.;
    assert_eq!(output.verify_motion(&plan, &samples, &limits), Err(Fault::Joint(1, 5)));
    limits[1][5] = f64::NAN;
    assert_eq!(output.verify_motion(&plan, &samples, &limits), Err(Fault::Domain));
}
