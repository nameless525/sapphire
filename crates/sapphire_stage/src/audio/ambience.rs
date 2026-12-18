//! A zone's ambience (M6 U7, spec §5.15): its emitters, beds and scatterers (`sapphire_zone::sounds`) chosen once a
//! frame, before the mixer's update, and handed to it as emitters, starts and the frame's parameters. Presentation
//! only: nothing here runs in a fixed step, reads the simulation's random stream or the OS's clock.
//!
//! - **The frame's parameters:** the hour, the ground's wetness as the frame shows it, the weather's
//!   precipitation, wind and thunder, the air's speed and its gust at the listener, and how far indoors the listener
//!   is, each set on every frame, sounds or not, under `sapphire_audio`'s names ([`HOUR`] and the rest), so a cue's curves and blends
//!   do the mixing. The gust is Y3's weighted by the air's speed up to the breeze's, so a gust in calm air is 0.
//!   Indoors moves over the room's fade, as its reverb does, so a cue's curve on it never steps.
//! - **Beds and emitters:** each in its window of hours, whose cue the mixer has, is a candidate within its reach: a
//!   bed within its edge of its shape (its share falling from 1 at the shape to 0 at the edge's end), an emitter
//!   within its cue's attenuation (`AudioSystem::cue_reach`). One handed over already stays `STAY` past either,
//!   and ranks `MARGIN` ahead. Of them, the closest (a bed by its share, an emitter by its distance over its
//!   reach) are chosen, [`MAX_HEARD`] at most and [`AMBIENCE_STREAMS`] of those whose cue streams, each an emitter
//!   of its own whose looped cue starts from silence and comes in over [`AMBIENCE_FADE`]. One left out fades to
//!   silence over it, holding its place, then its emitter goes and its loop ends (U3); within the caps, the mixer's
//!   ranking sends one virtual and back as it would any loop, and a streamed one yields its ring to a score or the
//!   conversation's line (U8b). A zone without sounds, or a scene with none, fades out what was handed over the same
//!   way. Each zone taken takes a new span of IDs, and a voice the mixer ended or never started is asked for again
//!   once an [`AMBIENCE_FADE`] at most, its picks from the ambience's own random stream.
//! - **Where they stand:** an emitter at its own point (its own height: occlusion's ray goes to it, not a metre
//!   over it as an actor's does, [`sounds_from`]); a bed at the listener, heard all round, its share
//!   [`Emitter::share`], and never occluded.
//! - **Scatterers:** sound `k` of a scatterer falls at `(k + ½ + jitter·(u − ½))·every` seconds of the world's clock,
//!   `u` a hash of its seed and `k`, at a place inside its shape drawn by the same hash: a function of the clock, so a
//!   paused clock draws nothing, a faster one more, and the same walk draws the same sounds. Each frame asks for those
//!   its clock passed, in their hours and within their cue's reach of the listener, four a frame at most, the rest
//!   counted; a clock stepped back walks on from where it got to, and one that leapt by more than a minute draws
//!   nothing for the leap.
//!
//! Nothing allocates in a frame once the zone's sounds are taken ([`Ambience::frame`]).

use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_audio::{
    AmbienceStats, CueRequest, CueTarget, Emitter, EmitterId, FrameParameters, GUST, HOUR, INDOORS,
    PRECIPITATION, ParameterValue, Rooms, Space, THUNDER, WETNESS, WIND, WIND_SPEED,
};
use sapphire_math::Vec3;
use sapphire_world::tod::VolumeShape;
use sapphire_world::weather::WeatherAudio;
use sapphire_zone::sounds::{MAX_BEDS, MAX_SCATTERERS, MAX_SOUND_EMITTERS};
use sapphire_zone::{CookedZoneSounds, Hours, ZoneShape};

/// The most beds and emitters handed to the mixer a frame: a quarter of Mobile-Low's real voices, so the zone's
/// ambience never crowds out a fight.
pub const MAX_HEARD: usize = 6;

/// The most of them whose cue streams (U8b) handed over at once, each a ring of the pool's while it's real: the
/// pool is a score's and the lines', so ambience takes few.
pub const AMBIENCE_STREAMS: usize = 3;

/// The most one-shots a scatterer asks for in a frame: a clock that ran fast skips the rest.
const MOST_FIRES: usize = 4;

