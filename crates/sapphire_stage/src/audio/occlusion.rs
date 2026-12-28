//! Occlusion (M6 U6, spec §5.15): how closed each audible emitter is to the listener, measured once a frame after
//! the frame's fixed steps and handed to the mixer as [`Emitter::occlusion`], which `sapphire_audio` turns into a
//! low-pass and a gain by the mix's curve. Presentation only: nothing here runs in a fixed step or reaches one.
//!
//! - **Rooms decide first** (M6 U5's [`Rooms`]): an emitter in another space than the listener's is closed by
//!   that, with no ray, since a room's walls are what its volume stands for. Rays go only where rooms can't say:
//!   to emitters in the listener's own room, or outdoors with it.
//! - **A ray** runs from the listener toward a point a metre over the emitter (an actor's emitter stands
//!   at its feet, `sapphire_cues::actor_emitter`), or to a zone's ambience emitter's own point, which stands where
//!   it sounds from (M6 U7, [`super::ambience::sounds_from`]), and stops half a metre before it, so the ground under it and
//!   whatever it stands against don't count. It meets the collision world's static [`Group::World`] colliders
//!   only, never a character or a hurtbox, and is cast through [`PhysicsWorld::cast_ray_tallied`], so the
//!   simulation's per-step tally ([`PhysicsWorld::take_stats`]) never sees it. A hit closes the emitter wholly;
//!   the mixer's attack and release make that a glide.
//! - **The player's own:** the played character's emitter is never closed by a room alone, since the listener is
//!   the camera, which can stand in another room than the character at a doorway for a moment: it takes a ray
//!   like any other, and the camera's own collision keeps the character in its sight.
//! - **Budgeted:** at most [`occlusion_rays`] rays a frame by tier. Of the emitters that need one, those that
//!   have no ray since they were first kept, or since a room last closed them, go first; among each, the one that
//!   has gone longest since its last ray (or since it was kept), counting the frames it was quiet, ties by
//!   [`EmitterId`]. So one newly heard goes before the rest, one heard again after a long quiet goes early, one
//!   heard again after a frame's gap can't jump the queue, and every emitter kept and in the listener's space is
//!   measured within ceil(emitters ÷ rays) frames of its last ray, however the rest come and go. One not
//!   measured keeps its last value.
//! - **Only what's wanted:** an emitter counts while a voice on it plays, real or virtual
//!   ([`AudioSystem::has_voice`]; a virtual voice's emitter is measured too, since it comes back real once it ranks
//!   loud enough, and its occlusion is part of how loud), or this frame asks for a sound on it; any other spends
//!   nothing and keeps its last value. A mix with no occlusion curve spends nothing at all.
//!
//! Nothing allocates once the stage has made room for 64 emitters (the mixer tracks as many); past that, the rest
//! are left open.

use sapphire_audio::{
    AudioBackend, AudioSystem, CueRequest, CueTarget, Emitter, EmitterId, LineRequest, OcclusionStats, Rooms,
    SpeechRequest,
};
use sapphire_math::Vec3;
use sapphire_physics::{Group, GroupMask, PhysicsWorld, QueryFilter, RayTally};
use sapphire_render::quality::TierId;

use super::ambience::sounds_from;

/// The rays a frame may cast on the desktops (M6 U6). The occlusion row allows 0.05 ms a frame there, and the kill
/// line is 5 µs a ray, so ten at the line: eight leaves a fifth of the row spare.
const DESKTOP_RAYS: u32 = 8;
/// Mobile-High's. Its row is 0.08 ms; allowing a phone's core half a desktop's speed, a ray at the kill line costs
/// 10 µs there, so eight fit: six leaves a quarter spare.
const MOBILE_HIGH_RAYS: u32 = 6;
/// Mobile-Low's, on the same row and the slowest cores: four leaves half of it spare.
const MOBILE_LOW_RAYS: u32 = 4;

/// The rays `tier` may cast for occlusion in a frame (M6 U6, spec §5.15). A per-tier constant, as
/// `MOBILE_LOW_REVERBS` is, not a `tiers.ron` setting: it's the row's budget, not a look.
#[must_use]
pub const fn occlusion_rays(tier: TierId) -> u32 {
    match tier {
        TierId::DesktopHigh | TierId::DesktopLow => DESKTOP_RAYS,
        TierId::MobileHigh => MOBILE_HIGH_RAYS,
        TierId::MobileLow => MOBILE_LOW_RAYS,
    }
}

/// How far over an emitter's position its sound comes from, in metres: an actor's emitter stands at its feet,
/// and a body sounds from about its middle.
pub(crate) const SOUNDS_FROM: f32 = 1.0;

/// How far short of where an emitter sounds from a ray stops, in metres: past a character's capsule (0.35 m), so
/// the wall an emitter stands against, or a crate it stands behind, closes it only if it's between.
pub(crate) const SHORT_OF: f32 = 0.5;

/// The most emitters measured at once: the mixer's own count of emitters it tracks.
pub(crate) const MAX_MEASURED: usize = sapphire_audio::MAX_EMITTERS;

