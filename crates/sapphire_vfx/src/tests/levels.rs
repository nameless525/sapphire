//! Levels by distance (M6 N10): an effect far from the eye thins, then stops drawing, and comes back inside its
//! hysteresis without flickering.

use super::*;
use crate::{VfxLevel, VfxLevels};

/// A stream of still dots at its placement: its bound is its place, give or take a dot.
fn stream(sim: Sim) -> Effect {
    let mut dots = dots("dots", Spawn::Rate { per_second: 60.0, duration: 0.0 });
    dots.motion.speed = (0.0, 0.0);
    dots.sim = sim;
    Effect {
        name: "stream".to_owned(),
        emitters: vec![dots],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

/// Desktop-Low's levels: thinned past 50 m, stopped past 80, each coming back 4 m inside.
const BUDGET: VfxBudget = VfxBudget::DESKTOP_LOW;

/// `steps` steps with the eye `distance` along +X from the origin, a frame written after each: the last frame.
fn walk(world: &mut VfxWorld, distance: f32, steps: u32) -> VfxFrame {
    world.set_eye(Some(Vec3::new(distance, 0.0, 0.0)));
    let mut frame = VfxFrame::default();
    for _ in 0..steps {
        world.advance(&ALL_RUN);
        world.write_frame(&mut frame, 1.0);
    }
    frame
}

#[test]
fn the_tiers_levels_lie_past_their_framing_and_shrink_down_the_tiers() {
    let combat =
        [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW];
    let world = [
        VfxBudget::WORLD_DESKTOP_HIGH,
        VfxBudget::WORLD_DESKTOP_LOW,
        VfxBudget::WORLD_MOBILE_HIGH,
        VfxBudget::WORLD_MOBILE_LOW,
    ];
    for rows in [combat, world] {
        for pair in rows.windows(2) {
            assert!(pair[1].levels.thin <= pair[0].levels.thin && pair[1].levels.stop <= pair[0].levels.stop);
        }
        for VfxBudget { levels, .. } in rows {
            // Past a fight's framing, and each level's hysteresis well inside the gap between them.
            assert!(levels.thin >= 30.0 && levels.stop > levels.thin, "{levels:?}");
            assert!(
                levels.hysteresis > 0.0 && levels.hysteresis < (levels.stop - levels.thin) / 2.0,
                "{levels:?}"
            );
        }
    }
}

#[test]
fn a_level_goes_farther_at_once_and_comes_back_only_inside_its_hysteresis() {
    let levels = VfxLevels { thin: 50.0, stop: 80.0, hysteresis: 4.0 };
    assert_eq!(levels.first(10.0), VfxLevel::Whole);
    assert_eq!(levels.first(50.5), VfxLevel::Thinned);
    assert_eq!(levels.first(90.0), VfxLevel::Stopped);
    assert_eq!(levels.next(VfxLevel::Whole, 90.0), VfxLevel::Stopped, "straight past both");
    assert_eq!(levels.next(VfxLevel::Stopped, 77.0), VfxLevel::Stopped, "inside the hysteresis");
    assert_eq!(levels.next(VfxLevel::Stopped, 75.0), VfxLevel::Thinned);
    assert_eq!(levels.next(VfxLevel::Thinned, 47.0), VfxLevel::Thinned, "inside the hysteresis");
    assert_eq!(levels.next(VfxLevel::Thinned, 45.0), VfxLevel::Whole);
    assert_eq!(levels.next(VfxLevel::Stopped, 10.0), VfxLevel::Whole, "straight back past both");
    assert_eq!(
        levels.next(VfxLevel::Thinned, f32::NAN),
        VfxLevel::Whole,
        "a distance that isn't one is near"
    );
    for distance in [0.0, 1e3, f32::INFINITY] {
        assert_eq!(VfxLevels::WHOLE.first(distance), VfxLevel::Whole);
    }
}

/// The Done when's test: an effect stepping out through the distances thins (half its births) and stops (none,
/// nothing drawn, still playing), and stepping back each level returns only inside its hysteresis, holding while
/// the eye wavers on a line.
#[test]
fn an_effect_stepping_out_thins_then_stops_and_coming_back_doesnt_flicker() {
    let mut world = world_of(vec![stream(Sim::Cpu)], BUDGET);
    world.set_eye(Some(Vec3::new(10.0, 0.0, 0.0)));
    let handle = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    // A second's stream, each dot living a second: 60 alive whole.
    let frame = walk(&mut world, 10.0, 90);
    assert_eq!(world.level(handle), Some(VfxLevel::Whole));
    let whole = frame.sprites.len();
    assert!((58..=61).contains(&whole), "{whole}");
    let frame = walk(&mut world, 60.0, 90);
    assert_eq!(world.level(handle), Some(VfxLevel::Thinned));
    assert_eq!(world.stats().thinned_effects, 1);
    let thinned = frame.sprites.len();
    assert!((29..=31).contains(&thinned), "{thinned}: half of {whole}");
    assert_eq!(world.stats().dropped_particles, 0, "a thinned birth isn't a dropped one");
    let frame = walk(&mut world, 90.0, 90);
    assert_eq!(world.level(handle), Some(VfxLevel::Stopped));
    assert_eq!(world.stats().stopped_effects, 1);
    assert!(frame.sprites.is_empty() && world.stats().particles == 0, "it fires none and draws none");
    assert!(world.is_playing(handle), "it still plays");
    // Back to just inside the stop, by less than its hysteresis, wavering: it stays stopped.
    for distance in [79.0, 77.0, 79.5, 77.0] {
        walk(&mut world, distance, 3);
        assert_eq!(world.level(handle), Some(VfxLevel::Stopped), "at {distance} m");
    }
    walk(&mut world, 75.0, 1);
    assert_eq!(world.level(handle), Some(VfxLevel::Thinned));
    for distance in [49.0, 47.0, 51.0, 47.0] {
        walk(&mut world, distance, 3);
        assert_eq!(world.level(handle), Some(VfxLevel::Thinned), "at {distance} m");
    }
    // It came back firing at its rate from then, not a heap of what it missed.
    let frame = walk(&mut world, 45.0, 90);
    assert_eq!(world.level(handle), Some(VfxLevel::Whole));
    assert!((58..=61).contains(&frame.sprites.len()), "{}", frame.sprites.len());
    assert_eq!((world.stats().thinned_effects, world.stats().stopped_effects), (0, 0));
}

/// The party's effects, and every effect of a world with no eye, play whole however far they are.
#[test]
fn the_partys_effects_and_a_world_with_no_eye_never_thin() {
    let mut world = world_of(vec![stream(Sim::Cpu)], BUDGET);
    world.set_party(&[OwnerId(2)]);
    world.set_eye(Some(Vec3::new(200.0, 0.0, 0.0)));
    let enemy = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    let party = world.spawn(EffectId(0), OwnerId(2), Placement::default()).expect("spawned");
    assert_eq!(world.level(enemy), Some(VfxLevel::Stopped), "taken as it starts, by its placement");
    walk(&mut world, 200.0, 30);
    assert_eq!((world.level(enemy), world.level(party)), (Some(VfxLevel::Stopped), Some(VfxLevel::Whole)));
    world.set_eye(None);
    assert_eq!(world.level(enemy), Some(VfxLevel::Whole));
    let mut frame = VfxFrame::default();
    world.advance(&ALL_RUN);
    world.write_frame(&mut frame, 1.0);
    assert_eq!(world.level(enemy), Some(VfxLevel::Whole));
}

/// A thinned effect's stateless instances draw every second slot, and a stopped one's write none and take no room
/// under the cap, nor count as dropped; coming back near, it writes its instance whole again.
#[test]
fn a_far_stateless_effect_draws_every_second_slot_then_none() {
    let mut world = world_of(vec![stream(Sim::Stateless)], VfxBudget { max_stateless: 1, ..BUDGET });
    let near = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    let far = world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::new(1e3, 0.0, 0.0))).expect("spawned");
    let frame = walk(&mut world, 10.0, 2);
    assert_eq!(world.level(far), Some(VfxLevel::Stopped));
    assert_eq!(frame.stateless.len(), 1, "the far one takes no room under a cap of one");
    assert_eq!(frame.stateless[0].stride(), 1);
    assert_eq!(world.stats().dropped_stateless, 0);
    let frame = walk(&mut world, 60.0, 2);
    assert_eq!(world.level(near), Some(VfxLevel::Thinned));
    assert_eq!(frame.stateless[0].stride(), 2);
    assert_eq!(frame.stateless[0].drawn_slots(61), 31);
    let frame = walk(&mut world, 10.0, 2);
    assert_eq!(world.level(near), Some(VfxLevel::Whole));
    assert_eq!(frame.stateless[0].stride(), 1);
}

