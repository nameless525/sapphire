//! A tallied ray (M6 U6) walks as `cast_ray` does and counts into its caller's tally, never the world's:
//! the stage's occlusion rays between fixed steps leave the simulation's per-step stats as they were.

mod common;

use common::{Rng, world};
use glam::Vec3;
use sapphire_physics::{Group, GroupMask, PhysicsStats, QueryFilter, RayTally};

/// Rays from about the scene's middle, every way, long and short: over boxes, spheres, capsules, the
/// walls, the mesh patch and the characters' capsules and hurtboxes, with a zero direction among them.
fn rays(count: usize) -> Vec<(Vec3, Vec3, f32)> {
    let mut rng = Rng(0x0cc1_0de5);
    (0..count)
        .map(|i| {
            let origin = Vec3::new(rng.range(-20.0, 20.0), rng.range(0.2, 3.0), rng.range(-20.0, 20.0));
            let direction = if i.is_multiple_of(97) {
                Vec3::ZERO
            } else {
                Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.4, 0.4), rng.range(-1.0, 1.0))
            };
            (origin, direction, rng.range(0.5, 60.0))
        })
        .collect()
}

const FILTERS: [QueryFilter; 3] = [
    QueryFilter::new(GroupMask::ALL),
    QueryFilter::new(Group::World.mask()).excluding_groups(GroupMask::ALL),
    QueryFilter::new(Group::Hurtbox.mask()),
];

#[test]
fn a_tallied_ray_hits_what_cast_ray_hits_and_counts_what_it_counts() {
    let world = world();
    world.take_stats();
    let mut tally = RayTally::default();
    let mut hits = 0;
    for (origin, direction, reach) in rays(1_000) {
        for filter in &FILTERS {
            let counted = world.cast_ray(origin, direction, reach, filter);
            let tallied = world.cast_ray_tallied(origin, direction, reach, filter, &mut tally);
            assert_eq!(counted, tallied, "a ray from {origin} along {direction} within {reach}");
            hits += usize::from(tallied.is_some());
        }
    }
    assert!(hits > 1_000, "the rays reach things: {hits} of 3,000 hit");
    let stats = world.take_stats();
    assert_eq!(stats.ray_casts, tally.rays);
    assert_eq!(stats.narrow_tests, tally.narrow_tests);
}

#[test]
fn a_thousand_tallied_rays_leave_the_worlds_stats_unchanged() {
    let world = world();
    world.take_stats();
    let mut tally = RayTally::default();
    for (origin, direction, reach) in rays(1_000) {
        world.cast_ray_tallied(origin, direction, reach, &FILTERS[1], &mut tally);
    }
    let after = world.take_stats();
    assert_eq!(
        after,
        PhysicsStats { statics: after.statics, bodies: after.bodies, ..PhysicsStats::default() }
    );
    assert_eq!(tally.rays, 1_000);
    assert!(tally.narrow_tests > 0);
}

/// Queries run through `uncounted_for_presentation` (M6 A20) find what they would otherwise and leave the
/// stats as they were, what was counted before them included.
#[test]
fn uncounted_queries_leave_the_worlds_stats_as_they_were() {
    let world = world();
    world.take_stats();
    for (origin, direction, reach) in rays(10) {
        world.cast_ray(origin, direction, reach, &FILTERS[0]);
    }
    let before = world.take_stats();
    for (origin, direction, reach) in rays(10) {
        world.cast_ray(origin, direction, reach, &FILTERS[0]);
    }
    let hits = world.uncounted_for_presentation(|world| {
        rays(1_000)
            .into_iter()
            .map(|(origin, direction, reach)| world.cast_ray(origin, direction, reach, &FILTERS[0]))
            .collect::<Vec<_>>()
    });
    let counted: Vec<_> = rays(1_000)
        .into_iter()
        .map(|(origin, direction, reach)| world.cast_ray(origin, direction, reach, &FILTERS[0]))
        .collect();
    assert_eq!(hits, counted, "the same hits, counted or not");
    world.take_stats();
    for (origin, direction, reach) in rays(10) {
        world.cast_ray(origin, direction, reach, &FILTERS[0]);
    }
    world.uncounted_for_presentation(|world| {
        for (origin, direction, reach) in rays(1_000) {
            world.cast_ray(origin, direction, reach, &FILTERS[0]);
        }
    });
    assert_eq!(world.take_stats(), before, "only the ten counted rays");
}

/// Queries that unwind out of `uncounted_for_presentation` leave the stats as they were too: its guard puts
/// them back on the way out, as a `dev` build's or a test's caught panic would leave them.
#[test]
fn uncounted_queries_that_panic_leave_the_worlds_stats_as_they_were() {
    let world = world();
    world.take_stats();
    for (origin, direction, reach) in rays(10) {
        world.cast_ray(origin, direction, reach, &FILTERS[0]);
    }
    let before = world.take_stats();
    for (origin, direction, reach) in rays(10) {
        world.cast_ray(origin, direction, reach, &FILTERS[0]);
    }
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        world.uncounted_for_presentation(|world| {
            for (origin, direction, reach) in rays(1_000) {
                world.cast_ray(origin, direction, reach, &FILTERS[0]);
            }
            panic!("a query panics after its casts");
        })
    }));
    assert!(unwound.is_err(), "it panicked");
    assert_eq!(world.take_stats(), before, "only the ten counted rays");
}
