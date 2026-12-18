//! Ribbons and beams (M6 N6): an emitter's particles joined in the order they were born, a beam's points a pure
//! function of its clock and seed, and both under the ribbon points' cap.

use glam::Vec3;
use sapphire_look::{VfxFrame, VfxRibbonPoint};

use super::{ALL_RUN, TICK, dots, frame_of, trail, world_of};
use crate::curve::Curve;
use crate::world::strip::beam_point;
use crate::{
    BeamEnd, Effect, EffectId, EffectLibrary, EmitterDesc, Light, Motion, OwnerId, OwnerSteps, Placement,
    Render, RibbonUv, Spawn, Stepping, VfxBudget, VfxWorld,
};

/// An effect of one emitter drawing as `render`: a rate of 30 a second, each particle flying along +X at 1 m/s for
/// half a second.
fn strip(render: Render) -> Effect {
    let emitter = EmitterDesc {
        spawn: Spawn::Rate { per_second: 30.0, duration: 0.0 },
        lifetime: (0.5, 0.5),
        motion: Motion { speed: (1.0, 1.0), direction: [1.0, 0.0, 0.0], ..Motion::default() },
        size: Curve(vec![(0.0, 0.1), (1.0, 0.05)]),
        render,
        ..dots("stream", Spawn::Burst { count: 1 })
    };
    Effect {
        name: "strip".to_owned(),
        emitters: vec![emitter],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

fn ribbon(uv: RibbonUv) -> Render {
    Render::Ribbon { width: Curve(vec![(0.0, 1.0)]), uv }
}

/// A beam of `segments` to `to`, every particle a strike, struck four times a second.
fn beam(to: BeamEnd, segments: u32, jitter: f32) -> Effect {
    let mut effect = strip(Render::Beam { to, segments, jitter });
    effect.name = "beam".to_owned();
    let emitter = &mut effect.emitters[0];
    emitter.spawn = Spawn::Repeat { count: 1, interval: 0.25, times: 0 };
    emitter.motion = Motion::default();
    effect
}

/// The ribbon joins the live particles of its emitter in the order they were born, its newest last, whatever order
/// the step keeps them in (a death's swap moves the last particle into its place), one strip an effect playing,
/// each ending; the dead are gone from it, and its particles draw no quad.
#[test]
fn a_ribbon_joins_its_particles_in_the_order_they_were_born_and_drops_the_dead() {
    let mut world = world_of(vec![strip(ribbon(RibbonUv::Segment))], VfxBudget::DESKTOP_HIGH);
    let at = [Vec3::ZERO, Vec3::new(0.0, 0.0, 5.0)];
    for place in at {
        world.spawn(EffectId(0), OwnerId(1), Placement::at(place)).expect("spawned");
    }
    for _ in 0..50 {
        world.advance(&ALL_RUN);
    }
    let frame = frame_of(&mut world);
    assert!(frame.sprites.is_empty(), "a strip's particles draw no quad");
    let live = world.stats().particles as usize;
    assert_eq!(frame.ribbon_points.len(), live);
    assert_eq!((frame.stats.strips, frame.stats.strip_points), (2, live as u32));
    assert_eq!(frame.stats.ribbons, 2);
    let mut strips = frame.ribbon_points.split_inclusive(|point| point.ends);
    for place in at {
        let points = strips.next().expect("a strip an effect");
        assert!(points.len() >= 13, "half a second at 30 a second: {}", points.len());
        // Oldest first, the farthest flown; the newest last, nearest its source. None has outlived its half second.
        for pair in points.windows(2) {
            assert!(pair[0].base.x > pair[1].base.x, "{points:?}");
        }
        assert!(points.iter().all(|point| (point.base - place).x <= 0.5 + 1e-4 && point.half_width > 0.0));
        assert!(points.iter().all(|point| point.base == point.tip && point.base.z == place.z));
    }
    assert!(strips.next().is_none());
}

/// Each `uv` reads the curves by what it says: `Segment` by each particle's age (the newest the youngest), `Stretch`
/// by the place along the strip (its head 0, its tail 1), `Tile` by the length from its head, again each tile.
#[test]
fn a_ribbons_uv_says_what_its_curves_are_read_by() {
    let widths = |uv| {
        let mut world = world_of(vec![strip(ribbon(uv))], VfxBudget::DESKTOP_HIGH);
        world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
        for _ in 0..50 {
            world.advance(&ALL_RUN);
        }
        let frame = frame_of(&mut world);
        frame.ribbon_points.iter().map(|point| (point.base.x, point.half_width)).collect::<Vec<_>>()
    };
    // The size curve runs 0.1 to 0.05 over a life of 0.5 s, flying 1 m/s: by age, by its share of the strip, by the
    // length from the head over a tile of 0.27 m.
    for (x, half) in widths(RibbonUv::Segment) {
        assert!((half - (0.1 - 0.05 * x / 0.5)).abs() < 2e-3, "{x}: {half}");
    }
    let stretched = widths(RibbonUv::Stretch);
    assert!((stretched[0].1 - 0.05).abs() < 1e-6 && (stretched.last().expect("a head").1 - 0.1).abs() < 1e-6);
    let head = stretched.last().expect("a head").0;
    for (x, half) in widths(RibbonUv::Tile(0.27)) {
        let t = ((x - head) / 0.27).fract();
        assert!((half - (0.1 - 0.05 * t)).abs() < 1e-4, "{x}: {half} against {t}");
    }
}

/// A beam's points are a pure function of its ends, its clock and its seed: the same arguments give the same bits,
/// its ends are exact, every point lies within `jitter` of the line across it, and another clock or seed moves it.
#[test]
fn a_beams_points_are_a_pure_function_of_its_clock_and_seed() {
    let ends = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(4.0, 1.5, -2.0));
    let points = |seed: Vec3, clock: f32| {
        (0..=16).map(|index| beam_point(ends, index, 16, 0.3, (seed, clock))).collect::<Vec<_>>()
    };
    let seed = Vec3::new(17.0, 230.5, 9.25);
    let one = points(seed, 0.1);
    assert_eq!(one.iter().map(|p| p.to_array().map(f32::to_bits)).collect::<Vec<_>>(), {
        points(seed, 0.1).iter().map(|p| p.to_array().map(f32::to_bits)).collect::<Vec<_>>()
    });
    assert_eq!((one[0], one[16]), ends);
    let line = (ends.1 - ends.0).normalize();
    for (index, point) in one.iter().enumerate() {
        let straight = ends.0.lerp(ends.1, index as f32 / 16.0);
        let off = *point - straight;
        assert!(off.length() <= 0.3 + 1e-5 && off.dot(line).abs() < 1e-4, "{index}: {off}");
    }
    assert!(
        one.iter()
            .any(|point| point.distance(ends.0) > 1e-3 && (*point - ends.0).cross(line).length() > 0.05)
    );
    assert_ne!(one, points(seed, 0.2), "another clock");
    assert_ne!(one, points(seed + Vec3::new(40.0, 0.0, 0.0), 0.1), "another seed");
    let straight = (0..=16).map(|index| beam_point(ends, index, 16, 0.0, (seed, 0.1)));
    for (index, point) in straight.enumerate() {
        assert!(point.distance(ends.0.lerp(ends.1, index as f32 / 16.0)) < 1e-5);
    }
}

/// A beam runs from each particle to its end: a local point follows its effect's placement, the owner's target is
/// where the placement says, and an effect with no target draws none. Two worlds from one seed draw the same beams.
#[test]
fn a_beam_runs_to_its_end_and_draws_none_without_a_target() {
    let local = Effect { name: "local".to_owned(), ..beam(BeamEnd::Local([0.0, 2.0, 0.0]), 8, 0.2) };
    let target = beam(BeamEnd::Target, 8, 0.2);
    let play = |placement: Placement| {
        let mut world = world_of(vec![local.clone(), target.clone()], VfxBudget::DESKTOP_HIGH);
        for effect in [EffectId(0), EffectId(1)] {
            world.spawn(effect, OwnerId(1), placement).expect("spawned");
        }
        for _ in 0..5 {
            world.advance(&ALL_RUN);
        }
        frame_of(&mut world)
    };
    let at = Vec3::new(1.0, 0.0, -1.0);
    let alone = play(Placement::at(at));
    assert_eq!((alone.ribbon_points.len(), alone.stats.strips), (9, 1), "no target, no second beam");
    assert_eq!(alone.ribbon_points[0].base, at);
    assert_eq!(alone.ribbon_points[8].base, at + Vec3::new(0.0, 2.0, 0.0));
    let aimed = Vec3::new(-3.0, 1.0, 2.0);
    let both = play(Placement::at(at).with_target(aimed));
    assert_eq!((both.ribbon_points.len(), both.stats.strips), (18, 2));
    assert_eq!(both.ribbon_points[17].base, aimed);
    assert!(both.ribbon_points.iter().filter(|point| point.ends).count() == 2);
    assert_eq!(
        play(Placement::at(at).with_target(aimed)).ribbon_points,
        both.ribbon_points,
        "one seed, one show"
    );
}

/// On twos (N5's `step`), a beam holds each drawing: two frames within one drawing draw the same points to the bit,
/// where a beam that isn't stepped writhes between them.
#[test]
fn a_stepped_beam_holds_its_drawing() {
    let frames = |step: Option<Stepping>| {
        let mut effect = beam(BeamEnd::Local([2.0, 0.0, 0.0]), 12, 0.3);
        effect.emitters[0].step = step;
        let mut world = world_of(vec![effect], VfxBudget::DESKTOP_HIGH);
        world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
        // Its clock at 4 and 5 ticks: 0.067 and 0.083 s, both before the second drawing of twos turns at 1/12 s.
        for _ in 0..4 {
            world.advance(&ALL_RUN);
        }
        let mut early = VfxFrame::default();
        world.write_frame(&mut early, 0.1);
        let mut late = VfxFrame::default();
        world.write_frame(&mut late, 0.9);
        (early.ribbon_points, late.ribbon_points)
    };
    let (early, late) = frames(Some(Stepping::Twos));
    assert_eq!(early.len(), 13);
    assert_eq!(early, late, "a drawing holds");
    let (early, late) = frames(None);
    assert_ne!(early, late, "unstepped, it writhes");
}

/// The strips share the frame's cap on ribbon points with the trails: a ribbon or a beam that doesn't fit whole draws
/// none (M6 W27, after M6 Z3's review), and what's left out is counted.
#[test]
fn strips_share_the_ribbon_cap_and_count_what_doesnt_fit() {
    let budget = VfxBudget { max_ribbon_points: 10, ..VfxBudget::DESKTOP_HIGH };
    let mut flash = beam(BeamEnd::Target, 16, 0.0);
    flash.emitters[0].lifetime = (0.2, 0.2);
    let mut world = world_of(vec![strip(ribbon(RibbonUv::Segment)), flash], budget);
    world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.spawn(EffectId(1), OwnerId(1), Placement::default().with_target(Vec3::Y)).expect("spawned");
    for _ in 0..50 {
        world.advance(&ALL_RUN);
    }
    let live = world.stats().particles as u64 - 1;
    let frame = frame_of(&mut world);
    assert!(frame.ribbon_points.is_empty(), "{}", frame.ribbon_points.len());
    assert_eq!(frame.stats.strips, 0, "neither the ribbon nor the beam fits whole");
    assert_eq!(frame.stats.dropped_ribbon_points, live + 17);
    // A trail before them takes its room first.
    let mut world = world_of(vec![trail(32), strip(ribbon(RibbonUv::Segment))], budget);
    let blade = world.spawn(EffectId(0), OwnerId(1), Placement::default()).expect("spawned");
    world.spawn(EffectId(1), OwnerId(1), Placement::default()).expect("spawned");
    for step in 0..50 {
        world.advance(&OwnerSteps { world: TICK, owners: &[] });
        let x = step as f32 * 0.01;
        world.sample_trail(blade, Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), 0.0);
    }
    let frame = frame_of(&mut world);
    assert!(frame.ribbon_points.len() <= 10);
    assert_eq!((frame.stats.ribbons, frame.stats.strips), (1, 0), "the trail fills the cap");
}

