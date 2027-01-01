//! [`TimelinePlayer`]: one playhead over a timeline, and what its tracks say there.

use std::sync::Arc;
use std::time::Duration;

use crate::focus::ShotFocus;
use glam::{Mat3, Quat, Vec3};
use sapphire_core::Name;
use sapphire_look::PostParams;
use sapphire_time::{Stopwatch, TICK_HZ};
use sapphire_timeline::{
    CameraKey, CameraTrack, CookedCharacter, CookedCue, Ease, EyeRule, LookKey, MAX_FACE_CURVES, PlaceKey,
    PostParameter, ScalarKey, Timeline, TimelineClock,
};

/// Where a timeline's own space sits in the world: a cutscene's is the zone's own, and a cinematic's sits on
/// who cast it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Origin {
    pub position: Vec3,
    /// About +Y, from +Z toward +X.
    pub yaw: f32,
}

impl Origin {
    pub(crate) fn point(&self, local: [f32; 3]) -> Vec3 {
        self.position + Quat::from_rotation_y(self.yaw) * Vec3::from(local)
    }
}

/// Where the simulation is, for a timeline on its steps: from `Simulation::timeline`, with the frame's
/// interpolation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepClock {
    /// Steps the run has taken.
    pub taken: u32,
    /// How far this frame draws between the last step and the next, as poses do.
    /// Clamped to 0–1; a nonfinite value draws the previous step (0).
    pub alpha: f32,
}

/// How far along a player is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playing {
    /// Its tracks are in charge, and if it's on [`TimelineClock::Real`] the simulation is held.
    Yes,
    /// It reached its end, and has let go of everything. The director's blend out goes on without it.
    Finished,
    /// As [`Self::Finished`], by a skip.
    Skipped,
}

/// The shot the camera track has at the playhead, in the world, in the terms of the director's takeover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub eye: Vec3,
    /// Turns +Z to where it looks and +Y to its up.
    pub rotation: Quat,
    /// The full vertical field of view, in radians.
    pub fov_y: f32,
    /// This frame crossed a [`Ease::Cut`] key: the renderer's history is no use to it, nor the eye's last
    /// place.
    pub cut: bool,
    /// What the shot keeps sharp (M5 L8), if either key around the playhead has focus: for a
    /// [`FocusFollow`](crate::FocusFollow) to find and hand post.
    pub focus: Option<ShotFocus>,
}

/// How a camera track blends and treats the eye, for the director's takeover terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraTerms {
    pub blend_in: f32,
    pub blend_out: f32,
    pub eye: EyeRule,
}

/// The line up at the playhead, as keys for `sapphire_loc`. It's never text, so a language change is
/// nothing to do with a timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subtitle<'a> {
    pub key: &'a str,
    pub speaker: Option<&'a str>,
}

/// Where a track has a character stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Its feet.
    pub position: Vec3,
    /// About +Y; 0 faces +Z.
    pub yaw: f32,
}

/// What a character's track says at the playhead: what goes in the combat slot of its `GraphInput`, as the
/// animation graph's own row, and where it stands. With no row, the slot is empty, which is how a character
/// is handed back: the graph's exit decay blends it out of the last row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterCue {
    /// The row's move name in its graph.
    pub row: Option<Name>,
    /// Which playing this is, of this timeline's for it: what makes two plays of one row a transition.
    pub serial: u32,
    /// How far into the row, in ticks of 1/60 s: the units the slot takes.
    pub position_ticks: f64,
    /// `None` if its track has no places, so it stands where it is.
    pub placed: Option<Placed>,
    /// The expression its face shows, from the last face key the playhead has passed: `None` before the
    /// first, and the face is its own (M5 C5).
    pub face: Option<FaceCue>,
    /// Where it looks, in the world: `None` before its first look key or from one that hands the look back
    /// (M5 C5).
    pub look: Option<Vec3>,
    /// The presets its face curves drive at the playhead (M6 A23), in the track's order: a curve drives from
    /// its first key's time to its last's, and is `None` outside them.
    pub curves: [Option<CurveCue>; MAX_FACE_CURVES],
    /// The face clip playing at the playhead (M6 A23), if one is.
    pub face_clip: Option<FaceClipCue>,
}

/// A preset a face curve drives at the playhead (M6 A23): what a face layer (`sapphire_anim::FaceLayer`) shows
/// of it, over the rest of the face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveCue {
    /// The expression preset, by its VRM name's hash.
    pub expression: Name,
    /// 0 to 1, by the keys around the playhead and the later one's ease.
    pub weight: f32,
}

/// A face clip at the playhead (M6 A23): a clip of morph weights alone, over whatever the body plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceClipCue {
    /// The clip block of the character's graph, by its name's hash.
    pub clip: Name,
    /// Seconds since its span started, so two touching spans of one clip are two plays, the second from its
    /// start: past the clip's end, a face layer holds its last frame.
    pub seconds: f32,
}

/// A face key at the playhead: what a face layer (`sapphire_anim::FaceLayer`) is asked to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceCue {
    /// The expression preset, by its VRM name's hash.
    pub expression: Name,
    pub weight: f32,
    /// Seconds to blend to it.
    pub blend: f32,
    /// Which of the track's face keys it is, from 1: a new one is a new expression to blend to.
    pub key: u32,
    /// Seconds since the playhead passed its key: how far into its blend a face should be.
    pub since: f32,
}

/// A hold that's wanted at the playhead (M7 Q1): which of the book's, and who takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldCue<'a> {
    /// Its name in the book of holds.
    pub hold: Name,
    /// When it began, in the timeline's seconds: what tells it from the same hold begun anew as this one ends.
    pub from: f32,
    who: &'a [u64],
}

impl<'a> HoldCue<'a> {
    /// The roles that take it, in the order the book lists its people.
    pub fn who(self) -> impl ExactSizeIterator<Item = Name> + 'a {
        self.who.iter().map(|role| Name::from_u64(*role))
    }
}

/// A cue the playhead reached since the last advance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FiredCue {
    pub cue: Name,
    /// Where it happens.
    pub place: Vec3,
}

/// What a player has done, for the frame's stats (rule R9). No row of §3.2 budgets a sequencer: it costs
/// binary searches, and `sequencer_bench` has what they come to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SequencerStats {
    pub advances: u64,
    /// Cues the playhead reached.
    pub cues_fired: u64,
    /// Cues a skip jumped, which are transient and never fire.
    pub cues_skipped: u64,
    pub last_advance: Duration,
    pub longest_advance: Duration,
}

