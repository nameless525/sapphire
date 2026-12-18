//! The ambience's choice and its motes, on the shipped library's ambient effects: no GPU.

use sapphire_render::quality::TierId;
use sapphire_vfx::EffectLibrary;
use sapphire_zone::sounds::Hours;

use super::*;
use crate::effects::world_budget;

const TICK: f32 = 1.0 / 60.0;

fn ambience(effect: &str, motes: u32, reach: f32) -> Ambience {
    Ambience { effect: effect.to_owned(), motes, hours: None, shuns: Vec::new(), reach }
}

fn sphere(center: [f32; 3], radius: f32) -> VolumeShape {
    VolumeShape::Sphere { center: Vec3::from(center), radius }
}

/// A zone whose own ambience is pollen, with a cave of dust about the origin, a lake of fireflies 20 m off whose
/// fireflies reach 12 m, a shrine's sparks 5 m off at a higher priority, and embers far away.
fn zone() -> ZoneAmbience {
    let fireflies = Ambience {
        hours: Some(Hours { from: 19.5, to: 5.0 }),
        shuns: vec![Falling::Rain],
        ..ambience("ambient_fireflies", 300, 12.0)
    };
    let volume = |shape, kind, priority, order| AmbienceVolume { shape, kind, priority, order };
    ZoneAmbience {
        kinds: vec![
            ambience("ambient_pollen", 600, 0.0),
            ambience("ambient_cave_dust", 450, 0.0),
            fireflies,
            ambience("ambient_shrine_sparks", 120, 6.0),
            ambience("ambient_embers", 240, 4.0),
        ],
        own: Some(0),
        volumes: vec![
            volume(sphere([0.0, 0.0, 0.0], 8.0), 1, 0, 0),
            volume(sphere([20.0, 0.0, 0.0], 10.0), 2, 0, 1),
            volume(sphere([0.0, 0.0, 12.0], 4.0), 3, 2, 2),
            volume(sphere([500.0, 0.0, 0.0], 10.0), 4, 0, 3),
        ],
    }
}

fn night(eye: [f32; 3]) -> AmbienceAir {
    AmbienceAir { eye: Vec3::from(eye), hour: 22.0, falling: [0.0; 4] }
}

/// The kinds that play: the volumes the eye is within reach of, nearest and most specific first, then the zone's
/// own, at most three, each once, by their hours and what falls.
#[test]
fn the_nearest_and_most_specific_three_kinds_play() {
    let life = {
        let mut life = AmbientLife::new(1_500);
        life.set_zone(zone());
        life
    };
    // In the cave (0 m), 2 m from the lake (12 m reach) and 4 m from the shrine (6 m reach): the zone's own is fourth.
    assert_eq!(life.choose(&night([0.0, 0.0, 6.0])), [Some(1), Some(3), Some(2)]);
    // Out in the open by the shrine: the shrine, the zone's own, nothing else near.
    assert_eq!(life.choose(&night([0.0, 0.0, 20.0])), [Some(3), Some(0), None]);
    // By day the lake's fireflies rest, and in the rain too.
    let day = AmbienceAir { hour: 12.0, ..night([0.0, 0.0, 6.0]) };
    assert_eq!(life.choose(&day), [Some(1), Some(3), Some(0)]);
    let rain = AmbienceAir { falling: [0.6, 0.0, 0.0, 0.0], ..night([0.0, 0.0, 6.0]) };
    assert_eq!(life.choose(&rain), [Some(1), Some(3), Some(0)]);
    let drizzle = AmbienceAir { falling: [SHUNNED_DENSITY, 0.0, 0.0, 0.0], ..night([0.0, 0.0, 6.0]) };
    assert_eq!(life.choose(&drizzle), [Some(1), Some(3), Some(2)], "a trace of rain doesn't count");
    // Of two equally near volumes, the higher priority first: the eye inside both the cave and the shrine.
    let mut overlapping = zone();
    overlapping.volumes[2].shape = sphere([0.0, 0.0, 0.0], 2.0);
    let mut life = AmbientLife::new(1_500);
    life.set_zone(overlapping);
    assert_eq!(life.choose(&night([0.0, 0.0, 0.0]))[..2], [Some(3), Some(1)]);
    // Two volumes naming one kind, the eye within reach of both: it plays once.
    let mut twice = zone();
    twice.volumes[3] = AmbienceVolume { shape: sphere([20.0, 0.0, 25.0], 2.0), ..twice.volumes[1] };
    life.set_zone(twice);
    assert_eq!(life.choose(&night([20.0, 0.0, 18.0])), [Some(2), Some(0), None]);
    life.set_arm(AmbienceArm::Off);
    assert_eq!(life.choose(&night([0.0, 0.0, 6.0])), [None; LIVE_KINDS], "off, none");
}