/// The most starts the ambience asks for in a frame: each bed and emitter handed over, and every scatterer's most.
pub(crate) const MOST_REQUESTS: usize = MAX_HEARD + MAX_SCATTERERS * MOST_FIRES;

/// How far past its reach an emitter already handed over stays, and a bed past its edge, in metres, so one at the
/// edge doesn't come and go.
const STAY: f32 = 2.0;

/// How much closer a sound not yet handed over must be than one that is to take its place at the caps, so two
/// about as close don't trade places each time they cross.
const MARGIN: f32 = 0.1;

/// The seconds a sound handed over takes to come in from silence, and to go back to it once it's left out (its
/// hours shut, past its reach, crowded out or its zone gone): no loop starts at its level or stops at once.
pub const AMBIENCE_FADE: f32 = 1.0;

/// The longest the world's clock may move between two frames and still be walked, in seconds: past it, a leap (a
/// clock set, a restart), whose sounds nobody heard fall.
const LONGEST_STEP: f64 = 60.0;

/// The seconds `indoors` takes to move when the listener leaves for no room: a room's default fade.
const LEAVING_FADE: f32 = 0.5;

/// The first of ambience's emitter IDs: far above any actor's (`sapphire_cues::emitter_of`), and the app's own 0.
const FIRST_EMITTER: u32 = 0xA000_0000;

/// The IDs each zone's sounds take: its emitters', then its beds'. Each zone taken takes the next span (of
/// [`GENERATIONS`]), so a new zone's sound never stands on an ID the last zone's loop still plays on.
const IDS_PER_ZONE: u32 = 0x100;

/// How many spans there are before they come round again: far more than zones a loop could outlive.
const GENERATIONS: u32 = 0x1_0000;

const _: () = assert!(MAX_SOUND_EMITTERS + MAX_BEDS <= IDS_PER_ZONE as usize);

/// What the ambience asks of the mixer.
pub(crate) trait MixerKnows {
    /// The shared emitter budget left after the scene and fighters.
    fn slots(&self) -> usize {
        MAX_HEARD
    }

    /// How far from the listener `cue` is heard: its attenuation's `far`, infinite for a flat cue; none for one
    /// the mixer wasn't given, which plays nothing (`AudioSystem::cue_reach`).
    fn reach(&self, cue: AssetId) -> Option<f32>;
    /// Whether `cue`'s sounds stream.
    fn streams(&self, cue: AssetId) -> bool;
    /// Whether a voice plays on `emitter` (`AudioSystem::has_voice`).
    fn voiced(&self, emitter: EmitterId) -> bool;
}

/// Whether `emitter` is one of a zone's ambience's.
#[must_use]
pub(crate) fn is_ambience(emitter: EmitterId) -> bool {
    emitter.0 >= FIRST_EMITTER
}

/// How far over an emitter's position its sound comes from, in metres, for occlusion's ray: an actor's middle,
/// a metre over its feet, but an ambience emitter's own point (U6's note for U7).
#[must_use]
pub(crate) fn sounds_from(emitter: EmitterId) -> f32 {
    if is_ambience(emitter) { 0.0 } else { super::occlusion::SOUNDS_FROM }
}

/// What a frame of ambience reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hearing<'a> {
    /// The zone's sounds, in its own space, if it has any: the frame's parameters are set either way.
    pub sounds: Option<&'a Arc<CookedZoneSounds>>,
    /// Where the zone's origin lies in the world.
    pub origin: Vec3,
    pub listener: Vec3,
    /// The hour, 0 up to 24.
    pub hour: f32,
    /// How wet the ground is, as the frame shows it.
    pub wetness: f32,
    pub weather: WeatherAudio,
    pub rooms: Rooms<'a>,
    /// The world's clock, in seconds.
    pub seconds: f64,
    /// Real seconds since the last frame.
    pub dt: f32,
}

/// What a frame of ambience asks of the mixer: its emitters (points first, for occlusion to measure, then beds),
/// its starts, and the frame's parameters.
pub(crate) struct Asked<'a> {
    /// Emitters at their points, which occlusion measures.
    pub points: &'a [Emitter],
    /// Beds' emitters, at the listener, which it doesn't.
    pub beds: &'a [Emitter],
    pub requests: &'a [CueRequest],
    pub parameters: FrameParameters,
}

