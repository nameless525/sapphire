use super::*;
use capture::{Frame, Jet, Verdict, B, G, V};
use matcher::fixture;

const KEY: Key = Key {
    run: 1,
    actor: 2,
    occurrence: 3,
    impact: 4,
    support: 5,
    actor_gen: 6,
    support_gen: 7,
    path: 8,
    geometry: 9,
    binding: 10,
    mass_set: 11,
    takes: 12,
    cut_serial: 13,
};

fn current() -> Check<'static> {
    Check {
        pins: &[],
        current: KEY,
        phase: 9,
        accepted: 8,
        free: 3,
        prior: 1,
        blockers: &[],
    }
}

fn ferry() -> Input {
    Input {
        h: 1.09,
        spin: 0.65,
        ticks: 12,
        mu: 0.5,
        p: V(2., 0.),
        q: V(2., 0.),
        dq: V(0., 0.),
        a: V(0., 0.),
    }
}

fn catch() -> Fall {
    Fall {
        key: KEY,
        sample: Sample::Catch(ferry()),
    }
}
fn down() -> Fall {
    Fall {
        key: KEY,
        sample: Sample::Down(fixture()[0].axes),
    }
}
fn step() -> Step {
    Step {
        start: V(2.16, 0.),
        plant: V(2.24, 0.04),
        side: 1,
    }
}
fn get(mask: u16) -> Variant {
    Variant {
        directions: 511,
        begin: 0,
        end: 10,
        take: Take::GetUp(mask),
    }
}
fn rail(x: f64) -> Sphere {
    Sphere {
        lateral: V(x, 0.),
        height: 450.,
        radius: 100.,
    }
}

#[test]
fn one_sided_hold_still_needs_120_n() {
    let z = Jet {
        v: V(0., 0.),
        a: V(0., 0.),
    };
    let f = Frame {
        origin: z,
        yaw: 0.,
        spin: 1.,
        turn_accel: 0.,
        rate: 0.,
        rate_accel: 0.,
    };
    let j = f.inertial(V(2., 0.), z).unwrap();
    assert_eq!(j.v, V(0., -2.));
    assert_eq!(j.a, V(-2., 0.));
    assert_eq!(60. * j.a.norm(), 120.);
    assert!(60. * j.a.norm() > 0.2 * 60. * G);
    assert!(Frame { yaw: f64::NAN, ..f }
        .inertial(V(2., 0.), z)
        .is_none());
}

#[test]
fn turning_and_mirrored_pressure() {
    let input = ferry();
    let p = input.propose().unwrap();
    assert_eq!(p.verdict, Verdict::Fits);
    assert!((p.foot - V(2.2606621760056835, 0.04230019416276489)).norm() < 1e-13);
    let mirror = Input {
        spin: -input.spin,
        ..input
    }
    .propose()
    .unwrap();
    assert_eq!(mirror.foot, V(p.foot.0, -p.foot.1));
    let no_turn = Input { spin: 0., ..input }.propose().unwrap();
    assert_eq!(no_turn.foot, input.p);
    assert!(!step().fits(input, no_turn));
    assert!(step().fits(input, p));
    assert!(!Step { side: -1, ..step() }.fits(input, p));
}

#[test]
fn slip_review_and_no_witness_on_refusal() {
    for (mu, want) in [
        (0.1, Verdict::Slip),
        (0.15, Verdict::Review),
        (0.2, Verdict::Fits),
    ] {
        let input = Input { mu, ..ferry() };
        assert_eq!(input.propose().unwrap().verdict, want);
        let m = input.plan().unwrap();
        assert_eq!(m.at(0, 60.).is_some(), want == Verdict::Fits);
    }
    let input = Input {
        mu: 0.,
        spin: 0.,
        ..ferry()
    };
    assert_eq!(input.propose().unwrap().verdict, Verdict::Review);
    for t in [0, 6, 16, 255] {
        assert!(Input { ticks: t, ..input }.plan().is_none());
    }
    for s in [f64::NAN, f64::INFINITY, -1.50001] {
        assert!(Input { spin: s, ..input }.plan().is_none());
    }
}