/// Each tier's motes, given out in rank order as whole copies: Desktop-High's 1,500 hold all three kinds, and
/// Mobile-Low's 250 one copy of the dust, one of the shrine's sparks and one of the fireflies.
#[test]
fn each_tier_lays_whole_copies_within_its_motes() {
    let eye = night([0.0, 0.0, 6.0]);
    // Ranked dust (150 a copy, 450 wanted), the shrine's sparks (40, 120), the fireflies (60, 300).
    let cases = [
        (TierId::DesktopHigh, [(3, 450), (3, 120), (5, 300)], 0),
        (TierId::DesktopLow, [(3, 450), (3, 120), (5, 300)], 0),
        (TierId::MobileHigh, [(3, 450), (3, 120), (0, 0)], 300),
        (TierId::MobileLow, [(1, 150), (2, 80), (0, 0)], 300 + 40 + 300),
    ];
    for (tier, expected, left_out) in cases {
        let motes = match tier {
            TierId::DesktopHigh => 1_500,
            TierId::DesktopLow => 1_000,
            TierId::MobileHigh => 600,
            TierId::MobileLow => 250,
        };
        let mut effects = WorldEffects::new(EffectLibrary::default_effects(), world_budget(tier));
        let mut life = AmbientLife::new(motes);
        life.set_zone(zone());
        life.step(&mut effects, &eye);
        effects.step(TICK);
        let stats = life.stats();
        let laid: Vec<(u32, u32)> =
            stats.live.iter().flatten().map(|live| (live.copies, live.motes)).collect();
        assert_eq!(laid, expected, "{tier}");
        let kinds: Vec<u32> = stats.live.iter().flatten().map(|live| live.kind).collect();
        assert_eq!(kinds, [1, 3, 2], "{tier}: in rank order");
        assert!(stats.motes <= motes, "{tier}: {} motes", stats.motes);
        assert_eq!(stats.left_out, left_out, "{tier}");
        let drawing = expected.iter().filter(|(copies, _)| *copies > 0).count() as u32;
        assert_eq!((stats.kinds(), stats.waiting, stats.missing), (drawing, 0, 0), "{tier}: kinds drawing");
        let copies: u32 = expected.iter().map(|(copies, _)| copies).sum();
        let mut frame = sapphire_look::VfxFrame::default();
        effects.append_frame(&mut frame, 1.0);
        assert_eq!(frame.stateless.len() as u32, copies, "{tier}: an instance a copy");
    }
}

