//! Her strands beside whoever she's told of ([`Around`]): out of them on every tier, and as before where they're out of reach.

use sapphire_math::det;

use super::*;

/// Somebody's arm down through the strands on the right, which hang clear of the shirt: `z` is how far behind them its middle is.
fn arm_at(z: f32) -> [Outside; 1] {
    arm_at_x(0.175, z)
}

fn arm_at_x(x: f32, z: f32) -> [Outside; 1] {
    [Outside { key: 7, ends: [Vec3::new(x, -0.1, z), Vec3::new(x, -0.4, z)], radii: [0.05, 0.03] }]
}

/// How deep each strand lies in anybody, as it's drawn, with the gap it keeps.
fn lies_in(clearance: &mut Clearance, pose: &CharacterPose) -> Vec<f32> {
    let chest_from_model = pose.model()[clearance.chest].inverse();
    let (around, strands) = (&clearance.around.now, &clearance.strands);
    let mut probes = Vec::new();
    let depths = strands.iter().map(|strand| {
        strand_probes(strand, pose.model(), chest_from_model, &mut probes).expect("a strand");
        around.deepest(&probes, strand.relief.rotation, &mut ClearanceMeasures::default())
    });
    depths.collect()
}

fn deepest(depths: &[f32]) -> f32 {
    depths.iter().copied().fold(0.0, f32::max)
}

/// One of them on a tier, with an interval begun and every part solved.
fn on_a_tier(
    build: fn() -> (CharacterPose, Clearance),
    quality: &SpringQuality,
) -> (CharacterPose, Clearance) {
    let (pose, mut clearance) = build();
    clearance.set_schedule(quality.clearance.schedule);
    clearance.reset();
    clearance.settle(&mut pose.clone(), 0.0);
    (pose, clearance)
}

/// An arm through three strands is out of them within an interval and a few ticks, on every tier and every frame, and untold
/// they hang in it. They go no faster than they ever do.
#[test]
fn strands_hang_out_of_whoever_shes_told_of() {
    for (quality, interval) in SpringQuality::SHIPPED.iter().flat_map(|q| [(q, 1), (q, q.clearance.interval)])
    {
        let (pose, mut clearance) = on_a_tier(slab_strands, quality);
        for tick in 0..60 {
            clearance.tell(&arm_at(0.02));
            let was: Vec<_> = clearance.strands.iter().map(|strand| strand.relief.rotation).collect();
            clearance.update(&mut pose.clone(), f64::from(tick), 1.0, Some(interval), quality.entry);
            for (strand, was) in clearance.strands.iter().zip(was) {
                let went = degrees_between(was, strand.relief.rotation);
                assert!(went <= 2.0 * MAX_TURN_PER_TICK + 0.01, "{interval}: {went} degrees in tick {tick}");
            }
            if tick == 0 {
                let untold = on_a_tier(slab_strands, quality).1.strands;
                let told = std::mem::replace(&mut clearance.strands, untold);
                assert!(deepest(&lies_in(&mut clearance, &pose)) > 0.03, "untold they hang in the arm");
                clearance.strands = told;
            }
            if tick > interval + 8 {
                let deep = deepest(&lies_in(&mut clearance, &pose));
                assert!(deep < 0.001, "{interval}: {deep} deep at tick {tick}");
            }
        }
    }
}

/// Where strands solve every tick, they begin to turn before somebody who comes up at them is there. Every second tick isn't held
/// to that: where they're going to be counts for about a quarter of where they are, as her own arms do.
#[test]
fn strands_make_way_for_whoever_comes() {
    let quality = SpringQuality::DESKTOP_HIGH;
    let (pose, mut clearance) = on_a_tier(slab_strands, &quality);
    let made_way = (0..40).find(|&tick| {
        clearance.tell(&arm_at(0.2 - 0.008 * tick as f32));
        clearance.update(&mut pose.clone(), f64::from(tick), 1.0, Some(1), quality.entry);
        degrees_between(Quat::IDENTITY, clearance.strands[9].relief.rotation) > 0.5
    });
    assert!(made_way.is_some(), "it never turned");
    clearance.strands[9].relief.rotation = Quat::IDENTITY;
    let deep = lies_in(&mut clearance, &pose)[9];
    assert!(deep <= 0.0, "the arm was {deep} in before it turned");
}