/// M6 N6b: banded light on a strip changes how it draws, never where: a ribbon and a beam in banded light write the
/// same points as their emissive twins to the bit over 600 steps, marked banded, and the sparks beside them the same
/// sprites; a library written before (version 4, before strips, so it has no strip to band) plays its sprites under
/// version 5 to the bit over the same 600 steps (each step of the first half second sampled, as its bursts live).
#[test]
fn a_banded_strip_moves_nothing_and_an_older_library_plays_as_before() {
    let effects = |light: Light| {
        let mut effects =
            vec![strip(ribbon(RibbonUv::Stretch)), beam(BeamEnd::Local([0.0, 2.0, 0.0]), 8, 0.2)];
        for effect in &mut effects {
            effect.emitters[0].light = light;
            let sparks = EmitterDesc {
                name: "sparks".to_owned(),
                render: Render::Sprite,
                light: Light::Emissive,
                ..effect.emitters[0].clone()
            };
            effect.emitters.push(sparks);
        }
        effects
    };
    let play = |library: EffectLibrary| {
        let mut world = VfxWorld::new(library, VfxBudget::DESKTOP_HIGH, 7);
        for index in 0..world.library().effects().len() {
            world.spawn(EffectId(index as u16), OwnerId::WORLD, Placement::default());
        }
        let mut frames = Vec::new();
        for step in 1..=600 {
            world.advance(&ALL_RUN);
            if step <= 30 || step % 60 == 0 {
                frames.push(frame_of(&mut world));
            }
        }
        frames
    };
    let emissive = play(EffectLibrary::new(effects(Light::Emissive)).expect("valid"));
    let banded = play(EffectLibrary::new(effects(Light::Banded)).expect("valid"));
    for (plain, banded) in emissive.iter().zip(&banded) {
        assert!(plain.ribbon_points.iter().all(|point| !point.banded));
        assert!(banded.ribbon_points.iter().all(|point| point.banded));
        let unmarked: Vec<_> =
            banded.ribbon_points.iter().map(|&point| VfxRibbonPoint { banded: false, ..point }).collect();
        assert_eq!(unmarked, plain.ribbon_points);
        assert_eq!(banded.sprites, plain.sprites);
    }
    assert!(
        emissive.iter().filter(|frame| frame.ribbon_points.len() > 10).count() >= 10,
        "its strips are compared"
    );
    let text = include_str!("../../testdata/v4.effects.ron");
    let four = play(EffectLibrary::from_ron(text).expect("version 4 reads"));
    let five = play(EffectLibrary::from_ron(&text.replacen("version: 4,", "version: 5,", 1)).expect("reads"));
    assert!(four.iter().any(|frame| !frame.sprites.is_empty()), "its sprites are compared");
    assert_eq!(four, five);
}