/// A kind that stops ranking stops its copies, which play out; one coming back lays them again; the same air
/// step after step lays nothing more; a kind whose effect the library hasn't is counted and lays nothing.
#[test]
fn kinds_come_and_go_with_the_eye() {
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), world_budget(TierId::DesktopHigh));
    let mut life = AmbientLife::new(1_500);
    life.set_zone(zone());
    let cave = night([0.0, 0.0, 6.0]);
    life.step(&mut effects, &cave);
    effects.step(TICK);
    let instances = |effects: &mut WorldEffects| {
        let mut frame = sapphire_look::VfxFrame::default();
        effects.append_frame(&mut frame, 1.0);
        frame.stateless.len()
    };
    assert_eq!(instances(&mut effects), 11, "3 + 3 + 5 copies");
    for _ in 0..10 {
        life.step(&mut effects, &cave);
        effects.step(TICK);
    }
    assert_eq!(instances(&mut effects), 11, "the same air lays nothing more");
    // Out by the shrine: the dust and the fireflies stop, the pollen comes in.
    let open = night([0.0, 0.0, 20.0]);
    life.step(&mut effects, &open);
    effects.step(TICK);
    let kinds: Vec<u32> = life.stats().live.iter().flatten().map(|live| live.kind).collect();
    assert_eq!(kinds, [3, 0]);
    // The shrine's 3 and the pollen's 5, and the dust's 3 and the fireflies' 5 playing out, counted fading: 16
    // copies, ambient life's share of the tier's 64 effects, the pollen's sixth waiting; 1,370 drawn, within the
    // tier's 1,500.
    assert_eq!(instances(&mut effects), 3 + 5 + 3 + 5);
    let stats = life.stats();
    assert_eq!((stats.motes, stats.fading, stats.waiting), (120 + 500, 450 + 300, 1));
    for _ in 0..(7.0 / TICK) as u32 {
        life.step(&mut effects, &open);
        effects.step(TICK);
    }
    assert_eq!(instances(&mut effects), 3 + 6, "past the longest life, the stopped copies are gone");
    assert_eq!(life.stats().fading, 0);
    // A kind the library hasn't: counted, and nothing laid.
    let mut missing = zone();
    missing.kinds[0].effect = "no_such_motes".to_owned();
    life.set_zone(missing);
    life.step(&mut effects, &open);
    let stats = life.stats();
    assert_eq!((stats.missing, stats.live[1]), (1, None), "a missing kind takes no place");
}

/// The stateless slots the world draws this frame, playing copies and stopped ones alike: what the tier's motes
/// cap, read from the frame the renderer gets rather than the ambient life's own count.
fn drawn_slots(effects: &mut WorldEffects) -> u32 {
    let mut frame = sapphire_look::VfxFrame::default();
    effects.append_frame(&mut frame, 1.0);
    frame
        .stateless
        .iter()
        .map(|instance| frame.stateless_emitters[instance.emitter() as usize].emitter.slots())
        .sum()
}

/// Steps `life` and the world `steps` times in `air`, checking the world draws within `cap` at every step.
fn walk_within(life: &mut AmbientLife, effects: &mut WorldEffects, air: &AmbienceAir, steps: u32, cap: u32) {
    for step in 0..steps {
        life.step(effects, air);
        effects.step(TICK);
        let drawn = drawn_slots(effects);
        assert!(drawn <= cap, "step {step}: {drawn} slots drawn over {cap}: {:?}", life.stats());
    }
}

/// The motes drawn, kept and fading, never pass the tier's: on Mobile-Low, leaving the cave for the open, the
/// sparks and the pollen wait for the dust to drain before their copies come in.
#[test]
fn the_motes_drawn_never_pass_the_tiers() {
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), world_budget(TierId::MobileLow));
    let mut life = AmbientLife::new(250);
    life.set_zone(zone());
    walk_within(&mut life, &mut effects, &night([0.0, 0.0, 6.0]), 60, 250);
    assert_eq!(life.stats().motes, 150 + 80, "a copy of dust and two of the shrine's sparks");
    walk_within(&mut life, &mut effects, &night([0.0, 0.0, 20.0]), 1, 250);
    let stats = life.stats();
    // The sparks' third copy and the pollen's one wait while the dust's 150 fade: 20 spare.
    assert_eq!((stats.motes, stats.fading, stats.waiting), (80, 150, 2), "the copies wait: {stats:?}");
    assert_eq!(stats.left_out, 500, "the pollen past its one copy: {stats:?}");
    walk_within(&mut life, &mut effects, &night([0.0, 0.0, 20.0]), (7.0 / TICK) as u32, 250);
    let stats = life.stats();
    assert_eq!(
        (stats.motes, stats.fading, stats.waiting),
        (120 + 100, 0, 0),
        "the dust drained: the sparks whole, a copy of pollen: {stats:?}"
    );
}

