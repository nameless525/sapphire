//! Time of day, the screen effects and the world's own effects allocate nothing per step or per frame: ticking
//! runs inside the fixed step (rule R6), and resolving runs every frame, as does resolving characters' light rigs.
//! Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::sync::Arc;

use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_look::VfxFrame;
use sapphire_math::{Mat4, Vec2, Vec3};
use sapphire_render::quality::TierId;
use sapphire_render::{
    CameraData, CharacterBody, CharacterFace, CharacterInstance, FramePacket, InstanceId, MaterialDrive,
};
use sapphire_time::ScaledClock;
use sapphire_vfx::EffectLibrary as VfxLibrary;
use sapphire_world::ambience::{AmbienceAir, AmbienceVolume, AmbientLife, ZoneAmbience};
use sapphire_world::effects::{WorldEffects, world_budget};
use sapphire_world::light_rig::LightRigId;
use sapphire_world::screen_effects::{EffectLibrary, EffectStack};
use sapphire_world::tod::weather::WeatherBlend;
use sapphire_world::tod::{
    ShotTime, TimeOfDay, TodCutscene, TodKey, TodTimeline, TodVolume, VolumeShape, default_day,
};
use sapphire_world::weather::default_weather;
use sapphire_zone::{Ambience, ArchivedCookedEffect, CookedEffect};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

#[test]
fn ticking_and_resolving_allocate_nothing() {
    let mut world = ScaledClock::new();
    let clock = world.new_local_clock();
    let mut tod = TimeOfDay::new(default_day(), clock, 17.0).expect("complete");
    tod.clock_mut().set_day_length(Some(60.0));
    let zone = TodTimeline::new(vec![TodKey { exposure: Some(1.0), ..TodKey::default() }]).expect("valid");
    let shape = VolumeShape::Sphere { center: Vec3::ZERO, radius: 2.0 };
    tod.add_volume(TodVolume { blend_distance: 4.0, ..TodVolume::new(shape, Arc::new(zone)) });
    let rigs = sapphire_world::light_rig::default_rigs();
    let portrait = *rigs.rig(rigs.find("portrait").expect("shipped"));
    let shot = TodCutscene::new(
        1.0,
        0.25,
        0.25,
        Some(ShotTime { hours: 21.0, hours_per_second: 0.0 }),
        Vec::new(),
        Some(portrait),
    )
    .expect("valid");
    tod.play_cutscene(Arc::new(shot));
    // Rain closing to a storm, with a cutscene's overcast over it (M6 W24: the lid's shares, hue and fade).
    let presets = default_weather();
    let state = |name: &str| presets.state(name).expect("shipped");
    let (rain, storm, overcast) = (state("rain"), state("storm"), state("overcast"));
    tod.set_weather(Some(Arc::clone(&presets)));
    tod.set_weather_blend(Some(WeatherBlend { from: Some(rain), to: storm, weight: 0.4 }));
    tod.set_weather_shot(Some((overcast, 0.5)));
    let mut packet = FramePacket::default();
    packet.characters.reserve(2);
    let gameplay = rigs.rig(LightRigId::DEFAULT);

    let ((), counts) = alloc::count_in_scope(|| {
        // A minute of frames: through two keys, in and out of the zone, the whole shot, with two
        // characters lit.
        for frame in 0..3600_u32 {
            world.tick();
            tod.tick(&world);
            let probe = Vec3::new((frame % 600) as f32 * 0.01, 0.0, 0.0);
            let camera = CameraData::look_at(probe + Vec3::new(0.0, 1.5, 4.0), probe, Vec3::Y, 0.8, 1.5, 0.1);
            let resolved = tod.resolve(probe, 0.5);
            resolved.write(&mut packet);
            packet.characters.clear();
            for id in 0..2 {
                let lighting = resolved.character_lighting(gameplay, &camera, Vec3::new(id as f32, 1.6, 0.0));
                let face = CharacterFace::default();
                let body = CharacterBody::capsule(
                    Vec3::new(id as f32, 0.25, 0.0),
                    Vec3::new(id as f32, 1.6, 0.0),
                    0.25,
                );
                packet.characters.push(CharacterInstance {
                    id: InstanceId(id),
                    lighting,
                    face,
                    body,
                    opacity: 1.0,
                    drive: MaterialDrive::NONE,
                });
            }
        }
    });
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "rule R6");
    }
    assert!(tod.stats().resolves >= 3600);
    assert!(tod.frame().look.shadow_fade > 0.5, "under the lid");
}

