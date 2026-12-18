//! Mesh particles (M6 N7): each a generated shape sized and turned as its emitter says, from random numbers of its
//! own, under the frame's cap, the effects that started first first.

use super::*;
use crate::{MeshAlign, MeshShape, VfxLevels};

/// A burst of `count` shards, flung from the effect at 1 to 3 m/s across a wide cone.
fn shards(count: u32, align: MeshAlign) -> EmitterDesc {
    EmitterDesc {
        motion: Motion { speed: (1.0, 3.0), spread: 60.0, ..Motion::default() },
        size_scale: (0.5, 1.5),
        render: Render::Mesh { shape: MeshShape::Shard, spin: (2.0, 6.0), align },
        ..dots("shards", Spawn::Burst { count })
    }
}

/// Sparks across a wide cone, each quad turning from an angle of its own: every number they draw shows.
fn sparks() -> EmitterDesc {
    EmitterDesc {
        motion: Motion { speed: (1.0, 4.0), spread: 80.0, ..Motion::default() },
        facing: Facing::Camera { spin: (-6.0, 6.0) },
        size_scale: (0.5, 1.5),
        lifetime: (0.6, 1.4),
        ..dots("sparks", Spawn::Rate { per_second: 30.0, duration: 0.0 })
    }
}

fn effect(name: &str, emitters: Vec<EmitterDesc>) -> Effect {
    Effect {
        name: name.to_owned(),
        emitters,
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

/// The frame after `ticks` steps of the world.
fn after(world: &mut VfxWorld, ticks: u32) -> VfxFrame {
    for _ in 0..ticks {
        world.advance(&ALL_RUN);
    }
    frame_of(world)
}

/// Adding a mesh emitter to an effect, before its sparks or after them, moves no spark of its own or of any effect
/// spawned after it: its particles draw from streams of their own, keyed as their events' are.
#[test]
fn a_mesh_emitter_moves_no_other_particle() {
    let play = |effects: Vec<Effect>| {
        let mut world = world_of(effects, VfxBudget::DESKTOP_HIGH);
        for (index, x) in [0.0, 3.0, 6.0].into_iter().enumerate() {
            world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::new(x, 0.0, 0.0))).expect("spawned");
            if index == 1 {
                world.spawn(EffectId(1), OwnerId(1), Placement::at(Vec3::new(x, 0.0, 4.0))).expect("spawned");
            }
        }
        after(&mut world, 30)
    };
    let others = effect("others", vec![sparks()]);
    let without = play(vec![effect("effect", vec![sparks()]), others.clone()]);
    assert!(without.sprites.len() > 40 && without.mesh_particles.is_empty());
    for emitters in
        [vec![shards(12, MeshAlign::Tumble), sparks()], vec![sparks(), shards(12, MeshAlign::Tumble)]]
    {
        let with = play(vec![effect("effect", emitters), others.clone()]);
        assert_eq!(with.sprites, without.sprites, "every spark where it was");
        assert_eq!(with.mesh_particles.len(), 36, "three effects' shards");
        assert_eq!((with.stats.mesh_particles, with.stats.dropped_mesh_particles), (36, 0));
    }
}