/// A far emitter's copy in the frame carries its own far line on every tier, whatever its levels (M6 line 51): its
/// dots at their own opacity to 100 m, four times it from 130 m on, with an eye or without, so the look at a distance
/// is the same on a phone as on a desktop.
#[test]
fn a_far_emitters_line_is_its_own_on_every_tier() {
    let mut effect = stream(Sim::Stateless);
    effect.emitters[0].alpha = Curve(vec![(0.0, 0.25)]);
    effect.emitters[0].far_alpha = 4.0;
    effect.emitters[0].far_line = Some([100.0, 130.0]);
    let plain = Effect { name: "plain".to_owned(), ..stream(Sim::Stateless) };
    let tiers =
        [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW];
    for budget in tiers {
        let mut world = world_of(vec![effect.clone(), plain.clone()], budget);
        world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
        world.spawn(EffectId(1), OwnerId(1), Placement::default()).expect("spawned");
        let factors = |frame: &VfxFrame, place: usize| {
            [10.0, 45.0, 100.0, 115.0, 130.0, 500.0]
                .map(|distance| frame.stateless_emitters[place].emitter.far_alpha(distance))
        };
        let frame = walk(&mut world, 10.0, 2);
        assert_eq!(frame.stateless_emitters.len(), 2);
        let grown = factors(&frame, 0);
        let want = [1.0, 1.0, 1.0, 2.5, 4.0, 4.0];
        assert!(grown.iter().zip(want).all(|(got, want)| (got - want).abs() < 1e-6), "{budget:?}: {grown:?}");
        assert_eq!(factors(&frame, 1), [1.0; 6], "a plain emitter's opacity is its own anywhere");
        world.set_eye(None);
        world.advance(&ALL_RUN);
        assert_eq!(factors(&frame_of(&mut world), 0), grown, "the same with no eye");
    }
}