/// A kind arriving ranked first over a full cap: the kind that still ranks keeps its copies throughout, and the
/// newcomer fills in as the one pushed out drains (1,000 motes, in Desktop-High's 16 copies).
#[test]
fn a_kind_ranked_first_fills_in_as_another_drains() {
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), world_budget(TierId::DesktopHigh));
    let mut life = AmbientLife::new(1_000);
    let volume = |shape, kind, priority, order| AmbienceVolume { shape, kind, priority, order };
    life.set_zone(ZoneAmbience {
        kinds: vec![
            ambience("ambient_pollen", 600, 0.0),
            ambience("ambient_embers", 400, 0.0),
            ambience("ambient_shrine_sparks", 400, 0.0),
        ],
        own: Some(1),
        volumes: vec![
            volume(sphere([0.0, 0.0, 0.0], 8.0), 0, 0, 0),
            volume(sphere([0.0, 0.0, 6.0], 3.0), 2, 5, 1),
        ],
    });
    let copies = |life: &AmbientLife| life.stats().live.map(|live| live.map_or(0, |live| live.copies));
    // The pollen's volume, then the zone's embers: 600 and 360 of 1,000.
    walk_within(&mut life, &mut effects, &night([0.0, 0.0, 0.0]), 60, 1_000);
    assert_eq!(copies(&life), [6, 6, 0]);
    // The shrine's sparks rank first: the embers, now third, have nothing left and fade; the pollen keeps its 6.
    let shrine = night([0.0, 0.0, 5.0]);
    walk_within(&mut life, &mut effects, &shrine, 1, 1_000);
    let stats = life.stats();
    assert_eq!(copies(&life), [1, 6, 0], "{stats:?}");
    assert_eq!((stats.fading, stats.waiting), (360, 9), "{stats:?}");
    for _ in 0..(7.0 / TICK) as u32 {
        walk_within(&mut life, &mut effects, &shrine, 1, 1_000);
        assert_eq!(copies(&life)[1], 6, "the pollen never fades: {:?}", life.stats());
    }
    let stats = life.stats();
    assert_eq!(copies(&life), [10, 6, 0], "{stats:?}");
    assert_eq!((stats.motes, stats.fading, stats.waiting), (1_000, 0, 0), "{stats:?}");
}

/// The probe's `cap` arm lays the tier's whole motes of the first kind that plays, and what's left to the next.
#[test]
fn the_cap_arm_lays_the_tiers_whole_motes() {
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), world_budget(TierId::DesktopHigh));
    let mut life = AmbientLife::new(1_500);
    life.set_zone(zone());
    life.set_arm(AmbienceArm::Cap);
    life.step(&mut effects, &night([0.0, 0.0, 6.0]));
    let stats = life.stats();
    assert_eq!(stats.live[0], Some(LiveKind { kind: 1, copies: 10, motes: 1_500 }), "{stats:?}");
    assert_eq!((stats.motes, stats.kinds()), (1_500, 1));
}

/// The `cap` arm passes ambient life's share of the world's effects: the lake's fireflies, 60 slots a copy, lay
/// Desktop-High's whole 1,500 motes in 25 copies, past the share's 16.
#[test]
fn the_cap_arm_passes_the_share_of_the_worlds_effects() {
    let budget = world_budget(TierId::DesktopHigh);
    assert_eq!(budget.max_effects / EFFECT_SHARE, 16);
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), budget);
    let mut life = AmbientLife::new(1_500);
    life.set_zone(zone());
    life.set_arm(AmbienceArm::Cap);
    life.step(&mut effects, &night([20.0, 0.0, 0.0]));
    let stats = life.stats();
    assert_eq!(stats.live[0], Some(LiveKind { kind: 2, copies: 25, motes: 1_500 }), "{stats:?}");
    assert_eq!((stats.motes, stats.waiting, stats.left_out), (1_500, 0, 0), "{stats:?}");
}