/// A mesh particle draws its shape at twice its size (as wide as its quad would be), in its colour, its banded flag
/// its emitter's light; one tumbling turns about an axis of its own at its spin, from a start of its own, and one
/// aligned to its velocity points its +Y the way it flies.
#[test]
fn a_mesh_particle_is_its_shape_sized_and_turned() {
    let mut tumbling = shards(8, MeshAlign::Tumble);
    tumbling.render = Render::Mesh { shape: MeshShape::Chip, spin: (3.0, 3.0), align: MeshAlign::Tumble };
    tumbling.light = Light::Banded;
    let mut flying = shards(8, MeshAlign::Velocity);
    flying.motion = Motion { speed: (2.0, 2.0), direction: [1.0, 0.0, 0.0], ..Motion::default() };
    flying.size_scale = (1.0, 1.0);
    let effects = vec![effect("tumbling", vec![tumbling]), effect("flying", vec![flying])];
    let mut world = world_of(effects, VfxBudget::DESKTOP_HIGH);
    world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::ZERO)).expect("spawned");
    world.spawn(EffectId(1), OwnerId(1), Placement::at(Vec3::new(0.0, 0.0, 5.0))).expect("spawned");
    let first = after(&mut world, 1);
    let second = after(&mut world, 1);
    assert_eq!(second.mesh_particles.len(), 16);
    for (before, now) in first.mesh_particles.iter().zip(&second.mesh_particles) {
        assert!(now.rotation.is_normalized() && now.alpha > 0.9);
        if now.shape == sapphire_look::VfxMeshShape::Chip {
            assert!(now.banded);
            // Turned 3 rad/s for a tick about its own axis.
            let (_, angle) = (now.rotation * before.rotation.inverse()).to_axis_angle();
            let angle = if angle > std::f32::consts::PI { std::f32::consts::TAU - angle } else { angle };
            assert!((angle - 3.0 * TICK).abs() < 1e-3, "{angle}");
            assert!((0.1..=0.3).contains(&now.scale), "twice 0.1 × 0.5 to 1.5: {}", now.scale);
        } else {
            assert_eq!(now.shape, sapphire_look::VfxMeshShape::Shard);
            assert!(!now.banded && (now.scale - 0.2).abs() < 1e-6, "{}", now.scale);
            assert!((now.rotation * Vec3::Y).distance(Vec3::X) < 1e-4, "points the way it flies");
        }
    }
    let starts: Vec<Quat> = second.mesh_particles[..8].iter().map(|particle| particle.rotation).collect();
    for (index, a) in starts.iter().enumerate() {
        assert!(starts[index + 1..].iter().all(|b| a.dot(*b).abs() < 0.9999), "each from a turn of its own");
    }
}

/// Past the budget's cap the effects that started first draw all theirs, admitted by the most they keep alive, and
/// one that doesn't fit draws none for its life, counted once a frame each, so no effect draws a part or flickers; a
/// later one that fits is admitted, and the frame holds them in the order their effects started. A stopped effect's
/// (M6 N10) draw none and take no room until it's drawn.
#[test]
fn the_cap_keeps_the_first_effects_mesh_particles_and_counts_the_rest() {
    let budget = VfxBudget { max_mesh_particles: 20, ..VfxBudget::DESKTOP_HIGH };
    let short = EmitterDesc { lifetime: (0.05, 0.05), ..shards(10, MeshAlign::Tumble) };
    let effects = vec![effect("short", vec![short]), effect("long", vec![shards(10, MeshAlign::Tumble)])];
    let mut world = world_of(effects, budget);
    for (effect, x) in [(0, 0.0), (1, 10.0), (1, 20.0)] {
        world.spawn(EffectId(effect), OwnerId(1), Placement::at(Vec3::new(x, 0.0, 0.0))).expect("spawned");
    }
    let frame = after(&mut world, 1);
    assert_eq!((frame.stats.mesh_particles, frame.stats.dropped_mesh_particles), (20, 10));
    assert!(frame.mesh_particles.iter().all(|particle| particle.position.x < 15.0), "the first two effects'");
    let frame = after(&mut world, 1);
    assert_eq!(frame.stats.dropped_mesh_particles, 20, "counted again each frame");
    assert_eq!(world.stats().particles, 30, "they live on");
    // The short effect's shards end after three ticks, and the last, refused at its start, still draws none.
    let frame = after(&mut world, 2);
    assert_eq!((frame.mesh_particles.len(), world.stats().particles), (10, 20));
    assert!(frame.mesh_particles.iter().all(|particle| (5.0..15.0).contains(&particle.position.x)));

    // An effect past what's left draws none, and a later one that fits draws, after the first, in start order.
    let tight = VfxBudget { max_mesh_particles: 18, ..budget };
    let effects = vec![
        effect("ten", vec![shards(10, MeshAlign::Tumble)]),
        effect("few", vec![shards(4, MeshAlign::Tumble)]),
    ];
    let mut world = world_of(effects, tight);
    for (effect, x) in [(1, -20.0), (0, 0.0), (0, 10.0), (1, 20.0)] {
        world.spawn(EffectId(effect), OwnerId(1), Placement::at(Vec3::new(x, 0.0, 0.0))).expect("spawned");
    }
    let frame = after(&mut world, 1);
    assert_eq!(
        (frame.stats.mesh_particles, frame.stats.dropped_mesh_particles),
        (18, 10),
        "4, 10 and 4 drawn"
    );
    let xs: Vec<f32> = frame.mesh_particles.iter().map(|particle| particle.position.x).collect();
    let near = |x: f32, at: f32| (at - 5.0..at + 5.0).contains(&x);
    assert!(
        xs[..4].iter().all(|&x| near(x, -20.0))
            && xs[4..14].iter().all(|&x| near(x, 0.0))
            && xs[14..].iter().all(|&x| near(x, 20.0)),
        "{xs:?}"
    );
    assert!(frame.owners.mesh_particles.is_sorted(), "in the order their effects started");

    // Stopped far from the eye: the near effects draw whole, the far one none, uncounted.
    let levels = VfxLevels { thin: 30.0, stop: 40.0, ..budget.levels };
    let effects = vec![effect("long", vec![shards(10, MeshAlign::Tumble)])];
    let mut world = world_of(effects, VfxBudget { levels, ..budget });
    world.set_eye(Some(Vec3::ZERO));
    for at in [Vec3::new(0.0, 0.0, 100.0), Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0)] {
        world.spawn(EffectId(0), OwnerId(1), Placement::at(at)).expect("spawned");
    }
    let frame = after(&mut world, 1);
    assert_eq!((frame.stats.mesh_particles, frame.stats.dropped_mesh_particles), (20, 0));
    assert!(frame.mesh_particles.iter().all(|particle| particle.position.z < 50.0));
}