/// What a ray may meet: scenery alone, every body left out.
const SCENERY: QueryFilter = QueryFilter::new(Group::World.mask()).excluding_groups(GroupMask::ALL);

/// One emitter as occlusion knows it.
#[derive(Clone, Copy, Debug)]
struct Measured {
    id: EmitterId,
    position: Vec3,
    /// As last measured, 0 open to 1 closed.
    occlusion: f32,
    /// Frames since its last ray, or since it was kept if none, counting those it was quiet.
    waited: u32,
    /// No ray since it was kept, or since a room last closed it: it goes before every emitter with one.
    fresh: bool,
    /// It needs a ray this frame: audible, in the listener's space, with a world to cast in.
    needs_ray: bool,
    /// In this frame's list.
    present: bool,
}

impl Measured {
    /// Its place in the queue for a ray, the greatest first.
    fn rank(&self) -> (bool, u32) {
        (self.fresh, self.waited)
    }
}

/// The emitters' occlusion as measured, and its counters. See the [module docs](self).
pub(crate) struct Occlusion {
    /// By [`EmitterId`], ascending.
    measured: Vec<Measured>,
    stats: OcclusionStats,
}

/// What a frame measures occlusion against.
pub(crate) struct Measure<'a> {
    /// The collision world, if the frame has one: none closes nothing by a ray.
    pub world: Option<&'a PhysicsWorld>,
    pub listener: Vec3,
    pub rooms: Rooms<'a>,
    /// The played character's emitter, which no room closes alone: the listener is the camera.
    pub own: Option<EmitterId>,
    /// The rays it may cast.
    pub budget: u32,
}

impl Occlusion {
    pub(crate) fn new() -> Self {
        Self { measured: Vec::with_capacity(MAX_MEASURED), stats: OcclusionStats::default() }
    }

    /// The counters, all told, and the last frame's rays against its budget.
    pub(crate) fn stats(&self) -> OcclusionStats {
        self.stats
    }

    /// Measures this frame's `emitters` and writes each one's [`Emitter::occlusion`]: by rooms, then by rays
    /// within the budget for those `audible` says are wanted, the rest keeping their last value. After the frame's
    /// fixed steps, before the mixer's update. Allocates nothing.
    pub(crate) fn measure(
        &mut self,
        at: &Measure<'_>,
        emitters: &mut [Emitter],
        audible: impl Fn(EmitterId) -> bool,
    ) {
        profiling::scope!("Occlusion::measure");
        self.follow(emitters);
        let listener_space = at.rooms.space_at(at.listener);
        let mut needing = 0_u32;
        for measured in &mut self.measured {
            measured.needs_ray = false;
            // Every frame counts, quiet ones too, so one heard again after a long quiet goes early.
            measured.waited = measured.waited.saturating_add(1);
            if !audible(measured.id) {
                continue;
            }
            if Some(measured.id) != at.own && at.rooms.space_at(measured.position) != listener_space {
                // Its next ray is its first since: it goes before those with one.
                measured.occlusion = 1.0;
                measured.fresh = true;
                self.stats.closed_by_room += 1;
            } else if at.world.is_none() {
                measured.occlusion = 0.0;
                measured.fresh = true;
            } else {
                measured.needs_ray = true;
                needing += 1;
            }
        }

        let mut tally = RayTally::default();
        let mut resolved = 0;
        if let Some(world) = at.world {
            while tally.rays < at.budget {
                // Fresh first, then the longest since its last ray, ties by ID: the list's order.
                let Some(next) = self
                    .measured
                    .iter_mut()
                    .filter(|measured| measured.needs_ray)
                    .reduce(|best, measured| if measured.rank() > best.rank() { measured } else { best })
                else {
                    break;
                };
                next.occlusion = if blocked(
                    world,
                    at.listener,
                    next.position + Vec3::Y * sounds_from(next.id),
                    &mut tally,
                ) {
                    1.0
                } else {
                    0.0
                };
                next.needs_ray = false;
                next.fresh = false;
                next.waited = 0;
                resolved += 1;
            }
        }

        self.stats.budget = at.budget;
        self.stats.rays_last_frame = tally.rays;
        self.stats.rays += u64::from(tally.rays);
        self.stats.rays_skipped += u64::from(needing - resolved);
        self.stats.narrow_tests += u64::from(tally.narrow_tests);
        for emitter in emitters {
            emitter.occlusion = self.occlusion_of(emitter.id);
        }
    }