/// Whoever is out of every strand's reach changes no bit of what's drawn and nothing that's measured, and neither does being told
/// of nobody after somebody.
#[test]
fn whoever_is_out_of_reach_changes_no_bit() {
    for quality in SpringQuality::SHIPPED {
        let (pose, mut told) = on_a_tier(armed_slab, &quality);
        let mut untold = told.clone();
        let interval = Some(quality.clearance.interval);
        for frame in 0..64_u32 {
            let animated = swung(&pose, frame);
            let drawn = [&mut told, &mut untold].map(|clearance| {
                let mut drawn = animated.clone();
                clearance.update(&mut drawn, f64::from(frame), 1.0, interval, quality.entry);
                (drawn, clearance.take_measures())
            });
            assert!(same_pose(&drawn[0].0, &drawn[1].0), "frame {frame}");
            assert_eq!(drawn[0].1, drawn[1].1, "frame {frame}");
            let far = arm_at_x(if frame % 2 == 0 { 3.0 } else { -3.0 }, 0.0);
            told.tell(if frame % 20 == 19 { &[] } else { &far });
        }
    }
}

/// The bounded search and the full one turn every strand the same, bit for bit, with an arm that goes through them and comes back.
#[test]
fn the_bounded_search_turns_them_as_the_full_one_does_beside_somebody() {
    for quality in SpringQuality::SHIPPED {
        for interval in [1, quality.clearance.interval] {
            let (pose, mut clearance) = on_a_tier(armed_slab, &quality);
            clearance.set_search(ClearanceSearch::Checked);
            let mut lay_in = 0.0_f32;
            for frame in 0..96_u32 {
                let at = det::sin(frame as f32 * 0.13);
                clearance.tell(&arm_at_x(0.1 * at, 0.06 * det::sin(frame as f32 * 0.31)));
                if frame == 48 {
                    clearance.reset();
                    clearance.enter(&mut pose.clone(), 48.0, Some(interval), 0.0, false);
                }
                let mut drawn = swung(&pose, frame);
                clearance.update(&mut drawn, f64::from(frame), 1.0, Some(interval), quality.entry);
                lay_in = lay_in.max(deepest(&lies_in(&mut clearance, &swung(&pose, frame))));
            }
            assert!(lay_in > 0.01, "it went through them");
            assert_eq!(clearance.take_measures().search_misses, 0, "{interval}");
        }
    }
}

/// Lets an arm come into strand 9, which has its tick later, and counts what solves in each frame after.
fn solved_after(
    quality: &SpringQuality,
    interval: u32,
    frames: u32,
    arm: impl Fn(u32) -> [Outside; 1],
) -> Vec<u32> {
    let (pose, mut clearance) = on_a_tier(slab_strands, quality);
    let strands = ((1 << 12) - 1) << STRANDS;
    let frame = |clearance: &mut Clearance, tick: u32| {
        clearance.tell(&arm(tick));
        let before = clearance.held.clone();
        clearance.update(&mut pose.clone(), f64::from(tick), 1.0, Some(interval), quality.entry);
        let solved = (0..before.len()).filter(|&part| clearance.held[part] == 0.0 && before[part] >= 0.0);
        solved.fold(0, |parts, part| parts | 1 << part) & strands
    };
    (0..frames).map(|tick| frame(&mut clearance, tick)).collect()
}