/// An effect is admitted by the most its mesh emitters keep alive, not by how many are alive yet (M6 N7): a stream
/// of shards that keeps eleven alive holds eleven of the cap from its first frame, so a burst of four started after
/// it draws none for its life, though the stream has only begun.
#[test]
fn an_effect_is_admitted_by_the_most_it_keeps_alive() {
    let budget = VfxBudget { max_mesh_particles: 12, ..VfxBudget::DESKTOP_HIGH };
    let stream = EmitterDesc {
        spawn: Spawn::Rate { per_second: 36.0, duration: 0.0 },
        lifetime: (0.25, 0.25),
        ..shards(0, MeshAlign::Tumble)
    };
    assert_eq!(stream.most_alive(), Some(11));
    let effects = vec![effect("stream", vec![stream]), effect("few", vec![shards(4, MeshAlign::Tumble)])];
    let mut world = world_of(effects, budget);
    world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::ZERO)).expect("spawned");
    world.spawn(EffectId(1), OwnerId(1), Placement::at(Vec3::new(20.0, 0.0, 0.0))).expect("spawned");
    let mut dropped = 0;
    for _ in 0..12 {
        let frame = after(&mut world, 1);
        assert!(frame.stats.mesh_particles <= 11, "{}", frame.stats.mesh_particles);
        assert!(frame.mesh_particles.iter().all(|particle| particle.position.x < 10.0), "the stream's alone");
        assert_eq!(frame.stats.dropped_mesh_particles - dropped, 4, "the burst's, counted each frame");
        dropped = frame.stats.dropped_mesh_particles;
    }
}

/// The most a mesh emitter keeps alive bounds it on fixed-tick steps (M6 N7). Births land at the ends of steps, so
/// these keep more alive than a bound a step short allowed (24, 24 and 23): a pulse whose first gap is short of its
/// interval, a pulse whose life ends a step after the next, and a rate of five a step. A pulse every 17 ticks living
/// 50 keeps four bursts alive, where its quotient floored in f32's rounding allowed three (36), and six every 4.75 s
/// living 33.233 s keep eight for a step, f32's drift past what a margin of 1e-6 allowed (seven, 42). Each, played
/// alone under its bound as the cap to past its steady state, keeps more than that, never more than its bound, and
/// draws whole.
#[test]
fn a_mesh_emitter_never_keeps_more_alive_than_its_bound() {
    let pulse = |count, interval, life| EmitterDesc {
        spawn: Spawn::Repeat { count, interval, times: 0 },
        lifetime: (life, life),
        ..shards(0, MeshAlign::Tumble)
    };
    let rate = EmitterDesc { spawn: Spawn::Rate { per_second: 300.0, duration: 0.0 }, ..pulse(1, 1.0, 0.07) };
    let edge = pulse(12, 17.0 / 60.0, 50.0 / 60.0);
    let drift = pulse(6, 4.75, 33.233);
    let cases = [
        (pulse(24, 0.5, 0.49), 24, 180),
        (pulse(24, 0.21, 0.205), 24, 180),
        (rate, 23, 180),
        (edge, 36, 180),
        (drift, 42, 2100),
    ];
    for (desc, short, steps) in cases {
        let bound = desc.most_alive().expect("counted");
        let cap = u32::try_from(bound).expect("small");
        let budget = VfxBudget { max_mesh_particles: cap, ..VfxBudget::DESKTOP_HIGH };
        let mut world = world_of(vec![effect("pulse", vec![desc.clone()])], budget);
        world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::ZERO)).expect("spawned");
        let mut most = 0;
        for _ in 0..steps {
            let frame = after(&mut world, 1);
            assert_eq!(frame.stats.dropped_mesh_particles, 0, "{:?}: admitted, drawn whole", desc.spawn);
            most = most.max(frame.stats.mesh_particles);
        }
        assert!(
            u64::from(most) <= bound && most > short,
            "{:?}: {most} alive at most, bound {bound}",
            desc.spawn
        );
    }
}

