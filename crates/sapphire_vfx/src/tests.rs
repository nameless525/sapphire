//! The simulation's contracts: owners' clocks, caps, seeds, and what a trail resolves to.

use std::time::Duration;

use glam::{Quat, Vec3};
use sapphire_look::{VfxFrame, VfxShape, VfxSprite, VfxStats};
use sapphire_time::Stopwatch;

use crate::curve::Curve;
use crate::document::MAX_RATE;
use crate::{
    Effect, EffectHandle, EffectId, EffectLibrary, EmitterDesc, Facing, Light, MAX_EMITTERS, Motion, OwnerId,
    OwnerSteps, Placement, Render, Shape, Sim, Source, Spawn, TrailCore, TrailDesc, VfxBudget, VfxWorld,
};

mod bends;
mod events;
mod forces;
mod levels;
mod lights;
mod meshes;
mod strips;
mod tint;

const TICK: f32 = 1.0 / 60.0;

fn dots(name: &str, spawn: Spawn) -> EmitterDesc {
    EmitterDesc {
        name: name.to_owned(),
        spawn,
        delay: 0.0,
        source: Source::Point,
        lifetime: (1.0, 1.0),
        motion: Motion { speed: (2.0, 2.0), ..Motion::default() },
        shape: Shape::SoftDot,
        facing: Facing::default(),
        light: Light::Emissive,
        step: None,
        tinted: true,
        additive: 1.0,
        soft: 0.02,
        size_scale: (1.0, 1.0),
        size: Curve(vec![(0.0, 0.1)]),
        color: Curve(vec![(0.0, [1.0, 1.0, 1.0])]),
        alpha: Curve(vec![(0.0, 1.0), (1.0, 0.0)]),
        far_alpha: 1.0,
        far_line: None,
        forces: Vec::new(),
        collide: None,
        sim: Sim::Cpu,
        wrap: None,
        sheet: None,
        events: Vec::new(),
        render: Render::Sprite,
        point_light: None,
    }
}