/// A bed or an emitter that may be handed over this frame.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    emitter: EmitterId,
    cue: AssetId,
    /// Where it stands, in the world.
    position: Vec3,
    /// A bed's share at the listener, or 1.
    share: f32,
    /// How close it is, 0 at its reach to 1 at the listener (or inside a bed's shape), [`MARGIN`] more for one
    /// handed over already: the greatest go first.
    closeness: f32,
    bed: bool,
    /// Whether its cue's sounds stream.
    streaming: bool,
    /// Whether it ranked within the caps.
    chosen: bool,
}

/// A bed or an emitter handed over: chosen, or fading out after it was left out.
#[derive(Clone, Copy, Debug)]
struct Held {
    emitter: EmitterId,
    /// Where it stands, in the world: a bed's follows the listener.
    position: Vec3,
    bed: bool,
    streaming: bool,
    /// Its share as heard, moving toward `target` by at most a frame's [`AMBIENCE_FADE`].
    level: f32,
    /// Its share while chosen, else 0.
    target: f32,
    /// Whether it's chosen this frame: one that isn't goes once its level is 0.
    chosen: bool,
    /// Seconds until its cue may be asked for again if the mixer has no voice for it.
    retry: f32,
}

/// Where a scatterer's clock got to.
#[derive(Clone, Copy, Debug)]
struct Scattering {
    /// The world's seconds its last frame read: none before its first.
    last: Option<f64>,
}

/// A zone's ambience as it plays. See the [module docs](self).
pub(crate) struct Ambience {
    /// The sounds it plays: a new zone's start it over.
    sounds: Option<Arc<CookedZoneSounds>>,
    /// Which span of IDs the sounds take ([`IDS_PER_ZONE`]).
    generation: u32,
    /// The beds and emitters handed over, by ID, ascending: [`MAX_HEARD`] at most, those fading out included.
    held: Vec<Held>,
    candidates: Vec<Candidate>,
    scattering: Vec<Scattering>,
    points: Vec<Emitter>,
    beds: Vec<Emitter>,
    requests: Vec<CueRequest>,
    /// How far indoors the listener is heard, moving toward where it is.
    indoors: f32,
    /// The fade `indoors` moves over: the room the listener is in, or was last in.
    indoors_fade: f32,
    stats: AmbienceStats,
}

impl Ambience {
    pub(crate) fn new() -> Self {
        Self {
            sounds: None,
            generation: 0,
            held: Vec::with_capacity(MAX_HEARD),
            candidates: Vec::with_capacity(MAX_BEDS + MAX_SOUND_EMITTERS),
            scattering: Vec::with_capacity(MAX_SCATTERERS),
            points: Vec::with_capacity(MAX_HEARD),
            beds: Vec::with_capacity(MAX_HEARD),
            requests: Vec::with_capacity(MOST_REQUESTS),
            indoors: 0.0,
            indoors_fade: LEAVING_FADE,
            stats: AmbienceStats::default(),
        }
    }

    /// The counters: the last frame's beds and emitters, and the scatterers' one-shots, all told.
    pub(crate) fn stats(&self) -> AmbienceStats {
        self.stats
    }

    /// No zone's sounds this frame: whatever was handed over fades out over [`AMBIENCE_FADE`], beds at the
    /// listener, and once all of it is silent the zone's sounds are let go.
    fn fade_out(&mut self, hearing: &Hearing<'_>) {
        self.leave_all(hearing.listener);
        self.settle(hearing.dt);
        self.stats.left_out = 0;
        if self.held.is_empty() {
            self.sounds = None;
        }
    }

    /// Everything handed over is left out this frame, unless chosen again; a bed stays at the listener.
    fn leave_all(&mut self, listener: Vec3) {
        for held in &mut self.held {
            (held.target, held.chosen) = (0.0, false);
            if held.bed {
                held.position = listener;
            }
        }
    }