    /// Keeps the frame's emitters in [`Self::measured`], by ID, where they stand now: those gone are forgotten,
    /// and those new start open, never measured.
    fn follow(&mut self, emitters: &[Emitter]) {
        for measured in &mut self.measured {
            measured.present = false;
        }
        for emitter in emitters {
            if let Ok(place) = self.measured.binary_search_by_key(&emitter.id, |measured| measured.id) {
                let measured = &mut self.measured[place];
                measured.position = emitter.position;
                measured.present = true;
            }
        }
        // The departed go before the new come in, so a full list makes room for this frame's.
        self.measured.retain(|measured| measured.present);
        for emitter in emitters {
            if self.measured.len() == MAX_MEASURED {
                break;
            }
            if let Err(place) = self.measured.binary_search_by_key(&emitter.id, |measured| measured.id) {
                self.measured.insert(
                    place,
                    Measured {
                        id: emitter.id,
                        position: emitter.position,
                        occlusion: 0.0,
                        waited: 0,
                        fresh: true,
                        needs_ray: false,
                        present: true,
                    },
                );
            }
        }
    }

    /// `emitter`'s occlusion as last measured: open for one not kept.
    fn occlusion_of(&self, emitter: EmitterId) -> f32 {
        self.measured
            .binary_search_by_key(&emitter, |measured| measured.id)
            .map_or(0.0, |place| self.measured[place].occlusion)
    }
}

/// Whether scenery stands between `listener` and an emitter sounding from `sounds_at`, by one tallied ray.
fn blocked(world: &PhysicsWorld, listener: Vec3, sounds_at: Vec3, tally: &mut RayTally) -> bool {
    let along = sounds_at - listener;
    let reach = along.length() - SHORT_OF;
    if reach.is_nan() || reach <= 0.0 {
        // At the emitter, or nowhere, nothing can stand between.
        return false;
    }
    world.cast_ray_tallied(listener, along, reach, &SCENERY, tally).is_some()
}

/// Whether a voice on `emitter` plays, real or virtual, or this frame asks for a sound on it: what occlusion
/// measures.
pub(crate) fn heard_or_asked<B: AudioBackend>(
    system: &AudioSystem<B>,
    emitter: EmitterId,
    cues: &[CueRequest],
    lines: &[LineRequest],
    speech: Option<SpeechRequest>,
) -> bool {
    let on = |target: CueTarget| target == CueTarget::On(emitter);
    system.has_voice(emitter)
        || cues.iter().any(|request| on(request.target))
        || lines.iter().any(|request| on(request.target))
        || speech.is_some_and(|speech| on(speech.target))
}

#[cfg(test)]
mod tests {
    use sapphire_assets::AssetId;
    use sapphire_assets::cue::{Bus, Cue, CueNode, HitstopResponse};
    use sapphire_assets::mix::Mix;
    use sapphire_assets::sound::DecodedSound;
    use sapphire_audio::{
        AudioFrame, CueRng, Listener, MockBackend, MockCall, Room, RoomShape, VoiceCaps, VoiceParams,
    };
    use sapphire_core::Name;
    use sapphire_physics::{ColliderId, Pose, Shape, StaticCollider, StaticShape};

    use super::*;
    use crate::audio::{CHARACTER, CueSounds, Held, Loaded, OfflineAudio, SceneSound, occlude};

    const DT: f32 = 1.0 / 60.0;
    const HIT: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000e7");
    const ENEMY: EmitterId = EmitterId(9);
    /// Where the listener stands: a camera's height over the ground at the origin.
    const LISTENER: Vec3 = Vec3::new(0.0, 1.6, 0.0);
    /// Where the enemy stands, 10 m ahead, behind the block when there is one.
    const BEHIND: Vec3 = Vec3::new(0.0, 0.0, -10.0);
    /// Where it stands in the open, off to the side of the block.
    const IN_VIEW: Vec3 = Vec3::new(8.0, 0.0, -10.0);

    fn shipped() -> Mix {
        Mix::from_document(include_str!("../../../../content/audio/game.mix.ron")).unwrap()
    }

    /// The ground, and a wall 4 m tall and 4 m wide halfway to [`BEHIND`] if `block`.
    fn world(block: bool) -> PhysicsWorld {
        let collider = |id: u32, half_extents: Vec3, at: Vec3| StaticCollider {
            id: ColliderId(id),
            shape: StaticShape::Convex(Shape::Box { half_extents }),
            pose: Pose::at(at),
            memberships: Group::World.mask(),
        };
        let mut colliders = vec![collider(0, Vec3::new(60.0, 0.5, 60.0), Vec3::new(0.0, -0.5, 0.0))];
        if block {
            colliders.push(collider(1, Vec3::new(2.0, 2.0, 0.25), Vec3::new(0.0, 2.0, -5.0)));
        }
        PhysicsWorld::new(colliders, 0).unwrap()
    }

    fn scene(tier: TierId) -> SceneSound {
        SceneSound {
            listener: Listener { position: LISTENER, ..Listener::default() },
            world_time_scale: 1.0,
            character: LISTENER,
            hitstop: false,
            tier,
            rooms: None,
            rooms_origin: Vec3::ZERO,
            weather: sapphire_world::weather::WeatherAudio::default(),
            ambience: None,
            hour: 0.0,
            wetness: 0.0,
            seconds: 0.0,
            thunders: Default::default(),
        }
    }