/// Plays a [`Timeline`]'s presentation half. See the [crate docs](crate). Allocates only in [`Self::new`].
#[derive(Clone, Debug)]
pub struct TimelinePlayer {
    timeline: Arc<Timeline>,
    origin: Origin,
    /// Unrolled camera bearings at the keys, so a seek through a pole agrees with a slow tilt.
    bearings: Vec<Bearing>,
    /// Whether the way to each key from the one before passes straight over or under the eye.
    through_pole: Vec<bool>,
    /// Real-time accumulation stays precise even on hour-long timelines.
    elapsed: f64,
    /// Sample in track precision.
    playhead: f32,
    /// Where it was at the last advance's start.
    before: f32,
    state: Playing,
    /// The next cue the playhead hasn't reached, and the first of those the last advance fired.
    next_cue: usize,
    fired_from: usize,
    stats: SequencerStats,
}

impl TimelinePlayer {
    /// Ready at its first moment. The timeline's tracks were checked when it was read.
    #[must_use]
    pub fn new(timeline: Arc<Timeline>, origin: Origin) -> Self {
        let (mut bearings, mut through_pole) = (Vec::new(), Vec::new());
        if let Some(camera) = &timeline.presentation.camera {
            let mut bearing = Bearing::default();
            for key in &camera.keys {
                if key.ease == Ease::Cut {
                    bearing = Bearing::default();
                }
                let next = bearing.follow(Vec3::from(key.look_at) - Vec3::from(key.eye));
                through_pole.push(next.inverted != bearing.inverted);
                bearing = next;
                bearings.push(bearing);
            }
            // An opening vertical shot borrows its first defined side, up to the first cut.
            for i in (1..bearings.len()).rev() {
                if bearings[i - 1].side.is_none() && camera.keys[i].ease != Ease::Cut {
                    bearings[i - 1] = bearings[i];
                }
            }
        }
        Self {
            bearings,
            through_pole,
            timeline,
            origin,
            elapsed: 0.0,
            playhead: 0.0,
            before: 0.0,
            state: Playing::Yes,
            next_cue: 0,
            fired_from: 0,
            stats: SequencerStats::default(),
        }
    }

    /// Moves the playhead for this frame: `real_dt` is the frame's unscaled seconds, 0 while paused, for a
    /// timeline on [`TimelineClock::Real`]. `steps` is the run's progress for one on
    /// [`TimelineClock::Steps`], `None` once it's over. So a time scale, or a stop, slows the world under a
    /// timeline and not the timeline itself.
    pub fn advance(&mut self, real_dt: f32, steps: Option<StepClock>) {
        profiling::scope!("TimelinePlayer::advance");
        let stopwatch = Stopwatch::start();
        self.before = self.playhead;
        self.fired_from = self.next_cue;
        if self.state == Playing::Yes {
            let length = self.length();
            let at = match self.presentation_clock() {
                // Past a frame's worth of nothing: a nonfinite or negative step moves nothing.
                TimelineClock::Real => {
                    self.elapsed + if real_dt.is_finite() { f64::from(real_dt.max(0.0)) } else { 0.0 }
                }
                // What's drawn is between the last two steps, as poses are.
                TimelineClock::Steps => match steps {
                    Some(steps) => {
                        let alpha = if steps.alpha.is_finite() { steps.alpha.clamp(0.0, 1.0) } else { 0.0 };
                        f64::from((steps.taken as f32 - 1.0 + alpha) / TICK_HZ as f32)
                    }
                    None => f64::from(length),
                },
            };
            self.elapsed = at.clamp(self.elapsed, f64::from(length));
            self.playhead = self.elapsed as f32;
            let cues = &self.timeline.presentation.cues;
            self.next_cue += cues[self.next_cue..].partition_point(|cue| cue.at <= self.playhead);
            self.stats.cues_fired += (self.next_cue - self.fired_from) as u64;
            if self.elapsed >= f64::from(length) {
                self.state = Playing::Finished;
            }
        }
        let elapsed = stopwatch.elapsed();
        self.stats.advances += 1;
        self.stats.last_advance = elapsed;
        self.stats.longest_advance = self.stats.longest_advance.max(elapsed);
    }

    /// Lets go of everything at once, and says how far it had got, in milliseconds, for a replay to record.
    /// Cues it jumps never fire: they're transient, and there's nothing they could reach that's kept. A post
    /// offset drops to nothing, as a cut would. For a timeline on the steps, the app then runs the steps
    /// the simulation still holds; see `sapphire_gameplay`'s `timeline` module.
    pub fn skip(&mut self) -> u32 {
        let at_ms = (self.playhead * 1000.0) as u32;
        if self.state == Playing::Yes {
            let cues = self.timeline.presentation.cues.len();
            self.stats.cues_skipped += (cues - self.next_cue) as u64;
            self.next_cue = cues;
            self.fired_from = cues;
            self.playhead = self.length();
            self.elapsed = f64::from(self.playhead);
            self.before = self.playhead;
            self.state = Playing::Skipped;
        }
        at_ms
    }

    #[must_use]
    pub fn state(&self) -> Playing {
        self.state
    }

    /// Whether the app should run no fixed steps this frame: a cutscene, until it ends or is skipped.
    #[must_use]
    pub fn holds_simulation(&self) -> bool {
        self.state == Playing::Yes && self.presentation_clock() == TimelineClock::Real
    }

    /// The playhead, in seconds.
    #[must_use]
    pub fn playhead(&self) -> f32 {
        self.playhead
    }

    #[must_use]
    pub fn length(&self) -> f32 {
        self.timeline.presentation.length
    }

    fn presentation_clock(&self) -> TimelineClock {
        self.timeline.presentation.clock
    }

    /// How its camera track blends, if it has one.
    #[must_use]
    pub fn camera_terms(&self) -> Option<CameraTerms> {
        let camera = self.timeline.presentation.camera.as_ref()?;
        Some(CameraTerms { blend_in: camera.blend_in, blend_out: camera.blend_out, eye: camera.eye })
    }

    /// The shot at the playhead. `None` with no camera track, or once it's over: the director blends back.
    #[must_use]
    pub fn shot(&self) -> Option<Shot> {
        if self.state != Playing::Yes {
            return None;
        }
        let camera = self.timeline.presentation.camera.as_ref()?;
        let (eye, look_at, roll, fov) = sample_camera(camera, self.playhead);
        let forward = (Vec3::from(look_at) - Vec3::from(eye)).normalize_or(Vec3::Z);
        let eye = self.origin.point(eye);
        let from = camera.keys.partition_point(|key| key.at <= self.before);
        let to = camera.keys.partition_point(|key| key.at <= self.playhead);
        let cut = camera.keys[from..to].iter().any(|key| key.ease == Ease::Cut);
        let (before, after, share) = between(&camera.keys, self.playhead, |key| key.at, |key| key.ease);
        let focus = ShotFocus::between(before, after, share, &self.origin);
        let bearing = self.bearings[to.saturating_sub(1)];
        // The keys say which way the view goes, not each sample: rounding turns a bearing this near the pole.
        let bearing = if self.through_pole.get(to) == Some(&true) {
            bearing.through_pole(forward)
        } else {
            bearing.follow(forward)
        };
        let rotation = (Quat::from_rotation_y(self.origin.yaw) * bearing.rotation(forward, roll)).normalize();
        Some(Shot { eye, rotation, fov_y: fov.to_radians(), cut, focus })
    }