#[test]
fn pushing_ticking_and_resolving_screen_effects_allocate_nothing() {
    let mut world = ScaledClock::new();
    let mut stack = EffectStack::new(world.new_local_clock());
    let library = EffectLibrary::default_effects();
    let mut packet = FramePacket::default();
    let ((), counts) = alloc::count_in_scope(|| {
        // A minute of frames with a preset pushed every other frame, so the stack fills and
        // drops layers.
        for frame in 0..3600_usize {
            world.tick();
            stack.tick(&world);
            if frame % 2 == 0 {
                let preset = &library.presets()[frame / 2 % library.presets().len()];
                stack.push_at(preset, Vec2::new(0.4, 0.5));
            }
            packet.post.effects = stack.resolve(0.5);
        }
    });
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "rule R6");
    }
    assert!(stack.stats().pushed > 0 && stack.stats().dropped > 0, "{:?}", stack.stats());
}

/// The world's own effects (M6 N9) step and append to a frame allocating nothing, with a zone's looped effect
/// resident and playing, once the frame has held as much as they write.
#[test]
fn the_worlds_own_effects_step_and_append_allocating_nothing() {
    let mut effects = WorldEffects::new(VfxLibrary::default_effects(), world_budget(TierId::DesktopHigh));
    let cooked = CookedEffect {
        cell: None,
        effect: "ember_drift".to_owned(),
        position: [0.0, 1.0, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        hours: None,
        looped: true,
    };
    let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&cooked).expect("writes");
    let archived = rkyv::access::<ArchivedCookedEffect, rkyv::rancor::Error>(&bytes).expect("reads");
    effects.place(archived, Mat4::IDENTITY);
    let mut frame = VfxFrame::default();
    let mut run = |effects: &mut WorldEffects, steps: u32| {
        for _ in 0..steps {
            effects.step(1.0 / 60.0);
            frame.clear();
            effects.append_frame(&mut frame, 0.5);
        }
    };
    // Ten seconds, for the frame's vectors to grow to the most the embers fill.
    run(&mut effects, 600);
    let ((), counts) = alloc::count_in_scope(|| run(&mut effects, 3600));
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "rule R6");
    }
    let stats = effects.stats();
    assert_eq!((stats.resident, stats.vfx.effects), (1, 1), "{stats:?}");
    assert!(stats.vfx.particles > 0, "the embers play: {stats:?}");
}

/// A zone's ambient life (M6 V9) chooses and lays its kinds allocating nothing, the eye walking in and out of a
/// volume's reach so a kind comes and goes, once each kind's copies have held as many.
#[test]
fn ambient_life_chooses_and_lays_allocating_nothing() {
    let mut effects = WorldEffects::new(VfxLibrary::default_effects(), world_budget(TierId::DesktopHigh));
    let ambience = |effect: &str, motes: u32| Ambience {
        effect: effect.to_owned(),
        motes,
        hours: None,
        shuns: Vec::new(),
        reach: 2.0,
    };
    let mut life = AmbientLife::new(1_500);
    life.set_zone(ZoneAmbience {
        kinds: vec![ambience("ambient_pollen", 600), ambience("ambient_fireflies", 300)],
        own: Some(0),
        volumes: vec![AmbienceVolume {
            shape: VolumeShape::Sphere { center: Vec3::new(10.0, 0.0, 0.0), radius: 3.0 },
            kind: 1,
            priority: 0,
            order: 0,
        }],
    });
    let mut frame = VfxFrame::default();
    let mut run = |life: &mut AmbientLife, effects: &mut WorldEffects, steps: u32| {
        for step in 0..steps {
            // Into the volume's reach and out again every two seconds.
            let x = if (step / 120) % 2 == 0 { 0.0 } else { 9.0 };
            life.step(effects, &AmbienceAir { eye: Vec3::new(x, 0.0, 0.0), hour: 22.0, falling: [0.0; 4] });
            effects.step(1.0 / 60.0);
            frame.clear();
            effects.append_frame(&mut frame, 0.5);
        }
    };
    run(&mut life, &mut effects, 600);
    let ((), counts) = alloc::count_in_scope(|| run(&mut life, &mut effects, 1200));
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "rule R6");
    }
    assert_eq!(life.stats().kinds(), 2, "in the volume's reach at the end: {:?}", life.stats());
}