    /// Moves each sound handed over toward its share, a fade at most, lets go of one left out once it's silent,
    /// and hands the rest to the mixer.
    fn settle(&mut self, dt: f32) {
        let step = if dt > 0.0 { dt / AMBIENCE_FADE } else { 0.0 };
        for held in &mut self.held {
            held.level += (held.target - held.level).clamp(-step, step);
            held.retry -= dt.max(0.0);
        }
        self.held.retain(|held| held.chosen || held.level > 0.0);
        let mut counts = (0, 0);
        for held in &self.held {
            let emitter = Emitter { share: held.level, ..Emitter::new(held.emitter, held.position, false) };
            if held.bed {
                self.beds.push(emitter);
                counts.0 += 1;
            } else {
                self.points.push(emitter);
                counts.1 += 1;
            }
        }
        (self.stats.beds, self.stats.emitters) = counts;
        self.stats.streamed = self.held.iter().filter(|held| held.streaming).count() as u32;
    }

    /// The mixer stopped every voice (a fight started over): what was handed over is handed over again, from
    /// silence, on the next frame.
    pub(crate) fn forget_heard(&mut self) {
        self.held.clear();
    }

    /// One frame of `hearing`: what to hand the mixer, and the frame's parameters over `base`'s, set whether the
    /// zone has sounds or not. `mixer` says what the mixer knows of a cue and an emitter. Allocates nothing once
    /// `hearing`'s sounds were taken.
    pub(crate) fn frame(
        &mut self,
        hearing: &Hearing<'_>,
        base: FrameParameters,
        mixer: &impl MixerKnows,
    ) -> Asked<'_> {
        profiling::scope!("Ambience::frame");
        self.points.clear();
        self.beds.clear();
        self.requests.clear();
        let parameters = self.parameters(hearing, base);
        // Losing a slot to a fighter retires that loop immediately. A normal change of
        // selection still fades out over AMBIENCE_FADE while it retains its slot.
        self.held.truncate(mixer.slots());
        match hearing.sounds {
            Some(sounds) => {
                if !self.sounds.as_ref().is_some_and(|taken| Arc::ptr_eq(taken, sounds)) {
                    self.take(sounds);
                }
                self.choose(hearing, mixer);
                self.scatter(hearing, mixer);
            }
            None => self.fade_out(hearing),
        }
        Asked { points: &self.points, beds: &self.beds, requests: &self.requests, parameters }
    }

    /// Starts `sounds` over, in the next span of IDs: what the last zone handed over fades out under its own, and
    /// every scatterer's clock starts from the next frame's.
    fn take(&mut self, sounds: &Arc<CookedZoneSounds>) {
        self.generation = (self.generation + 1) % GENERATIONS;
        for held in &mut self.held {
            held.target = 0.0;
        }
        self.scattering.clear();
        self.scattering.resize(sounds.scatterers.len(), Scattering { last: None });
        self.sounds = Some(Arc::clone(sounds));
    }

    /// The emitter ID of this zone's emitter `index`.
    fn emitter_id(&self, index: usize) -> EmitterId {
        EmitterId(FIRST_EMITTER + self.generation * IDS_PER_ZONE + index as u32)
    }

    /// The emitter ID of this zone's bed `index`.
    fn bed_id(&self, index: usize) -> EmitterId {
        self.emitter_id(MAX_SOUND_EMITTERS + index)
    }

    /// The levels of what's handed over, by ID.
    #[cfg(test)]
    pub(super) fn levels(&self) -> Vec<f32> {
        self.held.iter().map(|held| held.level).collect()
    }

    /// Where `emitter` is in [`Self::held`], if it is.
    pub(super) fn held_at(&self, emitter: EmitterId) -> Option<usize> {
        self.held.binary_search_by_key(&emitter, |held| held.emitter).ok()
    }

    /// The frame's parameters over `base`, `indoors` moved on toward where the listener is.
    fn parameters(&mut self, hearing: &Hearing<'_>, base: FrameParameters) -> FrameParameters {
        let indoors = match hearing.rooms.space_at(hearing.listener) {
            Space::Room(room) => {
                self.indoors_fade = hearing.rooms.rooms[room].fade;
                1.0
            }
            Space::Outdoors => 0.0,
        };
        let step = if self.indoors_fade > 0.0 { hearing.dt.max(0.0) / self.indoors_fade } else { 1.0 };
        self.indoors += (indoors - self.indoors).clamp(-step, step);
        if indoors == 0.0 && self.indoors == 0.0 {
            self.indoors_fade = LEAVING_FADE;
        }
        let weather = hearing.weather;
        // A gust is a rise over the air's speed: in calm air there's nothing to rise (as Y3's review found).
        let gust = weather.gust * weather.wind_speed.clamp(0.0, 1.0);
        let number = |value: f32| ParameterValue::Number(if value.is_finite() { value } else { 0.0 });
        let mut parameters = base;
        for (name, value) in [
            (HOUR, hearing.hour),
            (WETNESS, hearing.wetness),
            (PRECIPITATION, weather.precipitation),
            (WIND, weather.wind),
            (WIND_SPEED, weather.wind_speed),
            (GUST, gust),
            (THUNDER, weather.thunder),
            (INDOORS, self.indoors),
        ] {
            let room = parameters.set(name, number(value));
            debug_assert!(room, "the fight's parameters leave no room for {name:?}");
        }
        parameters
    }

    /// The beds and emitters to hand over: the closest within the caps, each new one started from silence once
    /// there's room, each left out fading to silence before it goes.
    fn choose(&mut self, hearing: &Hearing<'_>, mixer: &impl MixerKnows) {
        let Some(sounds) = self.sounds.clone() else { return };
        let local = hearing.listener - hearing.origin;
        let open = |hours: Option<Hours>| hours.is_none_or(|hours| hours.holds(hearing.hour));
        self.candidates.clear();
        for (index, bed) in sounds.beds.iter().enumerate() {
            // A cue the mixer wasn't given plays nothing: it takes no place.
            if !open(bed.hours) || mixer.reach(bed.cue).is_none() {
                continue;
            }
            let id = self.bed_id(index);
            let distance = VolumeShape::from_zone(bed.position, bed.shape).distance(local);
            let share = if distance <= 0.0 {
                1.0
            } else if bed.edge > 0.0 {
                (1.0 - distance / bed.edge).max(0.0)
            } else {
                0.0
            };
            // One handed over stays until it's STAY past its edge, silent there.
            let held = self.held_at(id).is_some();
            let stays = if held { distance < bed.edge + STAY } else { share > 0.0 };
            if stays {
                self.candidates.push(Candidate {
                    emitter: id,
                    cue: bed.cue,
                    position: hearing.listener,
                    share,
                    closeness: share + if held { MARGIN } else { 0.0 },
                    bed: true,
                    streaming: mixer.streams(bed.cue),
                    chosen: false,
                });
            }
        }
        for (index, emitter) in sounds.emitters.iter().enumerate() {
            if !open(emitter.hours) {
                continue;
            }
            // A cue the mixer wasn't given plays nothing: it takes no place.
            let Some(reach) = mixer.reach(emitter.cue) else { continue };
            let id = self.emitter_id(index);
            let held = self.held_at(id).is_some();
            let position = Vec3::from(emitter.position) + hearing.origin;
            let distance = position.distance(hearing.listener);
            let stays = if held { reach + STAY } else { reach };
            if distance.partial_cmp(&stays) != Some(std::cmp::Ordering::Less) {
                continue;
            }
            let closeness = if reach.is_finite() {
                (1.0 - distance / reach.max(f32::MIN_POSITIVE)).max(0.0)
            } else {
                1.0
            };
            self.candidates.push(Candidate {
                emitter: id,
                cue: emitter.cue,
                position,
                share: 1.0,
                closeness: closeness + if held { MARGIN } else { 0.0 },
                bed: false,
                streaming: mixer.streams(emitter.cue),
                chosen: false,
            });
        }
        // The closest first, ties by ID: the same frame chooses the same.
        self.candidates
            .sort_unstable_by(|a, b| b.closeness.total_cmp(&a.closeness).then(a.emitter.cmp(&b.emitter)));
        let (mut heard, mut streamed) = (0, 0);
        for candidate in &mut self.candidates {
            if heard == mixer.slots() || (candidate.streaming && streamed == AMBIENCE_STREAMS) {
                continue;
            }
            heard += 1;
            streamed += usize::from(candidate.streaming);
            candidate.chosen = true;
        }
        // What was handed over goes, unless it's chosen again.
        self.leave_all(hearing.listener);
        let mut left_out = 0_u32;
        for candidate in &self.candidates {
            if !candidate.chosen {
                left_out += 1;
                continue;
            }
            if let Some(at) = self.held_at(candidate.emitter) {
                let held = &mut self.held[at];
                (held.target, held.chosen) = (candidate.share, true);
                held.position = candidate.position;
                // A voice the mixer ended or never started (no output, a voice limit) is asked for again from
                // silence, once a fade at most, so a refusal isn't asked again every frame.
                if !mixer.voiced(candidate.emitter) && held.retry <= 0.0 {
                    (held.level, held.retry) = (0.0, AMBIENCE_FADE);
                    self.requests.push(CueRequest::new(candidate.cue, CueTarget::On(candidate.emitter)));
                }
                continue;
            }
            // A new one waits for room: those fading out still hold theirs.
            let streams_held = self.held.iter().filter(|held| held.streaming).count();
            if self.held.len() == mixer.slots() || (candidate.streaming && streams_held == AMBIENCE_STREAMS) {
                left_out += 1;
                continue;
            }
            let at = self.held.partition_point(|held| held.emitter < candidate.emitter);
            self.held.insert(
                at,
                Held {
                    emitter: candidate.emitter,
                    position: candidate.position,
                    bed: candidate.bed,
                    streaming: candidate.streaming,
                    level: 0.0,
                    target: candidate.share,
                    chosen: true,
                    retry: AMBIENCE_FADE,
                },
            );
            self.requests.push(CueRequest::new(candidate.cue, CueTarget::On(candidate.emitter)));
        }
        self.settle(hearing.dt);
        self.stats.left_out = left_out;
    }

    /// The scatterers' one-shots the world's clock passed this frame: none out of their hours, and past
    /// [`MOST_FIRES`] the rest counted, not drawn.
    fn scatter(&mut self, hearing: &Hearing<'_>, mixer: &impl MixerKnows) {
        let Some(sounds) = &self.sounds else { return };
        let now = hearing.seconds;
        for (scatterer, clock) in sounds.scatterers.iter().zip(&mut self.scattering) {
            let Some(last) = clock.last else {
                clock.last = Some(now);
                continue;
            };
            if now.partial_cmp(&last) != Some(std::cmp::Ordering::Greater) {
                // A clock held, or stepped back a little, walks on from where it got to, so nothing falls twice;
                // one set far back starts from there.
                if last - now > LONGEST_STEP {
                    clock.last = Some(now);
                }
                continue;
            }
            clock.last = Some(now);
            if now - last > LONGEST_STEP || !scatterer.hours.is_none_or(|hours| hours.holds(hearing.hour)) {
                continue;
            }
            // A cue the mixer wasn't given plays nothing.
            let Some(reach) = mixer.reach(scatterer.cue) else { continue };
            let every = f64::from(scatterer.every);
            let (first, end) = ((last / every).floor() as i64, (now / every).floor() as i64);
            let mut fired = 0;
            for k in first..=end {
                if fired == MOST_FIRES {
                    // The rest are skipped by count, one a k: the last k's sound may fall after now, in the
                    // next frame's walk, so it isn't counted here.
                    self.stats.scatter_skipped += u64::try_from(end - k).unwrap_or(0);
                    break;
                }
                let draw = Draw::new(scatterer.seed, k);
                let at =
                    (k as f64 + 0.5 + f64::from(scatterer.jitter) * (f64::from(draw.unit(0)) - 0.5)) * every;
                if !(at > last && at <= now) {
                    continue;
                }
                let place = Vec3::from(scatterer.position) + draw.inside(scatterer.shape) + hearing.origin;
                if place.distance(hearing.listener) < reach {
                    self.requests.push(CueRequest::new(scatterer.cue, CueTarget::At(place)));
                    fired += 1;
                    self.stats.scattered += 1;
                } else {
                    self.stats.scatter_skipped += 1;
                }
            }
        }
    }
}