    /// Where the view will jump to in the next `within` seconds, in order: each camera cut's eye, and the
    /// first shot's before the playhead has moved, since the blend in heads there. What streaming asks for
    /// ahead, so that a cut never lands on cells not yet there (M3 Q3). Nothing once it's over.
    pub fn cuts_ahead(&self, within: f32) -> impl Iterator<Item = Vec3> + '_ {
        let keys = match (&self.timeline.presentation.camera, self.state) {
            (Some(camera), Playing::Yes) => &camera.keys[..],
            _ => &[],
        };
        let starting = self.playhead <= 0.0;
        let from = if starting { 0 } else { keys.partition_point(|key| key.at <= self.playhead) };
        let to = keys.partition_point(|key| key.at <= self.playhead + within.max(0.0));
        // The opening key holds even before its authored time.
        let to = if starting && !keys.is_empty() { to.max(1) } else { to };
        keys[from..to.max(from)]
            .iter()
            .enumerate()
            .filter(move |(index, key)| key.ease == Ease::Cut || (starting && from + index == 0))
            .map(|(_, key)| self.origin.point(key.eye))
    }

    /// Adds the post tracks' offsets at the playhead to what the look resolved. Nothing here bakes a LUT, so
    /// it costs what writing four numbers does, and every track ends on 0, so handing back moves nothing.
    pub fn apply_post(&self, post: &mut PostParams) {
        if self.state != Playing::Yes {
            return;
        }
        for track in &self.timeline.presentation.post {
            let offset = sample_scalar(&track.keys, self.playhead);
            match track.parameter {
                PostParameter::Exposure => post.exposure += offset,
                PostParameter::Bloom => post.bloom.intensity = (post.bloom.intensity + offset).max(0.0),
                PostParameter::Vignette => {
                    post.vignette.intensity = (post.vignette.intensity + offset).max(0.0);
                }
                PostParameter::Diffusion => {
                    post.diffusion.intensity = (post.diffusion.intensity + offset).max(0.0);
                }
            }
        }
    }

    /// The line up at the playhead.
    #[must_use]
    pub fn subtitle(&self) -> Option<Subtitle<'_>> {
        if self.state != Playing::Yes {
            return None;
        }
        let lines = &self.timeline.presentation.subtitles;
        let index = lines.partition_point(|line| line.from <= self.playhead).checked_sub(1)?;
        let line = &lines[index];
        (self.playhead < line.to).then(|| Subtitle { key: &line.key, speaker: line.speaker.as_deref() })
    }

    /// The roles it has a part for, as their names' hashes.
    pub fn roles(&self) -> impl Iterator<Item = Name> + '_ {
        self.timeline.presentation.characters.iter().map(|character| Name::from_u64(character.role))
    }

    /// What `role`'s track says at the playhead, and `None` once there's no track to say it: the character's
    /// back with whoever had it.
    #[must_use]
    pub fn character(&self, role: Name) -> Option<CharacterCue> {
        if self.state != Playing::Yes {
            return None;
        }
        let characters = &self.timeline.presentation.characters;
        let character = characters.iter().find(|character| character.role == role.as_u64())?;
        Some(self.cue_of(character))
    }

    fn cue_of(&self, character: &CookedCharacter) -> CharacterCue {
        let at = self.playhead;
        let index = character.plays.partition_point(|play| play.from <= at);
        let playing = index
            .checked_sub(1)
            .map(|index| (index, &character.plays[index]))
            .filter(|(_, play)| at < play.to);
        let placed = (!character.places.is_empty()).then(|| {
            let (position, yaw) = sample_place(&character.places, at);
            Placed { position: self.origin.point(position), yaw: self.origin.yaw + yaw.to_radians() }
        });
        let faces = &character.faces;
        let face = faces.partition_point(|key| key.at <= at).checked_sub(1).map(|index| {
            let key = &faces[index];
            FaceCue {
                expression: Name::from_u64(key.expression),
                weight: key.weight,
                blend: key.blend,
                key: index as u32 + 1,
                since: at - key.at,
            }
        });
        let look = sample_look(&character.looks, at).map(|local| self.origin.point(local));
        let mut curves = [None; MAX_FACE_CURVES];
        for (cue, curve) in curves.iter_mut().zip(&character.curves) {
            let (Some(first), Some(last)) = (curve.keys.first(), curve.keys.last()) else { continue };
            if (first.at..=last.at).contains(&at) {
                let weight = sample_scalar(&curve.keys, at);
                *cue = Some(CurveCue { expression: Name::from_u64(curve.expression), weight });
            }
        }
        let clips = &character.face_clips;
        let face_clip = clips
            .partition_point(|span| span.from <= at)
            .checked_sub(1)
            .filter(|&index| at < clips[index].to)
            .map(|index| FaceClipCue {
                clip: Name::from_u64(clips[index].clip),
                seconds: at - clips[index].from,
            });
        let (row, serial, position_ticks) = match playing {
            Some((index, play)) => (
                Some(Name::from_u64(play.row)),
                index as u32 + 1,
                f64::from(at - play.from) * f64::from(TICK_HZ),
            ),
            None => (None, 0, 0.0),
        };
        CharacterCue { row, serial, position_ticks, placed, face, look, curves, face_clip }
    }

    /// The holds wanted at the playhead, in the document's order, which is the one to ask for them in: each from its
    /// `from` until just before its `to`. None once it's over, so all are let go.
    pub fn holds(&self) -> impl Iterator<Item = HoldCue<'_>> {
        let holds = match self.state {
            Playing::Yes => &self.timeline.presentation.holds[..],
            Playing::Finished | Playing::Skipped => &[],
        };
        let begun = holds.partition_point(|span| span.from <= self.playhead);
        let on = holds[..begun].iter().filter(|span| self.playhead < span.to);
        on.map(|span| HoldCue { hold: Name::from_u64(span.hold), from: span.from, who: &span.who })
    }

    /// The cues the last advance reached. Each frame's are gone at the next, and a skip fires none.
    pub fn fired(&self) -> impl ExactSizeIterator<Item = FiredCue> + '_ {
        let cues: &[CookedCue] = &self.timeline.presentation.cues[self.fired_from..self.next_cue];
        cues.iter().map(|cue| FiredCue { cue: Name::from_u64(cue.cue), place: self.origin.point(cue.place) })
    }

    #[must_use]
    pub fn stats(&self) -> SequencerStats {
        self.stats
    }
}

/// The index of the last of `keys` at or before `at`: the first key holds before any.
fn key_before<K>(keys: &[K], at: f32, time: impl Fn(&K) -> f32) -> usize {
    keys.partition_point(|key| time(key) <= at).saturating_sub(1)
}