/// Ambient life holds at most a quarter of the world's effects, its copies kept and fading together
/// ([`EFFECT_SHARE`]), though it lays them before the placed effects start each step: on Mobile-High (32 effects), a
/// zone's 24 placed effects all start and none is dropped while three kinds of small copies, 12 of them asked for,
/// change rank about the eye, the copies stopped by a change fading within the share.
#[test]
fn ambient_life_leaves_the_placed_effects_the_rest_of_the_world() {
    let budget = world_budget(TierId::MobileHigh);
    let share = budget.max_effects / EFFECT_SHARE;
    assert_eq!(share, 8);
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), budget);
    let embers = rkyv::to_bytes::<rkyv::rancor::Error>(&sapphire_zone::CookedEffect {
        cell: None,
        effect: "ember_drift".to_owned(),
        position: [0.0, 1.0, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        hours: None,
        looped: true,
    })
    .expect("writes");
    let embers =
        rkyv::access::<sapphire_zone::ArchivedCookedEffect, rkyv::rancor::Error>(&embers).expect("reads");
    let placed = budget.max_effects - share;
    for index in 0..placed {
        let _ = effects.place(embers, sapphire_math::Mat4::from_translation(Vec3::X * index as f32));
    }
    // Sparks (40 a copy), fireflies and embers (60 a copy), each in a volume of its own: 6, 3 and 3 copies wanted,
    // all 600 of the tier's motes.
    let volume =
        |x: f32, kind, order| AmbienceVolume { shape: sphere([x, 0.0, 0.0], 4.0), kind, priority: 0, order };
    let mut life = AmbientLife::new(600);
    life.set_zone(ZoneAmbience {
        kinds: vec![
            ambience("ambient_shrine_sparks", 240, 20.0),
            ambience("ambient_fireflies", 180, 20.0),
            ambience("ambient_embers", 180, 20.0),
        ],
        own: None,
        volumes: vec![volume(0.0, 0, 0), volume(10.0, 1, 1), volume(20.0, 2, 2)],
    });
    // Back and forth across the three volumes, each nearest in turn ranking first, with time to drain between.
    let mut frame = sapphire_look::VfxFrame::default();
    let mut most = 0;
    for x in [0.0, 10.0, 20.0, 10.0, 0.0, 20.0, 0.0] {
        for step in 0..(3.0 / TICK) as u32 {
            life.step(&mut effects, &night([x, 0.0, 0.0]));
            effects.step(TICK);
            let stats = effects.stats();
            assert_eq!(
                stats.total_spawned,
                u64::from(placed),
                "at {x}, step {step}: every placed effect plays"
            );
            assert_eq!(stats.vfx.dropped_effects, 0, "at {x}, step {step}: none dropped");
            frame.clear();
            effects.append_frame(&mut frame, 1.0);
            let copies = frame.stateless.len() as u32;
            assert!(copies <= share, "at {x}, step {step}: {copies} copies: {:?}", life.stats());
            most = most.max(copies);
        }
    }
    assert_eq!(most, share, "ambient life lays copies up to its share");
    let stats = life.stats();
    assert!(stats.left_out > 0, "what's past the share is counted left out: {stats:?}");
}

/// The bright places of the motes `life`'s world draws with its eye at `eye`: each live particle's, by its instance
/// and its slot.
fn motes(effects: &mut WorldEffects, eye: Vec3) -> Vec<Option<Vec3>> {
    let mut frame = sapphire_look::VfxFrame::default();
    effects.set_wrap_center(eye);
    effects.append_frame(&mut frame, 1.0);
    let mut places = Vec::new();
    for instance in &frame.stateless {
        let emitter = frame.stateless_emitters[instance.emitter() as usize].emitter;
        let particles = (0..emitter.slots()).map(|slot| emitter.particle(instance, slot));
        places.extend(particles.map(|mote| mote.alive.then_some(mote.position)));
    }
    places
}