/// On a tier that solves each strand every eighth tick, one that somebody comes into solves in that very frame if it has room, turns
/// no further than a frame's share, and goes on in the next frames until it's out. No frame takes more strands than the interval's
/// busiest has of its own, and one that nobody has come deeper into waits for its tick.
#[test]
fn a_strand_somebody_comes_into_solves_before_its_tick() {
    let quality = SpringQuality::MOBILE;
    let interval = quality.clearance.interval;
    let far = |_| arm_at(3.0);
    let alone = solved_after(&quality, interval, 48, far);
    let busiest = alone.iter().map(|solved| solved.count_ones()).max().expect("a frame");
    let mut goes_on = false;
    for from in 16..24 {
        let comes = |tick| arm_at(if tick < from { 3.0 } else { 0.02 });
        let beside = solved_after(&quality, interval, 48, comes);
        assert_eq!(beside[..from as usize], alone[..from as usize], "before it comes");
        let sooner: Vec<_> = (0..48).filter(|&at| beside[at] & !alone[at] != 0).collect();
        assert!(sooner.iter().all(|&at| (beside[at] & !alone[at]).count_ones() == 1), "one a frame");
        assert!(
            beside.iter().all(|solved| solved.count_ones() <= busiest),
            "no frame takes more than the busiest"
        );
        let first =
            (from as usize..48).find(|&at| alone[at].count_ones() < busiest).expect("a frame with room");
        assert_eq!(sooner.first(), Some(&first), "from {from}");
        goes_on |= sooner.windows(2).any(|two| two[1] == two[0] + 1 && beside[two[0]] & beside[two[1]] != 0);
        assert!(
            *sooner.last().expect("some") < from as usize + 20,
            "once they're out each waits for its tick: {sooner:?}"
        );
    }
    assert!(goes_on, "one that needs more than a frame's share goes on in the next");
    let (pose, mut clearance) = on_a_tier(slab_strands, &quality);
    for tick in 0..20 {
        clearance.tell(&arm_at(0.02));
        let solved = clearance.update(&mut pose.clone(), f64::from(tick), 1.0, None, quality.entry);
        assert_eq!(solved, (0, false), "past the far band nothing solves");
    }
}

/// One that lies in two of them as far as it must waits for its tick like any other: nobody has come deeper into it since.
#[test]
fn a_strand_that_cant_get_out_doesnt_solve_sooner_for_it() {
    let quality = SpringQuality::MOBILE;
    let interval = quality.clearance.interval;
    // Three millimetres in both, before and behind.
    let wall = |key, z: f32| Outside {
        key,
        ends: [Vec3::new(-0.3, -0.3, z), Vec3::new(0.7, -0.3, z)],
        radii: [0.068; 2],
    };
    let two = [wall(1, 0.07), wall(2, -0.07)];
    let (pose, mut clearance) = on_a_tier(slab_strands, &quality);
    for tick in 0..64 {
        clearance.tell(&two);
        clearance.update(&mut pose.clone(), f64::from(tick), 1.0, Some(interval), quality.entry);
        if tick >= 32 {
            assert_eq!(clearance.soon, 0, "tick {tick}");
            let deep = lies_in(&mut clearance, &pose)[9];
            assert!((SOON..WEDGED).contains(&deep), "it lies in: {deep}");
        }
    }
}

/// One that solves before its tick turns by a frame's share and not by all the ticks it waited.
#[test]
fn a_strand_that_solves_before_its_tick_turns_by_a_frame() {
    let quality = SpringQuality::MOBILE;
    let (pose, mut clearance) = on_a_tier(slab_strands, &quality);
    let mut fastest = 0.0_f32;
    for tick in 0..40_u32 {
        clearance.tell(&arm_at(if tick < 18 { 3.0 } else { 0.02 }));
        let was: Vec<_> = clearance.strands.iter().map(|strand| strand.relief.rotation).collect();
        clearance.update(&mut pose.clone(), f64::from(tick), 1.0, Some(8), quality.entry);
        for (index, (strand, was)) in clearance.strands.iter().zip(was).enumerate() {
            if clearance.soon & 1 << Clearance::strand_part(index) != 0 {
                fastest = fastest.max(degrees_between(was, strand.relief.rotation));
            }
        }
    }
    assert!((4.0..=MAX_TURN_PER_TICK + 0.01).contains(&fastest), "{fastest} degrees in a frame");
}