/// The keys around `at` and how far from the first to the second, eased: past the last, that key twice.
fn between<K>(keys: &[K], at: f32, time: impl Fn(&K) -> f32, ease: impl Fn(&K) -> Ease) -> (&K, &K, f32) {
    let index = key_before(keys, at, &time);
    let from = &keys[index];
    let Some(to) = keys.get(index + 1) else { return (from, from, 0.0) };
    let share = ((at - time(from)) / (time(to) - time(from))).clamp(0.0, 1.0);
    (from, to, ease(to).eased(share))
}

fn lerp(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

fn lerp3(from: [f32; 3], to: [f32; 3], share: f32) -> [f32; 3] {
    [lerp(from[0], to[0], share), lerp(from[1], to[1], share), lerp(from[2], to[2], share)]
}

fn sample_camera(camera: &CameraTrack, at: f32) -> ([f32; 3], [f32; 3], f32, f32) {
    let (from, to, share): (&CameraKey, &CameraKey, f32) =
        between(&camera.keys, at, |key| key.at, |key| key.ease);
    (
        lerp3(from.eye, to.eye, share),
        lerp3(from.look_at, to.look_at, share),
        lerp(from.roll_degrees, to.roll_degrees, share),
        lerp(from.fov_degrees, to.fov_degrees, share),
    )
}

fn sample_scalar(keys: &[ScalarKey], at: f32) -> f32 {
    let (from, to, share) = between(keys, at, |key| key.at, |key| key.ease);
    lerp(from.value, to.value, share)
}

fn sample_place(keys: &[PlaceKey], at: f32) -> ([f32; 3], f32) {
    let (from, to, share) = between(keys, at, |key| key.at, |key| key.ease);
    (lerp3(from.position, to.position, share), lerp(from.yaw_degrees, to.yaw_degrees, share))
}

/// Samples a local target at finite time `at` in seconds. The keys must have strictly increasing finite times.
/// A target holds until release and moves toward the next target with its arrival easing.
/// Returns `None` before the first key and from each release until the next target.
#[must_use]
pub fn sample_look(keys: &[LookKey], at: f32) -> Option<[f32; 3]> {
    let index = keys.partition_point(|key| key.at <= at).checked_sub(1)?;
    let from = keys[index].look_at?;
    let Some(next) = keys.get(index + 1) else { return Some(from) };
    let Some(to) = next.look_at else { return Some(from) };
    let share = ((at - keys[index].at) / (next.at - keys[index].at)).clamp(0.0, 1.0);
    Some(lerp3(from, to, next.ease.eased(share)))
}

/// The rotation that turns +Z to `eye`'s way to `at`, with `roll` degrees about it, as a camera pose's does: what a
/// camera key frames, its side +X and its up +Y.
#[must_use]
pub fn looking(eye: Vec3, at: Vec3, roll: f32) -> Quat {
    let forward = (at - eye).normalize_or(Vec3::Z);
    Bearing::default().follow(forward).rotation(forward, roll)
}

#[derive(Clone, Copy, Debug, Default)]
struct Bearing {
    side: Option<Vec3>,
    inverted: bool,
}

impl Bearing {
    fn follow(self, forward: Vec3) -> Self {
        let Some(side) = Vec3::Y.cross(forward).try_normalize() else { return self };
        // Interpolated eye and aim give a straight segment in the horizontal plane.
        // Opposite bearings pass through the pole. Keep the same side across it.
        // Opposite is within a thousandth of a radian: positions far from the origin round.
        let crossed = self
            .side
            .is_some_and(|previous| previous.dot(side) < 0.0 && previous.cross(side).length_squared() < 1e-6);
        Self { side: Some(side), inverted: self.inverted ^ crossed }
    }

    /// [`Self::follow`] on the way through the pole, where rounding can turn the bearing: then the side stays.
    fn through_pole(self, forward: Vec3) -> Self {
        let next = self.follow(forward);
        let Some((side, turned)) = self.side.zip(next.side) else { return next };
        let along = side.dot(forward);
        // An aim that passes through the eye itself has no way to look, so `forward` is no part of the tilt.
        if turned.cross(side).length_squared() < 1e-6 || along.abs() > 0.5 {
            return next;
        }
        Self { side: Some((side - forward * along).normalize()), ..self }
    }

    fn rotation(self, forward: Vec3, roll: f32) -> Quat {
        let side = self.side.unwrap_or(Vec3::X);
        let side = if self.inverted { -side } else { side };
        let upward = forward.cross(side);
        let unrolled = Quat::from_mat3(&Mat3::from_cols(side, upward, forward));
        (unrolled * Quat::from_rotation_z(roll.to_radians())).normalize()
    }
}

/// How far `rotation`, a camera pose's (+Z its forward, +Y its up), is turned from upright about its backward, in
/// radians: the roll a stage's orbit camera takes as its shake's (`OrbitCamera::set_shake`'s z), from the upright it
/// looks with (`OrbitCamera::camera_data` looks with world up, +Y). Away from straight up or down that is the upright
/// [`looking`] rolls from, so a shot of `roll` degrees gives minus `roll` in radians, away from a turn of half a
/// circle. The arena's director and the editor's pilot share this convention (M6 T16b).
#[must_use]
pub fn shake_roll(rotation: Quat) -> f32 {
    let forward = rotation * Vec3::Z;
    let right = forward.cross(Vec3::Y).normalize_or_zero();
    let upright = right.cross(forward);
    let up = rotation * Vec3::Y;
    (-up.dot(right)).atan2(up.dot(upright))
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
    use sapphire_timeline::TimelineDocument;

    use super::*;

    /// A shot's roll reads back as the shake that turns a camera looking with world up (+Y), as a stage's orbit
    /// camera looks, onto the shot (M6 T16b): away from straight up or down, minus the roll in radians.
    #[test]
    fn a_shots_roll_reads_back_as_the_shakes() {
        let eye = Vec3::new(1.0, 2.0, 3.0);
        let rolls = [-170.0_f32, -4.0, 0.0, 3.0, 90.0, 179.0];
        for at in [Vec3::new(4.0, 1.5, -6.0), Vec3::new(-2.0, 2.4, 3.5)] {
            for roll in rolls {
                let read = shake_roll(looking(eye, at, roll));
                assert!((read + roll.to_radians()).abs() < 1e-4, "{roll} toward {at}: {read}");
            }
        }
        // Near straight down (tipped toward +X, then toward -Z) and near straight up. World up's side is read off a
        // view's lean from vertical, as little as a thousandth here, so an `f32` rotation's rounding turns it by
        // about 1e-4.
        for at in [Vec3::new(1.01, -8.0, 3.0), Vec3::new(1.0, -8.0, 2.7), Vec3::new(0.8, 12.0, 3.0)] {
            let forward = (at - eye).normalize();
            assert!(forward.y.abs() > 0.999, "{at} is in the band");
            let side = Vec3::Y.cross(forward).normalize();
            let upright = Quat::from_mat3(&Mat3::from_cols(side, forward.cross(side), forward));
            for roll in rolls {
                let shot = looking(eye, at, roll);
                let shaken = upright * Quat::from_rotation_z(-shake_roll(shot));
                let (up, wanted) = (shaken * Vec3::Y, shot * Vec3::Y);
                assert!(up.distance(wanted) < 1e-3, "{roll} toward {at}: {up} against {wanted}");
            }
        }
    }

    #[global_allocator]
    static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

    const CUTSCENE: &str = include_str!("../../sapphire_timeline/test_content/cutscene.timeline.ron");
    const CINEMATIC: &str = include_str!("../../sapphire_timeline/test_content/cinematic.timeline.ron");
    const HOLDS: &str = include_str!("../../sapphire_timeline/test_content/holds.timeline.ron");
    const DT: f32 = 1.0 / 60.0;

    fn timeline(text: &str) -> Arc<Timeline> {
        Arc::new(TimelineDocument::from_ron(text).unwrap().cook().unwrap())
    }

    fn player() -> TimelinePlayer {
        TimelinePlayer::new(timeline(CUTSCENE), Origin::default())
    }

    fn at(seconds: f32) -> TimelinePlayer {
        let mut player = player();
        player.advance(seconds, None);
        player
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn the_first_eye_is_preloaded_even_before_its_key_enters_the_horizon() {
        let delayed = CUTSCENE.replacen("at: 0.0, eye:", "at: 2.0, eye:", 1);
        let player = TimelinePlayer::new(timeline(&delayed), Origin::default());
        let opening = player.shot().unwrap().eye;
        for horizon in [0.0, 0.5, 2.0, 2.99] {
            assert_eq!(player.cuts_ahead(horizon).collect::<Vec<_>>(), [opening]);
        }
        assert_eq!(player.cuts_ahead(3.0).count(), 2);
    }

    /// M3 Q3: what streaming is asked for ahead, on the Lantern Ward's gate: the first shot as it starts,
    /// each cut once it's within reach, and nothing once it's over or skipped.
    #[test]
    fn the_cuts_ahead_are_the_first_shot_and_each_cut_within_reach() {
        const GATE: &str = include_str!("../../../content/zones/lantern_ward/court_gate.timeline.ron");
        let ahead = |player: &TimelinePlayer, within| player.cuts_ahead(within).collect::<Vec<_>>();
        let mut player = TimelinePlayer::new(timeline(GATE), Origin::default());
        assert_eq!(ahead(&player, 1.5), [Vec3::new(2.6, 2.7, -57.0)]);
        player.advance(0.5, None);
        assert!(ahead(&player, 1.5).is_empty(), "the first cut is 2 s off");
        player.advance(0.6, None);
        assert_eq!(ahead(&player, 1.5), [Vec3::new(1.9, 1.3, -84.6)]);
        assert_eq!(
            ahead(&player, 6.5),
            [Vec3::new(1.9, 1.3, -84.6), Vec3::new(-1.5, 0.95, -67.2), Vec3::new(1.1, 2.1, -58.2)]
        );
        player.advance(1.5, None);
        assert!(ahead(&player, 1.5).is_empty(), "a cut behind the playhead has landed");
        player.skip();
        assert!(ahead(&player, 100.0).is_empty());
    }

    #[test]
    fn a_shot_runs_through_its_keys_and_holds_up_to_a_cut() {
        let shot = |seconds| at(seconds).shot().unwrap();
        assert!(close(shot(0.0).eye, Vec3::new(0.0, 1.6, -4.0)));
        assert!((shot(0.0).fov_y - 35_f32.to_radians()).abs() < 1e-5);
        // `Smooth`: at half-time, half-way.
        assert!(close(shot(1.25).eye, Vec3::new(0.75, 1.6, -3.5)));
        assert!(shot(0.25).eye.x < 0.15, "and slow away from the key: {}", shot(0.25).eye);
        assert!(close(shot(2.5).eye, Vec3::new(1.5, 1.6, -3.0)));
        // The key before holds until the cut's own time.
        assert!(close(shot(2.99).eye, Vec3::new(1.5, 1.6, -3.0)));
        assert!(close(shot(3.0).eye, Vec3::new(-2.0, 1.2, 2.0)));
        assert!(close(shot(5.9).eye, Vec3::new(-2.0, 1.2, 2.0)), "the last holds to the end");
    }

    #[test]
    fn a_shot_looks_where_it_says_with_its_up_up_and_its_roll() {
        let shot = at(0.0).shot().unwrap();
        let forward = shot.rotation * Vec3::Z;
        assert!(close(forward, (Vec3::new(0.0, 1.4, 0.0) - shot.eye).normalize()), "{forward}");
        assert!((shot.rotation * Vec3::Y).y > 0.99);
        // Right-handed: +X is the look's own left, turned from +Y to +Z's far side.
        assert!(close(shot.rotation * Vec3::X, (Vec3::Y.cross(forward)).normalize()));
        let rolled = at(3.0).shot().unwrap();
        let unrolled_side = Vec3::Y.cross(rolled.rotation * Vec3::Z).normalize();
        assert!((rolled.rotation * Vec3::X).dot(unrolled_side) < 0.999, "4 degrees of roll");
        // Straight down has no world up, and it's still a rotation.
        let down = looking(Vec3::Y, Vec3::ZERO, 0.0);
        assert!(close(down * Vec3::Z, Vec3::NEG_Y));
    }

    #[test]
    fn a_tilt_keeps_its_side_through_vertical_with_and_without_roll() {
        for up in [1.0, -1.0] {
            for roll in [0.0, 20.0] {
                let mut film = timeline(CUTSCENE);
                let camera = Arc::make_mut(&mut film).presentation.camera.as_mut().unwrap();
                for (key, z) in camera.keys.iter_mut().zip([0.08, -0.08, -0.12]) {
                    key.eye = [0.0; 3];
                    key.look_at = [0.0, up, z];
                    key.roll_degrees = roll;
                    key.ease = Ease::Linear;
                }
                let mut player = TimelinePlayer::new(film, Origin::default());
                let mut previous = player.shot().unwrap().rotation;
                for tick in 1..=96 {
                    player.advance(1.0 / 32.0, None);
                    let now = player.shot().unwrap().rotation;
                    assert!(now.dot(previous).abs() > 0.999, "tick {tick}, roll {roll}");
                    previous = now;
                }
            }
        }
    }

    /// Interpolated positions round, so the view's horizontal bearing is never quite opposite past the pole.
    #[test]
    fn a_diagonal_tilt_away_from_the_origin_keeps_its_side_through_vertical() {
        for eye in [[1.3, 2.1, 3.7], [41.3, 2.1, -63.7]] {
            for height in [2.0, -2.0] {
                let mut film = timeline(CUTSCENE);
                let camera = Arc::make_mut(&mut film).presentation.camera.as_mut().unwrap();
                for (key, lean) in camera.keys.iter_mut().zip([1.0, -1.0, -1.5]) {
                    key.eye = eye;
                    key.look_at = [eye[0] + 0.06 * lean, eye[1] + height, eye[2] + 0.08 * lean];
                    key.roll_degrees = 0.0;
                    key.ease = Ease::Linear;
                }
                let mut player = TimelinePlayer::new(film, Origin::default());
                let mut previous = player.shot().unwrap().rotation;
                for tick in 1..=300 {
                    player.advance(0.01, None);
                    let now = player.shot().unwrap().rotation;
                    assert!(now.dot(previous).abs() > 0.999, "eye {eye:?}, height {height}, tick {tick}");
                    previous = now;
                }
            }
        }
    }

    /// The keys of a tilt over the eye, from `lean` to its opposite.
    fn tilt_over(eye: [f32; 3], lean: [f32; 3]) -> Arc<Timeline> {
        let mut film = timeline(CUTSCENE);
        let camera = Arc::make_mut(&mut film).presentation.camera.as_mut().unwrap();
        for (key, along) in camera.keys.iter_mut().zip([1.0, -1.0, -1.5]) {
            key.eye = eye;
            key.look_at = [eye[0] + lean[0] * along, eye[1] + lean[1], eye[2] + lean[2] * along];
            key.roll_degrees = 0.0;
            key.ease = Ease::Linear;
        }
        film
    }

    /// Up to the pole a tilt is what any other shot is, to the bit: only a bearing that rounding turned is replaced.
    #[test]
    fn a_tilt_up_to_the_pole_keeps_the_bits_of_an_ordinary_shot() {
        let film = tilt_over([0.0; 3], [0.06, 2.0, 0.08]);
        let mut player = TimelinePlayer::new(film.clone(), Origin::default());
        for tick in 0..120 {
            let (eye, look_at, roll, _) =
                sample_camera(film.presentation.camera.as_ref().unwrap(), player.playhead());
            let ordinary = looking(Vec3::from(eye), Vec3::from(look_at), roll);
            let ordinary = (Quat::from_rotation_y(0.0) * ordinary).normalize();
            assert_eq!(player.shot().unwrap().rotation, ordinary, "tick {tick}");
            player.advance(0.01, None);
        }
    }

    /// An aim that passes through the eye itself has no way to look at that moment, and it's still a rotation.
    #[test]
    fn an_aim_through_the_eye_is_a_rotation() {
        let mut player = TimelinePlayer::new(tilt_over([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]), Origin::default());
        for tick in 0..20 {
            let rotation = player.shot().unwrap().rotation;
            assert!(rotation.is_normalized(), "tick {tick}: {rotation}");
            player.advance(0.125, None);
        }
    }

    #[test]
    fn a_cut_is_marked_on_the_one_frame_that_crosses_it() {
        let mut player = player();
        player.advance(2.9, None);
        assert!(!player.shot().unwrap().cut);
        player.advance(0.2, None);
        assert!(player.shot().unwrap().cut);
        player.advance(0.1, None);
        assert!(!player.shot().unwrap().cut);
    }

    #[test]
    fn a_cut_is_retained_when_the_frame_also_crosses_a_smooth_key() {
        let mut document = TimelineDocument::from_ron(CUTSCENE).unwrap();
        let keys = &mut document.camera.as_mut().unwrap().keys;
        let mut smooth = keys.last().unwrap().clone();
        smooth.at = 3.5;
        smooth.ease = Ease::Smooth;
        keys.push(smooth);
        let mut cut = keys.last().unwrap().clone();
        cut.at = 4.0;
        cut.ease = Ease::Cut;
        keys.push(cut);
        let mut smooth = keys.last().unwrap().clone();
        smooth.at = 4.5;
        smooth.ease = Ease::Smooth;
        keys.push(smooth);
        let timeline = Arc::new(document.cook().unwrap());
        for delta in [0.1, 0.8, 1.8] {
            let mut player = TimelinePlayer::new(timeline.clone(), Origin::default());
            player.advance(2.9, None);
            assert!(!player.shot().unwrap().cut);
            player.advance(delta, None);
            assert!(player.shot().unwrap().cut);
            player.advance(0.0, None);
            assert!(!player.shot().unwrap().cut);
            player.advance(10.0, None);
            assert_eq!(player.shot(), None, "completion hands back the shot");
        }
    }

    #[test]
    fn invalid_step_interpolation_cannot_poison_the_playhead() {
        for (alpha, expected) in
            [(f32::NAN, 0.0), (f32::INFINITY, 0.0), (f32::NEG_INFINITY, 0.0), (-1.0, 0.0), (2.0, 1.0)]
        {
            let mut player = TimelinePlayer::new(timeline(CINEMATIC), Origin::default());
            player.advance(0.0, Some(StepClock { taken: 0, alpha }));
            assert_eq!(player.playhead(), 0.0);
            player.advance(0.0, Some(StepClock { taken: 31, alpha }));
            assert!((player.playhead() - (30.0 + expected) / 60.0).abs() < 1e-5);
            player.advance(0.0, Some(StepClock { taken: 32, alpha: 0.5 }));
            assert!((player.playhead() - 31.5 / 60.0).abs() < 1e-5);
        }
    }

    #[test]
    fn an_origin_places_the_shot_and_everything_else() {
        let origin = Origin { position: Vec3::new(10.0, 0.0, 0.0), yaw: std::f32::consts::FRAC_PI_2 };
        let mut player = TimelinePlayer::new(timeline(CUTSCENE), origin);
        player.advance(1.0, None);
        // +Z locally is +X in the world, a quarter turn on.
        let eye = player.shot().unwrap().eye;
        let plain = at(1.0).shot().unwrap().eye;
        assert!(close(eye, Vec3::new(10.0 + plain.z, plain.y, -plain.x)), "{eye} from {plain}");
        let forward = player.shot().unwrap().rotation * Vec3::Z;
        let plain_forward = at(1.0).shot().unwrap().rotation * Vec3::Z;
        assert!(close(forward, Vec3::new(plain_forward.z, plain_forward.y, -plain_forward.x)));
        let fired: Vec<FiredCue> = player.fired().collect();
        assert!(close(fired[0].place, Vec3::new(10.0, 2.0, 0.0)), "{fired:?}");
    }

    #[test]
    fn post_offsets_add_to_what_the_look_resolved_and_end_on_nothing() {
        let resolved = PostParams::default();
        let post = |seconds| {
            let mut post = resolved;
            at(seconds).apply_post(&mut post);
            post
        };
        assert!((post(1.0).exposure - (resolved.exposure - 0.5)).abs() < 1e-5);
        assert!((post(3.0).exposure - (resolved.exposure - 0.25)).abs() < 1e-5);
        assert!((post(0.0).vignette.intensity - (resolved.vignette.intensity + 0.25)).abs() < 1e-5);
        assert_eq!(post(6.0).exposure, resolved.exposure);
        assert_eq!(post(6.0).vignette.intensity, resolved.vignette.intensity);
        // A skip drops them at once, and a negative one can't take a look below nothing.
        let mut player = at(1.0);
        player.skip();
        let mut after = resolved;
        player.apply_post(&mut after);
        assert_eq!(after.exposure, resolved.exposure);
    }

    #[test]
    fn a_subtitle_is_a_key_for_its_time_and_never_after() {
        let first = Subtitle { key: "intro-first-line", speaker: Some("hero-name") };
        assert_eq!(at(0.5).subtitle(), None);
        assert_eq!(at(1.0).subtitle(), Some(first));
        assert_eq!(at(2.99).subtitle(), Some(first));
        assert_eq!(at(3.0).subtitle(), Some(Subtitle { key: "intro-second-line.short", speaker: None }));
        assert_eq!(at(5.0).subtitle(), None);
    }

    /// One clock: a subtitle and a cue written at one time come up on the same frame, whatever the frame rate.
    #[test]
    fn a_subtitle_and_a_cue_at_one_time_come_up_together() {
        for hz in [24.0, 30.0, 60.0, 144.0] {
            let mut player = player();
            let mut bell_on_screen = None;
            for frame in 0..(hz as u32 * 6) {
                player.advance(1.0 / hz, None);
                if player.fired().count() > 0 && bell_on_screen.is_none() {
                    bell_on_screen = Some((frame, player.subtitle().map(|line| line.key.to_owned())));
                }
            }
            let (_, line) = bell_on_screen.expect("it rang");
            assert_eq!(line.as_deref(), Some("intro-first-line"), "at {hz} Hz");
        }
    }

    #[test]
    fn a_characters_cue_is_its_row_serial_and_place() {
        let hero = Name::new("hero");
        let cue = |seconds| at(seconds).character(hero).unwrap();
        assert_eq!(cue(0.1).row, None);
        assert_eq!(cue(1.0).row, Some(Name::new("bow")));
        assert_eq!(cue(1.0).serial, 1);
        assert!((cue(1.0).position_ticks - 30.0).abs() < 1e-3);
        assert_eq!((cue(2.2).row, cue(2.2).serial), (None, 0), "between plays the slot's empty");
        assert_eq!((cue(3.0).row, cue(3.0).serial), (Some(Name::new("wave")), 2));
        let placed = cue(0.0).placed.unwrap();
        assert!(close(placed.position, Vec3::ZERO) && (placed.yaw - std::f32::consts::PI).abs() < 1e-5);
        let placed = cue(4.0).placed.unwrap();
        assert!(close(placed.position, Vec3::X));
        let villain = at(1.0).character(Name::new("villain")).unwrap();
        assert_eq!((villain.row, villain.placed), (Some(Name::new("stand")), None));
        assert_eq!(at(1.0).character(Name::new("nobody")), None);
        assert_eq!(at(1.0).roles().collect::<Vec<_>>(), [hero, Name::new("villain")]);
    }

    /// M6 A23: a face curve drives its preset from its first key to its last, eased between, and nothing outside
    /// them; a face clip plays over its span, counted from its start; the body's row plays on.
    #[test]
    fn a_characters_face_curves_and_clip_follow_their_keys() {
        const FACE_LANE: &str = include_str!("../../sapphire_timeline/test_content/face_lane.timeline.ron");
        let hero = Name::new("hero");
        let cue = |seconds| {
            let mut player = TimelinePlayer::new(timeline(FACE_LANE), Origin::default());
            player.advance(seconds, None);
            player.character(hero).unwrap()
        };
        let happy = |seconds| cue(seconds).curves[0].map(|curve| (curve.expression, curve.weight));
        assert_eq!(happy(0.25), None, "before its first key a curve drives nothing");
        assert_eq!(happy(0.5), Some((Name::new("happy"), 0.0)));
        let (_, rising) = happy(0.75).unwrap();
        assert!((rising - 0.4).abs() < 1e-6, "smooth: half-way at half-time: {rising}");
        assert_eq!(happy(2.0), Some((Name::new("happy"), 0.8)));
        assert_eq!(happy(3.5), Some((Name::new("happy"), 0.0)), "its last key");
        assert_eq!(happy(3.75), None, "and past it, nothing");
        let blink = cue(2.25).curves[1].unwrap();
        assert_eq!((blink.expression, blink.weight), (Name::new("blinkLeft"), 1.0));
        assert!(cue(1.0).curves[1].is_none() && cue(1.0).curves[2..].iter().all(Option::is_none));

        assert_eq!(cue(1.0).face_clip, None);
        let wince = cue(2.0).face_clip.unwrap();
        assert_eq!(wince.clip, Name::new("wince"));
        assert!((wince.seconds - 0.5).abs() < 1e-6);
        let again = cue(2.5).face_clip.unwrap();
        assert_eq!(again.seconds, 0.0, "a touching span is a new play from its start");
        assert_eq!(cue(3.0).face_clip, None, "a span ends at its end");
        assert_eq!(cue(2.0).row, Some(Name::new("wave")), "over the body's row");
        assert_eq!(cue(2.0).face.unwrap().expression, Name::new("relaxed"), "and the step holds' face");
    }

    /// M7 Q1: what's wanted at the playhead is the holds on there, each with its people in the book's order, and
    /// nothing once the timeline is over.
    #[test]
    fn holds_are_wanted_from_when_they_begin_until_they_end() {
        let wanted = |player: &TimelinePlayer| {
            player.holds().map(|cue| (cue.hold, cue.who().collect())).collect::<Vec<(_, Vec<_>)>>()
        };
        let at = |seconds| {
            let mut player = TimelinePlayer::new(timeline(HOLDS), Origin::default());
            player.advance(seconds, None);
            player
        };
        let [porter, guest, child] = ["porter", "guest", "child"].map(Name::new);
        let shake = (Name::new("handshake"), vec![porter, guest]);
        let shoulder = (Name::new("hand_on_shoulder"), vec![guest, child]);
        assert_eq!(wanted(&at(0.9)), []);
        assert_eq!(wanted(&at(1.0)), from_ref(&shake), "from its `from` on");
        assert_eq!(
            wanted(&at(2.5)),
            [shake.clone(), shoulder.clone()],
            "two at once, in the document's order"
        );
        assert_eq!(wanted(&at(3.0)), from_ref(&shoulder), "until its `to`");
        assert_eq!(wanted(&at(4.5)), [shoulder, shake]);
        assert_eq!(wanted(&at(5.0)), []);
        let mut skipped = at(2.5);
        skipped.skip();
        assert_eq!(wanted(&skipped), [], "a skip lets everybody go");
        // One that's on up to the end is let go there.
        let mut to_the_end = TimelineDocument::from_ron(HOLDS).unwrap();
        to_the_end.holds[2].to = to_the_end.length;
        let mut player = TimelinePlayer::new(Arc::new(to_the_end.cook().unwrap()), Origin::default());
        player.advance(5.9, None);
        assert_eq!(player.holds().count(), 1);
        player.advance(0.2, None);
        assert_eq!((player.state(), player.holds().count()), (Playing::Finished, 0));
    }

    /// M5 C5: a face key holds from its time on, with how long ago it was passed; a look moves between keys
    /// and is handed back by one that looks nowhere.
    #[test]
    fn a_characters_face_and_look_follow_their_keys() {
        let hero = Name::new("hero");
        let cue = |seconds| at(seconds).character(hero).unwrap();
        assert_eq!(cue(0.9).face, None, "before the first key the face is its own");
        let happy = cue(1.25).face.unwrap();
        assert_eq!(
            (happy.expression, happy.weight, happy.blend, happy.key),
            (Name::new("happy"), 0.8, 0.4, 1)
        );
        assert!((happy.since - 0.25).abs() < 1e-5);
        let surprised = cue(5.0).face.unwrap();
        assert_eq!((surprised.expression, surprised.weight, surprised.key), (Name::new("surprised"), 1.0, 2));
        assert_eq!(at(1.0).character(Name::new("villain")).unwrap().face, None);

        assert_eq!(cue(0.4).look, None);
        assert!(close(cue(0.5).look.unwrap(), Vec3::new(0.0, 1.5, 2.0)));
        assert!(close(cue(1.0).look.unwrap(), Vec3::new(1.0, 1.5, 2.0)), "smooth: half-way at half-time");
        assert!(close(cue(4.4).look.unwrap(), Vec3::new(2.0, 1.5, 2.0)), "held up to the hand back");
        assert_eq!(cue(4.5).look, None);
        // Through the origin, as everything else is.
        let origin = Origin { position: Vec3::new(10.0, 0.0, 0.0), yaw: std::f32::consts::FRAC_PI_2 };
        let mut player = TimelinePlayer::new(timeline(CUTSCENE), origin);
        player.advance(0.5, None);
        assert!(close(player.character(hero).unwrap().look.unwrap(), Vec3::new(12.0, 1.5, 0.0)));
        // And once it's over, the character's handed back, face and look with the rest.
        assert_eq!(at(6.0).character(hero), None);
    }

    #[test]
    fn long_real_time_shots_end_on_the_first_frame_covering_their_length() {
        let long = timeline(&CUTSCENE.replace("length: 6.0", "length: 3600.0"));
        for hz in [30, 60, 120, 144] {
            let mut player = TimelinePlayer::new(Arc::clone(&long), Origin::default());
            let dt = 1.0 / hz as f32;
            let frames = (3600.0 / f64::from(dt)).ceil() as usize;
            for _ in 1..frames {
                player.advance(dt, None);
            }
            player.advance(0.0, None);
            assert!(player.holds_simulation(), "{hz} Hz");
            player.advance(dt, None);
            assert_eq!(player.state(), Playing::Finished);
        }
    }

    #[test]
    fn its_over_at_its_end_and_hands_everything_back() {
        let mut player = at(5.99);
        assert_eq!(player.state(), Playing::Yes);
        assert!(player.holds_simulation());
        player.advance(0.1, None);
        assert_eq!(player.state(), Playing::Finished);
        assert_eq!(player.playhead(), 6.0, "held to its length");
        assert!(!player.holds_simulation());
        assert_eq!(player.shot(), None);
        assert_eq!(player.subtitle(), None);
        assert_eq!(player.character(Name::new("hero")), None);
    }

    #[test]
    fn a_cue_fires_once_and_nothing_goes_backward() {
        let mut player = player();
        let mut fired = 0;
        for _ in 0..(60 * 7) {
            player.advance(DT, None);
            fired += player.fired().count();
        }
        assert_eq!(fired, 2);
        assert_eq!(player.stats().cues_fired, 2);
        assert_eq!(player.fired().count(), 0, "its last advance fired none");

        // Nonsense for a step doesn't move it, nor can a step go back.
        let mut player = at(1.0);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
            player.advance(bad, None);
            assert_eq!(player.playhead(), 1.0);
        }
    }

    #[test]
    fn a_skip_lets_go_at_once_and_drops_what_it_jumped() {
        let mut player = at(1.5);
        assert_eq!(player.fired().count(), 1);
        assert_eq!(player.skip(), 1500);
        assert_eq!(player.state(), Playing::Skipped);
        assert!(!player.holds_simulation());
        assert_eq!((player.shot(), player.subtitle()), (None, None));
        assert_eq!(player.fired().count(), 0, "not even what the frame had");
        assert_eq!((player.stats().cues_fired, player.stats().cues_skipped), (1, 1));
        player.advance(DT, None);
        assert_eq!(player.fired().count(), 0, "and nothing later");
        assert_eq!(player.state(), Playing::Skipped);
    }

    #[test]
    fn on_the_steps_it_follows_the_run_and_a_slow_world_doesnt_slow_it() {
        let mut player = TimelinePlayer::new(timeline(CINEMATIC), Origin::default());
        assert!(!player.holds_simulation(), "the simulation runs under it");
        player.advance(5.0, Some(StepClock { taken: 0, alpha: 0.5 }));
        assert_eq!(player.playhead(), 0.0, "the real clock's nothing to it, and it can't start early");
        player.advance(0.0, Some(StepClock { taken: 31, alpha: 0.5 }));
        assert!((player.playhead() - 30.5 / 60.0).abs() < 1e-5);
        player.advance(0.0, Some(StepClock { taken: 30, alpha: 0.0 }));
        assert!((player.playhead() - 30.5 / 60.0).abs() < 1e-5, "never back");
        player.advance(0.0, None);
        assert_eq!(player.state(), Playing::Finished);
    }

    #[test]
    fn a_frame_allocates_nothing() {
        if !PER_THREAD_COUNTS {
            return;
        }
        let mut player = player();
        let mut held = TimelinePlayer::new(timeline(HOLDS), Origin::default());
        let hero = Name::new("hero");
        let mut post = PostParams::default();
        let mut sink = 0.0;
        let ((), counts) = alloc::count_in_scope(|| {
            for _ in 0..(60 * 7) {
                player.advance(DT, None);
                sink += player.shot().map_or(0.0, |shot| shot.fov_y);
                player.apply_post(&mut post);
                sink += player.subtitle().map_or(0.0, |line| line.key.len() as f32);
                sink += player.character(hero).map_or(0.0, |cue| cue.position_ticks as f32);
                sink += player.fired().map(|cue| cue.place.x).sum::<f32>();
                held.advance(DT, None);
                sink += held.holds().flat_map(HoldCue::who).count() as f32;
            }
        });
        assert!(sink.is_finite());
        assert_eq!(counts.allocations, 0);
    }
}