    /// A looped cue of the flat sound, `volume_db` up, as loud anywhere.
    fn looped(volume_db: f32) -> Cue {
        Cue {
            play: CueNode::one_of(vec![HIT]),
            volume_db: [volume_db, volume_db],
            pitch: [1.0, 1.0],
            attenuation: None,
            bus: Bus::Sfx,
            hitstop: HitstopResponse::Ignore,
            looped: true,
            ..Cue::default()
        }
    }

    fn flat_sound() -> DecodedSound {
        DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.5; 48_000] }
    }

    /// The mixer the stage drives, on the mock, with the shipped mix and a hit's cue, flat in level.
    fn mixer() -> AudioSystem<MockBackend> {
        let mut system = AudioSystem::new(MockBackend::new());
        system.set_mix(&shipped()).unwrap();
        system.add_sound(HIT, &flat_sound());
        system.add_cue(HIT, looped(0.0));
        system.backend_mut().take_calls();
        system
    }

    /// One frame as the stage plays it, the enemy at `enemy`: occlusion measured through `world`, then the
    /// mixer's update. What the mixer was told of its voices: each start's and each move's parameters.
    fn frame(
        system: &mut AudioSystem<MockBackend>,
        occlusion: &mut Occlusion,
        world: &PhysicsWorld,
        enemy: Vec3,
        cues: &[CueRequest],
    ) -> Vec<VoiceParams> {
        let scene = scene(TierId::DesktopHigh);
        let fight = CueSounds { requests: cues, scenery: Some(world), ..CueSounds::NONE };
        let mut emitters = [Emitter::new(ENEMY, enemy, false)];
        occlude(occlusion, system, &scene, &fight, cues, &mut emitters);
        let audio = AudioFrame { emitters: &emitters, cues, ..AudioFrame::new(DT, scene.listener) };
        system.update(&audio, &mut CueRng::new(1));
        system
            .backend_mut()
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::StartVoice { params, .. } | MockCall::SetVoice { params, .. } => Some(params),
                _ => None,
            })
            .collect()
    }

    #[track_caller]
    fn assert_closed(params: VoiceParams, closed: bool) {
        let curve = shipped().occlusion.unwrap();
        if closed {
            assert!((params.gain_db - curve.closed_db).abs() < 1e-3, "{params:?}");
            assert!((params.low_pass_hz - curve.closed_hz).abs() < 0.5, "{params:?}");
        } else {
            assert_eq!((params.gain_db, params.low_pass_hz), (0.0, f32::INFINITY), "{params:?}");
        }
    }

    /// The row's proof: a hit's cue at an emitter behind a block starts closed by the curve, its low-pass at the
    /// closed cutoff and its gain the closed gain, and the same cue with the block gone stays open. An emitter
    /// stepping behind the block while its voice sounds closes within the curve's attack, and stepping out again
    /// opens within its release.
    #[test]
    fn a_hit_behind_a_block_closes_its_low_pass_by_the_curve() {
        let hit = [CueRequest::new(HIT, CueTarget::On(ENEMY))];
        for block in [true, false] {
            let (mut system, mut occlusion) = (mixer(), Occlusion::new());
            let started = frame(&mut system, &mut occlusion, &world(block), BEHIND, &hit);
            assert_eq!(started.len(), 1);
            assert_closed(started[0], block);
            assert_eq!(
                occlusion.stats().rays_last_frame,
                1,
                "the hit's emitter is measured as it's asked for"
            );
            for _ in 0..30 {
                for params in frame(&mut system, &mut occlusion, &world(block), BEHIND, &[]) {
                    assert_closed(params, block);
                }
            }
        }

        let curve = shipped().occlusion.unwrap();
        let (mut system, mut occlusion, walled) = (mixer(), Occlusion::new(), world(true));
        assert_closed(frame(&mut system, &mut occlusion, &walled, IN_VIEW, &hit)[0], false);
        let mut last = None;
        let within = (curve.attack / DT).ceil() as usize;
        for _ in 0..within {
            last = frame(&mut system, &mut occlusion, &walled, BEHIND, &[]).last().copied().or(last);
        }
        assert_closed(last.expect("the voice moved"), true);
        assert_eq!(system.heard_occlusion(ENEMY), Some(1.0), "closed within {within} frames, its attack");
        let within = (curve.release / DT).ceil() as usize;
        for _ in 0..within {
            last = frame(&mut system, &mut occlusion, &walled, IN_VIEW, &[]).last().copied().or(last);
        }
        assert_closed(last.unwrap(), false);
    }

    /// `count` emitters in a row 7 m wide behind the wall, every ray to them through it.
    fn emitters(count: u32) -> Vec<Emitter> {
        (0..count)
            .map(|n| Emitter::new(EmitterId(100 + n), Vec3::new(n as f32 * 0.35 - 3.5, 0.0, -10.0), false))
            .collect()
    }

    /// No frame casts more than the tier's rays, and with more emitters than that, every audible one is measured
    /// within ceil(emitters ÷ rays) frames, one newly heard in its first; one not heard spends none.
    #[test]
    fn the_budget_holds_and_the_turns_go_round() {
        let world = world(true);
        let late = EmitterId(105);
        for tier in [TierId::DesktopHigh, TierId::MobileHigh, TierId::MobileLow] {
            let budget = occlusion_rays(tier);
            let mut emitters = emitters(21);
            let turn = emitters.len().div_ceil(budget as usize) as u32;
            let mut occlusion = Occlusion::new();
            let at =
                Measure { world: Some(&world), listener: LISTENER, rooms: Rooms::NONE, budget, own: None };
            let mut last_measured = [0u32; 21];
            for frame in 1..=60u32 {
                // One emitter is heard only from frame 30 on.
                occlusion.measure(&at, &mut emitters, |id| id != late || frame >= 30);
                let stats = occlusion.stats();
                assert!(stats.rays_last_frame <= budget, "{tier:?} cast {} rays", stats.rays_last_frame);
                for measured in &occlusion.measured {
                    let place = (measured.id.0 - 100) as usize;
                    if measured.waited == 0 {
                        last_measured[place] = frame;
                    }
                    if measured.id == late && frame < 30 {
                        assert_eq!(last_measured[place], 0, "unheard, it spends no ray");
                        continue;
                    }
                    if measured.id == late && frame == 30 {
                        assert_eq!(last_measured[place], 30, "newly heard, it goes first");
                    }
                    // Frames since its last ray, or since it was first heard if none yet: under a turn.
                    let heard_since = if measured.id == late { 30 } else { 1 };
                    let measured_at = last_measured[place];
                    let waited = if measured_at >= heard_since {
                        frame - measured_at
                    } else {
                        frame + 1 - heard_since
                    };
                    assert!(
                        waited < turn,
                        "{tier:?}: {:?} last measured at frame {measured_at} by frame {frame}, its turn {turn}",
                        measured.id,
                    );
                }
            }
            let stats = occlusion.stats();
            assert_eq!(stats.budget, budget);
            assert!(stats.rays_skipped > 0 && stats.narrow_tests > 0, "{stats:?}");
            assert!(emitters.iter().all(|emitter| emitter.occlusion == 1.0), "all behind the wall");
        }
    }

    /// An emitter in another space than the listener's is closed by its room with no ray; one in the listener's
    /// space takes a ray, and with no world nothing closes it.
    #[test]
    fn rooms_close_what_stands_elsewhere_with_no_ray() {
        let open = world(false);
        let shelter = shelter();
        let rooms = Rooms { rooms: &shelter, origin: Vec3::ZERO };
        let mut emitters = [Emitter::new(ENEMY, BEHIND, false), Emitter::new(EmitterId(10), IN_VIEW, false)];
        let mut occlusion = Occlusion::new();
        let at = Measure { world: Some(&open), listener: LISTENER, rooms, budget: 8, own: None };
        occlusion.measure(&at, &mut emitters, |_| true);
        assert_eq!([emitters[0].occlusion, emitters[1].occlusion], [1.0, 0.0]);
        let stats = occlusion.stats();
        assert_eq!((stats.closed_by_room, stats.rays), (1, 1), "the sheltered one took no ray");

        // The listener walks into the shelter: now the one outside is elsewhere.
        let inside = Measure { listener: BEHIND + Vec3::new(1.0, 1.6, 1.0), ..at };
        occlusion.measure(&inside, &mut emitters, |_| true);
        assert_eq!([emitters[0].occlusion, emitters[1].occlusion], [0.0, 1.0]);

        let nowhere = Measure { world: None, rooms: Rooms::NONE, ..at };
        occlusion.measure(&nowhere, &mut emitters, |_| true);
        assert_eq!([emitters[0].occlusion, emitters[1].occlusion], [0.0, 0.0]);
    }

    /// However the rest come and go, no emitter waits past its turn: with the budget's worth of lower-ID one-shots
    /// heard again every frame (each going quiet the frame between), one heard throughout is still measured within
    /// ceil(emitters ÷ rays) frames of its last ray, or of first being heard.
    #[test]
    fn one_shots_heard_again_starve_no_one() {
        let world = world(true);
        let steady = EmitterId(200);
        for tier in [TierId::DesktopHigh, TierId::MobileHigh, TierId::MobileLow] {
            let budget = occlusion_rays(tier);
            let mut emitters: Vec<Emitter> = (0..2 * budget)
                .map(|n| Emitter::new(EmitterId(100 + n), Vec3::new(n as f32 * 0.2 - 1.5, 0.0, -10.0), false))
                .collect();
            emitters.push(Emitter::new(steady, BEHIND, false));
            let turn = emitters.len().div_ceil(budget as usize) as u32;
            let mut occlusion = Occlusion::new();
            let at =
                Measure { world: Some(&world), listener: LISTENER, rooms: Rooms::NONE, budget, own: None };
            let mut last_ray = 0;
            for frame in 1..=120u32 {
                // Half the one-shots sound on odd frames and half on even: the budget's worth heard again each.
                occlusion.measure(&at, &mut emitters, |id| id == steady || (id.0 + frame).is_multiple_of(2));
                assert_eq!(
                    occlusion.stats().rays_last_frame,
                    budget,
                    "{tier:?}: more want a ray than it has"
                );
                let measured = occlusion.measured.iter().find(|measured| measured.id == steady).unwrap();
                if measured.waited == 0 {
                    last_ray = frame;
                }
                assert!(
                    frame - last_ray < turn,
                    "{tier:?}: last measured at frame {last_ray} by frame {frame}"
                );
            }
            assert_eq!(emitters.last().unwrap().occlusion, 1.0);
        }
    }

    fn shelter() -> [Room; 1] {
        [Room {
            position: BEHIND,
            shape: RoomShape::Box { half_extents: Vec3::splat(3.0) },
            priority: 1,
            reverb: Name::new("shelter"),
            outdoor: false,
            fade: 0.3,
        }]
    }

    /// One a room closed goes first once it needs a ray: stepping out of the shelter, it's measured that frame
    /// though the budget is one and others have waited.
    #[test]
    fn one_out_of_a_room_takes_the_next_ray() {
        let open = world(false);
        let shelter = shelter();
        let rooms = Rooms { rooms: &shelter, origin: Vec3::ZERO };
        let mut emitters = [
            Emitter::new(EmitterId(1), IN_VIEW, false),
            Emitter::new(EmitterId(2), -IN_VIEW, false),
            Emitter::new(ENEMY, BEHIND, false),
        ];
        let mut occlusion = Occlusion::new();
        let at = Measure { world: Some(&open), listener: LISTENER, rooms, budget: 1, own: None };
        for _ in 0..6 {
            occlusion.measure(&at, &mut emitters, |_| true);
        }
        assert_eq!(emitters[2].occlusion, 1.0, "sheltered");
        emitters[2].position = BEHIND + Vec3::new(0.0, 0.0, 6.0);
        occlusion.measure(&at, &mut emitters, |_| true);
        assert_eq!(emitters[2].occlusion, 0.0, "out of the shelter, it took the frame's one ray");
    }

    #[test]
    fn a_short_segment_leaves_the_frames_ray_for_the_wall() {
        let wall = world(true);
        let mut occlusion = Occlusion::new();
        let near = LISTENER - Vec3::Y * sounds_from(CHARACTER) + Vec3::X * 0.1;
        let mut emitters = [Emitter::new(CHARACTER, near, false), Emitter::new(ENEMY, BEHIND, false)];
        let at = Measure { world: Some(&wall), listener: LISTENER, rooms: Rooms::NONE, budget: 1, own: None };
        occlusion.measure(&at, &mut emitters, |_| true);
        assert_eq!([emitters[0].occlusion, emitters[1].occlusion], [0.0, 1.0]);
        assert_eq!(occlusion.stats().rays_last_frame, 1);
        assert_eq!(occlusion.stats().rays_skipped, 0);
    }

    /// The played character's emitter is never closed by a room alone: at a doorway, the camera outside and the
    /// character just in, it takes a ray and is open, while an enemy at the same spot is closed by the room.
    #[test]
    fn the_players_own_sounds_take_a_ray_at_a_doorway() {
        let open = world(false);
        let shelter = shelter();
        let rooms = Rooms { rooms: &shelter, origin: Vec3::ZERO };
        let doorway = BEHIND + Vec3::new(0.0, 0.0, 2.5);
        let listener = doorway + Vec3::new(0.0, 1.6, 3.0);
        assert_ne!(
            rooms.space_at(listener),
            rooms.space_at(doorway),
            "the camera is outside, the character in"
        );
        let mut emitters = [Emitter::new(CHARACTER, doorway, false), Emitter::new(ENEMY, doorway, false)];
        let mut occlusion = Occlusion::new();
        let at = Measure { world: Some(&open), listener, rooms, budget: 8, own: Some(CHARACTER) };
        occlusion.measure(&at, &mut emitters, |_| true);
        assert_eq!([emitters[0].occlusion, emitters[1].occlusion], [0.0, 1.0]);
        let stats = occlusion.stats();
        assert_eq!((stats.rays, stats.closed_by_room), (1, 1), "the character's took a ray");
    }

    #[test]
    fn a_fights_doorway_exemption_follows_its_controlled_emitter() {
        let open = world(false);
        let system = mixer();
        let mut scene = scene(TierId::DesktopHigh);
        let doorway = BEHIND + Vec3::new(0.0, 0.0, 2.5);
        scene.listener.position = doorway + Vec3::new(0.0, 1.6, 3.0);
        scene.rooms = Some(shelter().into());
        let mut occlusion = Occlusion::new();
        let ids = [CHARACTER, EmitterId(1), ENEMY];
        let mut emitters = ids.map(|id| Emitter::new(id, doorway, false));
        let cues = ids.map(|id| CueRequest::new(HIT, CueTarget::On(id)));
        for own in ids {
            let fight = CueSounds { controlled: Some(own), scenery: Some(&open), ..CueSounds::NONE };
            occlude(&mut occlusion, &system, &scene, &fight, &cues, &mut emitters);
            for emitter in emitters {
                assert_eq!(emitter.occlusion, if emitter.id == own { 0.0 } else { 1.0 });
            }
            assert_eq!(occlusion.stats().rays_last_frame, 1);
        }
    }

    /// A loop that went virtual behind a wall comes back real once the wall is gone: its emitter is still measured
    /// while its voice is virtual, so the occlusion its rank is heard through opens.
    #[test]
    fn a_virtual_voice_behind_a_wall_comes_back_real_once_the_wall_is_gone() {
        const LOUD: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000e8");
        const OTHER: EmitterId = EmitterId(10);
        let mut system = mixer();
        system.add_cue(LOUD, looped(6.0));
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 8 });
        let mut occlusion = Occlusion::new();
        let scene = scene(TierId::DesktopHigh);
        let mut run = |system: &mut AudioSystem<MockBackend>, world: &PhysicsWorld, cues: &[CueRequest]| {
            let fight = CueSounds { requests: cues, scenery: Some(world), ..CueSounds::NONE };
            let mut emitters = [Emitter::new(ENEMY, BEHIND, false), Emitter::new(OTHER, IN_VIEW, false)];
            occlude(&mut occlusion, system, &scene, &fight, cues, &mut emitters);
            let audio = AudioFrame { emitters: &emitters, cues, ..AudioFrame::new(DT, scene.listener) };
            system.update(&audio, &mut CueRng::new(1));
        };
        let (walled, open) = (world(true), world(false));
        let both = [CueRequest::new(LOUD, CueTarget::On(ENEMY)), CueRequest::new(HIT, CueTarget::On(OTHER))];
        run(&mut system, &walled, &both);
        for _ in 0..30 {
            run(&mut system, &walled, &[]);
        }
        let walled_stats = system.stats();
        assert_eq!((walled_stats.voices, walled_stats.virtual_voices), (1, 1), "{walled_stats:?}");
        assert_eq!(system.heard_occlusion(ENEMY), Some(1.0), "6 dB up, closed it's below the other");
        assert_eq!(walled_stats.voices_revived, 0);
        for _ in 0..60 {
            run(&mut system, &open, &[]);
        }
        assert_eq!(system.heard_occlusion(ENEMY), Some(0.0), "measured while virtual, it opened");
        assert!(system.stats().voices_revived > 0, "and came back real: {:?}", system.stats());
    }

    /// The wiring, through [`OfflineAudio::update`], the stage's own offline path: the fight's scenery and cues
    /// reach the measuring, a hit's emitter behind the wall is heard closed, and with no scenery it's open.
    #[test]
    fn the_offline_path_measures_what_the_fight_hands_it() {
        let walled = world(true);
        let hit = [CueRequest::new(HIT, CueTarget::On(ENEMY))];
        let emitters = [Emitter::new(ENEMY, BEHIND, false)];
        for (scenery, heard, rays) in [(Some(&walled), 1.0, 1), (None, 0.0, 0)] {
            let loaded = Loaded {
                cues: vec![(HIT, looped(0.0), vec![(HIT, Held::Whole(flat_sound()))])],
                score: None,
                voices: Vec::new(),
                lines_unloaded: 0,
                mix: Some(shipped()),
                mouths: std::collections::HashMap::new(),
                kept: 0,
                ambience: Vec::new(),
            };
            let mut offline = OfflineAudio::with_loaded(loaded, None).unwrap();
            let fight = CueSounds { requests: &hit, emitters: &emitters, scenery, ..CueSounds::NONE };
            offline.update(DT, scene(TierId::DesktopHigh), fight);
            assert_eq!(offline.system.heard_occlusion(ENEMY), Some(heard));
            let stats = offline.stats().occlusion;
            assert_eq!((stats.rays, stats.budget), (rays, occlusion_rays(TierId::DesktopHigh)), "{stats:?}");
        }
    }

    /// Once its emitters are known, measuring allocates nothing, emitters coming and going within the room kept.
    #[test]
    fn measuring_allocates_nothing() {
        let world = world(true);
        let mut all = emitters(40);
        let mut occlusion = Occlusion::new();
        let at =
            Measure { world: Some(&world), listener: LISTENER, rooms: Rooms::NONE, budget: 8, own: None };
        occlusion.measure(&at, &mut all, |_| true);
        let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
            for frame in 0..120_u32 {
                let some = if frame.is_multiple_of(3) { &mut all[..20] } else { &mut all[..] };
                occlusion.measure(&at, some, |id| id.0.is_multiple_of(2));
            }
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0);
        }
        assert!(occlusion.stats().rays > 0);
    }

    /// The per-step tally doesn't move: a scripted fight with occlusion casting against its world between every
    /// step has the same physics stats each step, and the same checksums, as the fight with none.
    #[test]
    fn rays_between_steps_leave_the_simulation_as_it_was() {
        use sapphire_gameplay::replay::{self, SCENARIOS};

        let scenario = replay::find_scenario(&SCENARIOS, "duel").expect("listed");
        let script = replay::find_script("fight").expect("listed");
        let run = |occluding: bool| {
            let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
            let mut occlusion = Occlusion::new();
            let mut steps = Vec::new();
            for tick in 0..u64::from(script.ticks) {
                sim.step(&script.actions(tick, &cast));
                steps.push((sim.stats().physics, sim.checksum()));
                if occluding {
                    // The duel's world is its floor alone, so each emitter stands 3 m under its actor: every
                    // ray then meets the floor and runs its narrow test against the simulation's own world.
                    let mut emitters: Vec<Emitter> = sim
                        .actors()
                        .map(|actor| {
                            Emitter::new(EmitterId(actor.id.raw()), actor.position - 3.0 * Vec3::Y, false)
                        })
                        .collect();
                    let at = Measure {
                        world: Some(sim.physics()),
                        listener: Vec3::new(0.0, 3.0, 8.0),
                        rooms: Rooms::NONE,
                        budget: 8,
                        own: None,
                    };
                    occlusion.measure(&at, &mut emitters, |_| true);
                }
            }
            (steps, occlusion.stats())
        };
        let (without, none) = run(false);
        let (with, cast) = run(true);
        assert_eq!(none.rays, 0);
        assert!(cast.rays > 0 && cast.narrow_tests > 0, "it cast: {cast:?}");
        assert_eq!(without.len(), with.len());
        for (tick, (a, b)) in without.iter().zip(&with).enumerate() {
            assert_eq!(a, b, "step {tick}");
        }
    }

    /// The occlusion row's ray half (M6 U6), for its kill line: each tier's rays a frame through this module's own
    /// measuring, against the generated district's static world (its ground and its blocks, cooked here from the
    /// document), a listener walking its avenue and 24 heard emitters on its streets, so rays run down open streets
    /// and across blocks alike. Prints µs a ray and a frame's total against the row (50 µs on the desktops, 80 on
    /// the phones) and the kill line (5 µs a ray), and fails on none of them, since a loaded machine would fail it.
    /// Only meaningful optimized, on a quiet machine:
    /// `cargo test -p sapphire_stage --release --locked --lib audio::occlusion::tests::what_occlusion_rays_cost -- --ignored --nocapture --test-threads=1`.
    #[test]
    #[ignore = "prints what occlusion's rays cost: run it optimized, by hand"]
    fn what_occlusion_rays_cost() {
        use sapphire_physics::ColliderSet;
        use sapphire_synthetic_zone::district;
        use sapphire_time::Stopwatch;

        const ROUNDS: usize = 12;
        const FRAMES: usize = 240;
        let cooked = district::colliders().cook().unwrap().to_cooked().unwrap();
        let world = PhysicsWorld::from_cooked(ColliderSet::read(&cooked).unwrap(), 0).unwrap();
        let streets = [-district::CELL_SIZE, 0.0, district::CELL_SIZE];
        let mut emitters: Vec<Emitter> = (0..24u32)
            .map(|n| {
                let along = (n / 3) as f32 * 14.0 - 49.0;
                Emitter::new(EmitterId(n), Vec3::new(streets[(n % 3) as usize], 0.0, along), false)
            })
            .collect();
        for tier in [TierId::DesktopHigh, TierId::MobileHigh, TierId::MobileLow] {
            let budget = occlusion_rays(tier);
            let (mut frames, mut rays, mut hits) = (Vec::new(), 0u64, 0usize);
            for _ in 0..ROUNDS {
                let mut occlusion = Occlusion::new();
                for frame in 0..FRAMES {
                    let listener = Vec3::new(0.0, 1.6, frame as f32 * 0.5 - 60.0);
                    let at = Measure { world: Some(&world), listener, rooms: Rooms::NONE, budget, own: None };
                    let timer = Stopwatch::start();
                    occlusion.measure(&at, &mut emitters, |_| true);
                    frames.push(timer.elapsed());
                    hits += emitters.iter().filter(|emitter| emitter.occlusion == 1.0).count();
                }
                rays += occlusion.stats().rays;
            }
            frames.sort_unstable();
            let (fastest, median) = (frames[0], frames[frames.len() / 2]);
            let micros = |time: std::time::Duration| time.as_secs_f64() * 1e6;
            let row = if matches!(tier, TierId::DesktopHigh | TierId::DesktopLow) { 50.0 } else { 80.0 };
            let per_frame = rays as f64 / (ROUNDS * FRAMES) as f64;
            #[allow(clippy::print_stdout, reason = "printing the numbers is this test's whole job")]
            {
                println!(
                    "{tier:?}: {budget} rays a frame ({per_frame:.1} cast), a frame {:.2} us, median {:.2} us ({:.0}% of its \
                     {row} us row); {:.2} us a ray at the median against the kill line's 5; {:.0}% of emitters closed",
                    micros(fastest),
                    micros(median),
                    micros(median) / row * 100.0,
                    micros(median) / per_frame,
                    hits as f64 / (ROUNDS * FRAMES * emitters.len()) as f64 * 100.0
                );
            }
        }
    }
}
