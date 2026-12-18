//! Effects' lights (M6 N13): where an emitter's light stands, how bright it is over its particles' lives, when it
//! dies, and the tier's cap on both worlds together.

use super::*;
use crate::EffectLight;

/// A burst of `count` dots that cast a light of `intensity` and radius 4, its brightness falling from whole at birth
/// to nothing at death.
fn lit(name: &str, count: u32, intensity: f32) -> Effect {
    Effect {
        name: name.to_owned(),
        emitters: vec![EmitterDesc {
            point_light: Some(EffectLight {
                color: [1.0, 0.5, 0.25],
                intensity,
                radius: 4.0,
                over_life: Curve(vec![(0.0, 1.0), (1.0, 0.0)]),
            }),
            ..dots("glow", Spawn::Burst { count })
        }],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

/// Plays each of `lights` (a name, an intensity and where) and steps once.
fn world_with(lights: &[(&str, f32, Vec3)], budget: VfxBudget) -> VfxWorld {
    let effects = lights.iter().map(|&(name, intensity, _)| lit(name, 8, intensity)).collect();
    let mut world = world_of(effects, budget);
    for &(name, _, at) in lights {
        let id = world.library().find(name).unwrap();
        world.spawn(id, OwnerId::WORLD, Placement::at(at)).unwrap();
    }
    world.advance(&ALL_RUN);
    world
}

#[test]
fn a_light_stands_at_its_particles_centre_and_follows_its_curve_until_they_die() {
    let mut world = world_of(vec![lit("glow", 8, 6.0)], VfxBudget::DESKTOP_HIGH);
    let id = world.library().find("glow").unwrap();
    let at = Vec3::new(2.0, 1.0, -3.0);
    world.spawn(id, OwnerId::WORLD, Placement::at(at)).unwrap();
    let mut last = f32::INFINITY;
    // The dots live a second at 60 steps a second.
    for step in 1..=58 {
        world.advance(&ALL_RUN);
        let frame = frame_of(&mut world);
        let [light] = frame.lights[..] else { panic!("one light at step {step}: {:?}", frame.lights) };
        let centre =
            frame.sprites.iter().map(|sprite| sprite.position).sum::<Vec3>() / frame.sprites.len() as f32;
        assert!(light.position.distance(centre) < 1e-4, "{:?} against {centre:?}", light.position);
        // A particle is born at age 0 on the step that fires it.
        let life = (step - 1) as f32 * TICK;
        assert!((light.intensity - 6.0 * (1.0 - life)).abs() < 1e-3, "{} at {life}", light.intensity);
        assert!(light.intensity < last, "it fades as they age");
        last = light.intensity;
        assert_eq!((light.color, light.range), (Vec3::new(1.0, 0.5, 0.25), 4.0));
        assert_eq!((frame.stats.lights, frame.stats.refused_lights), (1, 0));
    }
    for _ in 0..4 {
        world.advance(&ALL_RUN);
    }
    let frame = frame_of(&mut world);
    assert!(frame.sprites.is_empty() && frame.lights.is_empty(), "it dies with its particles");
    assert_eq!(world.stats().lights, 0);
}

#[test]
fn a_light_reads_back_between_two_steps_as_its_particles_do() {
    let mut world = world_of(vec![lit("glow", 4, 6.0)], VfxBudget::DESKTOP_HIGH);
    let id = world.library().find("glow").unwrap();
    world.spawn(id, OwnerId::WORLD, Placement::default()).unwrap();
    for _ in 0..10 {
        world.advance(&ALL_RUN);
    }
    let mut frame = VfxFrame::default();
    world.write_frame(&mut frame, 0.25);
    let centre =
        frame.sprites.iter().map(|sprite| sprite.position).sum::<Vec3>() / frame.sprites.len() as f32;
    assert!(frame.lights[0].position.distance(centre) < 1e-4);
    // A quarter of the way from the step before: brighter than at the latest step.
    assert!(frame.lights[0].intensity > 6.0 * (1.0 - 10.0 * TICK) + 1e-3, "{}", frame.lights[0].intensity);
}

#[test]
fn the_cap_keeps_the_brightest_and_nearest_and_counts_the_rest() {
    let eye = Vec3::ZERO;
    let lights = [
        ("far_bright", 8.0, Vec3::new(0.0, 0.0, 20.0)),
        ("near_dim", 1.0, Vec3::new(0.0, 0.0, 2.0)),
        ("near_bright", 8.0, Vec3::new(0.0, 0.0, 2.0)),
        ("mid", 4.0, Vec3::new(0.0, 0.0, 4.0)),
        ("close", 2.0, Vec3::new(0.0, 0.0, 0.5)),
    ];
    // Each light's weight at the eye is its intensity over its distance squared, at least a meter's.
    let caps = [
        (VfxBudget::DESKTOP_HIGH, &["near_bright", "near_dim", "close", "mid"][..]),
        (VfxBudget::DESKTOP_LOW, &["near_bright", "near_dim", "close", "mid"][..]),
        (VfxBudget::MOBILE_HIGH, &["near_bright", "close"][..]),
        (VfxBudget::MOBILE_LOW, &[][..]),
    ];
    for (budget, kept) in caps {
        let mut world = world_with(&lights, budget);
        world.set_eye(Some(eye));
        let frame = frame_of(&mut world);
        assert_eq!(frame.lights.len(), budget.max_lights as usize);
        let intensity_of = |name: &str| lights.iter().find(|light| light.0 == name).unwrap().1;
        let at_of = |name: &str| lights.iter().find(|light| light.0 == name).unwrap().2;
        // The brightest first: the order of `kept` by weight, where ties keep the order they started in.
        let mut sorted = kept.to_vec();
        sorted.sort_by(|a, b| {
            let weight = |name: &str| intensity_of(name) / at_of(name).length_squared().max(1.0);
            weight(b).total_cmp(&weight(a))
        });
        for (light, name) in frame.lights.iter().zip(&sorted) {
            assert!(light.position.distance(at_of(name)) < 0.5, "{name}: {:?}", light.position);
        }
        let refused = lights.len() as u32 - budget.max_lights;
        assert_eq!((frame.stats.lights, frame.stats.refused_lights), (budget.max_lights, refused));
    }
    // Without an eye, by intensity alone.
    let mut world = world_with(&lights, VfxBudget::MOBILE_HIGH);
    let frame = frame_of(&mut world);
    let bright = |light: &sapphire_look::VfxPointLight| (light.position.z.round(), light.intensity > 7.0);
    assert_eq!(frame.lights.iter().map(bright).collect::<Vec<_>>(), [(20.0, true), (2.0, true)]);
}

#[test]
fn a_second_world_takes_what_the_first_left_under_one_cap() {
    let combat = [("a", 4.0, Vec3::X), ("b", 4.0, Vec3::Y), ("c", 4.0, Vec3::Z)];
    let near = [("d", 60.0, Vec3::ZERO), ("e", 60.0, Vec3::ZERO)];
    let mut first = world_with(&combat, VfxBudget::DESKTOP_HIGH);
    let mut second = world_with(&near, VfxBudget::WORLD_DESKTOP_HIGH);
    let mut frame = VfxFrame::default();
    first.write_frame(&mut frame, 1.0);
    let stats = second.append_frame(&mut frame, 1.0);
    assert_eq!(frame.lights.len(), 4, "the tier's cap on both worlds together");
    assert_eq!((frame.stats.lights, frame.stats.refused_lights), (3, 0), "combat's first");
    assert_eq!((stats.lights, stats.refused_lights), (1, 1), "the world's take what's left, however bright");
    assert!(frame.lights[3].intensity > 50.0);
}

#[test]
fn a_stopped_effect_casts_no_light_and_an_unlit_library_none() {
    let mut world = world_with(&[("glow", 6.0, Vec3::new(0.0, 0.0, 500.0))], VfxBudget::DESKTOP_HIGH);
    world.set_eye(Some(Vec3::ZERO));
    world.advance(&ALL_RUN);
    assert!(frame_of(&mut world).lights.is_empty(), "past its stop line");
    world.set_eye(None);
    world.advance(&ALL_RUN);
    assert_eq!(frame_of(&mut world).lights.len(), 1);

    let mut world = world_of(vec![burst(8)], VfxBudget::DESKTOP_HIGH);
    world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
    world.advance(&ALL_RUN);
    let frame = frame_of(&mut world);
    assert!(!frame.sprites.is_empty() && frame.lights.is_empty());
}

/// Lights are presentation: the particles a lit library plays are the same to the bit as its unlit twin's.
#[test]
fn a_light_moves_no_particle() {
    let unlit = Effect { name: "glow".to_owned(), ..burst(8) };
    let mut worlds = [
        world_of(vec![lit("glow", 8, 6.0)], VfxBudget::DESKTOP_HIGH),
        world_of(vec![unlit], VfxBudget::DESKTOP_HIGH),
    ];
    for world in &mut worlds {
        world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        for _ in 0..20 {
            world.advance(&ALL_RUN);
        }
    }
    let [lit, unlit] = worlds.each_mut().map(frame_of);
    assert_eq!(lit.sprites, unlit.sprites);
    assert_eq!((lit.lights.len(), unlit.lights.len()), (1, 0));
}

#[test]
fn a_light_out_of_range_is_refused_by_its_field() {
    let named = |effect: Effect| {
        matches!(
            EffectLibrary::new(vec![effect]),
            Err(crate::EffectLibraryError::Invalid { field: "point_light", .. })
        )
    };
    let refused = |light: EffectLight| {
        let mut effect = lit("glow", 1, 1.0);
        effect.emitters[0].point_light = Some(light);
        named(effect)
    };
    let light =
        || EffectLight { color: [1.0; 3], intensity: 1.0, radius: 2.0, over_life: Curve(vec![(0.0, 1.0)]) };
    assert!(!refused(light()));
    assert!(refused(EffectLight { color: [-1.0, 1.0, 1.0], ..light() }));
    assert!(refused(EffectLight { intensity: 65.0, ..light() }));
    assert!(refused(EffectLight { intensity: f32::NAN, ..light() }));
    assert!(refused(EffectLight { radius: 0.0, ..light() }));
    assert!(refused(EffectLight { radius: 16.5, ..light() }));
    assert!(refused(EffectLight { over_life: Curve(vec![(0.0, -1.0)]), ..light() }));
    let mut stateless = lit("glow", 1, 1.0);
    stateless.emitters[0].sim = Sim::Stateless;
    stateless.emitters[0].spawn = Spawn::Rate { per_second: 4.0, duration: 0.0 };
    assert!(named(stateless));
}

/// A library written before lights (version 4) and the same under version 5 play the same frames to the bit, with
/// no light: the field is optional, and left out casts none.
#[test]
fn a_v4_library_and_its_v5_twin_play_the_same_to_the_bit() {
    let text = include_str!("../../testdata/v4.effects.ron");
    let four = EffectLibrary::from_ron(text).expect("version 4 reads");
    let five =
        EffectLibrary::from_ron(&text.replacen("version: 4,", "version: 5,", 1)).expect("version 5 reads");
    assert!(!four.has_lights() && !five.has_lights());
    let mut worlds = [four, five].map(|library| VfxWorld::new(library, VfxBudget::DESKTOP_HIGH, 7));
    for world in &mut worlds {
        for index in 0..world.library().effects().len() {
            world.spawn(EffectId(index as u16), OwnerId::WORLD, Placement::default());
        }
        for _ in 0..30 {
            world.advance(&ALL_RUN);
        }
    }
    let [four, five] = worlds.each_mut().map(frame_of);
    assert!(!four.sprites.is_empty());
    assert_eq!(four, five);
    assert!(four.lights.is_empty());
}

#[test]
fn two_near_tied_lights_at_the_cap_hold_still_under_a_jittering_eye() {
    // Steady lights that outlive the walk: an anchor kept always, and two equal ones either side of the eye, of
    // which Mobile-High's cap of 2 keeps one. Without the kept light's margin they'd swap at each move of the eye.
    let steady = |name: &str, intensity: f32| {
        let mut effect = lit(name, 4, intensity);
        let emitter = &mut effect.emitters[0];
        emitter.lifetime = (3.0, 3.0);
        emitter.motion = Motion::default();
        emitter.point_light.as_mut().unwrap().over_life = Curve(vec![(0.0, 1.0)]);
        effect
    };
    let effects =
        vec![steady("anchor", 40.0), steady("left", 4.0), steady("right", 4.0), steady("bright", 40.0)];
    let mut world = world_of(effects, VfxBudget::MOBILE_HIGH);
    let spots = [("anchor", Vec3::new(0.0, 0.0, 1.0)), ("left", -4.0 * Vec3::X), ("right", 4.0 * Vec3::X)];
    for (name, at) in spots {
        let id = world.library().find(name).unwrap();
        world.spawn(id, OwnerId::WORLD, Placement::at(at)).unwrap();
    }
    let right_kept = |frame: &VfxFrame| {
        let tied: Vec<bool> = frame
            .lights
            .iter()
            .filter(|light| light.intensity < 10.0)
            .map(|light| light.position.x > 0.0)
            .collect();
        let [right] = tied[..] else { panic!("one of the tied pair: {:?}", frame.lights) };
        right
    };
    let (mut swaps, mut last) = (0, None);
    for step in 0..60 {
        // Five centimetres either way, every step.
        let jitter = if step % 2 == 0 { 0.05 } else { -0.05 };
        world.set_eye(Some(Vec3::new(jitter, 0.0, 0.0)));
        world.advance(&ALL_RUN);
        let right = right_kept(&frame_of(&mut world));
        swaps += u32::from(last.is_some_and(|last| last != right));
        last = Some(right);
    }
    assert_eq!(swaps, 0, "the first frame's pick holds");
    // A clearly brighter newcomer takes a place at once.
    let id = world.library().find("bright").unwrap();
    world.spawn(id, OwnerId::WORLD, Placement::at(Vec3::new(0.0, 0.0, -1.0))).unwrap();
    world.advance(&ALL_RUN);
    let frame = frame_of(&mut world);
    assert!(frame.lights.iter().all(|light| light.intensity > 10.0), "{:?}", frame.lights);
}

#[test]
fn a_world_whose_last_lit_effect_ended_counts_no_lights() {
    let mut first = world_with(&[("a", 4.0, Vec3::X)], VfxBudget::DESKTOP_HIGH);
    let mut second = world_with(&[("b", 4.0, Vec3::Y)], VfxBudget::WORLD_DESKTOP_HIGH);
    let mut frame = VfxFrame::default();
    first.write_frame(&mut frame, 1.0);
    assert_eq!(second.append_frame(&mut frame, 1.0).lights, 1);
    // The dots live a second: past it, the world holds nothing and appends nothing.
    for _ in 0..90 {
        second.advance(&ALL_RUN);
    }
    first.write_frame(&mut frame, 1.0);
    let stats = second.append_frame(&mut frame, 1.0);
    assert_eq!((stats.effects, stats.lights, stats.refused_lights), (0, 0, 0));
}

#[test]
fn an_overflowing_light_takes_no_place_from_a_visible_one() {
    let mut extreme = lit("extreme", 1, 2.0);
    extreme.emitters[0].point_light.as_mut().unwrap().over_life = Curve(vec![(0.0, f32::MAX)]);
    let budget = VfxBudget { max_lights: 1, ..VfxBudget::DESKTOP_HIGH };
    let mut world = world_of(vec![extreme, lit("regular", 1, 1.0)], budget);
    for id in [0, 1] {
        world.spawn(EffectId(id), OwnerId::WORLD, Placement::default()).unwrap();
    }
    world.advance(&ALL_RUN);
    let frame = frame_of(&mut world);
    assert_eq!(frame.lights.len(), 1);
    assert!(frame.lights[0].intensity.is_finite());
}
