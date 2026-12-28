//! Particles that bend the picture (M6 N13, `Render::Bend`): each draws as a bend where its quad would stand, none
//! as a sprite, under the tier's cap on both worlds together, each effect holding its most alive as its places, and
//! none on Mobile-Low.

use sapphire_look::VfxBend;
use sapphire_serialize::AssetId;

use super::*;
use crate::{Bend, Distortion, EventTrigger, ParticleEvent};

/// A burst of `count` dots that bend the picture outward by `strength`.
fn bending(name: &str, count: u32, strength: f32) -> Effect {
    Effect {
        name: name.to_owned(),
        emitters: vec![EmitterDesc {
            render: Render::Bend(Distortion { bend: Bend::Outward, strength: Curve(vec![(0.0, strength)]) }),
            ..dots("haze", Spawn::Burst { count })
        }],
        trail: None,
        mark: false,
        meshes: Vec::new(),
        decals: Vec::new(),
        thinned_on_mobile_low: false,
    }
}

#[test]
fn a_bending_particle_draws_as_a_bend_where_its_sprite_would_stand() {
    let bent = bending("haze", 8, 0.02);
    let plain = Effect { emitters: vec![dots("haze", Spawn::Burst { count: 8 })], ..bent.clone() };
    let at = Vec3::new(1.0, 2.0, -3.0);
    let frame_with = |effect: Effect| {
        let mut world = world_of(vec![effect], VfxBudget::DESKTOP_HIGH);
        world.spawn(EffectId(0), OwnerId::WORLD, Placement::at(at)).unwrap();
        for _ in 0..10 {
            world.advance(&ALL_RUN);
        }
        let mut frame = VfxFrame::default();
        world.write_frame(&mut frame, 0.5);
        frame
    };
    let (bends, sprites) = (frame_with(bent), frame_with(plain));
    assert!(bends.sprites.is_empty() && sprites.sprite_bends.is_empty());
    assert_eq!(bends.sprite_bends.len(), 8);
    assert_eq!(bends.stats.sprite_bends, 8);
    for (bend, sprite) in bends.sprite_bends.iter().zip(&sprites.sprites) {
        assert_eq!(
            (bend.position, bend.half_width, bend.alpha),
            (sprite.position, sprite.half_width, sprite.alpha)
        );
        assert_eq!((bend.bend, bend.strength), (VfxBend::Outward, 0.02));
    }
    assert_eq!(bends.owners.sprite_bends, vec![0; 8], "each owned by its effect's bound");
}