/// A wall before the strands and a thinner one behind them, which meet where strand 9 hangs.
fn two_walls() -> [Outside; 2] {
    let wall = |key, z: f32, radius: f32| Outside {
        key,
        ends: [Vec3::new(-0.1, -0.3, z), Vec3::new(0.5, -0.3, z)],
        radii: [radius; 2],
    };
    [wall(1, 0.06, 0.07), wall(2, -0.035, 0.03)]
}

/// Between two with no room between them, a strand that no small turn frees looks past one of them, goes there, and stays.
#[test]
fn a_wedged_strand_goes_past_whoever_its_wedged_in() {
    for (quality, interval) in
        [(SpringQuality::DESKTOP_HIGH, 1), (SpringQuality::DESKTOP_LOW, 4), (SpringQuality::MOBILE, 8)]
    {
        let (pose, mut clearance) = on_a_tier(slab_strands, &quality);
        let (mut went, mut depths) = (false, Vec::new());
        for tick in 0..120 {
            clearance.tell(&two_walls());
            let was = clearance.strands[9].relief.rotation;
            clearance.update(&mut pose.clone(), f64::from(tick), 1.0, Some(interval), quality.entry);
            let turned = degrees_between(was, clearance.strands[9].relief.rotation);
            assert!(turned <= 2.0 * MAX_TURN_PER_TICK + 0.01, "{interval}: {turned} degrees at tick {tick}");
            went |= clearance.strands[9].lay.goes_to.is_some();
            depths.push(lies_in(&mut clearance, &pose)[9]);
        }
        assert!(went, "{interval}: it looked past them: {depths:.3?}");
        assert!(deepest(&depths[90..]) < 0.001, "{interval}: {depths:.3?}");
    }
}

/// One on its way past somebody gives it up at once when they let go, when its owner's cut to another place and when she sleeps, as
/// she may wake beside somebody else.
#[test]
fn a_strand_goes_past_nobody_who_has_gone() {
    for way in ["let go", "cut", "sleeps"] {
        let quality = SpringQuality::DESKTOP_LOW;
        let (pose, mut clearance) = on_a_tier(slab_strands, &quality);
        let goes =
            |clearance: &Clearance| clearance.strands.iter().any(|strand| strand.lay.goes_to.is_some());
        let mut tick = 0;
        while !goes(&clearance) {
            assert!(tick < 200, "none looks past them");
            clearance.tell(&two_walls());
            clearance.update(&mut pose.clone(), f64::from(tick), 1.0, Some(4), quality.entry);
            tick += 1;
        }
        let mut without = clearance.clone();
        without.strands.iter_mut().for_each(|strand| strand.lay = Lay::default());
        for clearance in [&mut clearance, &mut without] {
            match way {
                "cut" => {
                    clearance.reset();
                    clearance.settle(&mut pose.clone(), 0.0);
                    continue;
                }
                "sleeps" => {
                    clearance.sleep();
                    clearance.tell(&arm_at(0.02));
                    clearance.enter(&mut pose.clone(), f64::from(tick), Some(4), 3.0, false);
                }
                _ => clearance.tell(&[]),
            }
            for after in 1..=4 {
                clearance.update(&mut pose.clone(), f64::from(tick + after), 1.0, Some(4), quality.entry);
            }
        }
        for (strand, without) in clearance.strands.iter().zip(&without.strands) {
            assert_eq!((strand.relief, strand.lay), (without.relief, without.lay), "{way}");
        }
    }
}