#[test]
fn analytic_contact_and_load_onset() {
    let m = ferry().plan().unwrap();
    assert_eq!(m.at(12 * B, 60.).unwrap().sites[1].rider[1], 0.);
    assert!(m.at(12 * B + 1, 60.).unwrap().sites[1].rider[1] > 0.);
    for tick in 0..=33 {
        let r = m.at(tick * B, 60.).unwrap();
        for s in r.sites {
            assert_eq!(s.rider.map(|x| -x), s.deck);
        }
        let share = (tick.saturating_sub(12)).min(6) as f64 / 8.;
        assert_eq!(r.sites[1].rider[1], 60. * share * G);
        assert_eq!(r.sites[0].rider[1], 60. * (1. - share) * G);
    }
    assert!(m.at(33 * B + 1, 60.).is_none());
    assert!(m.at(33 * B, f64::NAN).is_none());
}

#[test]
fn release_generation_and_each_stale_field_invalidate_without_advancing() {
    let b = fixture();
    let rows = [get(3)];
    let takes = Takes::bind(&b, 12, &rows).unwrap();
    let fall = down();
    let report = takes.choose(fall, current()).unwrap();
    assert_eq!(report.source, fall);
    for key in [
        Key { run: 2, ..KEY },
        Key { actor: 3, ..KEY },
        Key {
            occurrence: 4,
            ..KEY
        },
        Key { impact: 5, ..KEY },
        Key { support: 4, ..KEY },
        Key {
            actor_gen: 5,
            ..KEY
        },
        Key {
            support_gen: 8,
            ..KEY
        },
        Key { path: 7, ..KEY },
        Key { geometry: 8, ..KEY },
        Key { binding: 9, ..KEY },
        Key {
            mass_set: 12,
            ..KEY
        },
        Key { takes: 13, ..KEY },
        Key {
            cut_serial: 14,
            ..KEY
        },
    ] {
        let changed = Check {
            current: key,
            ..current()
        };
        assert_eq!(takes.choose(fall, changed), Err(Refusal::Stale));
    }
    assert_eq!(
        takes.choose(
            fall,
            Check {
                free: 0,
                ..current()
            }
        ),
        Err(Refusal::Unfit)
    );
    assert_eq!(takes.choose(fall, current()), Ok(report));
    assert_eq!(
        Takes::bind(&b, 13, &rows).unwrap().choose(fall, current()),
        Err(Refusal::Stale)
    );
}

#[test]
fn arm_midpoint_kills_one_side_then_both() {
    let b = fixture();
    let rows = [get(3)];
    let takes = Takes::bind(&b, 12, &rows).unwrap();
    let run = |blockers: &[Sphere], free| {
        takes
            .choose(
                down(),
                Check {
                    free,
                    blockers,
                    ..current()
                },
            )
            .map(|r| match r.choice {
                Choice::GetUp(h) => h.index,
                _ => unreachable!(),
            })
    };
    assert_eq!(run(&[], 3), Ok(0));
    assert_eq!(run(&[rail(-250.)], 3), Ok(1));
    assert_eq!(run(&[rail(250.)], 3), Ok(0));
    assert_eq!(run(&[rail(-250.), rail(250.)], 3), Err(Refusal::Unfit));
    assert_eq!(run(&[rail(-250.)], 1), Err(Refusal::Unfit));
    assert_eq!(run(&[rail(250.); 5], 3), Err(Refusal::Invalid));
    assert_eq!(run(&[rail(f64::NAN)], 3), Err(Refusal::Invalid));
}