/// A frame's events are those its steps fired since the frame before, where `events` is the total: a burst of 4
/// whose births each fire a flash, written after one step and then after two more with nothing new.
#[test]
fn a_frames_events_are_those_since_the_last_frame() {
    let mut sparks = dots("sparks", Spawn::Burst { count: 4 });
    sparks.events = vec![crate::ParticleEvent {
        on: crate::EventTrigger::Birth,
        emitter: "flash".to_owned(),
        inherit: 0.0,
    }];
    let flash = dots("flash", Spawn::Burst { count: 1 });
    let effect = Effect { name: "flashing".to_owned(), emitters: vec![sparks, flash], ..burst(1) };
    let mut world = world_of(vec![effect], BUDGET);
    assert_eq!(frame_of(&mut world).stats.frame_events, 0);
    assert!(world.spawn(EffectId(0), OwnerId(1), Placement::default()).is_some());
    world.advance(&ALL_RUN);
    let frame = frame_of(&mut world);
    assert_eq!((frame.stats.frame_events, frame.stats.events), (4, 4));
    world.advance(&ALL_RUN);
    world.advance(&ALL_RUN);
    let frame = frame_of(&mut world);
    assert_eq!((frame.stats.frame_events, frame.stats.events), (0, 4));
}

/// A stopped effect's particles fire no events (M6 N10): a burst of 4 whose deaths each fire a flash, born near and
/// dying far, fires no flash and counts none, where born and dying near it fires all four.
#[test]
fn a_stopped_effects_dying_particles_fire_no_events() {
    let mut sparks = dots("sparks", Spawn::Burst { count: 4 });
    sparks.events = vec![crate::ParticleEvent {
        on: crate::EventTrigger::Death,
        emitter: "flash".to_owned(),
        inherit: 0.0,
    }];
    let flash = dots("flash", Spawn::Burst { count: 1 });
    let effect = Effect { name: "flashing".to_owned(), emitters: vec![sparks, flash], ..burst(1) };
    for (far, fired) in [(10.0, 4), (200.0, 0)] {
        let mut world = world_of(vec![effect.clone()], BUDGET);
        let handle = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("room");
        walk(&mut world, 0.0, 1);
        assert_eq!(world.stats().particles, 4);
        walk(&mut world, far, 2);
        let level = if fired == 0 { VfxLevel::Stopped } else { VfxLevel::Whole };
        assert_eq!(world.level(handle), Some(level), "{far} m");
        walk(&mut world, far, 90);
        assert_eq!((world.stats().events, world.stats().dropped_events), (fired, 0), "{far} m");
        if fired == 0 {
            assert_eq!(world.stats().particles, 0, "no flash");
        }
    }
}