/// An admitted effect's room (M6 N7) is held while it lives, stopped by its distance (M6 N10) too, and given back
/// when it ends: a later effect that didn't fit beside it is admitted at its first frame after.
#[test]
fn an_admitted_effects_room_is_held_while_it_lives_and_given_back_when_it_ends() {
    let budget = VfxBudget { max_mesh_particles: 10, ..VfxBudget::DESKTOP_HIGH };
    let short = EmitterDesc { lifetime: (0.05, 0.05), ..shards(10, MeshAlign::Tumble) };
    let effects = vec![effect("short", vec![short]), effect("long", vec![shards(10, MeshAlign::Tumble)])];

    // Given back: the short effect's ten end after three ticks, and a long one spawned then draws.
    let mut world = world_of(effects.clone(), budget);
    world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::ZERO)).expect("spawned");
    world.spawn(EffectId(1), OwnerId(1), Placement::at(Vec3::new(20.0, 0.0, 0.0))).expect("spawned");
    assert_eq!(after(&mut world, 1).stats.mesh_particles, 10);
    let frame = after(&mut world, 3);
    assert_eq!(frame.stats.mesh_particles, 0, "the refused one still draws none");
    world.spawn(EffectId(1), OwnerId(1), Placement::at(Vec3::new(-20.0, 0.0, 0.0))).expect("spawned");
    let frame = after(&mut world, 1);
    assert_eq!(frame.stats.mesh_particles, 10, "the room the short one held is free");
    assert!(frame.mesh_particles.iter().all(|particle| particle.position.x < -15.0));

    // Held while stopped: an admitted effect taken past the stopping distance draws none, and one started then
    // doesn't fit beside it.
    let levels = VfxLevels { thin: 30.0, stop: 40.0, ..budget.levels };
    let mut world = world_of(effects, VfxBudget { levels, ..budget });
    world.set_eye(Some(Vec3::ZERO));
    let first = world.spawn(EffectId(1), OwnerId(1), Placement::at(Vec3::ZERO)).expect("spawned");
    assert_eq!(after(&mut world, 1).stats.mesh_particles, 10);
    world.set_eye(Some(Vec3::new(0.0, 0.0, 500.0)));
    world.spawn(EffectId(1), OwnerId(1), Placement::at(Vec3::new(0.0, 0.0, 500.0))).expect("spawned");
    for _ in 0..3 {
        let frame = after(&mut world, 1);
        assert_eq!(
            (frame.stats.mesh_particles, frame.mesh_particles.len()),
            (0, 0),
            "{first:?} keeps its room"
        );
    }
}

/// The step the bounds on particles alive assume is the simulation's fixed tick (M6 N7).
#[test]
fn the_bounds_step_is_the_fixed_tick() {
    assert!((crate::document::BOUND_STEP - f64::from(sapphire_time::TICK_SECONDS)).abs() < 1e-8);
}

#[test]
fn immediate_end_frees_mesh_admission_before_the_next_tick() {
    let budget = VfxBudget { max_effects: 2, max_mesh_particles: 1, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(vec![effect("chip", vec![shards(1, MeshAlign::Tumble)])], budget);
    let play = |world: &mut VfxWorld| world.spawn(EffectId(0), OwnerId(1), Placement::default()).unwrap();
    let first = play(&mut world);
    assert_eq!(after(&mut world, 1).mesh_particles.len(), 1);
    world.end(first);
    play(&mut world);
    assert!(frame_of(&mut world).mesh_particles.is_empty());
    assert_eq!(after(&mut world, 1).mesh_particles.len(), 1);
}