#[test]
fn swing_obstruction_and_wrong_stance() {
    let b = fixture();
    let early = Step {
        plant: V(2.17, 0.),
        ..step()
    };
    let rows = [
        Variant {
            take: Take::Step(early),
            ..get(3)
        },
        Variant {
            take: Take::Step(step()),
            ..get(3)
        },
    ];
    let takes = Takes::bind(&b, 12, &rows).unwrap();
    let frames = anchors();
    let pins = [pins::Trace {
        key: KEY,
        ordinal: 1,
        frames: &frames,
    }];
    assert_eq!(
        takes
            .choose(
                catch(),
                Check {
                    pins: &pins,
                    ..current()
                }
            )
            .unwrap()
            .ordinal,
        1
    );
    let obstacle = Sphere {
        lateral: V(200., 20.),
        height: 40.,
        radius: 15.,
    };
    for u in [0., 1.] {
        let (p, h) = step().swing(u);
        assert_eq!(h, 0.);
        assert!((p - V(2.20, 0.02)).norm() > 0.015);
    }
    assert_eq!(
        takes.choose(
            catch(),
            Check {
                blockers: &[obstacle],
                ..current()
            }
        ),
        Err(Refusal::Unfit)
    );
    assert_eq!(takes.choose(down(), current()), Err(Refusal::Unfit));
}

#[test]
fn ordinal_before_pose_even_if_lower_score() {
    let b = fixture();
    let rows = [get(1 << 8), get(1)];
    let takes = Takes::bind(&b, 12, &rows).unwrap();
    let r = takes.choose(down(), current()).unwrap();
    assert_eq!(r.ordinal, 0);
    assert!(matches!(r.choice, Choice::GetUp(Hit { index: 8, .. })));
    let blocked = Check {
        blockers: &[rail(250.)],
        ..current()
    };
    assert_eq!(takes.choose(down(), blocked).unwrap().ordinal, 1);
}

#[test]
fn every_heading_and_phase_end() {
    let b = fixture();
    let rows = std::array::from_fn::<_, 9, _>(|i| Variant {
        directions: 1 << i,
        ..get(1)
    });
    let takes = Takes::bind(&b, 12, &rows).unwrap();
    for accepted in 0..9 {
        for phase in 0..10 {
            let r = takes
                .choose(
                    down(),
                    Check {
                        accepted,
                        phase,
                        ..current()
                    },
                )
                .unwrap();
            assert_eq!(
                (r.ordinal, r.accepted, r.phase),
                (accepted, accepted, phase)
            );
        }
        assert_eq!(
            takes.choose(
                down(),
                Check {
                    accepted,
                    phase: 10,
                    ..current()
                }
            ),
            Err(Refusal::Unfit)
        );
    }
    assert_eq!(
        takes.choose(
            down(),
            Check {
                accepted: 9,
                ..current()
            }
        ),
        Err(Refusal::Invalid)
    );
}

#[test]
fn bad_bindings_fail_before_reading_any_winner() {
    let b = fixture();
    for i in 0..5 {
        let mut invalid = b;
        match i {
            0 => invalid[15].id = invalid[1].id,
            1 => invalid[15].axes.up = [i16::MIN; 3],
            2 => invalid[15].axes.up = invalid[15].axes.fwd,
            3 => invalid[15].turn ^= 1,
            _ => invalid[15].hand = 3,
        }
        assert!(Bound::bind(&invalid).is_none());
    }
    assert!(Takes::bind(&b, 12, &[get(3); 33]).is_none());
    for r in [
        get(0),
        Variant {
            directions: 512,
            ..get(1)
        },
        Variant {
            begin: 10,
            ..get(1)
        },
    ] {
        assert!(Takes::bind(&b, 12, &[get(3), r]).is_none());
    }
}

#[test]
fn exhaustive_static_masks_against_direct_scan() {
    let b = fixture();
    let bank = Bound::bind(&b).unwrap();
    let mut work = Work::default();
    let obstacles = [rail(-250.)];
    for allowed in 0..=u16::MAX {
        let ctx = Context {
            axes: b[allowed as usize % 16].axes,
            allowed,
            free: 3,
            prior: 1,
            blockers: &obstacles,
        };
        let expected = bank.select::<false, false, false>(ctx, &mut work);
        assert_eq!(bank.select::<true, false, false>(ctx, &mut work), expected);
        assert_eq!(bank.select::<true, true, false>(ctx, &mut work), expected);
    }
}