/// A world's own stats give its last frame's stateless instances (M6 N10), and none once nothing plays: after a
/// stateless burst has played out and an empty append, and after `clear`.
#[test]
fn a_worlds_stateless_count_falls_to_none_when_nothing_plays() {
    let motes = EmitterDesc { sim: Sim::Stateless, ..dots("motes", Spawn::Burst { count: 4 }) };
    let once = Effect { name: "once".to_owned(), emitters: vec![motes], ..burst(1) };
    let mut world = world_of(vec![once, stream(Sim::Stateless)], BUDGET);
    assert!(world.spawn(EffectId(0), OwnerId(1), Placement::default()).is_some());
    world.advance(&ALL_RUN);
    assert_eq!(world.append_frame(&mut VfxFrame::default(), 1.0).stateless, 1);
    assert_eq!(world.stats().stateless, 1);
    for _ in 0..180 {
        world.advance(&ALL_RUN);
    }
    assert_eq!(world.stats().effects, 0, "played out");
    assert_eq!(world.append_frame(&mut VfxFrame::default(), 1.0).stateless, 0);
    assert_eq!(world.stats().stateless, 0);
    assert!(world.spawn(EffectId(1), OwnerId(1), Placement::default()).is_some());
    world.advance(&ALL_RUN);
    assert_eq!(frame_of(&mut world).stats.stateless, 1);
    world.clear();
    assert_eq!(world.stats().stateless, 0);
}

#[test]
fn thinning_precedes_the_particle_cap_and_only_eligible_births_can_drop() {
    for (count, particles, drops) in [(510, 255, 0), (511, 256, 0), (512, 256, 0), (514, 256, 1)] {
        let mut world = world_of(vec![burst(count)], VfxBudget::WORLD_MOBILE_LOW);
        world.set_eye(Some(Vec3::X * 40.0));
        let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        assert_eq!(world.level(handle), Some(VfxLevel::Thinned));
        world.advance(&ALL_RUN);
        let stats = world.stats();
        assert_eq!((stats.particles, stats.dropped_particles), (particles, drops));
    }
}

#[test]
fn visibility_before_the_first_step_keeps_a_distant_burst() {
    let mut world = world_of(vec![burst(4)], BUDGET);
    world.set_eye(Some(Vec3::X * 200.0));
    let play = |world: &mut VfxWorld, owner| world.spawn(EffectId(0), owner, Placement::default()).unwrap();
    let seen = play(&mut world, OwnerId(1));
    let party = play(&mut world, OwnerId(2));
    let far = play(&mut world, OwnerId(3));
    world.keep_in_sight(seen);
    world.set_party(&[OwnerId(2)]);
    assert_eq!(world.level(seen), Some(VfxLevel::Thinned));
    assert_eq!(world.level(party), Some(VfxLevel::Whole));
    assert_eq!(world.level(far), Some(VfxLevel::Stopped));
    world.advance(&ALL_RUN);
    assert_eq!(world.stats().particles, 6);
}