/// Out of somebody is worth a turn against its route round the sleeve, which a strand that stays where it hangs doesn't pay for. With
/// nobody near it pays as it always has.
#[test]
fn a_strand_leaves_somebody_against_its_route() {
    let along = Vec3::NEG_Y;
    let route = Vec3::new(1.0, 0.3, 0.8);
    // Clear a few degrees back and inward, away from the route.
    let free = Relief::rotation(along, Vec3::new(-0.5, 0.0, -1.0), 4.0);
    let deep = |rotation: Quat, _: Loses<'_>| {
        Some(((degrees_between(rotation, free) * 0.006 - 0.012).clamp(0.0, 0.010), 0.0))
    };
    let solve = |way_out: Option<fn(Quat) -> Option<Quat>>| {
        let since = Since::Ticks(8.0);
        super::super::choose(Relief::default(), since, along, 1.0, 1.0, Some(route), true, deep, way_out)
            .rotation
    };
    assert!(deep(solve(None), None).expect("whole").0 > 0.005);
    assert!(deep(solve(Some(|_| None)), None).expect("whole").0 <= CLEAR);
}

/// Straight out is a way that none of the search's own turns has.
#[test]
fn a_strand_goes_straight_out_of_somebody() {
    let along = Vec3::NEG_Y;
    // Clear in one place alone, between the ways and the steps that the small turns have.
    let free = Relief::rotation(along, Vec3::new(0.4, 0.0, 1.0), 3.3);
    let deep = |rotation: Quat, _: Loses<'_>| {
        Some(((degrees_between(rotation, free) * 0.004).clamp(0.0, 0.010), 0.0))
    };
    let solve = |way_out: fn(Quat, Quat) -> Option<Quat>| {
        let since = Since::Ticks(1.0);
        let way_out = Some(|held: Quat| way_out(held, free));
        let relief = Relief::default();
        let turned = super::super::choose(relief, since, along, 1.0, 1.0, None, true, deep, way_out).rotation;
        deep(turned, None).expect("whole").0
    };
    let none = solve(|_, _| None);
    assert!(none > CLEAR, "the small turns leave it {none} in");
    assert!(solve(|held, free| Some(free * held.conjugate())) < 0.0002);
}

/// One that hangs clear of somebody, far off its route, stays there, though with its route's cost the place would lose to one that
/// lies in them.
#[test]
fn a_strand_thats_clear_isnt_drawn_back_in_by_its_route() {
    let along = Vec3::NEG_Y;
    let route = Vec3::new(1.0, 0.0, 0.8);
    let held =
        Relief { direction: -route, rotation: Relief::rotation(along, Vec3::new(-1.0, 0.0, -0.8), 6.0) };
    // Clear in the place it hangs in alone.
    let deep = |rotation: Quat, _: Loses<'_>| {
        Some(((degrees_between(rotation, held.rotation) * 0.004).clamp(0.0, 0.005), 0.0))
    };
    for bounded in [false, true] {
        let solve = |way_out: Option<fn(Quat) -> Option<Quat>>| {
            let since = Since::Ticks(2.0);
            super::super::choose(held, since, along, 1.0, 1.0, Some(route), bounded, deep, way_out).rotation
        };
        assert!(deep(solve(None), None).expect("whole").0 > 0.004, "alone it follows its route");
        assert!(deep(solve(Some(|_| None)), None).expect("whole").0 < CLEAR);
    }
}

/// One that hangs in somebody isn't kept there by being weighed again, where the search has a better place that isn't quite clear.
#[test]
fn a_strand_thats_in_somebody_isnt_kept_there() {
    let along = Vec3::NEG_Y;
    let route = Vec3::new(1.0, 0.0, 0.8);
    let held = Relief { direction: route, rotation: Relief::rotation(along, route, 2.0) };
    // A centimetre in where it hangs and for six degrees all round, and a millimetre further off.
    let deep = |rotation: Quat, _: Loses<'_>| {
        Some((if degrees_between(rotation, held.rotation) > 6.0 { 0.001 } else { 0.010 }, 0.0))
    };
    for bounded in [false, true] {
        let way_out = Some(|_: Quat| None);
        let since = Since::Ticks(2.0);
        let turned =
            super::super::choose(held, since, along, 1.0, 1.0, Some(route), bounded, deep, way_out).rotation;
        assert!(deep(turned, None).expect("whole").0 < 0.002);
    }
}