fn burst(count: u32) -> Effect {
    Effect {
        name: "burst".to_owned(),
        emitters: vec![dots("dots", Spawn::Burst { count })],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

fn trail(max_samples: u32) -> Effect {
    Effect {
        name: "trail".to_owned(),
        emitters: Vec::new(),
        trail: Some(TrailDesc {
            lifetime: 0.5,
            max_samples,
            width: Curve(vec![(0.0, 1.0)]),
            anchor: 1.0,
            color: Curve(vec![(0.0, [0.2, 0.5, 1.0])]),
            alpha: Curve(vec![(0.0, 1.0), (1.0, 0.0)]),
            core: TrailCore { position: 0.9, half_width: 0.05, color: Curve(vec![(0.0, [4.0; 3])]) },
            glow_reach: 0.8,
            start_fade: 0.0,
            step: None,
            additive: 0.8,
            soft: 0.02,
        }),
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

fn world_of(effects: Vec<Effect>, budget: VfxBudget) -> VfxWorld {
    VfxWorld::new(EffectLibrary::new(effects).expect("valid"), budget, 7)
}

fn frame_of(world: &mut VfxWorld) -> VfxFrame {
    let mut frame = VfxFrame::default();
    world.write_frame(&mut frame, 1.0);
    frame
}

/// Steps every owner by a tick.
const ALL_RUN: OwnerSteps<'static> = OwnerSteps { world: TICK, owners: &[] };

/// The frozen-owner test: hitstop freezes one owner's effects while another's, and the world's,
/// keep running.
#[test]
fn a_trails_start_grows_from_nothing() {
    let mut effect = trail(48);
    effect.trail.as_mut().unwrap().start_fade = 0.1;
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_HIGH);
    let id = world.library().find("trail").unwrap();
    let handle = world.spawn(id, OwnerId::WORLD, Placement::default()).unwrap();
    for tick in 0..12 {
        world.advance(&OwnerSteps { world: 0.02, owners: &[] });
        let x = tick as f32 * 0.1;
        world.sample_trail(handle, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
    }
    let frame = frame_of(&mut world);
    let width = |point: &sapphire_look::VfxRibbonPoint| point.tip.distance(point.base);
    let first = frame.ribbon_points.first().unwrap();
    let last = frame.ribbon_points.last().unwrap();
    assert!(width(first) < 0.15, "{}", width(first));
    assert!(first.alpha < 0.15, "{}", first.alpha);
    // Further than the fade's reach, the curves alone say what it is.
    assert!(width(last) > 0.9, "{}", width(last));
    assert!(last.alpha > 0.9, "{}", last.alpha);
}

/// A trail on twos (M6 W27): the strip follows the blade on every step, its points as young as its drawing says, so
/// it's whole through its first drawing, eaten at the next, held, and gone.
#[test]
fn a_stepped_trail_is_eaten_a_drawing_at_a_time() {
    let mut effect = trail(48);
    let desc = effect.trail.as_mut().unwrap();
    (desc.lifetime, desc.step) = (0.1, Some(crate::Stepping::Twos));
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_HIGH);
    let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    let mut drawn = Vec::new();
    for tick in 1..=16 {
        world.advance(&ALL_RUN);
        if tick <= 4 {
            let x = tick as f32 * 0.1;
            world.sample_trail(handle, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
        }
        let points = frame_of(&mut world).ribbon_points;
        drawn.push(points.iter().map(|point| point.alpha).collect::<Vec<_>>());
    }
    // Five ticks to a drawing on twos, from the effect's start.
    assert!(drawn[1..4].iter().flatten().all(|&alpha| alpha == 1.0), "whole as it's swung: {drawn:?}");
    assert!(drawn[2].len() > drawn[1].len() && drawn[3].len() > drawn[2].len(), "following the blade");
    let eaten = &drawn[4];
    assert!(
        eaten[0] < 0.5 && eaten.is_sorted() && eaten[eaten.len() - 1] > eaten[0],
        "from its tail: {eaten:?}"
    );
    for held in &drawn[5..9] {
        assert_eq!(held, eaten, "one drawing");
    }
    for gone in &drawn[10..] {
        assert!(gone.iter().all(|&alpha| alpha == 0.0), "{gone:?}");
    }
}

#[test]
fn a_frozen_owner_holds_its_effects_while_others_run() {
    let library = vec![burst(4), trail(32)];
    let mut world = world_of(library, VfxBudget::DESKTOP_HIGH);
    let (frozen, running) = (OwnerId(1), OwnerId(2));
    let spark = EffectId(0);
    world.spawn(spark, frozen, Placement::at(Vec3::X)).expect("spawned");
    world.spawn(spark, running, Placement::at(Vec3::NEG_X)).expect("spawned");
    world.spawn(spark, OwnerId::WORLD, Placement::at(Vec3::Z)).expect("spawned");
    let blade = world.spawn(EffectId(1), frozen, Placement::default()).expect("spawned");
    // A few ticks with everything running, so all of it has particles and samples.
    for tick in 0..6 {
        world.advance(&ALL_RUN);
        let swing = tick as f32 * 0.1;
        world.sample_trail(blade, Vec3::new(swing, 0.0, 0.0), Vec3::new(swing, 1.0, 0.0), 0.0);
    }
    let by_owner = |frame: &VfxFrame, near: Vec3| -> Vec<VfxSprite> {
        // Each owner's particles rise from where its effect stands.
        frame.sprites.iter().filter(|sprite| sprite.position.distance(near) < 0.5).copied().collect()
    };
    let before = frame_of(&mut world);
    let held = by_owner(&before, Vec3::X);
    assert_eq!(held.len(), 4);

    // Hitstop: `frozen`'s clock stops, and the rest go on.
    let steps = OwnerSteps { world: TICK, owners: &[(frozen, 0.0)] };
    for _ in 0..5 {
        world.advance(&steps);
        // A frozen owner's pose repeats, adding nothing.
        world.sample_trail(blade, Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.5, 1.0, 0.0), 0.0);
    }
    let after = frame_of(&mut world);
    assert_eq!(by_owner(&after, Vec3::X), held, "not one frozen particle moved or aged");
    assert_eq!(after.ribbon_points, before.ribbon_points, "nor its trail");
    let moved = |near: Vec3| {
        let (was, now) = (by_owner(&before, near), by_owner(&after, near));
        assert_eq!(was.len(), now.len());
        was.iter().zip(&now).all(|(a, b)| a.position != b.position && a.alpha > b.alpha)
    };
    assert!(moved(Vec3::NEG_X), "another owner's moved and aged");
    assert!(moved(Vec3::Z), "the world's moved and aged");

    // Thawed, it carries on from where it stood, and comes to the same place as a world never
    // frozen, its clock having lost those ticks.
    world.advance(&ALL_RUN);
    let thawed = frame_of(&mut world);
    let was = by_owner(&after, Vec3::X);
    assert!(by_owner(&thawed, Vec3::X).iter().zip(&was).all(|(a, b)| a.position != b.position));
    assert_ne!(thawed.ribbon_points, after.ribbon_points, "its trail ages again");
}

/// A burst whose one particle flies up at 6 m/s and turns, with no gravity, drag or spin of chance.
fn flying() -> Effect {
    let mut effect = burst(1);
    let emitter = &mut effect.emitters[0];
    emitter.lifetime = (10.0, 10.0);
    emitter.motion = Motion { speed: (6.0, 6.0), spread: 0.0, ..emitter.motion };
    emitter.facing = Facing::Camera { spin: (3.0, 3.0) };
    effect
}

fn drawn(world: &mut VfxWorld, alpha: f32) -> Vec<VfxSprite> {
    let mut frame = VfxFrame::default();
    world.write_frame(&mut frame, alpha);
    frame.sprites
}

/// Review WA-3: a frame reads a particle `alpha` of the way from the step before the latest to the
/// latest, as it reads a transform, so a particle that keeps its own last step never leads a pose.
#[test]
fn a_frame_draws_a_particle_between_its_last_two_steps() {
    let mut world = world_of(vec![flying()], VfxBudget::DESKTOP_LOW);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    // Its first step: it's only just born, so it reads from there at every alpha.
    let born = drawn(&mut world, 1.0)[0];
    assert_eq!(born.position, Vec3::ZERO);
    for alpha in [0.0, 0.25, 0.5] {
        assert_eq!(drawn(&mut world, alpha)[0], born, "alpha {alpha}");
    }
    world.advance(&ALL_RUN);
    let latest = drawn(&mut world, 1.0)[0];
    assert!((latest.position.y - 6.0 * TICK).abs() < 1e-5, "{}", latest.position);
    assert_eq!(drawn(&mut world, 0.0)[0].position, born.position, "where the last frame's step left it");
    assert!((drawn(&mut world, 0.0)[0].rotation - born.rotation).abs() < 1e-5);
    let halfway = drawn(&mut world, 0.5)[0];
    assert!((halfway.position.y - 3.0 * TICK).abs() < 1e-5, "{}", halfway.position);
    assert!((halfway.rotation - (born.rotation + latest.rotation) * 0.5).abs() < 1e-5);
    assert!(latest.alpha < halfway.alpha && halfway.alpha < born.alpha, "it ages along the step too");
    assert_eq!(drawn(&mut world, f32::NAN)[0], drawn(&mut world, 0.0)[0], "not a number: the step before");
    assert_eq!(drawn(&mut world, 2.0)[0], latest, "and never past the latest");
}

/// Each effect reads back along its own owner's step: hitstop holds it to the bit at every alpha, and a
/// slower owner's frame covers less ground. On the step it freezes it's still on its way there.
#[test]
fn a_frame_reads_each_effect_by_its_owners_last_step() {
    let owner = OwnerId(1);
    let mut world = world_of(vec![flying()], VfxBudget::DESKTOP_LOW);
    world.spawn(EffectId(0), owner, Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    world.advance(&ALL_RUN);
    let before = drawn(&mut world, 0.75)[0];
    world.advance(&OwnerSteps { world: TICK, owners: &[(owner, 0.0)] });
    let held = drawn(&mut world, 1.0)[0];
    assert!(before.position.y < held.position.y, "the frame before was still on its way");
    for alpha in [0.0, 0.25, 0.5] {
        assert_eq!(drawn(&mut world, alpha)[0], held, "frozen, at alpha {alpha}");
    }
    let slow = TICK * 0.2;
    world.advance(&OwnerSteps { world: TICK, owners: &[(owner, slow)] });
    let (from, to) = (drawn(&mut world, 0.0)[0], drawn(&mut world, 1.0)[0]);
    assert_eq!(from.position, held.position, "it thaws from where it held");
    assert!((to.position.y - held.position.y - 6.0 * slow).abs() < 1e-5, "{}", to.position);
}

/// A frame between two steps ends the strip between two samples, on the spline the next frame draws
/// through them, so the head stays with the blade and doesn't jump when the next step arrives.
#[test]
fn a_frame_ends_a_trail_where_the_frame_is() {
    let budget = VfxBudget { trail_subdivisions: 4, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(vec![trail(48)], budget);
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    let arc = |angle: f32, reach: f32| Vec3::new(angle.cos() * reach, angle.sin() * reach, 0.0);
    for tick in 0..6 {
        world.advance(&ALL_RUN);
        for sub in 0..4 {
            let angle = (tick * 4 + sub) as f32 * 0.05;
            let ago = TICK * (3 - sub) as f32 / 4.0;
            world.sample_trail(blade, arc(angle, 0.3), arc(angle, 1.2), ago);
        }
    }
    let points = |world: &mut VfxWorld, alpha: f32| {
        let mut frame = VfxFrame::default();
        world.write_frame(&mut frame, alpha);
        frame.ribbon_points
    };
    let whole = points(&mut world, 1.0);
    let newest = (5 * 4 + 3) as f32 * 0.05;
    let last = whole[whole.len() - 1];
    assert!(last.ends && last.tip.abs_diff_eq(arc(newest, 1.2), 1e-5), "{}", last.tip);
    // A tick's four samples ago is the step before's last: an exact sample again.
    let before = points(&mut world, 0.0);
    let head = before[before.len() - 1];
    assert!(head.ends && head.tip.abs_diff_eq(arc(newest - 0.2, 1.2), 1e-3), "{}", head.tip);
    assert_eq!(before.len(), whole.len() - 4 * 4, "four stretches of four points fewer");
    assert!(before[..before.len() - 1].iter().all(|point| !point.ends));
    // Halfway: halfway along that step's arc, between two samples, and still on it.
    let halfway = points(&mut world, 0.5);
    let head = halfway[halfway.len() - 1];
    assert!(head.ends && head.tip.abs_diff_eq(arc(newest - 0.1, 1.2), 2e-3), "{}", head.tip);
    assert!(before.len() < halfway.len() && halfway.len() < whole.len());
    // What's behind the head is the same strip it will be at the latest step: shifted in age, not place.
    for (a, b) in before.iter().zip(&whole).take(before.len() - 1) {
        assert!(a.tip.abs_diff_eq(b.tip, 1e-2), "{} {}", a.tip, b.tip);
        assert!(a.alpha >= b.alpha, "younger at the frame before");
    }
    // A trail frozen holds its head at every alpha.
    world.advance(&OwnerSteps { world: 0.0, owners: &[] });
    let held = points(&mut world, 0.25);
    assert_eq!(held, points(&mut world, 1.0));
    assert_eq!(held.len(), whole.len());
}

#[test]
fn a_smaller_step_is_slow_motion() {
    let mut world = world_of(vec![burst(1)], VfxBudget::DESKTOP_LOW);
    let (fast, slow) = (OwnerId(1), OwnerId(2));
    world.spawn(EffectId(0), fast, Placement::at(Vec3::X)).expect("spawned");
    world.spawn(EffectId(0), slow, Placement::at(Vec3::NEG_X)).expect("spawned");
    let steps = OwnerSteps { world: 0.0, owners: &[(fast, TICK), (slow, TICK * 0.25)] };
    world.advance(&steps);
    world.advance(&steps);
    let frame = frame_of(&mut world);
    let climb =
        |x: f32| frame.sprites.iter().find(|sprite| sprite.position.x == x).expect("its particle").position.y;
    assert!((climb(1.0) - 2.0 * TICK).abs() < 1e-5, "{}", climb(1.0));
    assert!((climb(-1.0) - 0.5 * TICK).abs() < 1e-5, "{}", climb(-1.0));
}

#[test]
fn bad_steps_count_as_none() {
    let mut world = world_of(vec![burst(1)], VfxBudget::DESKTOP_LOW);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&OwnerSteps { world: f32::NAN, owners: &[] });
    world.advance(&OwnerSteps { world: -1.0, owners: &[] });
    assert_eq!(world.stats().particles, 0, "it hasn't fired: no time has passed");
    world.advance(&ALL_RUN);
    world.advance(&OwnerSteps { world: f32::INFINITY, owners: &[] });
    let frame = frame_of(&mut world);
    assert_eq!(frame.sprites.len(), 1);
    assert!(frame.sprites[0].position.is_finite());
}

#[test]
fn past_the_particle_cap_it_counts_whats_dropped_and_keeps_drawing() {
    let budget = VfxBudget { max_particles: 10, ..VfxBudget::DESKTOP_LOW };
    let mut world = world_of(vec![burst(8)], budget);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    let frame = frame_of(&mut world);
    assert_eq!(frame.sprites.len(), 10, "as many as fit still draw");
    assert_eq!(frame.stats.particles, 10);
    assert_eq!(frame.stats.dropped_particles, 6);
}

/// A cap has to bound the work as well as the storage: a long step at the highest rate a document may
/// hold asks each emitter for more than a count can hold, and walked one at a time that's minutes of a
/// frame. It costs what fits.
#[test]
fn what_a_step_cant_fit_is_counted_without_being_walked() {
    let stream = |name: &str| dots(name, Spawn::Rate { per_second: MAX_RATE, duration: 0.0 });
    let flood = Effect {
        name: "flood".to_owned(),
        emitters: vec![stream("a"), stream("b"), stream("c"), stream("d")],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    for max_particles in [0, 512] {
        let budget = VfxBudget { max_particles, ..VfxBudget::MOBILE_LOW };
        let mut world = world_of(vec![flood.clone()], budget);
        for _ in 0..2 {
            world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
        }
        let stopwatch = Stopwatch::start();
        world.advance(&OwnerSteps { world: 1e6, owners: &[] });
        let took = stopwatch.elapsed();
        assert!(took < Duration::from_secs(5), "{max_particles} places took {took:?} to fill");
        let stats = world.stats();
        assert_eq!(stats.particles, max_particles);
        let asked = 8 * u64::from(u32::MAX);
        assert_eq!(stats.dropped_particles, asked - u64::from(max_particles), "{max_particles} places");
    }
}

/// Every effect the budget holds, each with as many of the largest burst as an effect may have.
#[test]
fn overlapping_bursts_past_the_cap_count_what_didnt_fit() {
    let full = Effect {
        name: "full".to_owned(),
        emitters: (0..MAX_EMITTERS).map(|_| dots("dots", Spawn::Burst { count: 4096 })).collect(),
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let budget = VfxBudget::DESKTOP_HIGH;
    let mut world = world_of(vec![full], budget);
    for _ in 0..budget.max_effects {
        world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    }
    world.advance(&ALL_RUN);
    let dropped =
        u64::from(budget.max_effects) * MAX_EMITTERS as u64 * 4096 - u64::from(budget.max_particles);
    assert_eq!(world.stats().particles, budget.max_particles);
    assert_eq!(world.stats().dropped_particles, dropped);
    // A burst fires once, so what didn't fit isn't asked for again.
    world.advance(&ALL_RUN);
    assert_eq!(world.stats().dropped_particles, dropped);
}

/// A world that runs out of room holds exactly what one with room made first: a drop takes no random
/// numbers, so what's kept doesn't move.
#[test]
fn what_a_full_world_keeps_is_what_it_would_have_made_first() {
    let effect = Effect {
        name: "mixed".to_owned(),
        emitters: vec![
            dots("burst", Spawn::Burst { count: 40 }),
            dots("rate", Spawn::Rate { per_second: 6_000.0, duration: 0.25 }),
            dots("late", Spawn::Burst { count: 7 }),
        ],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let sprites = |max_particles| {
        let budget = VfxBudget { max_particles, ..VfxBudget::DESKTOP_LOW };
        let mut world = world_of(vec![effect.clone()], budget);
        world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::Y)).expect("spawned");
        world.advance(&ALL_RUN);
        let dropped = world.stats().dropped_particles;
        (frame_of(&mut world).sprites, dropped)
    };
    let (roomy, none) = sprites(1024);
    assert_eq!(none, 0);
    let (full, dropped) = sprites(64);
    assert_eq!(dropped, roomy.len() as u64 - 64);
    assert_eq!(full[..], roomy[..64]);
}

/// A rate's fractions add up to what it owes, however its particles are kept or dropped.
#[test]
fn a_rate_owes_the_same_with_room_or_without() {
    let stream = Effect {
        name: "stream".to_owned(),
        emitters: vec![dots("dots", Spawn::Rate { per_second: 37.5, duration: 0.5 })],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let owed = |max_particles| {
        let budget = VfxBudget { max_particles, ..VfxBudget::DESKTOP_LOW };
        let mut world = world_of(vec![stream.clone()], budget);
        world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
        for _ in 0..30 {
            world.advance(&ALL_RUN);
        }
        u64::from(world.stats().particles) + world.stats().dropped_particles
    };
    let with_room = owed(1024);
    assert!((18..=19).contains(&with_room), "half a second at 37.5: {with_room}");
    assert_eq!(owed(4), with_room);
    assert_eq!(owed(0), with_room);
}

/// A finite rate gives as many as its rate times its seconds, though the nearest `f32` to those seconds is a hair
/// under them, however the time is divided.
#[test]
fn a_rate_gives_its_last_particle_at_its_duration() {
    for (per_second, duration, count) in [(10.0, 0.7, 7), (40.0, 0.7, 28), (10.0, 0.35, 3), (60.0, 0.5, 30)] {
        let stream = Effect {
            name: "stream".to_owned(),
            emitters: vec![dots("dots", Spawn::Rate { per_second, duration })],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        for step in [1.0 / 60.0, 0.04, 1.0] {
            let mut world =
                world_of(vec![stream.clone()], VfxBudget { max_particles: 0, ..VfxBudget::DESKTOP_LOW });
            world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
            for _ in 0..80 {
                world.advance(&OwnerSteps { world: step, owners: &[] });
            }
            let owed = world.stats().dropped_particles;
            assert_eq!(owed, count, "{duration} s at {per_second}, in steps of {step}");
        }
    }
}

/// A step too long to count owes as much as a count holds.
#[test]
fn a_step_too_long_to_count_owes_what_a_count_holds() {
    let stream = Effect {
        name: "stream".to_owned(),
        emitters: vec![dots("dots", Spawn::Rate { per_second: 60.0, duration: 0.0 })],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let mut world = world_of(vec![stream], VfxBudget { max_particles: 8, ..VfxBudget::DESKTOP_LOW });
    let handle = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&OwnerSteps { world: f32::MAX, owners: &[] });
    assert_eq!(world.stats().dropped_particles, u64::from(u32::MAX) - 8);
    assert!(world.is_playing(handle));
}

#[test]
fn a_continuous_emitter_recovers_after_large_finite_steps() {
    for step in [1e8, f32::MAX] {
        let mut emitter = dots("dots", Spawn::Rate { per_second: 60.0, duration: 0.0 });
        emitter.lifetime = (0.25, 0.25);
        let stream = Effect {
            name: "stream".to_owned(),
            emitters: vec![emitter],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        let mut world = world_of(vec![stream], VfxBudget { max_particles: 8, ..VfxBudget::DESKTOP_LOW });
        let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        world.advance(&OwnerSteps { world: step, owners: &[] });
        assert_eq!(world.stats().particles, 8);
        for _ in 0..3 {
            let dropped = world.stats().dropped_particles;
            world.advance(&OwnerSteps { world: 1.0, owners: &[] });
            assert_eq!(world.stats().particles, 8, "after {step}");
            assert_eq!(world.stats().dropped_particles - dropped, 52);
            assert!(world.is_playing(handle));
        }
    }
}

#[test]
fn a_large_step_respects_delayed_finite_emission_and_pauses() {
    for step in [1e8, f32::MAX] {
        let mut emitter = dots("dots", Spawn::Rate { per_second: 60.0, duration: 0.5 });
        emitter.delay = 1.0;
        emitter.lifetime = (0.25, 0.25);
        let stream = Effect {
            name: "stream".to_owned(),
            emitters: vec![emitter],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        let mut world = world_of(vec![stream], VfxBudget { max_particles: 8, ..VfxBudget::DESKTOP_LOW });
        let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        world.advance(&OwnerSteps { world: 0.0, owners: &[] });
        assert_eq!(world.stats().particles, 0);
        world.advance(&OwnerSteps { world: step, owners: &[] });
        assert_eq!(world.stats().particles, 8);
        assert_eq!(world.stats().dropped_particles, 22);
        let paused = frame_of(&mut world);
        world.advance(&OwnerSteps { world: 0.0, owners: &[] });
        assert_eq!(frame_of(&mut world), paused);
        world.advance(&OwnerSteps { world: 1.0, owners: &[] });
        assert_eq!(world.stats().particles, 0);
        assert_eq!(world.stats().dropped_particles, 22);
        assert!(!world.is_playing(handle));
    }
}

#[test]
fn past_the_effect_cap_a_spawn_is_counted_and_refused() {
    let budget = VfxBudget { max_effects: 2, ..VfxBudget::DESKTOP_LOW };
    let mut world = world_of(vec![burst(1)], budget);
    assert!(world.spawn(EffectId(0), OwnerId(1), Placement::default()).is_some());
    assert!(world.spawn(EffectId(0), OwnerId(1), Placement::default()).is_some());
    assert!(world.spawn(EffectId(0), OwnerId(1), Placement::default()).is_none());
    assert_eq!(world.stats().dropped_effects, 1);
    assert_eq!(world.stats().effects, 2);
    // An unknown effect isn't a dropped one.
    assert!(world.spawn(EffectId(9), OwnerId(1), Placement::default()).is_none());
    assert_eq!(world.stats().dropped_effects, 1);
}

#[test]
fn past_the_trail_cap_an_effect_plays_without_its_trail() {
    let budget = VfxBudget { max_trails: 1, ..VfxBudget::DESKTOP_LOW };
    let mut effect = trail(8);
    effect.emitters.push(dots("dots", Spawn::Burst { count: 1 }));
    let mut world = world_of(vec![effect], budget);
    let first = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    let second = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    assert_eq!(world.stats().dropped_trails, 1);
    world.advance(&ALL_RUN);
    world.sample_trail(first, Vec3::ZERO, Vec3::Y, 0.0);
    world.sample_trail(second, Vec3::ZERO, Vec3::Y, 0.0);
    world.advance(&ALL_RUN);
    world.sample_trail(first, Vec3::X, Vec3::X + Vec3::Y, 0.0);
    world.sample_trail(second, Vec3::X, Vec3::X + Vec3::Y, 0.0);
    let frame = frame_of(&mut world);
    assert_eq!(frame.sprites.len(), 2, "both particles");
    assert_eq!(frame.stats.ribbons, 1, "one trail");
    // Without its trail the second plays out like any effect without one.
    world.stop(first);
    for _ in 0..90 {
        world.advance(&ALL_RUN);
    }
    assert!(!world.is_playing(second));
    assert!(!world.is_playing(first));
}

#[test]
fn past_the_ribbon_cap_a_trail_loses_its_oldest() {
    let budget = VfxBudget { max_ribbon_points: 9, trail_subdivisions: 2, ..VfxBudget::DESKTOP_LOW };
    let mut world = world_of(vec![trail(32)], budget);
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    for step in 0..20 {
        world.advance(&ALL_RUN);
        let x = step as f32 * 0.1;
        world.sample_trail(blade, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
    }
    let frame = frame_of(&mut world);
    // 20 samples at 2 subdivisions want 39 points; 9 fit, whole stretches at a time.
    assert_eq!(frame.ribbon_points.len(), 9);
    assert_eq!(frame.stats.dropped_ribbon_points, 30);
    let newest = frame.ribbon_points.last().expect("points");
    assert!(newest.ends);
    assert!((newest.tip.x - 1.9).abs() < 1e-5, "the newest stays: {}", newest.tip.x);
    assert!((frame.ribbon_points[0].tip.x - 1.5).abs() < 1e-3, "{}", frame.ribbon_points[0].tip.x);
}

#[test]
fn a_ribbon_with_no_room_is_counted_and_others_still_draw() {
    let budget = VfxBudget { max_ribbon_points: 3, trail_subdivisions: 1, ..VfxBudget::DESKTOP_LOW };
    let mut world = world_of(vec![trail(32)], budget);
    let first = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    let second = world.spawn(EffectId(0), OwnerId(2), Placement::default()).expect("spawned");
    for step in 0..3 {
        world.advance(&ALL_RUN);
        let x = step as f32 * 0.1;
        world.sample_trail(first, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
        world.sample_trail(second, Vec3::new(x, 0.0, 1.0), Vec3::new(x, 1.0, 1.0), 0.0);
    }
    let frame = frame_of(&mut world);
    assert_eq!(frame.ribbon_points.len(), 3);
    assert_eq!(frame.stats.ribbons, 1);
    assert_eq!(frame.stats.dropped_ribbon_points, 3);
}

#[test]
fn one_seed_gives_one_show_and_another_seed_another() {
    let library = EffectLibrary::default_effects();
    let spark = library.find("hit_spark").expect("an effect");
    let play = |seed| {
        let mut world = VfxWorld::new(library.clone(), VfxBudget::DESKTOP_HIGH, seed);
        world.spawn(spark, OwnerId(1), Placement::at(Vec3::Y)).expect("spawned");
        for _ in 0..8 {
            world.advance(&ALL_RUN);
        }
        frame_of(&mut world).sprites
    };
    assert_eq!(play(7), play(7));
    assert_ne!(play(7), play(8));
}

#[test]
fn two_spawns_from_one_seed_differ() {
    let mut world = world_of(vec![burst(1)], VfxBudget::DESKTOP_LOW);
    let mut effect = burst(1);
    effect.emitters[0].motion = Motion { speed: (1.0, 2.0), spread: 180.0, ..Motion::default() };
    world.set_library(EffectLibrary::new(vec![effect]).expect("valid"));
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    world.advance(&ALL_RUN);
    let frame = frame_of(&mut world);
    assert_ne!(frame.sprites[0].position, frame.sprites[1].position);
}

/// A cue mark (M4 A5) draws its numbers from a stream of its own, so the sparks spawned after it land as
/// they would without it, while a plain effect in its place moves them.
#[test]
fn a_mark_moves_no_other_effects_numbers() {
    let mut spark = burst(4);
    spark.emitters[0].motion = Motion { speed: (1.0, 2.0), spread: 180.0, ..Motion::default() };
    let mark = Effect { name: "mark".to_owned(), mark: true, ..spark.clone() };
    let plain = Effect { name: "plain".to_owned(), ..spark.clone() };
    let play = |first: Option<EffectId>| {
        let library = EffectLibrary::new(vec![spark.clone(), mark.clone(), plain.clone()]).expect("valid");
        let mut world = VfxWorld::new(library, VfxBudget::DESKTOP_LOW, 7);
        if let Some(first) = first {
            world.spawn(first, OwnerId(2), Placement::at(Vec3::X * 9.0)).expect("spawned");
        }
        world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
        world.advance(&ALL_RUN);
        let frame = frame_of(&mut world);
        frame.sprites.into_iter().filter(|sprite| sprite.position.x < 5.0).collect::<Vec<_>>()
    };
    let alone = play(None);
    assert_eq!(alone.len(), 4);
    assert_eq!(play(Some(EffectId(1))), alone);
    assert_ne!(play(Some(EffectId(2))), alone);
}

#[test]
fn an_upright_quad_never_turns() {
    let mut effect = burst(3);
    effect.emitters[0].facing = Facing::Upright;
    effect.emitters[0].shape = Shape::Chevron;
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    for _ in 0..10 {
        world.advance(&ALL_RUN);
    }
    let frame = frame_of(&mut world);
    assert_eq!(frame.sprites.len(), 3);
    for sprite in frame.sprites {
        assert_eq!((sprite.axis, sprite.rotation, sprite.shape), (Vec3::ZERO, 0.0, VfxShape::Chevron));
    }
}

#[test]
fn particles_follow_their_curves_and_die_at_their_lifetime() {
    let mut effect = burst(1);
    effect.emitters[0].size = Curve(vec![(0.0, 0.1), (1.0, 0.3)]);
    effect.emitters[0].color = Curve(vec![(0.0, [1.0, 0.0, 0.0]), (1.0, [0.0, 0.0, 1.0])]);
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    let handle = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    for _ in 0..30 {
        world.advance(&ALL_RUN);
    }
    let frame = frame_of(&mut world);
    let sprite = frame.sprites[0];
    assert!((sprite.half_width - 0.2).abs() < 1e-4, "{}", sprite.half_width);
    assert!((sprite.alpha - 0.5).abs() < 1e-4, "{}", sprite.alpha);
    assert!((sprite.color.x - 0.5).abs() < 1e-4, "{}", sprite.color);
    assert_eq!(sprite.shape, VfxShape::SoftDot);
    // One more than a second's worth: 60 steps of 1/60 add up to a hair under 1 in f32.
    for _ in 0..31 {
        world.advance(&ALL_RUN);
    }
    assert_eq!(world.stats().particles, 0);
    assert!(!world.is_playing(handle), "a burst ends with its last particle");
}

#[test]
fn velocity_facing_lies_along_its_motion_and_stretches_with_speed() {
    let mut effect = burst(1);
    effect.emitters[0].motion =
        Motion { speed: (10.0, 10.0), direction: [1.0, 0.0, 0.0], ..Motion::default() };
    effect.emitters[0].facing = Facing::Velocity { stretch: 0.01 };
    effect.emitters[0].size = Curve(vec![(0.0, 0.1)]);
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    let sprite = frame_of(&mut world).sprites[0];
    assert_eq!(sprite.axis.normalize(), Vec3::X);
    assert!((sprite.half_length - 0.2).abs() < 1e-4, "{}", sprite.half_length);
    assert_eq!(sprite.half_width, 0.1);
}

#[test]
fn a_placements_rotation_turns_its_emitters() {
    let mut effect = burst(1);
    effect.emitters[0].motion = Motion { speed: (1.0, 1.0), direction: [0.0, 1.0, 0.0], ..Motion::default() };
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    let placement = Placement::turned(Vec3::ZERO, Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2));
    world.spawn(EffectId(0), OwnerId(1), placement).expect("spawned");
    world.advance(&ALL_RUN);
    world.advance(&ALL_RUN);
    let position = frame_of(&mut world).sprites[0].position;
    assert!(position.x > 0.0 && position.y.abs() < 1e-5, "+Y turned to +X: {position}");
}

#[test]
fn a_rate_emits_at_its_rate_and_stops_when_stopped() {
    let effect = Effect {
        name: "stream".to_owned(),
        emitters: vec![dots("dots", Spawn::Rate { per_second: 60.0, duration: 0.0 })],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    let handle = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    for _ in 0..30 {
        world.advance(&ALL_RUN);
    }
    let particles = world.stats().particles;
    assert!((29..=31).contains(&particles), "{particles}");
    world.stop(handle);
    world.advance(&ALL_RUN);
    assert_eq!(world.stats().particles, particles, "no new ones");
    for _ in 0..70 {
        world.advance(&ALL_RUN);
    }
    assert!(!world.is_playing(handle), "gone with its last particle");
}

/// What an effect says of itself is what the world does with it, left alone.
#[test]
fn an_effect_is_endless_exactly_when_it_never_ends_by_itself() {
    let of = |spawns: &[Spawn]| Effect {
        name: "effect".to_owned(),
        emitters: spawns.iter().map(|&spawn| dots("dots", spawn)).collect(),
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let (once, brief) = (Spawn::Burst { count: 2 }, Spawn::Rate { per_second: 60.0, duration: 0.5 });
    let endless = Spawn::Rate { per_second: 60.0, duration: 0.0 };
    let mut with_trail = burst(2);
    with_trail.trail = trail(8).trail;
    let effects = [
        (of(&[once]), false),
        (of(&[brief]), false),
        (of(&[once, brief]), false),
        (of(&[endless]), true),
        (of(&[once, endless]), true),
        (of(&[endless, brief]), true),
        (trail(8), true),
        (with_trail, true),
    ];
    for (effect, endless) in effects {
        assert_eq!(effect.is_endless(), endless, "{effect:?}");
        let mut world = world_of(vec![effect.clone()], VfxBudget::DESKTOP_LOW);
        let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).expect("spawned");
        for _ in 0..600 {
            world.advance(&ALL_RUN);
        }
        assert_eq!(world.is_playing(handle), endless, "{effect:?}");
        world.stop(handle);
        for _ in 0..600 {
            world.advance(&ALL_RUN);
        }
        assert!(!world.is_playing(handle), "stopping ends any of them: {effect:?}");
    }
}

#[test]
fn a_delayed_burst_keeps_its_absolute_clock_boundary_through_pauses() {
    for pause in [false, true] {
        let mut effect = burst(1);
        effect.emitters[0].delay = 0.1;
        let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
        world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        world.advance(&OwnerSteps { world: 0.0, owners: &[] });
        assert_eq!(world.stats().particles, 0, "a zero step cannot fire it early");
        for step in 1..=6 {
            if pause {
                let held = frame_of(&mut world);
                world.advance(&OwnerSteps { world: 0.0, owners: &[] });
                assert_eq!(frame_of(&mut world), held);
            }
            world.advance(&ALL_RUN);
            assert_eq!(world.stats().particles, u32::from(step == 6), "positive step {step}, pause={pause}");
        }
        world.advance(&OwnerSteps { world: 0.0, owners: &[] });
        assert_eq!(world.stats().particles, 1, "holding the boundary never fires twice");
    }
}

#[test]
fn a_delay_waits_on_the_owners_clock() {
    let mut effect = burst(1);
    effect.emitters[0].delay = 0.5;
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    let owner = OwnerId(1);
    world.spawn(EffectId(0), owner, Placement::default()).expect("spawned");
    // The world runs a second, but the owner is frozen.
    for _ in 0..60 {
        world.advance(&OwnerSteps { world: TICK, owners: &[(owner, 0.0)] });
    }
    assert_eq!(world.stats().particles, 0);
    for _ in 0..31 {
        world.advance(&ALL_RUN);
    }
    assert_eq!(world.stats().particles, 1);
}

#[test]
fn a_rates_duration_bounds_how_many_it_emits() {
    let effect = Effect {
        name: "stream".to_owned(),
        emitters: vec![EmitterDesc {
            lifetime: (10.0, 10.0),
            ..dots("dots", Spawn::Rate { per_second: 60.0, duration: 0.5 })
        }],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    for _ in 0..120 {
        world.advance(&ALL_RUN);
    }
    let particles = world.stats().particles;
    assert_eq!(particles, 30);
}

/// Sub-tick samples, smoothed: the strip runs through every sample, with points between.
#[test]
fn a_trail_runs_through_its_samples_smoothly() {
    let budget = VfxBudget { trail_subdivisions: 4, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(vec![trail(48)], budget);
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    // A quarter circle, a sample each sub-tick.
    let arc = |angle: f32, reach: f32| Vec3::new(angle.cos() * reach, angle.sin() * reach, 0.0);
    let sub_ticks = 4;
    let sample_angle = |tick: u32, sub: u32| (tick * sub_ticks + sub) as f32 * 0.05;
    for tick in 0..6 {
        world.advance(&ALL_RUN);
        for sub in 0..sub_ticks {
            let angle = sample_angle(tick, sub);
            let ago = TICK * (sub_ticks - 1 - sub) as f32 / sub_ticks as f32;
            world.sample_trail(blade, arc(angle, 0.3), arc(angle, 1.2), ago);
        }
    }
    let frame = frame_of(&mut world);
    let points = &frame.ribbon_points;
    let samples = 6 * sub_ticks as usize;
    assert_eq!(points.len(), (samples - 1) * 4 + 1);
    assert!(points[..points.len() - 1].iter().all(|point| !point.ends));
    assert!(points[points.len() - 1].ends);
    // Every fourth point is a sample, and everything between lies on the arc, close to its radius.
    for (index, point) in points.iter().enumerate() {
        let reach = point.tip.length();
        if index % 4 == 0 {
            assert!((reach - 1.2).abs() < 1e-3, "sample {index}: {reach}");
        }
        assert!((reach - 1.2).abs() < 2e-3, "smooth at {index}: {reach}");
    }
    // Younger toward the end: opacity rises along the strip, as the curve falls with age.
    assert!(points[0].alpha < points[points.len() - 1].alpha);
}

#[test]
fn a_trail_narrows_toward_its_anchor_with_age() {
    let mut effect = trail(32);
    let desc = effect.trail.as_mut().expect("a trail");
    desc.width = Curve(vec![(0.0, 1.0), (1.0, 0.0)]);
    desc.anchor = 1.0;
    let mut world = world_of(vec![effect], VfxBudget { trail_subdivisions: 1, ..VfxBudget::DESKTOP_LOW });
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    world.sample_trail(blade, Vec3::ZERO, Vec3::Y, 0.0);
    for _ in 0..15 {
        world.advance(&ALL_RUN);
    }
    world.sample_trail(blade, Vec3::X, Vec3::X + Vec3::Y, 0.0);
    let frame = frame_of(&mut world);
    let [old, new] = [frame.ribbon_points[0], frame.ribbon_points[1]];
    // A quarter second old of its half second: half its width, about the tip.
    assert!((old.tip - Vec3::Y).length() < 1e-5, "{}", old.tip);
    assert!((old.base - Vec3::Y * 0.5).length() < 1e-3, "{}", old.base);
    assert_eq!(new.base, Vec3::X);
    assert_eq!(new.tip, Vec3::X + Vec3::Y);
}

#[test]
fn a_full_trail_overwrites_its_oldest_samples() {
    let mut world = world_of(vec![trail(4)], VfxBudget { trail_subdivisions: 1, ..VfxBudget::DESKTOP_LOW });
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    for step in 0..7 {
        world.advance(&ALL_RUN);
        let x = step as f32;
        world.sample_trail(blade, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
    }
    let frame = frame_of(&mut world);
    let xs: Vec<f32> = frame.ribbon_points.iter().map(|point| point.tip.x).collect();
    assert_eq!(xs, [3.0, 4.0, 5.0, 6.0]);
}

#[test]
fn samples_retire_with_their_age_and_the_trail_ends_once_stopped() {
    let mut world = world_of(vec![trail(32)], VfxBudget { trail_subdivisions: 1, ..VfxBudget::DESKTOP_LOW });
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    for step in 0..4 {
        world.advance(&ALL_RUN);
        let x = step as f32;
        world.sample_trail(blade, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
    }
    assert_eq!(frame_of(&mut world).ribbon_points.len(), 4);
    world.stop(blade);
    world.sample_trail(blade, Vec3::new(9.0, 0.0, 0.0), Vec3::new(9.0, 1.0, 0.0), 0.0);
    assert_eq!(frame_of(&mut world).ribbon_points.len(), 4, "a stopped trail takes no more");
    assert!(world.is_playing(blade));
    for _ in 0..28 {
        world.advance(&ALL_RUN);
    }
    let fading = frame_of(&mut world);
    assert!(fading.ribbon_points.len() < 4, "its oldest have gone");
    assert!(fading.ribbon_points.len() >= 2 || fading.ribbon_points.is_empty());
    for _ in 0..10 {
        world.advance(&ALL_RUN);
    }
    assert!(!world.is_playing(blade));
    assert!(frame_of(&mut world).ribbon_points.is_empty());
    // Its ring is free again.
    let next = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    assert_eq!(world.stats().dropped_trails, 0);
    assert!(world.is_playing(next));
}

#[test]
fn a_trails_tail_fades_to_nothing_rather_than_cutting_off() {
    let mut world = world_of(vec![trail(32)], VfxBudget { trail_subdivisions: 1, ..VfxBudget::DESKTOP_LOW });
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    for step in 0..60 {
        world.advance(&ALL_RUN);
        let x = step as f32 * 0.05;
        world.sample_trail(blade, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
    }
    let frame = frame_of(&mut world);
    assert_eq!(frame.ribbon_points[0].alpha, 0.0, "the sample it fades into is at the end of its life");
    assert!(frame.ribbon_points[1].alpha > 0.0);
}

#[test]
fn bad_sockets_are_ignored() {
    let mut world = world_of(vec![trail(8)], VfxBudget::DESKTOP_LOW);
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    world.sample_trail(blade, Vec3::NAN, Vec3::Y, 0.0);
    world.sample_trail(blade, Vec3::ZERO, Vec3::INFINITY, 0.0);
    world.sample_trail(blade, Vec3::ZERO, Vec3::Y, f32::NAN);
    world.sample_trail(blade, Vec3::ZERO, Vec3::Y, 0.0);
    world.advance(&ALL_RUN);
    // Older than the newest it has: out of order.
    world.sample_trail(blade, Vec3::Z, Vec3::Y, 1.0);
    assert!(frame_of(&mut world).ribbon_points.is_empty(), "one sample draws no strip");
}

/// A new budget (a tier's change) ends every effect of particles, and no handle given before it names an effect
/// started after, in a slot of the same place or one a smaller budget dropped and a larger made again (M6 N9).
#[test]
fn a_new_budget_invalidates_every_handle_given_before_it() {
    let budget = VfxBudget { max_effects: 3, ..VfxBudget::DESKTOP_LOW };
    let mut world = world_of(vec![burst(4)], budget);
    let spawn =
        |world: &mut VfxWorld| world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    let before: Vec<EffectHandle> = (0..3).map(|_| spawn(&mut world)).collect();
    world.set_budget(VfxBudget { max_effects: 1, ..budget });
    let between = spawn(&mut world);
    world.set_budget(budget);
    let after: Vec<EffectHandle> = (0..3).map(|_| spawn(&mut world)).collect();
    for handle in before.iter().chain([&between]) {
        assert!(!world.is_playing(*handle), "{handle:?} names nothing after the change");
        assert!(!after.contains(handle), "{handle:?} is none of the new");
    }
    assert!(after.iter().all(|&handle| world.is_playing(handle)));
}

#[test]
fn starting_over_matches_a_fresh_world_and_invalidates_handles() {
    let budget = VfxBudget { max_effects: 3, max_particles: 8, ..VfxBudget::DESKTOP_LOW };
    let mut world = world_of(vec![burst(12)], budget);
    let mut fresh = world.clone();
    let old = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    world.advance(&ALL_RUN);
    world.spawn(EffectId(0), OwnerId::WORLD, Placement::default());
    world.spawn(EffectId(0), OwnerId::WORLD, Placement::default());
    world.spawn(EffectId(0), OwnerId::WORLD, Placement::default());
    assert!(world.stats().dropped_particles > 0 && world.stats().dropped_effects > 0);
    world.start_over();
    assert!(!world.is_playing(old));
    assert_eq!(world.stats(), fresh.stats());
    for index in 0..3 {
        let placement = Placement::at(Vec3::X * index as f32);
        world.spawn(EffectId(0), OwnerId::WORLD, placement);
        fresh.spawn(EffectId(0), OwnerId::WORLD, placement);
        world.stop(old);
        world.advance(&ALL_RUN);
        fresh.advance(&ALL_RUN);
        assert_eq!(frame_of(&mut world).sprites, frame_of(&mut fresh).sprites);
        assert_eq!(world.stats(), fresh.stats());
    }
}

/// A spray of dots whose every number is drawn: where in a sphere, how fast, which way and how long each lives.
fn spray() -> Effect {
    let dots = EmitterDesc {
        source: Source::Sphere(1.0),
        lifetime: (0.5, 1.5),
        motion: Motion { speed: (1.0, 3.0), spread: 180.0, ..Motion::default() },
        ..dots("spray", Spawn::Rate { per_second: 30.0, duration: 0.0 })
    };
    Effect { name: "spray".to_owned(), emitters: vec![dots], ..burst(1) }
}

/// M6 S1e: a keyed effect's CPU particles draw from its key alone, and spawning it takes no number of the world's
/// sequence. The spray keyed 7, spawned first in one world and after two unkeyed sprays in another, lives the same
/// particles to the bit 60 steps on; an unkeyed spray spawned after it draws as one spawned with no keyed spray
/// before it; and the key is what it draws by, since 8 draws other particles. Its next play (a looped placement's
/// next loop) draws other particles, again whatever was spawned before it. Drawn from the world's sequence, a zone's
/// placements swapped particles with the order their cells streamed in (exit test 15's aurora capture).
#[test]
fn a_keyed_effect_draws_from_its_key_whatever_the_world_spawned_around_it() {
    let at = |x: f32| Placement::at(Vec3::new(x, 0.0, 0.0));
    // The particles of the keyed spray (keyed `key`, none if `None`) and of the unkeyed one spawned after it, in a
    // world that spawned `before` unkeyed sprays first: each its emitter, key and state, in key order.
    let run_play = |before: u32, key: Option<u32>, play: u32| {
        let mut world = world_of(vec![spray()], VfxBudget::WORLD_DESKTOP_HIGH);
        for x in 0..before {
            world.spawn(EffectId(0), OwnerId::WORLD, at(10.0 + x as f32)).expect("room");
        }
        if let Some(key) = key {
            world.spawn_keyed(EffectId(0), OwnerId::WORLD, at(0.0), key, play).expect("room");
        }
        world.spawn(EffectId(0), OwnerId::WORLD, at(-10.0)).expect("room");
        for _ in 0..60 {
            world.advance(&ALL_RUN);
        }
        // A fresh world's slots go in spawn order.
        let (keyed, unkeyed) = (before as u16, before as u16 + u16::from(key.is_some()));
        let states = world.particle_states();
        let of = |slot: u16| {
            let mine = states.iter().filter(|state| state.slot == slot);
            mine.map(|state| (state.emitter, state.key, state.bits)).collect::<Vec<_>>()
        };
        (key.map(|_| of(keyed)), of(unkeyed))
    };
    let run = |before: u32, key: Option<u32>| run_play(before, key, 0);
    let (first, _) = run(0, Some(7));
    let (after_two, _) = run(2, Some(7));
    assert!(first.as_ref().is_some_and(|particles| particles.len() > 20), "the spray lives: {first:?}");
    assert_eq!(first, after_two, "the keyed spray draws the same whatever was spawned before it");
    assert_eq!(run(0, Some(7)).1, run(0, None).1, "the keyed spray moves no later unkeyed one's stream");
    assert_ne!(run(0, Some(8)).0, first, "another key draws other particles");
    assert_ne!(
        run_play(0, Some(7), 1).0,
        first,
        "a key's next play draws other particles: a loop isn't the last"
    );
    assert_eq!(
        run_play(2, Some(7), 1).0,
        run_play(0, Some(7), 1).0,
        "and the same whatever was spawned before it"
    );
}

/// An endless stateless effect for the world's clock's tests: motes over a box, keyed and world-aged as a placement.
fn endless_motes() -> Effect {
    let motes = EmitterDesc {
        sim: Sim::Stateless,
        source: Source::Box([2.0, 1.0, 2.0]),
        ..dots("motes", Spawn::Rate { per_second: 40.0, duration: 0.0 })
    };
    Effect {
        name: "motes".to_owned(),
        emitters: vec![motes],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

/// The stateless instances `world` writes after laying the endless motes keyed and world-aged and stepping `ticks`.
fn world_aged_after(world: &mut VfxWorld, ticks: u32) -> Vec<sapphire_look::StatelessInstance> {
    let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::at(Vec3::X)).expect("spawned");
    world.set_key(handle, 7);
    world.set_world_aged(handle);
    for _ in 0..ticks {
        world.advance(&ALL_RUN);
    }
    frame_of(world).stateless.iter().map(|instance| instance.of_emitter(0)).collect()
}

/// After M6 Z3's review: a world started over starts its clock over too, so a world-aged effect laid then writes the
/// instances a fresh world's does; before, it aged by the seconds stepped before the start over.
#[test]
fn starting_over_starts_the_worlds_clock_over() {
    let mut world = world_of(vec![endless_motes()], VfxBudget::WORLD_DESKTOP_HIGH);
    let mut fresh = world.clone();
    world_aged_after(&mut world, 90);
    world.start_over();
    assert_eq!(world_aged_after(&mut world, 30), world_aged_after(&mut fresh, 30));
}

/// After M6 Z3's review: a budget's change keeps the world's clock, so a world-aged effect laid after it draws as one
/// laid at the same step in a world that had the new budget from the start; before, its clock restarted at 0.
#[test]
fn a_budgets_change_keeps_the_worlds_clock() {
    let mut world = world_of(vec![endless_motes()], VfxBudget::WORLD_DESKTOP_HIGH);
    let mut always = world_of(vec![endless_motes()], VfxBudget::WORLD_MOBILE_LOW);
    for _ in 0..90 {
        world.advance(&ALL_RUN);
        always.advance(&ALL_RUN);
    }
    world.set_budget(VfxBudget::WORLD_MOBILE_LOW);
    assert_eq!(world_aged_after(&mut world, 30), world_aged_after(&mut always, 30));
}

/// M6 N12: a world started over seeds its stateless instances as a fresh world does, however many effects its
/// slots played before, so the editor's effects pane, which starts its world over at each scrub, draws the motes a
/// capture's fresh world draws; a stale handle still names nothing.
#[test]
fn starting_over_seeds_stateless_instances_as_a_fresh_world() {
    let motes = EmitterDesc {
        sim: Sim::Stateless,
        source: Source::Box([2.0, 1.0, 2.0]),
        ..dots("motes", Spawn::Rate { per_second: 40.0, duration: 0.0 })
    };
    let effect = Effect {
        name: "motes".to_owned(),
        emitters: vec![motes],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let budget = VfxBudget { max_effects: 3, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(vec![effect], budget);
    let mut fresh = world.clone();
    let played = |world: &mut VfxWorld| {
        let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::at(Vec3::X)).expect("spawned");
        for _ in 0..12 {
            world.advance(&ALL_RUN);
        }
        let seeds: Vec<u32> = frame_of(world).stateless.iter().map(|instance| instance.seed()).collect();
        (handle, seeds)
    };
    let (old, _) = played(&mut world);
    for _ in 0..4 {
        world.start_over();
        played(&mut world);
    }
    world.start_over();
    let (_, again) = played(&mut world);
    let (_, first) = played(&mut fresh);
    assert_eq!(again.len(), 1);
    assert_eq!(again, first, "seeded as a fresh world");
    assert!(!world.is_playing(old), "a handle from before stays stale");
}

#[test]
fn a_stale_handle_does_nothing() {
    let mut world = world_of(vec![burst(1)], VfxBudget { max_effects: 1, ..VfxBudget::DESKTOP_LOW });
    let handle = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.clear();
    assert!(!world.is_playing(handle));
    let next = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("the slot is free");
    world.stop(handle);
    world.set_placement(handle, Placement::at(Vec3::X));
    assert!(world.is_playing(next));
    assert_ne!(handle, next);
}

#[test]
fn clearing_frees_everything() {
    let mut world = world_of(vec![burst(4), trail(8)], VfxBudget::DESKTOP_LOW);
    world.spawn(EffectId(0), OwnerId(1), Placement::default());
    world.spawn(EffectId(1), OwnerId(1), Placement::default());
    world.advance(&ALL_RUN);
    world.clear();
    let stats = world.stats();
    assert_eq!((stats.effects, stats.particles), (0, 0));
    assert!(frame_of(&mut world).is_empty());
}

/// A duel's worst moment fits every tier's row with nothing dropped: two sword trails, 200 sparks
/// and 50 dust particles.
#[test]
fn a_duels_worst_moment_fits_every_tier() {
    for budget in
        [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
    {
        let library = EffectLibrary::default_effects();
        let (spark, sword, dust) = (
            library.find("hit_spark").expect("an effect"),
            library.find("sword_trail").expect("an effect"),
            library.find("dust_puff").expect("an effect"),
        );
        let mut world = VfxWorld::new(library, budget, 7);
        let blades = [
            world.spawn(sword, OwnerId(1), Placement::default()).expect("spawned"),
            world.spawn(sword, OwnerId(2), Placement::default()).expect("spawned"),
        ];
        // Eight hits of 26 particles (a flash, a ring, 18 sparks and 6 motes), 208 in all, and five
        // puffs of 10 dust motes.
        for _ in 0..8 {
            world.spawn(spark, OwnerId::WORLD, Placement::default()).expect("spawned");
        }
        for _ in 0..5 {
            world.spawn(dust, OwnerId::WORLD, Placement::default()).expect("spawned");
        }
        for tick in 0..12 {
            world.advance(&ALL_RUN);
            for (index, blade) in blades.iter().enumerate() {
                let x = tick as f32 * 0.1 + index as f32;
                world.sample_trail(*blade, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
            }
        }
        let frame = frame_of(&mut world);
        assert_eq!(frame.stats.dropped_particles, 0, "{budget:?}");
        assert_eq!(frame.stats.dropped_ribbon_points, 0, "{budget:?}");
        assert_eq!(frame.stats.ribbons, 2);
    }
}

/// A trail alone leaves the random numbers of what's spawned after it as they'd be without it, so a sword
/// trail never moves a hit's sparks.
#[test]
fn a_trail_takes_no_random_numbers_from_what_follows_it() {
    let sparks_after = |trail_first: bool| {
        let library = EffectLibrary::default_effects();
        let (trail, spark) =
            (library.find("blade_trail").expect("shipped"), library.find("hit_spark").expect("shipped"));
        let mut world = VfxWorld::new(library, VfxBudget::DESKTOP_HIGH, 7);
        if trail_first {
            assert!(world.spawn_trail(trail, OwnerId::WORLD, Placement::default()).is_some());
        }
        assert!(world.spawn(spark, OwnerId::WORLD, Placement::default()).is_some());
        world.advance(&OwnerSteps { world: 1.0 / 60.0, owners: &[] });
        let mut frame = VfxFrame::default();
        world.write_frame(&mut frame, 1.0);
        assert!(!frame.sprites.is_empty());
        frame.sprites
    };
    assert_eq!(sparks_after(true), sparks_after(false));
}

/// An effect with emitters takes numbers of its own, however it's spawned.
#[test]
fn spawning_a_trail_with_emitters_is_spawning_it() {
    let burst_after = |by_trail: bool| {
        let library = EffectLibrary::default_effects();
        let spark = library.find("hit_spark").expect("shipped");
        let mut world = VfxWorld::new(library, VfxBudget::DESKTOP_HIGH, 7);
        let spawned = if by_trail {
            world.spawn_trail(spark, OwnerId::WORLD, Placement::default())
        } else {
            world.spawn(spark, OwnerId::WORLD, Placement::default())
        };
        assert!(spawned.is_some());
        world.advance(&OwnerSteps { world: 1.0 / 60.0, owners: &[] });
        let mut frame = VfxFrame::default();
        world.write_frame(&mut frame, 1.0);
        frame.sprites
    };
    assert_eq!(burst_after(true), burst_after(false));
}

/// A stateless emitter is the GPU's (M6 N8a): a world simulates none of its particles and draws none of its
/// numbers, so beside a CPU emitter, or as an effect of its own spawned first, it moves no spark.
#[test]
fn a_stateless_emitter_moves_no_cpu_spark() {
    let sparks = || EmitterDesc {
        motion: Motion { speed: (1.0, 4.0), spread: 60.0, ..Motion::default() },
        source: Source::Ring { radius: 0.5, width: 0.2 },
        ..dots("sparks", Spawn::Rate { per_second: 90.0, duration: 0.5 })
    };
    let motes = || EmitterDesc {
        sim: Sim::Stateless,
        source: Source::Box([2.0, 1.0, 2.0]),
        ..dots("motes", Spawn::Rate { per_second: 200.0, duration: 3.0 })
    };
    let effect = |name: &str, emitters| Effect {
        name: name.to_owned(),
        emitters,
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let sprites = |effects: Vec<Effect>| {
        let names: Vec<String> = effects.iter().map(|effect| effect.name.clone()).collect();
        let mut world = world_of(effects, VfxBudget::DESKTOP_LOW);
        for index in 0..names.len() {
            world.spawn(EffectId(index as u16), OwnerId(1), Placement::default()).expect("spawned");
        }
        for _ in 0..20 {
            world.advance(&ALL_RUN);
        }
        let frame = frame_of(&mut world);
        (frame.sprites, world.stats())
    };
    let (alone, stats) = sprites(vec![effect("sparks", vec![sparks()])]);
    assert!(alone.len() > 20 && stats.particles as usize == alone.len());
    let (beside, stats) = sprites(vec![effect("mixed", vec![motes(), sparks()])]);
    assert_eq!(beside, alone, "beside a stateless emitter");
    assert_eq!(stats.particles as usize, alone.len());
    let (after, stats) = sprites(vec![effect("motes", vec![motes()]), effect("sparks", vec![sparks()])]);
    assert_eq!(after, alone, "after an effect of stateless emitters");
    let library = EffectLibrary::default_effects();
    let mut colored = effect("motes", vec![motes()]);
    colored.meshes = library.effect(library.find("shock_ring").unwrap()).unwrap().meshes.clone();
    assert!(colored.meshes.iter().any(|layer| layer.has_color()));
    let (after, _) = sprites(vec![colored, effect("sparks", vec![sparks()])]);
    assert_eq!(after, alone, "adding color beside motes leaves the sparks alone");
    assert_eq!(stats.effects, 2, "the stateless effect keeps its place while its motes may show (M6 N9)");
}

/// M6 N9, N8a's note: an effect of stateless emitters keeps its place until nothing of it can show, which the GPU
/// draws it for: its delay, its births' end and its longest life; stopped early, its stop and its longest life; an
/// endless one until it's stopped, then its longest life. One beside a CPU emitter waits for both.
#[test]
fn a_stateless_effect_lasts_until_its_last_particle_could() {
    let motes = |spawn| EmitterDesc { sim: Sim::Stateless, delay: 0.25, ..dots("motes", spawn) };
    let effect = |name: &str, emitters| Effect {
        name: name.to_owned(),
        emitters,
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let rate = motes(Spawn::Rate { per_second: 30.0, duration: 0.5 });
    let endless = motes(Spawn::Rate { per_second: 30.0, duration: 0.0 });
    let sparks = dots("sparks", Spawn::Burst { count: 4 });
    let library = vec![
        effect("rate", vec![rate.clone()]),
        effect("endless", vec![endless]),
        effect("mixed", vec![rate, EmitterDesc { lifetime: (2.5, 2.5), ..sparks }]),
    ];
    // The ticks an effect spawned at tick 0 and stopped at `stop`, if it is, plays for.
    let lasts = |name: &str, stop: Option<u32>| {
        let mut world = world_of(library.clone(), VfxBudget::DESKTOP_HIGH);
        let id = world.library().find(name).expect("an effect");
        let handle = world.spawn(id, OwnerId::WORLD, Placement::default()).expect("spawned");
        for tick in 1..=600 {
            if stop == Some(tick) {
                world.stop(handle);
            }
            world.advance(&ALL_RUN);
            if !world.is_playing(handle) {
                return Some(tick);
            }
        }
        None
    };
    // Its delay, 15 ticks, its fifteenth birth at tick 28, and its longest life, 60.
    assert!(
        lasts("rate", None).is_some_and(|ticks| (103..=104).contains(&ticks)),
        "{:?}",
        lasts("rate", None)
    );
    // Stopped 10 ticks after its births began: then its longest life.
    let early = lasts("rate", Some(25)).expect("it ends");
    assert!((84..=86).contains(&early), "{early}");
    assert_eq!(lasts("endless", None), None, "an endless one plays on");
    let stopped = lasts("endless", Some(200)).expect("it ends once stopped");
    assert!((259..=261).contains(&stopped), "{stopped}");
    // Beside sparks living 2.5 s, the sparks last longer: the effect ends with them.
    let mixed = lasts("mixed", None).expect("it ends");
    assert!(mixed >= 145, "{mixed}");
}

/// M6 N8a's sources on the CPU: each births its particles within its shape, turned by the placement.
#[test]
fn the_new_sources_birth_within_their_shapes() {
    let turned = Quat::from_rotation_y(0.8);
    let origin = Vec3::new(1.0, 2.0, 3.0);
    let born = |source| {
        let effect = Effect {
            emitters: vec![EmitterDesc {
                source,
                motion: Motion::default(),
                ..dots("dots", Spawn::Burst { count: 256 })
            }],
            ..burst(1)
        };
        let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
        world.spawn(EffectId(0), OwnerId(1), Placement::turned(origin, turned)).expect("spawned");
        world.advance(&ALL_RUN);
        let sprites = frame_of(&mut world).sprites;
        assert_eq!(sprites.len(), 256);
        sprites.into_iter().map(move |sprite| turned.inverse() * (sprite.position - origin))
    };
    for point in born(Source::Ring { radius: 2.0, width: 0.5 }) {
        let reach = Vec3::new(point.x, 0.0, point.z).length();
        assert!(point.y.abs() < 1e-5 && (1.75 - 1e-4..=2.25 + 1e-4).contains(&reach), "{point}");
    }
    for point in born(Source::Cone { angle: 20.0, length: 1.5 }) {
        let across = Vec3::new(point.x, 0.0, point.z).length();
        assert!((-1e-5..=1.5 + 1e-4).contains(&point.y), "{point}");
        assert!(across <= point.y * 20f32.to_radians().tan() + 1e-4, "{point}");
    }
    let half = Vec3::new(0.5, 1.0, 2.0);
    for point in born(Source::Box(half.to_array())) {
        assert!(point.abs().cmple(half + 1e-4).all(), "{point}");
    }
    for point in born(Source::Line(3.0)) {
        assert!(point.y.abs() < 1e-5 && point.z.abs() < 1e-4 && point.x.abs() <= 1.5 + 1e-4, "{point}");
    }
}

/// M6 E1: each live effect's bound holds everything the frame draws of it, at any `alpha`, and nothing of
/// another's: every shipped effect plays at once, each three kilometres from the next (the lightning's bolt, M6 W8b,
/// stands 420 m tall), its trail swinging.
#[test]
fn each_effects_bound_holds_what_it_draws_and_none_of_anothers() {
    const SPACING: f32 = 3_000.0;
    let library = EffectLibrary::default_effects();
    let count = library.effects().len() as u16;
    let mut world = VfxWorld::new(library, VfxBudget::DESKTOP_HIGH, 7);
    let playing: Vec<_> = (0..count)
        .filter_map(|index| {
            let at = Vec3::new(f32::from(index) * SPACING, 0.0, 0.0);
            let owner = OwnerId(u64::from(index) + 1);
            Some((world.spawn(EffectId(index), owner, Placement::at(at))?, at))
        })
        .collect();
    let (mut frame, mut held) = (VfxFrame::default(), [0_usize; 5]);
    for tick in 0..40 {
        world.advance(&ALL_RUN);
        for (handle, at) in &playing {
            let swing = Vec3::new(tick as f32 * 0.05, 0.0, 0.0);
            world.sample_trail(*handle, *at + swing, *at + swing + Vec3::Y, 0.0);
        }
        for alpha in [0.0, 0.5, 1.0] {
            world.write_frame(&mut frame, alpha);
            assert_eq!(frame.effects.len() as u32, frame.stats.effects, "one bound a live effect");
            let owners = &frame.owners;
            assert_eq!(
                [owners.sprites.len(), owners.ribbon_points.len(), owners.meshes.len()],
                [frame.sprites.len(), frame.ribbon_points.len(), frame.meshes.len()]
            );
            assert_eq!(
                [owners.decals.len(), owners.distortions.len()],
                [frame.decals.len(), frame.distortions.len()]
            );
            // The effects started in the order they were spawned, `SPACING` apart: each thing's owner is the
            // place, among those still playing, of the effect spawned nearest it, worked out from its x alone, and
            // its place lies in that effect's bound.
            let live: Vec<f32> =
                playing.iter().filter(|(handle, _)| world.is_playing(*handle)).map(|(_, at)| at.x).collect();
            assert_eq!(live.len(), frame.effects.len(), "tick {tick}: one bound a playing effect");
            let owns = |owner: u16, at: Vec3| {
                let expected = live.iter().position(|&x| (x - at.x).abs() < SPACING / 2.0);
                assert_eq!(Some(usize::from(owner)), expected, "tick {tick} at {alpha}: {at}'s owner");
                let bound = frame.effects[usize::from(owner)];
                assert!(
                    at.cmpge(bound.min).all() && at.cmple(bound.max).all(),
                    "tick {tick} at {alpha}: {at} {bound:?}"
                );
            };
            for (sprite, &owner) in frame.sprites.iter().zip(&owners.sprites) {
                owns(owner, sprite.position);
            }
            for (point, &owner) in frame.ribbon_points.iter().zip(&owners.ribbon_points) {
                owns(owner, point.base);
                owns(owner, point.tip);
            }
            for (mesh, &owner) in frame.meshes.iter().zip(&owners.meshes) {
                owns(owner, mesh.position);
            }
            for (decal, &owner) in frame.decals.iter().zip(&owners.decals) {
                owns(owner, decal.position);
            }
            for (bend, &owner) in frame.distortions.iter().zip(&owners.distortions) {
                owns(owner, bend.mesh.position);
            }
            // `SPACING` apart, no bound reaches another effect's.
            for effect in frame.effects.iter().filter(|effect| !effect.is_empty()) {
                assert!((effect.max - effect.min).max_element() < SPACING / 2.0, "{effect:?}");
            }
            let lists =
                [&owners.sprites, &owners.ribbon_points, &owners.meshes, &owners.decals, &owners.distortions];
            for (kind, list) in lists.into_iter().enumerate() {
                held[kind] += list.len();
            }
        }
    }
    assert!(held.iter().all(|&held| held > 0), "every kind of thing drawn: {held:?}");
}

/// M6 N9: two worlds write one frame, combat's then the world's own appended after it, and the frame is the two
/// frames each writes alone, end to end: the second's bounds after the first's, each thing owned by its own effect's
/// bound, so the renderer culls each world's effects as it would alone. The first's stats stay the frame's, the
/// second's caps are its own, and a list the first left without owners stays without them.
#[test]
fn a_second_world_appends_its_effects_owned_by_its_own_bounds() {
    let library = EffectLibrary::default_effects();
    let count = library.effects().len() as u16;
    let play = |offset: f32, owner: OwnerId| {
        let mut world = VfxWorld::new(EffectLibrary::default_effects(), VfxBudget::WORLD_DESKTOP_HIGH, 11);
        let handles: Vec<_> = (0..count)
            .filter_map(|index| {
                let at = Vec3::new(f32::from(index) * 100.0, 0.0, offset);
                Some((world.spawn(EffectId(index), owner, Placement::at(at))?, at))
            })
            .collect();
        (world, handles)
    };
    let (mut combat, combat_handles) = play(0.0, OwnerId(1));
    let (mut ambience, world_handles) = play(500.0, OwnerId::WORLD);
    let (mut together, mut alone) = (VfxFrame::default(), VfxFrame::default());
    for tick in 0..30 {
        for (world, handles) in [(&mut combat, &combat_handles), (&mut ambience, &world_handles)] {
            world.advance(&ALL_RUN);
            for (handle, at) in handles {
                let swing = Vec3::new(tick as f32 * 0.05, 0.0, 0.0);
                world.sample_trail(*handle, *at + swing, *at + swing + Vec3::Y, 0.0);
            }
        }
        combat.write_frame(&mut together, 0.5);
        let stats = together.stats;
        let own = ambience.append_frame(&mut together, 0.5);
        assert_eq!(together.stats, stats, "the frame's stats are the first writer's");
        combat.write_frame(&mut alone, 0.5);
        let first = alone.clone();
        ambience.write_frame(&mut alone, 0.5);
        let second = alone.clone();
        // Its drop counters ran on through both writes, so what it holds and what it wrote are compared.
        let wrote = |stats: VfxStats| {
            let VfxStats { effects, particles, ribbons, ribbon_points, meshes, decals, distortions, .. } =
                stats;
            [effects, particles, ribbons, ribbon_points, meshes, decals, distortions]
        };
        assert_eq!(wrote(own), wrote(second.stats), "the second world's stats are what it wrote alone");
        assert_eq!(together.effects, [&first.effects[..], &second.effects[..]].concat(), "tick {tick}");
        assert_eq!(together.sprites, [&first.sprites[..], &second.sprites[..]].concat());
        assert_eq!(together.ribbon_points, [&first.ribbon_points[..], &second.ribbon_points[..]].concat());
        assert_eq!(together.meshes, [&first.meshes[..], &second.meshes[..]].concat());
        assert_eq!(together.decals, [&first.decals[..], &second.decals[..]].concat());
        assert_eq!(together.distortions, [&first.distortions[..], &second.distortions[..]].concat());
        let offset = first.effects.len() as u16;
        let shifted = |owners: &[u16]| owners.iter().map(|owner| owner + offset).collect::<Vec<u16>>();
        let (both, one, two) = (&together.owners, &first.owners, &second.owners);
        assert_eq!(both.sprites, [&one.sprites[..], &shifted(&two.sprites)[..]].concat());
        assert_eq!(both.ribbon_points, [&one.ribbon_points[..], &shifted(&two.ribbon_points)[..]].concat());
        assert_eq!(both.meshes, [&one.meshes[..], &shifted(&two.meshes)[..]].concat());
        assert_eq!(both.decals, [&one.decals[..], &shifted(&two.decals)[..]].concat());
        assert_eq!(both.distortions, [&one.distortions[..], &shifted(&two.distortions)[..]].concat());
        if tick > 4 {
            assert!(
                !two.sprites.is_empty() && !one.ribbon_points.is_empty() && !two.ribbon_points.is_empty()
            );
        }
    }
    // A first writer that left its sprites without owners: the list stays short of them, so nothing of it is
    // culled by the second world's bounds.
    combat.write_frame(&mut together, 0.5);
    together.owners.sprites.clear();
    let unowned = together.sprites.len();
    ambience.append_frame(&mut together, 0.5);
    assert!(unowned > 0 && together.sprites.len() > unowned);
    assert_eq!(together.owners.sprites.len(), together.sprites.len() - unowned, "still short of the list");
    assert_eq!(sapphire_look::VfxOwners::of(&together.owners.sprites, together.sprites.len()), None);
}

/// M6 N4b: an emitter naming a sheet its atlas holds shows the frame each particle's age reaches, on its sprites
/// alone; one naming a sheet not listed, and every emitter once the sheets are taken away, shows its shape. Naming
/// sheets moves no particle: the frames are the same but for what the sprites show.
#[test]
fn sheets_show_the_frame_each_particles_age_reaches() {
    use sapphire_look::{VfxAtlasId, VfxSheet, VfxSheetFrame, VfxSheetTiming};
    use sapphire_serialize::AssetId;

    let (painted, other) = (AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16]));
    let effect = Effect {
        emitters: vec![
            EmitterDesc { sheet: Some(painted), ..dots("painted", Spawn::Burst { count: 2 }) },
            EmitterDesc { sheet: Some(other), ..dots("unlisted", Spawn::Burst { count: 2 }) },
            dots("shaped", Spawn::Burst { count: 2 }),
        ],
        ..burst(0)
    };
    let sheet = VfxSheet { atlas: VfxAtlasId(3), first_layer: 5, frames: 4, timing: VfxSheetTiming::Life };
    let run = |sheets: &[(AssetId, VfxSheet)]| {
        let mut world = world_of(vec![effect.clone()], VfxBudget::DESKTOP_LOW);
        world.set_sheets(sheets);
        world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).expect("spawned");
        let mut frames = Vec::new();
        for _ in 0..40 {
            world.advance(&ALL_RUN);
            let mut frame = VfxFrame::default();
            world.write_frame(&mut frame, 1.0);
            frames.push(frame.sprites);
        }
        frames
    };
    let shown = run(&[(painted, sheet)]);
    let plain = run(&[]);
    let mut layers = Vec::new();
    for (step, (shown, plain)) in shown.iter().zip(&plain).enumerate() {
        assert_eq!(shown.len(), 6, "step {step}");
        for (index, (shown, plain)) in shown.iter().zip(plain).enumerate() {
            assert_eq!(plain.sheet, None);
            assert_eq!(VfxSprite { sheet: None, ..*shown }, *plain, "step {step}: nothing else moved");
            match shown.sheet {
                Some(VfxSheetFrame { atlas, layer }) => {
                    assert!(index < 2 && atlas == VfxAtlasId(3), "step {step}, sprite {index}");
                    layers.push(layer);
                }
                None => assert!(index >= 2, "step {step}, sprite {index}: its emitter's sheet is listed"),
            }
        }
    }
    // Two particles over 40 steps of a sixtieth, in lives of 1 s: from the first of its four frames to the third, a
    // quarter of the life each, never back.
    assert_eq!(layers.len(), 80);
    assert!(layers.is_sorted(), "{layers:?}");
    assert_eq!((layers[0], layers[79]), (5, 7), "{layers:?}");
}

/// M6 N5: a sheet on twos holds each drawing for a twelfth of a second of its effect's clock, whatever the render
/// rate. A 60 Hz simulation drawn at 120 frames a second (half a step behind, then on it), at 60 (on each step) and
/// at 30 (every other step) shows at each frame the drawing of its world time's twelfth: the layer and the size hold
/// across a drawing's frames and turn on its boundary, while the particle moves every frame. A hitstop on its owner
/// holds the drawing however long it lasts, and the drawing turns again on the next boundary its clock reaches.
#[test]
fn a_stepped_sheet_holds_each_drawing_at_any_render_rate() {
    use sapphire_look::{VfxAtlasId, VfxSheet, VfxSheetTiming};
    use sapphire_serialize::AssetId;

    use crate::Stepping;

    let painted = AssetId::from_bytes([1; 16]);
    let effect = Effect {
        emitters: vec![EmitterDesc {
            sheet: Some(painted),
            step: Some(Stepping::Twos),
            lifetime: (2.0, 2.0),
            size: Curve(vec![(0.0, 0.1), (1.0, 0.5)]),
            ..dots("held", Spawn::Burst { count: 1 })
        }],
        ..burst(0)
    };
    let timing = VfxSheetTiming::PerSecond { rate: 24.0, looped: false };
    let sheet = VfxSheet { atlas: VfxAtlasId(1), first_layer: 0, frames: 48, timing };
    let owner = OwnerId(1);
    let mut world = world_of(vec![effect], VfxBudget::DESKTOP_LOW);
    world.set_sheets(&[(painted, sheet)]);
    world.spawn(EffectId(0), owner, Placement::default()).expect("spawned");
    world.advance(&ALL_RUN);
    // What a frame `alpha` of the way through the latest step shows: its layer, its size and where it is.
    let shown = |world: &mut VfxWorld, alpha: f32| {
        let mut frame = VfxFrame::default();
        world.write_frame(&mut frame, alpha);
        assert_eq!(frame.stats.stepped_sprites, 1);
        let sprite = frame.sprites[0];
        (sprite.sheet.expect("painted").layer, sprite.half_width, sprite.position)
    };
    // Frame m at 120 a second is m + 2 hundred-and-twentieths of the effect's clock in.
    let mut at_120 = vec![shown(&mut world, 1.0)];
    for _ in 0..60 {
        world.advance(&ALL_RUN);
        at_120.push(shown(&mut world, 0.5));
        at_120.push(shown(&mut world, 1.0));
    }
    let look = |frame: &(u32, f32, Vec3)| (frame.0, frame.1);
    for m in 1..at_120.len() {
        let (was, now) = (at_120[m - 1], at_120[m]);
        assert_ne!(was.2, now.2, "frame {m}: it moves every frame");
        if (m + 2) % 10 == 0 {
            assert!(now.0 > was.0 && now.1 > was.1, "frame {m}: the drawing turns on the boundary");
        } else {
            assert_eq!(look(&now), look(&was), "frame {m}: the drawing holds");
        }
    }
    // At 60 and 30 a second, every second and fourth frame of those: each the drawing of the twelfth it falls in, so
    // the 30's frames show what the 60's at the same moments do, and a drawing holds five and two and a half frames.
    let at_60: Vec<_> = at_120.iter().step_by(2).map(look).collect();
    let at_30: Vec<_> = at_120.iter().step_by(4).map(look).collect();
    assert_eq!(at_30, at_60.iter().step_by(2).copied().collect::<Vec<_>>());
    let drawings = |frames: &[(u32, f32)]| frames.windows(2).filter(|pair| pair[0] != pair[1]).count();
    assert_eq!(
        (drawings(&at_60), drawings(&at_30)),
        (12, 12),
        "a second at either rate shows twelve drawings"
    );
    // A hitstop holds it however long it lasts; its clock running again turns it on its next boundary, five sixtieths
    // on from the last.
    let held = shown(&mut world, 1.0);
    for _ in 0..12 {
        world.advance(&OwnerSteps { world: TICK, owners: &[(owner, 0.0)] });
        assert_eq!(shown(&mut world, 0.5), held, "a hitstop holds the drawing and the particle");
    }
    let mut after = vec![held];
    for _ in 0..5 {
        world.advance(&ALL_RUN);
        after.push(shown(&mut world, 1.0));
    }
    let turned: Vec<bool> = after.windows(2).map(|pair| look(&pair[0]) != look(&pair[1])).collect();
    assert_eq!(turned.iter().filter(|&&turned| turned).count(), 1, "{turned:?}");
}

/// M6 N8b: a world writes each live stateless emitter of each effect into the frame, its emitter once in the
/// frame's table however many play it, on its owner's clock, at its effect's place and with its stop, a seed of its
/// own; past the budget's instances the effects that started last write none, counted; and a CPU emitter beside
/// them writes as it did.
#[test]
fn a_world_writes_its_stateless_instances_into_the_frame() {
    let motes = |name: &str| EmitterDesc {
        sim: Sim::Stateless,
        source: Source::Box([2.0, 1.0, 2.0]),
        ..dots(name, Spawn::Rate { per_second: 40.0, duration: 0.0 })
    };
    let effect = |name: &str, emitters| Effect {
        name: name.to_owned(),
        emitters,
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    };
    let library = vec![
        effect("motes", vec![motes("near"), motes("far")]),
        effect("sparks", vec![dots("sparks", Spawn::Burst { count: 3 })]),
    ];
    let budget = VfxBudget { max_stateless: 5, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(library, budget);
    let at = |x: f32| Placement::at(Vec3::new(x, 0.0, 0.0));
    let first = world.spawn(EffectId(0), OwnerId(1), at(1.0)).expect("spawned");
    world.spawn(EffectId(1), OwnerId::WORLD, at(0.0)).expect("spawned");
    for _ in 0..30 {
        world.advance(&ALL_RUN);
    }
    world.spawn(EffectId(0), OwnerId::WORLD, at(2.0)).expect("spawned");
    world.spawn(EffectId(0), OwnerId::WORLD, at(3.0)).expect("spawned");
    world.advance(&ALL_RUN);
    world.stop(first);
    world.set_wrap_center(Vec3::new(0.0, 1.7, 5.0));
    let frame = frame_of(&mut world);
    // Two emitters, each once in the table; five instances of the three effects' six, the last started's left out.
    assert_eq!(frame.stateless_emitters.len(), 2);
    assert_eq!(frame.stateless.len(), 5);
    assert_eq!(frame.stats.stateless, 5);
    assert_eq!(world.stats().dropped_stateless, 1);
    assert_eq!(frame.owners.stateless.len(), 5);
    let emitters: Vec<u32> = frame.stateless.iter().map(|instance| instance.emitter()).collect();
    assert_eq!(emitters, [0, 1, 0, 1, 0], "each names its emitter's place in the table");
    // The first effect's: 31 ticks on its owner's clock, stopped, at its place.
    let oldest = &frame.stateless[0];
    assert!((oldest.age() - 31.0 * TICK).abs() < 1e-4, "{}", oldest.age());
    assert_eq!(oldest.position(), Vec3::new(1.0, 0.0, 0.0));
    assert_eq!(oldest.wrap_center(), Vec3::new(0.0, 1.7, 5.0));
    let seeds: std::collections::BTreeSet<u32> =
        frame.stateless.iter().map(|instance| instance.seed()).collect();
    assert_eq!(seeds.len(), 5, "a seed each");
    assert_eq!(frame.sprites.len(), 3, "the CPU's sparks as before");
}

#[test]
fn ending_a_play_frees_all_its_layers_and_invalidates_the_handle() {
    let mut mixed = endless_motes();
    mixed.trail = trail(48).trail;
    mixed.emitters.push(dots("dots", Spawn::Burst { count: 2 }));
    let budget = VfxBudget { max_effects: 1, max_trails: 1, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(vec![mixed], budget);
    let play = |world: &mut VfxWorld| world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    let handle = play(&mut world);
    for _ in 0..5 {
        world.advance(&ALL_RUN);
        world.sample_trail(handle, Vec3::ZERO, Vec3::Y, 0.0);
    }
    world.stop(handle);
    assert!(!frame_of(&mut world).stateless.is_empty());
    world.end(handle);
    assert!(!world.is_playing(handle));
    assert_eq!(world.stats().particles, 0);
    assert!(frame_of(&mut world).stateless.is_empty());
    let next = play(&mut world);
    world.end(handle);
    world.advance(&ALL_RUN);
    assert!(world.is_playing(next));
    assert_eq!(world.stats().dropped_trails, 0);
    assert_eq!(world.stats().particles, 2);
}

#[test]
fn world_aged_motes_stop_on_the_same_clock_they_draw_on() {
    let effect = endless_motes();
    let emitter = effect.emitters[0].stateless().unwrap();
    let budget = VfxBudget { max_effects: 1, ..VfxBudget::WORLD_DESKTOP_HIGH };
    let mut world = world_of(vec![effect], budget);
    world.advance(&OwnerSteps { world: 1200.0, owners: &[] });
    let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    world.set_world_aged(handle);
    world.advance(&OwnerSteps { world: 2400.0, owners: &[] });
    for tick in 1..=600 {
        world.advance(&ALL_RUN);
        if tick == 300 || tick == 600 {
            world.stop(handle);
            let clock = 3600.0 + f64::from(tick) * f64::from(TICK);
            let (_, stop) = emitter.wrapped_age(clock, Some(clock));
            let instance = frame_of(&mut world).stateless[0];
            assert_eq!(instance, instance.stopped_at(stop.unwrap()));
            if tick == 300 {
                assert!(world.resume(handle));
            }
        }
    }
    world.advance(&OwnerSteps { world: 1.1, owners: &[] });
    assert!(!world.is_playing(handle));
}

#[test]
fn a_finite_rate_owes_its_whole_births_across_tick_rates_and_drops() {
    for (per_second, duration, expected) in [(5.0, 0.2, 1), (4.0, 1.0, 4), (9.9, 0.2, 1)] {
        let mut effect = burst(1);
        effect.emitters[0].spawn = Spawn::Rate { per_second, duration };
        effect.emitters[0].delay = 0.125;
        effect.emitters[0].lifetime = (3.0, 3.0);
        for max_particles in [0, 8] {
            for step in [1.0 / 30.0, TICK, TICK * 0.5, 0.13] {
                let budget = VfxBudget { max_particles, ..VfxBudget::DESKTOP_LOW };
                let mut world = world_of(vec![effect.clone()], budget);
                world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
                for _ in 0..(1.5 / step) as u32 {
                    world.advance(&OwnerSteps { world: step, owners: &[] });
                }
                let stats = world.stats();
                assert_eq!(u64::from(stats.particles) + stats.dropped_particles, expected);
            }
        }
    }
}

#[test]
fn a_stateless_burst_releases_its_place_after_one_life() {
    for delay in [0.0, 0.5] {
        let mut effect = burst(1);
        effect.emitters[0].sim = Sim::Stateless;
        effect.emitters[0].delay = delay;
        let mut world = world_of(vec![effect], VfxBudget { max_effects: 1, ..VfxBudget::DESKTOP_LOW });
        let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        world.advance(&ALL_RUN);
        assert!(!world.has_room());
        if delay > 0.0 {
            world.stop(handle);
            world.advance(&ALL_RUN);
        } else {
            world.advance(&OwnerSteps { world: 1.0, owners: &[] });
        }
        assert!(world.has_room());
        assert!(frame_of(&mut world).stateless.is_empty());
    }
}

#[test]
fn blades_reserve_whole_stretches_in_start_order_and_draw_in_slot_order() {
    for room in [4, 5, 9, 10] {
        let budget = VfxBudget { max_ribbon_points: room, trail_subdivisions: 4, ..VfxBudget::DESKTOP_LOW };
        let mut world = world_of(vec![trail(32)], budget);
        let play = |world: &mut VfxWorld| world.spawn(EffectId(0), OwnerId(1), Placement::default()).unwrap();
        let retired = play(&mut world);
        let first = play(&mut world);
        world.end(retired);
        let second = play(&mut world);
        for x in [0.0, 1.0] {
            world.advance(&ALL_RUN);
            for (handle, z) in [(first, 1.0), (second, 2.0)] {
                world.sample_trail(handle, Vec3::new(x, 0.0, z), Vec3::new(x, 1.0, z), 0.0);
            }
        }
        let frame = frame_of(&mut world);
        let drawn = (room as usize / 5) * 5;
        assert_eq!(frame.ribbon_points.len(), drawn);
        assert_eq!(frame.stats.dropped_ribbon_points, (10 - drawn) as u64);
        // With room for both, the second blade occupies the lower slot but has the later owner index.
        for (index, point) in frame.ribbon_points.iter().enumerate() {
            let second = drawn == 10 && index < 5;
            assert_eq!(point.base.z, if second { 2.0 } else { 1.0 });
            assert_eq!(frame.owners.ribbon_points[index], u16::from(second));
        }
    }
}

#[test]
fn a_new_stateless_mark_cycle_rebuilds_the_table() {
    let mut world = world_of(vec![endless_motes()], VfxBudget::DESKTOP_HIGH);
    world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    world.advance(&ALL_RUN);
    world.wrap_stateless_mark();
    let first = frame_of(&mut world);
    assert!(!first.stateless_emitters.is_empty());
    world.wrap_stateless_mark();
    assert_eq!(frame_of(&mut world).stateless_emitters, first.stateless_emitters);
}

#[test]
fn appended_effect_owners_never_wrap_into_the_first_world() {
    let mut world = world_of(vec![burst(1)], VfxBudget::DESKTOP_HIGH);
    for _ in 0..2 {
        world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    }
    world.advance(&ALL_RUN);
    let mut frame = VfxFrame::default();
    frame.effects.resize(65535, sapphire_look::VfxBound::EMPTY);
    world.append_frame(&mut frame, 1.0);
    assert!(frame.sprites.is_empty());
    assert_eq!(frame.appended_from, None);
    assert_eq!(frame.effects.len(), 65535);
    frame.effects.pop();
    world.append_frame(&mut frame, 1.0);
    assert_eq!(frame.appended_from, Some(65534));
    assert_eq!(frame.owners.sprites, [65534, 65535]);
}

/// An effect that has played for days still ages by each step: a trail stopped then plays out as at any time, where a
/// clock that summed steps in 32 bits would stand still, and the strip with it.
#[test]
fn an_effect_days_old_still_ages() {
    let mut world = world_of(vec![trail(48)], VfxBudget::DESKTOP_HIGH);
    let handle = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    // Six days: past them, 32 bits hold no sixtieth of a second.
    world.advance(&OwnerSteps { world: 524_288.0, owners: &[] });
    for tick in 0..30 {
        world.advance(&ALL_RUN);
        let x = tick as f32 * 0.1;
        world.sample_trail(handle, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
    }
    assert!(!frame_of(&mut world).ribbon_points.is_empty());
    world.stop(handle);
    for _ in 0..60 {
        world.advance(&ALL_RUN);
    }
    assert!(!world.is_playing(handle), "a trail of half a second, a second after it stopped");
}