/// M6 N16: where the motes are depends on the world's clock and the eye that sees them, never on where the eye was as
/// they were laid, on the step that laid them, or on what else the world was playing. Every shipped ambient kind, laid
/// by an eye on its way, by one a tick further on at a walk's 8 m/s and a tick later, by one metres off, ten steps
/// later, and into a world whose first slots are taken, draws the same motes in the same places to the one eye that
/// then looks at the same tick, each slot of each copy matched with its own (so a mote born or gone a tick apart
/// fails). Laid at the eye itself, the first pair stood 0.13 m apart, 80 pixels a half metre from the camera; seeded
/// from its slot, a copy laid after one other effect drew motes of other places altogether; and aged from its own
/// start, a copy laid a tick later stood 3 to 15 mm off at the median, some born or gone (the fresh review, 12-13).
#[test]
fn neither_the_eye_the_step_nor_the_slot_that_laid_them_moves_a_mote() {
    let kinds = ["pollen", "fireflies", "cave_dust", "diamond_dust", "embers", "shrine_sparks"];
    for kind in kinds.map(|kind| format!("ambient_{kind}")) {
        let seen = |laid_at: Vec3, wait: u32, others: u32| {
            let library = EffectLibrary::default_effects();
            let mut effects = WorldEffects::new(library, world_budget(TierId::DesktopHigh));
            let mut life = AmbientLife::new(1_500);
            life.set_zone(ZoneAmbience {
                kinds: vec![ambience(&kind, 200, 0.0)],
                own: Some(0),
                volumes: Vec::new(),
            });
            let air = |eye: Vec3| night(eye.to_array());
            let other = effects.find("torch_flame").expect("shipped");
            for _ in 0..others {
                effects.spawn(other, Placement::at(Vec3::ZERO)).expect("room");
            }
            for _ in 0..wait {
                effects.step(TICK);
            }
            life.step(&mut effects, &air(laid_at));
            effects.step(TICK);
            let end = Vec3::new(678.3, 4.1, 512.2);
            for _ in wait..480 {
                life.step(&mut effects, &air(end));
                effects.step(TICK);
            }
            motes(&mut effects, end)
        };
        let first = Vec3::new(661.42, 3.7, 512.0);
        let expected = seen(first, 0, 0);
        let live = expected.iter().flatten().count();
        assert!(live > 20, "{kind}: {live} motes live");
        let tick = Vec3::new(8.0 * TICK, 0.0, 0.0);
        let cases =
            [(tick, 1, 0), (Vec3::new(-11.0, 1.9, 7.3), 0, 0), (tick * 10.0, 10, 0), (Vec3::ZERO, 0, 3)];
        for (moved, wait, others) in cases {
            let found = seen(first + moved, wait, others);
            assert_eq!(expected.len(), found.len(), "{kind}");
            let born = |motes: &[Option<Vec3>]| motes.iter().map(Option::is_some).collect::<Vec<_>>();
            assert_eq!(
                born(&expected),
                born(&found),
                "{kind}: laid {moved} off, {wait} steps later: born or gone"
            );
            let pairs = expected.iter().zip(&found).filter_map(|(a, b)| a.zip(*b));
            let apart = pairs.map(|(a, b)| a.distance(b)).fold(0.0, f32::max);
            assert!(
                apart < 2e-3,
                "{kind}: laid {moved} off, {wait} steps later, {others} slots on: {apart} m"
            );
        }
    }
}