fn anchors() -> [pins::Pair; 34] {
    use pins::*;
    std::array::from_fn(|i| {
        let t = i.min(6) as f64 / 6.;
        // Independent Bernstein construction of the straight swing.
        let amount = 10. * (1. - t).powi(2) * t.powi(3) + 5. * (1. - t) * t.powi(4) + t.powi(5);
        let height = 2560000. * t.powi(3) * (1. - t).powi(3);
        Pair {
            binding: KEY.binding,
            planted: Foot {
                side: -1,
                xyz: [2000000, 0, 0],
                weight: FULL,
                met: true,
            },
            moving: Foot {
                side: 1,
                xyz: [
                    (2160000. + 80000. * amount).round() as i32,
                    height.round() as i32,
                    (40000. * amount).round() as i32,
                ],
                weight: i.saturating_sub(6).min(6) as u16 * INCREMENT,
                met: i >= 6,
            },
        }
    })
}

#[test]
fn anchor_gate_observes_every_intermediate_weight_and_held_sample() {
    let b = fixture();
    let rows = [Variant {
        take: Take::Step(step()),
        ..get(1)
    }];
    let takes = Takes::bind(&b, 12, &rows).unwrap();
    let check = |f: &[pins::Pair]| {
        let trace = pins::Trace {
            key: KEY,
            ordinal: 0,
            frames: f,
        };
        takes.choose(
            catch(),
            Check {
                pins: &[trace],
                ..current()
            },
        )
    };
    let frozen = anchors();
    assert!(check(&frozen).is_ok());
    assert_eq!(check(&frozen[..33]), Err(Refusal::Invalid));
    assert_eq!(takes.choose(catch(), current()), Err(Refusal::Invalid));
    for tick in 0..34 {
        for edit in 0..7 {
            let mut changed = frozen;
            let c = &mut changed[tick];
            match edit {
                0 => c.moving.side = c.planted.side,
                1 => c.moving.weight ^= 1,
                2 => c.moving.met = !c.moving.met,
                3 => c.binding += 1,
                4 => c.planted.xyz[2] += 149,
                5 => c.planted.weight -= 1,
                _ => c.moving.xyz[1] += 150,
            }
            assert_eq!(check(&changed), Err(Refusal::Unfit));
        }
    }
    let mut small = frozen;
    small[33].planted.xyz[2] += 148;
    assert!(check(&small).is_ok());
    assert_eq!(check(&frozen), check(&small));
}

#[test]
fn late_miss_tries_next_qualified_ordinal() {
    let bank = fixture();
    let mut rows = [Variant {
        take: Take::Step(step()),
        ..get(1)
    }; 32];
    for r in &mut rows[1..31] {
        r.directions = 1;
    }
    let takes = Takes::bind(&bank, 12, &rows).unwrap();
    let valid = anchors();
    let mut failed = valid;
    failed[33].moving.met = false;
    let a = pins::Trace {
        key: KEY,
        ordinal: 0,
        frames: &failed,
    };
    let b = pins::Trace {
        key: KEY,
        ordinal: 31,
        frames: &valid,
    };
    let query = |pins: &[pins::Trace]| takes.choose(catch(), Check { pins, ..current() });
    assert_eq!(query(&[b, a]).unwrap().ordinal, 31);
    assert_eq!(query(&[a, b]), query(&[b, a]));
    assert_eq!(query(&[a, a]), Err(Refusal::Invalid));
    let mismatch = pins::Trace {
        key: Key { binding: 11, ..KEY },
        ..a
    };
    assert_eq!(query(&[b, mismatch]), Err(Refusal::Stale));
}