/// Shedding (M6 G5) steps allocating nothing once laid: a grove of trees about the eye shedding at their rate in a
/// gusty wind, a blow bursting one each second, against the tier's cap.
#[test]
fn shedding_steps_allocating_nothing() {
    use sapphire_look::wind::{ResolvedWind, Wind, WindState};
    use sapphire_world::field::CellChunk;
    use sapphire_world::shed::{ShedKind, Shedding, leaf_budget};
    use sapphire_zone::foliage::{ScatterInstance, Shed};

    let mut effects = WorldEffects::new(VfxLibrary::default_effects(), world_budget(TierId::DesktopHigh));
    let shed = Shed { effect: "falling_leaf".to_owned(), per_second: 2.0, burst: 8, color: None };
    let canopy = [Vec3::new(-1.5, 3.0, -1.5), Vec3::new(1.5, 6.0, 1.5)];
    let kinds = [ShedKind { shed: Some(shed), canopy, whole: [Vec3::new(-1.5, 0.0, -1.5), canopy[1]] }];
    // A tree in each 16 m square of a 64 m square about the eye.
    let plants: Vec<ScatterInstance> = (0..16)
        .map(|square| {
            let (x, z) = ((square % 4) as f32 * 16.0 - 24.0, (square / 4) as f32 * 16.0 - 24.0);
            ScatterInstance::new([x, 0.0, z], (square * 37) as u8, 128, 0, 0)
        })
        .collect();
    let chunks: Vec<CellChunk> = (0..16)
        .map(|square| CellChunk {
            kind: 0,
            roots_min: plants[square].position,
            roots_max: plants[square].position,
            plants: square..square + 1,
            far: false,
        })
        .collect();
    let mut shedding = Shedding::new(leaf_budget(TierId::DesktopHigh));
    shedding.lay(&kinds, chunks.iter().map(|chunk| (chunk, &plants[..])), &effects);
    shedding.set_eye(Some(Vec3::new(0.0, 1.7, 0.0)));
    let wind = Wind { direction: Vec3::X, strength: 2.0, gustiness: 0.6 };
    let mut frame = VfxFrame::default();
    let mut run = |shedding: &mut Shedding, effects: &mut WorldEffects, from: u64, steps: u64| {
        for tick in from..from + steps {
            if tick % 60 == 0 {
                shedding.blow(Vec3::new(-8.0, 1.0, -8.0));
            }
            let air = ResolvedWind { state: WindState::new(&wind, tick as f64 / 60.0), ..ResolvedWind::CALM };
            shedding.step(effects, &air, tick, 1.0 / 60.0);
            effects.step(1.0 / 60.0);
            frame.clear();
            effects.append_frame(&mut frame, 0.5);
        }
    };
    run(&mut shedding, &mut effects, 0, 1200);
    let ((), counts) = alloc::count_in_scope(|| run(&mut shedding, &mut effects, 1200, 3600));
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "rule R6");
    }
    let stats = shedding.stats();
    assert!(stats.leaves > 0 && stats.bursts > 0 && stats.chunks == 12, "the 12 within 30 m: {stats:?}");
}