/// After M6 Z3's review: a kind chosen again while its copies fade takes them back rather than lay copies of their
/// keys, so no mote draws twice. The pollen plays in the open, stops for a step in the cave, and is chosen again back
/// in the open: no two instances of one emitter share a seed, and its six copies play. Laid anew, its first copy took
/// the key of a fading one and drew each of its live motes twice, at double brightness.
#[test]
fn a_kind_chosen_again_while_it_fades_takes_its_copies_back() {
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), world_budget(TierId::DesktopHigh));
    let mut life = AmbientLife::new(1_500);
    life.set_zone(zone());
    let (open, cave) = (night([0.0, 0.0, 20.0]), night([0.0, 0.0, 6.0]));
    for _ in 0..120 {
        life.step(&mut effects, &open);
        effects.step(TICK);
    }
    life.step(&mut effects, &cave);
    effects.step(TICK);
    assert!(life.stats().fading >= 500, "the pollen fades: {:?}", life.stats());
    for _ in 0..30 {
        life.step(&mut effects, &open);
        effects.step(TICK);
    }
    let mut frame = sapphire_look::VfxFrame::default();
    effects.append_frame(&mut frame, 1.0);
    let mut seeds: Vec<(u32, u32)> =
        frame.stateless.iter().map(|instance| (instance.emitter(), instance.seed())).collect();
    let all = seeds.len();
    seeds.sort_unstable();
    seeds.dedup();
    assert_eq!(seeds.len(), all, "no two instances of one emitter share a seed");
    let pollen = life.stats().live.iter().flatten().find(|live| live.kind == 0).map(|live| live.copies);
    assert_eq!(pollen, Some(6), "the pollen's six copies play: {:?}", life.stats());
}

fn seeds(effects: &mut WorldEffects) -> Vec<u32> {
    let mut frame = sapphire_look::VfxFrame::default();
    effects.append_frame(&mut frame, 1.0);
    frame.stateless.iter().map(|motes| motes.seed()).collect()
}

#[test]
fn copy_256_keeps_the_first_256_seeds_and_gets_its_own() {
    let mut budget = world_budget(TierId::DesktopHigh);
    budget.max_effects = 300;
    budget.max_stateless = 300;
    let mut effects = WorldEffects::new(EffectLibrary::default_effects(), budget);
    let mut life = AmbientLife::new(256 * 150);
    life.set_zone(zone());
    life.set_arm(AmbienceArm::Cap);
    let air = night([0.0, 0.0, 6.0]);
    life.step(&mut effects, &air);
    effects.step(TICK);
    let before = seeds(&mut effects);
    assert_eq!(before.len(), 256);
    life.set_motes(257 * 150);
    life.step(&mut effects, &air);
    effects.step(TICK);
    let after = seeds(&mut effects);
    assert_eq!(&after[..256], before);
    assert_eq!(after.iter().collect::<std::collections::BTreeSet<_>>().len(), 257);
}

#[test]
fn replenishing_a_finite_copy_does_not_reuse_the_survivors_key() {
    let mut data = EffectLibrary::default_effects().effects().to_vec();
    let pollen = data.iter_mut().find(|effect| effect.name == "ambient_pollen").expect("pollen");
    let emitter = &mut pollen.emitters[0];
    emitter.spawn = sapphire_vfx::Spawn::Rate { per_second: 20.0, duration: 0.5 };
    emitter.lifetime = (0.5, 0.5);
    let slots = emitter.stateless().expect("stateless").slots();
    let library = EffectLibrary::new(data).expect("finite pollen");
    let mut effects = WorldEffects::new(library, world_budget(TierId::DesktopHigh));
    let mut life = AmbientLife::new(slots);
    life.set_zone(zone());
    let air = night([0.0, 0.0, 20.0]);
    let mut original = Vec::new();
    for tick in 0..70 {
        match tick {
            20 => life.set_motes(2 * slots),
            63 => life.set_arm(AmbienceArm::Off),
            64 => life.set_arm(AmbienceArm::On),
            _ => {}
        }
        life.step(&mut effects, &air);
        effects.step(TICK);
        if matches!(tick, 22 | 62..=65) {
            let mut drawn = seeds(&mut effects);
            drawn.sort_unstable();
            assert_eq!(drawn.len(), 2);
            assert_ne!(drawn[0], drawn[1]);
            if tick == 22 {
                original = drawn;
            } else {
                assert_eq!(drawn, original, "tick {tick}");
            }
        }
    }
}