/// A scatterer's draws for its sound `k`: numbers from a hash of its seed and `k` alone, so every machine and every
/// walk draws the same.
#[derive(Clone, Copy, Debug)]
struct Draw {
    seed: u64,
}

impl Draw {
    fn new(seed: u64, k: i64) -> Self {
        Self { seed: seed ^ (k as u64).wrapping_mul(0xD1B5_4A32_D192_ED03) }
    }

    /// Its `n`th number, from 0 up to 1, on a grid of 2^-24.
    fn unit(self, n: u64) -> f32 {
        let mut z = self.seed.wrapping_add(n.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Sample the local box so a narrow or rotated shape has the same acceptance rate as a cube.
    /// For a sphere or ellipsoid, reject points outside the unit ball before scaling.
    fn inside(self, shape: ZoneShape) -> Vec3 {
        let (bound, turn, round) = match shape {
            ZoneShape::Sphere { radius } => (Vec3::splat(radius), 0.0, true),
            ZoneShape::Box { half_extents, yaw } => (Vec3::from(half_extents), yaw.to_radians(), false),
            ZoneShape::Ellipsoid { radii, yaw } => (Vec3::from(radii), yaw.to_radians(), true),
        };
        for attempt in 0..32 {
            let n = 1 + 3 * attempt;
            let unit = Vec3::new(self.unit(n), self.unit(n + 1), self.unit(n + 2)) * 2.0 - Vec3::ONE;
            if round && unit.length_squared() > 1.0 {
                continue;
            }
            let offset = sapphire_zone::shape::turned_back((unit * bound).to_array(), -turn);
            if shape.holds(offset) {
                return Vec3::from(offset);
            }
        }
        Vec3::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_rotated_volumes_scatter_along_their_length() {
        let axes = [50.0, 1.0, 0.5];
        for shape in [
            ZoneShape::Box { half_extents: axes, yaw: 42.0 },
            ZoneShape::Ellipsoid { radii: axes, yaw: 42.0 },
        ] {
            let mut far = 0;
            for n in 0..2048 {
                let point = Draw::new(0x5EED, n).inside(shape);
                assert!(shape.holds(point.to_array()));
                assert_ne!(point, Vec3::ZERO);
                far += usize::from(point.length() > 25.0);
            }
            assert!(far > 500, "{shape:?}: {far} points outside the middle half");
        }
    }

    #[test]
    fn a_draw_repeats_and_falls_inside_its_shape() {
        let shapes = [
            ZoneShape::Sphere { radius: 5.0 },
            ZoneShape::Box { half_extents: [4.0, 1.0, 2.0], yaw: 30.0 },
            ZoneShape::Ellipsoid { radii: [6.0, 2.0, 3.0], yaw: -45.0 },
        ];
        for shape in shapes {
            for k in 0..200 {
                let draw = Draw::new(0x5EED, k);
                let place = draw.inside(shape);
                assert_eq!(place, Draw::new(0x5EED, k).inside(shape), "the same draw");
                assert!(shape.holds(place.to_array()), "{shape:?}: {place}");
                assert!((0.0..1.0).contains(&draw.unit(0)));
            }
        }
        assert_ne!(Draw::new(1, 0).unit(0), Draw::new(2, 0).unit(0), "another seed, another draw");
    }

    /// A mixer that has every cue, heard everywhere, none streamed, every voice playing.
    struct Knows;

    impl MixerKnows for Knows {
        fn reach(&self, _: AssetId) -> Option<f32> {
            Some(f32::INFINITY)
        }

        fn streams(&self, _: AssetId) -> bool {
            false
        }

        fn voiced(&self, _: EmitterId) -> bool {
            true
        }
    }

    /// The one-shots a frame at `seconds` of the world's clock asks for.
    fn fires(ambience: &mut Ambience, sounds: &Arc<CookedZoneSounds>, seconds: f64) -> usize {
        let hearing = Hearing {
            sounds: Some(sounds),
            origin: Vec3::ZERO,
            listener: Vec3::ZERO,
            hour: 12.0,
            wetness: 0.0,
            weather: WeatherAudio::default(),
            rooms: Rooms::NONE,
            seconds,
            dt: 1.0 / 60.0,
        };
        ambience.frame(&hearing, FrameParameters::NONE, &Knows).requests.len()
    }

    /// The review's eighth: a clock stepped back walks on from where it got to, so no sound falls twice, and past
    /// the cap the rest are counted without being drawn.
    #[test]
    fn a_scatterers_clock_stepped_back_fires_nothing_twice() {
        let sounds = Arc::new(CookedZoneSounds {
            scatterers: vec![sapphire_zone::sounds::CookedSoundScatterer {
                id: 1,
                name: "birds".to_owned(),
                position: [0.0; 3],
                shape: ZoneShape::Sphere { radius: 1.0 },
                every: 1.0,
                jitter: 0.0,
                seed: 7,
                cue: AssetId::from_text("a7000000-0000-4000-8000-000000000004"),
                hours: None,
            }],
            ..CookedZoneSounds::default()
        });
        let mut ambience = Ambience::new();
        assert_eq!(fires(&mut ambience, &sounds, 0.0), 0, "the first frame starts the clock");
        assert_eq!(fires(&mut ambience, &sounds, 3.0), 3, "at 0.5, 1.5 and 2.5 s");
        assert_eq!(fires(&mut ambience, &sounds, 2.0), 0, "a step back");
        assert_eq!(fires(&mut ambience, &sounds, 3.0), 0, "2.5 s fell already");
        assert_eq!(fires(&mut ambience, &sounds, 4.0), 1, "3.5 s");
        // Forty passed at once: four fire and the rest are counted.
        let skipped = ambience.stats().scatter_skipped;
        assert_eq!(fires(&mut ambience, &sounds, 44.0), MOST_FIRES);
        assert_eq!(ambience.stats().scatter_skipped - skipped, 40 - MOST_FIRES as u64);
    }

    /// A mixer whose every cue is heard 10 m and streams.
    struct Streaming;

    impl MixerKnows for Streaming {
        fn reach(&self, _: AssetId) -> Option<f32> {
            Some(10.0)
        }

        fn streams(&self, _: AssetId) -> bool {
            true
        }

        fn voiced(&self, _: EmitterId) -> bool {
            true
        }
    }

    /// Round 3 of the review: at the caps (three that stream), one handed over keeps its place against one closer
    /// by less than `MARGIN`, and gives it up, fading out first, to one closer by more.
    #[test]
    fn at_the_caps_a_sound_handed_over_keeps_its_place_within_the_margin() {
        let emitter = |x: f32, id: u64| sapphire_zone::sounds::CookedSoundEmitter {
            id,
            name: format!("e{id}"),
            position: [x, 0.0, 0.0],
            cue: AssetId::from_text("a7000000-0000-4000-8000-000000000003"),
            hours: None,
        };
        let sounds = Arc::new(CookedZoneSounds {
            emitters: vec![emitter(0.0, 1), emitter(1.0, 2), emitter(2.0, 3), emitter(-2.1, 4)],
            ..CookedZoneSounds::default()
        });
        let mut ambience = Ambience::new();
        let hear = |ambience: &mut Ambience, x: f32| {
            let hearing = Hearing {
                sounds: Some(&sounds),
                origin: Vec3::ZERO,
                listener: Vec3::new(x, 0.0, 0.0),
                hour: 12.0,
                wetness: 0.0,
                weather: WeatherAudio::default(),
                rooms: Rooms::NONE,
                seconds: 0.0,
                dt: 1.0 / 60.0,
            };
            let asked = ambience.frame(&hearing, FrameParameters::NONE, &Streaming);
            let points: Vec<EmitterId> = asked.points.iter().map(|point| point.id).collect();
            (asked.requests.iter().map(|request| request.target).collect::<Vec<_>>(), points)
        };
        let (started, _) = hear(&mut ambience, 0.0);
        assert_eq!(started.len(), 3, "the three closest");
        let (a, b, c, d) =
            (ambience.emitter_id(0), ambience.emitter_id(1), ambience.emitter_id(2), ambience.emitter_id(3));
        // The fourth is now 0.01 closer than the third: within the margin, nothing trades places.
        for _ in 0..60 {
            let (started, points) = hear(&mut ambience, -0.1);
            assert!(started.is_empty());
            assert_eq!(points, [a, b, c]);
        }
        // Now 0.09 closer, past the margin: the third fades out over a second, then the fourth starts.
        let mut starts = Vec::new();
        for _ in 0..70 {
            starts.extend(hear(&mut ambience, -1.0).0);
        }
        assert_eq!(starts, [CueTarget::On(d)]);
        assert_eq!(hear(&mut ambience, -1.0).1, [a, b, d]);
    }

    #[test]
    fn ambience_emitters_stand_apart_from_actors_and_sound_from_their_point() {
        assert!(
            is_ambience(EmitterId(FIRST_EMITTER))
                && is_ambience(EmitterId(FIRST_EMITTER + GENERATIONS * IDS_PER_ZONE - 1))
        );
        assert!(!is_ambience(EmitterId(0)) && !is_ambience(EmitterId(1 << 20)));
        assert_eq!(sounds_from(EmitterId(FIRST_EMITTER)), 0.0);
        assert_eq!(sounds_from(EmitterId(7)), super::super::occlusion::SOUNDS_FROM);
    }
}