#[test]
fn the_cap_holds_both_worlds_together_and_mobile_low_draws_none() {
    for budget in
        [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
    {
        // Five effects of 8 bends a world: the cap admits whole effects, and every tier's is a multiple of 8.
        let cap = budget.max_sprite_bends as usize;
        let mut first = world_of(vec![bending("a", 8, 0.01)], budget);
        let mut second = world_of(vec![bending("b", 8, 0.01)], budget);
        for world in [&mut first, &mut second] {
            for _ in 0..5 {
                world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
            }
            world.advance(&ALL_RUN);
        }
        let mut frame = VfxFrame::default();
        first.write_frame(&mut frame, 1.0);
        let stats = second.append_frame(&mut frame, 1.0);
        assert_eq!(frame.sprite_bends.len(), cap.min(80), "{budget:?}");
        assert_eq!(frame.stats.sprite_bends as usize, cap.min(40), "combat's first: {budget:?}");
        assert_eq!(frame.stats.reserved_sprite_bends as usize, cap.min(40), "its places: {budget:?}");
        assert_eq!(stats.sprite_bends as usize, cap.min(80) - cap.min(40), "{budget:?}");
        // What the cap left out is counted where a tier draws bends; Mobile-Low draws none and counts none.
        let dropped = if cap == 0 { 0 } else { 80 - cap.min(80) as u64 };
        assert_eq!(frame.stats.dropped_sprite_bends + stats.dropped_sprite_bends, dropped, "{budget:?}");
        assert!(frame.sprites.is_empty(), "a bend never falls back to a sprite: {budget:?}");
    }
}

#[test]
fn a_bend_is_refused_on_a_stateless_lit_or_painted_emitter_and_past_its_strength() {
    let refused = |emitter: EmitterDesc, field: &str| {
        let mut effect = bending("haze", 1, 0.01);
        effect.emitters[0] = emitter;
        match EffectLibrary::new(vec![effect]) {
            Err(crate::EffectLibraryError::Invalid { field: named, .. }) => named == field,
            _ => false,
        }
    };
    let bend = || bending("haze", 1, 0.01).emitters[0].clone();
    assert!(!refused(bend(), "render"));
    let repeat = |interval, life| EmitterDesc {
        spawn: Spawn::Repeat { count: 1, interval, times: 0 },
        lifetime: (life, life),
        ..bend()
    };
    assert!(!refused(repeat(60.0, 240.0), "render"));
    assert!(refused(repeat(60.1, 240.0), "render"));
    assert!(refused(repeat(60.0, 240.1), "render"));
    assert!(refused(
        EmitterDesc {
            render: Render::Bend(Distortion { bend: Bend::Shimmer, strength: Curve(vec![(0.0, 0.2)]) }),
            ..bend()
        },
        "render"
    ));
    assert!(refused(EmitterDesc { light: Light::Lit, ..bend() }, "light"));
    assert!(refused(EmitterDesc { sim: Sim::Stateless, ..bend() }, "sim"));
    assert!(refused(EmitterDesc { sheet: Some(AssetId::from_bytes([1; 16])), ..bend() }, "sheet"));
    // Its places under the cap are its most alive, which neither a move nor a sub-emitter's events can bound.
    assert!(refused(EmitterDesc { spawn: Spawn::PerMeter { per_meter: 4.0 }, ..bend() }, "spawn"));
    let mut fires = bending("haze", 1, 0.01);
    fires.emitters.insert(0, dots("sparks", Spawn::Burst { count: 4 }));
    fires.emitters[0].events.push(ParticleEvent {
        on: EventTrigger::Death,
        emitter: "haze".to_owned(),
        inherit: 0.0,
    });
    let refusal = EffectLibrary::new(vec![fires]).err().map(|error| error.to_string());
    assert!(refusal.is_some_and(|text| text.contains("never bends")), "a sub-emitter never bends");
}

#[test]
fn an_effect_holds_its_bending_emitters_most_alive_as_its_places() {
    let mut effect = bending("haze", 8, 0.01);
    effect.emitters.push(dots("dots", Spawn::Burst { count: 100 }));
    effect.emitters.push(EmitterDesc {
        name: "rate".to_owned(),
        spawn: Spawn::Rate { per_second: 12.0, duration: 0.0 },
        lifetime: (1.4, 2.0),
        ..bending("haze", 1, 0.01).emitters[0].clone()
    });
    // The burst's 8, and a rate's whole longest life and a step, rounded up, plus one (M6 N7): 12 × (2 + 1/60) → 25,
    // and 1. The plain dots hold none.
    assert_eq!(effect.most_bending(), 8 + 26);
    assert_eq!(bending("none", 0, 0.01).most_bending(), 0);
}

#[test]
fn a_bend_takes_no_sheet_and_no_light_from_the_tools_that_lay_them() {
    let mut library = EffectLibrary::new(vec![bending("haze", 1, 0.01)]).unwrap();
    let sheet = Some(AssetId::from_bytes([1; 16]));
    assert!(!library.set_sheet(EffectId(0), 0, sheet), "a bend shows no sheet");
    assert!(library.set_sheet(EffectId(0), 0, None));
    assert!(!library.set_look(EffectId(0), 0, Light::Banded, None), "nor banded light");
    assert!(!library.set_look(EffectId(0), 0, Light::Lit, None), "nor lit");
    assert!(library.set_look(EffectId(0), 0, Light::Emissive, None));
    let emitter = &library.effects()[0].emitters[0];
    assert_eq!((emitter.sheet, emitter.light), (None, Light::Emissive));
    assert!(EffectLibrary::new(library.effects().to_vec()).is_ok(), "the library stays valid");
}

#[test]
fn the_cap_admits_whole_effects_in_the_order_they_started_whatever_the_pool_order() {
    // Sparks started first, so their particles lie ahead of the bends' in the pool; as they die the pool swaps
    // later particles into their places. Two hazes of 24 bends: Mobile-High's cap of 32 holds the first whole and
    // refuses the second whole, every frame, and no bend drawn vanishes before its particle dies.
    let sparks = Effect {
        emitters: vec![EmitterDesc { lifetime: (0.1, 0.5), ..dots("sparks", Spawn::Burst { count: 40 }) }],
        ..bending("sparks", 1, 0.01)
    };
    let long = |name: &str, strength: f32| {
        let mut effect = bending(name, 24, strength);
        effect.emitters[0].lifetime = (2.0, 2.0);
        effect
    };
    let mut world = world_of(vec![sparks, long("first", 0.01), long("second", 0.02)], VfxBudget::MOBILE_HIGH);
    for name in ["sparks", "first", "second"] {
        let id = world.library().find(name).unwrap();
        world.spawn(id, OwnerId::WORLD, Placement::default()).unwrap();
    }
    world.advance(&ALL_RUN);
    let first_bound = |frame: &VfxFrame| frame.sprite_bends.iter().all(|bend| bend.strength == 0.01);
    for step in 0..60 {
        let frame = frame_of(&mut world);
        assert_eq!(frame.sprite_bends.len(), 24, "the first haze whole at step {step}");
        assert!(first_bound(&frame), "and only it at step {step}");
        assert_eq!(frame.stats.sprite_bends, 24);
        world.advance(&ALL_RUN);
    }
    assert!(world.stats().particles < 40 + 48, "the sparks died, moving the pool");
}

/// A haze that bends as long as it plays: 12 rounds a second living 1.4 to 2 s, so its count rises and falls round
/// 20 from frame to frame while its places stay 26, as the shipped `heat_haze`'s.
fn haze(name: &str, strength: f32) -> Effect {
    let mut effect = bending(name, 1, strength);
    effect.emitters[0].spawn = Spawn::Rate { per_second: 12.0, duration: 0.0 };
    effect.emitters[0].lifetime = (1.4, 2.0);
    effect
}

#[test]
fn an_older_haze_growing_never_pushes_a_younger_one_out() {
    // Three hazes on Desktop-High's cap of 64, each holding 26 places: the first two are admitted and the third
    // waits. Their live counts rise and fall, so the three together sometimes fit under the cap and sometimes not:
    // admitted by their live counts, the third would come and go, and a younger one go when an older one grew.
    let mut world = world_of(
        vec![haze("first", 0.01), haze("second", 0.02), haze("third", 0.03)],
        VfxBudget::DESKTOP_HIGH,
    );
    let mut handles = Vec::new();
    for name in ["first", "second", "third"] {
        let id = world.library().find(name).unwrap();
        handles.push(world.spawn(id, OwnerId::WORLD, Placement::default()).unwrap());
        for _ in 0..30 {
            world.advance(&ALL_RUN);
        }
    }
    let drawn_of = |frame: &VfxFrame, strength: f32| {
        frame.sprite_bends.iter().filter(|bend| bend.strength == strength).count() as u64
    };
    let (mut under, mut over) = (0, 0);
    let mut dropped = world.stats().dropped_sprite_bends;
    for step in 0..600 {
        let frame = frame_of(&mut world);
        let (first, second) = (drawn_of(&frame, 0.01), drawn_of(&frame, 0.02));
        assert!(first > 0 && second > 0, "both admitted draw at step {step}");
        assert_eq!(drawn_of(&frame, 0.03), 0, "the third waits at step {step}");
        assert_eq!(frame.stats.reserved_sprite_bends, 52);
        assert_eq!(u64::from(frame.stats.sprite_bends), first + second);
        // What the cap left out this frame is the third's whole count.
        let third = frame.stats.dropped_sprite_bends - dropped;
        dropped = frame.stats.dropped_sprite_bends;
        assert!(third > 0, "the third plays, unseen, at step {step}");
        let together = first + second + third;
        under += u32::from(together <= 64);
        over += u32::from(together > 64);
        world.advance(&ALL_RUN);
    }
    assert!(under > 0 && over > 0, "the counts cross the cap: {under} frames under, {over} over");

    // The first stops and its rounds die out: the second keeps its places throughout, and the third joins whole.
    world.stop(handles[0]);
    for step in 0..180 {
        let frame = frame_of(&mut world);
        assert!(drawn_of(&frame, 0.02) > 0, "the second draws at step {step}");
        dropped = frame.stats.dropped_sprite_bends;
        world.advance(&ALL_RUN);
    }
    let frame = frame_of(&mut world);
    assert_eq!(drawn_of(&frame, 0.01), 0, "the first has ended");
    assert!(drawn_of(&frame, 0.02) > 0 && drawn_of(&frame, 0.03) > 0, "the third joined");
    assert_eq!(frame.stats.reserved_sprite_bends, 52);
    assert_eq!(frame.stats.dropped_sprite_bends, dropped, "none left out once it fits");
}

#[test]
fn a_stopped_haze_gives_its_places_up_and_waits_when_it_comes_back() {
    // Desktop-High's cap of 64 with levels: the first haze, far off at x = 100, and the second admitted; the third
    // waits. The eye comes near the two at x = 0, so the first stops (M6 N10) and gives its places to the third;
    // seen whole again, the first waits, since the two younger ones hold the room it left.
    let levels = crate::VfxLevels { thin: 50.0, stop: 80.0, hysteresis: 4.0 };
    let mut world = world_of(
        vec![haze("first", 0.01), haze("second", 0.02), haze("third", 0.03)],
        VfxBudget { levels, ..VfxBudget::DESKTOP_HIGH },
    );
    for (name, x) in [("first", 100.0), ("second", 0.0), ("third", 0.0)] {
        let id = world.library().find(name).unwrap();
        world.spawn(id, OwnerId::WORLD, Placement::at(Vec3::new(x, 0.0, 0.0))).unwrap();
        for _ in 0..30 {
            world.advance(&ALL_RUN);
        }
    }
    let drawn_of = |frame: &VfxFrame, strength: f32| {
        frame.sprite_bends.iter().filter(|bend| bend.strength == strength).count()
    };
    let frame = frame_of(&mut world);
    assert!(drawn_of(&frame, 0.01) > 0 && drawn_of(&frame, 0.02) > 0, "the first two admitted");
    assert_eq!(drawn_of(&frame, 0.03), 0, "the third waits");

    world.set_eye(Some(Vec3::new(-10.0, 0.0, 0.0)));
    for step in 0..60 {
        let frame = frame_of(&mut world);
        assert_eq!(drawn_of(&frame, 0.01), 0, "the first, stopped, draws nothing at step {step}");
        assert!(
            drawn_of(&frame, 0.02) > 0 && drawn_of(&frame, 0.03) > 0,
            "the third took its places at {step}"
        );
        assert_eq!(frame.stats.reserved_sprite_bends, 52);
        world.advance(&ALL_RUN);
    }

    world.set_eye(None);
    for step in 0..60 {
        let frame = frame_of(&mut world);
        assert_eq!(drawn_of(&frame, 0.01), 0, "the first, back, waits at step {step}");
        assert!(drawn_of(&frame, 0.02) > 0 && drawn_of(&frame, 0.03) > 0, "the two keep theirs at {step}");
        world.advance(&ALL_RUN);
    }
}

#[test]
fn a_bending_library_plays_its_other_emitters_to_the_bit() {
    // The bend reads its particles as the sprite path does and moves none: the dots beside it draw as they would
    // with no bend in the library.
    let mut both = bending("haze", 8, 0.01);
    both.emitters.insert(0, dots("dots", Spawn::Burst { count: 8 }));
    let plain = Effect { emitters: vec![dots("dots", Spawn::Burst { count: 8 })], ..both.clone() };
    let sprites = |effect: Effect| {
        let mut world = world_of(vec![effect], VfxBudget::DESKTOP_HIGH);
        world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        for _ in 0..20 {
            world.advance(&ALL_RUN);
        }
        frame_of(&mut world).sprites
    };
    let (with, without) = (sprites(both), sprites(plain));
    assert_eq!(with.len(), without.len());
    assert!(with.iter().zip(&without).all(|(a, b)| a.position.to_array() == b.position.to_array()));
}

#[test]
fn a_spent_muted_burst_releases_its_places_but_a_delayed_one_keeps_them() {
    for delay in [0.0, 1.0] {
        let mut first = bending("first", 1, 0.01);
        first.emitters[0].delay = delay;
        first.emitters.push(dots("stream", Spawn::Rate { per_second: 60.0, duration: 0.0 }));
        let budget = VfxBudget { max_sprite_bends: 1, ..VfxBudget::DESKTOP_HIGH };
        let mut world = world_of(vec![first, bending("second", 1, 0.02)], budget);
        let active = world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        world.set_firing(active, 2);
        world.advance(&ALL_RUN);
        assert_eq!(world.stats().particles, 1);
        world.set_firing(active, 3);
        world.spawn(EffectId(1), OwnerId::WORLD, Placement::default()).unwrap();
        world.advance(&ALL_RUN);
        let frame = frame_of(&mut world);
        assert_eq!(frame.sprite_bends.len(), usize::from(delay == 0.0));
        assert_eq!(frame.stats.reserved_sprite_bends, 1);
        world.stop(active);
        assert!(world.resume(active));
        world.end(active);
        assert!(!world.resume(active));
        assert_eq!(frame_of(&mut world).sprite_bends.len(), 1);
    }
}

/// A bend whose rate or repeats have run out holds no places once its last particle is gone, as a spent burst
/// holds none, though its effect's smoke plays on; one that may still fire keeps them.
#[test]
fn a_bend_with_nothing_left_to_fire_releases_its_places() {
    let spawns = [
        (Spawn::Rate { per_second: 60.0, duration: 0.05 }, true),
        (Spawn::Repeat { count: 1, interval: 0.02, times: 2 }, true),
        (Spawn::Rate { per_second: 60.0, duration: 0.0 }, false),
        (Spawn::Repeat { count: 1, interval: 5.0, times: 2 }, false),
    ];
    for (spawn, released) in spawns {
        let mut first = bending("first", 1, 0.01);
        first.emitters[0].spawn = spawn;
        first.emitters[0].lifetime = (0.05, 0.05);
        first.emitters.push(dots("smoke", Spawn::Rate { per_second: 60.0, duration: 0.0 }));
        let places = first.most_bending() as u32;
        let budget = VfxBudget { max_sprite_bends: places, ..VfxBudget::DESKTOP_HIGH };
        let mut world = world_of(vec![first, bending("second", 1, 0.02)], budget);
        world.spawn(EffectId(0), OwnerId::WORLD, Placement::default()).unwrap();
        world.advance(&ALL_RUN);
        assert_eq!(frame_of(&mut world).stats.reserved_sprite_bends, places, "{spawn:?}");
        for _ in 0..30 {
            world.advance(&ALL_RUN);
        }
        world.spawn(EffectId(1), OwnerId::WORLD, Placement::default()).unwrap();
        world.advance(&ALL_RUN);
        let stats = frame_of(&mut world).stats;
        assert_eq!(stats.reserved_sprite_bends, if released { 1 } else { places }, "{spawn:?}");
        assert_eq!(stats.dropped_sprite_bends == 0, released, "{spawn:?}");
    }
}