/// A filled ribbon cap (M6 W27, after M6 Z3's review): within a world the effects nearest the eye draw first, each
/// ribbon whole or not at all, so a far ribbon started first never takes a near one's room and none is cut short; and
/// combat's world, which writes first, keeps every point of its own whatever the world's after it hold.
#[test]
fn a_filled_ribbon_cap_keeps_combats_and_never_cuts_a_ribbon() {
    let lone = |at: Vec3| {
        let mut world = world_of(vec![strip(ribbon(RibbonUv::Segment))], VfxBudget::DESKTOP_HIGH);
        world.spawn(EffectId(0), OwnerId(1), Placement::at(at)).expect("spawned");
        for _ in 0..50 {
            world.advance(&ALL_RUN);
        }
        frame_of(&mut world).ribbon_points
    };
    let (far, near) = (Vec3::new(0.0, 0.0, 20.0), Vec3::new(0.0, 0.0, 2.0));
    let one = lone(near).len();
    assert!(one > 4, "{one}");
    // Room for one ribbon and a little: the far one, started first, is left out whole, the near one drawn whole.
    let budget = VfxBudget { max_ribbon_points: (one + one / 2) as u32, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(vec![strip(ribbon(RibbonUv::Segment))], budget);
    for at in [far, near] {
        world.spawn(EffectId(0), OwnerId(1), Placement::at(at)).expect("spawned");
    }
    for _ in 0..50 {
        world.advance(&ALL_RUN);
    }
    let frame = frame_of(&mut world);
    assert_eq!(frame.stats.strips, 1);
    assert_eq!(frame.ribbon_points, lone(near), "the near ribbon, whole");
    assert_eq!(frame.stats.dropped_ribbon_points, lone(far).len() as u64, "the far one, whole");
    // Combat's ribbon, then the world's past its cap: combat's points stand first and whole.
    let mut combat = world_of(vec![strip(ribbon(RibbonUv::Segment))], VfxBudget::DESKTOP_HIGH);
    combat.spawn(EffectId(0), OwnerId(1), Placement::at(far)).expect("spawned");
    let tight = VfxBudget { max_ribbon_points: 3, ..VfxBudget::DESKTOP_HIGH };
    let mut ambient = world_of(vec![strip(ribbon(RibbonUv::Segment))], tight);
    ambient.spawn(EffectId(0), OwnerId(1), Placement::at(near)).expect("spawned");
    for _ in 0..50 {
        combat.advance(&ALL_RUN);
        ambient.advance(&ALL_RUN);
    }
    let mut frame = VfxFrame::default();
    combat.write_frame(&mut frame, 1.0);
    let combats = frame.ribbon_points.clone();
    ambient.append_frame(&mut frame, 1.0);
    assert_eq!(combats, lone(far));
    assert_eq!(
        frame.ribbon_points, combats,
        "the world's ribbon doesn't fit whole, and takes none of combat's"
    );
}

#[test]
fn the_strip_cap_follows_the_eye_without_a_wrap_center() {
    let budget = VfxBudget { max_ribbon_points: 10, ..VfxBudget::DESKTOP_HIGH };
    for offset in [0.0, 50.0, -50.0] {
        let effect = beam(BeamEnd::Local([0.0, 2.0, 0.0]), 8, 0.0);
        let mut world = world_of(vec![effect], budget);
        for x in [0.0, 10.0] {
            world.spawn(EffectId(0), OwnerId(1), Placement::at(Vec3::X * (offset + x))).unwrap();
        }
        for _ in 0..5 {
            world.advance(&ALL_RUN);
        }
        for (eye, nearest) in [(12.0, 10.0), (-2.0, 0.0), (5.0, 0.0)] {
            world.set_eye(Some(Vec3::X * (offset + eye)));
            let frame = frame_of(&mut world);
            assert_eq!(frame.ribbon_points.len(), 9);
            assert_eq!(frame.ribbon_points[0].base.x, offset + nearest);
        }
    }
}
