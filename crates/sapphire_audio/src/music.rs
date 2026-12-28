//! A score's segments and phases (M3 A1, M6 U9): which stems play, the bar or beat a change lands on, and how
//! loud each stem is along the score's intensity.
//!
//! Every stem of the segment playing loops from the same first frame, the silent ones at [`SILENCE_DB`], so they
//! stay in time with one another; a phase is a segment and the set of its stems that's up. A change of phase within
//! the segment fades the stems that differ on its next bar line of the music's clock, as the mixer counts it, so the
//! frame that asks only has to ask a little ahead: [`LEAD_SECONDS`]. Nothing changes before the line: a stem still
//! fading from the last change goes on, and the new fade starts from wherever that got to.
//!
//! **Transitions** (M6 U9). A change to a phase of another segment readies that segment's stems on the frame it's
//! asked ([`AudioBackend::ready_segment`]), each a voice not yet played, its stream opened if it streams; once every
//! streamed stem's ring holds its first frames, which on a device is the audio-IO worker's next pass, the move is
//! entered on the first bar or beat of the segment playing at least [`LEAD_SECONDS`] ahead: the new stems start
//! on the clock at that line, the old ones fade from it over the transition's beats and end once they're silent,
//! and the transition's stinger, a cue, starts on the clock at the line too. The clock never stops, so the new
//! segment's bars count from its line. One transition is under way at a time, and none starts while the last
//! score's stems may still be fading. Nor does a new score start while a transition is under way or the last score's
//! stems still fade, and a score stopped keeps its fade, counted in real time, for the next to wait on: so the music
//! holds at most two sets of stems, and their rings, as two scores crossfading do
//! ([`MAX_STREAMS`](crate::MAX_STREAMS)). A change or a score asked meanwhile waits for them, but for a transition
//! not yet heard: a new score calls off one readied, or entered with its line still [`LEAD_SECONDS`] ahead, so
//! nothing of it sounds and the new score crossfades from the stems playing.
//!
//! **Intensity** (M6 U9). A score's stems may each follow one parameter of the frame's, by name, with a curve of
//! decibels on its level: each frame the value moves, the stems up in the segment playing move to their new levels
//! over [`INTENSITY_TWEEN`], or, where a stem's fade is under way, by the rest of that fade, so it lands where the
//! fade would. A stem that's down waits silent at its new level for the next phase that brings it up.
//!
//! **Hot reload** (M6 U12a). A score added again as it plays (an editor's save) swaps in place where the mixer's
//! stems can go on as the new version's ([`ScoreAdded::InPlace`]): the clock runs on and the stems follow the new
//! levels; only a score whose tempo, beats a bar or playing segment's stems changed restarts
//! ([`ScoreAdded::Restarted`]).
//!
//! A request can name a phase to play in place of the one it asks for, if the score has it (M3 Z5a,
//! [`MusicRequest::instead`]): a boss's named phase, which the simulation keeps only as a [`Name`], so the
//! score's phases are matched by their names' hashes. A score without it plays the phase asked for, and
//! that's no error: a boss's phase may be named for its bar or its screen alone.

use std::collections::HashMap;
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::cue::{CurvePoint, MAX_VOLUME_DB, SILENCE_DB};
use sapphire_assets::score::{Boundary, MAX_STEMS, Score, Stem};
use sapphire_core::Name;

use crate::LOG_TARGET;
use crate::backend::{AudioBackend, STOP_FADE, StartError, StemStart};
use crate::events::FrameParameters;
use crate::stream::STREAM_WAKE;
use crate::system::add_db;
use crate::voice::fnv1a;

/// How far ahead of a bar line a change must be asked to land on it. The clock a frame reads is up to
/// one device callback old, and the command lands at the next: on desktop and phone devices each is
/// 5 to 20 ms. A change asked closer to the line takes the bar after.
pub const LEAD_SECONDS: f64 = 0.05;

/// How long a stem takes to follow its intensity (M6 U9): a voice's own parameters' time, enough to hide the steps
/// of a frame's updates.
pub const INTENSITY_TWEEN: Duration = Duration::from_millis(30);

/// How long stems ended take to be silent and give their rings back, past their fade (M6 U9, after its review): the
/// command lands a callback later, within [`LEAD_SECONDS`], each fades out over [`STOP_FADE`], and the audio-IO
/// worker frees a ring on its next pass.
const RINGS_BACK_SECONDS: f64 = LEAD_SECONDS + STOP_FADE.as_secs_f64() + STREAM_WAKE.as_secs_f64();

/// The music asked for this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicRequest<'a> {
    /// The score, added with [`AudioSystem::add_score`](crate::AudioSystem::add_score).
    pub score: AssetId,
    /// One of its phases, by name.
    pub phase: &'a str,
    /// The phase to play in place of `phase` if the score has one of this name: a boss's (M3 Z5a). Without
    /// one, `phase` plays, and nothing counts as unknown.
    pub instead: Option<Name>,
}

/// What [`AudioSystem::add_score`](crate::AudioSystem::add_score) did with a score of an ID that plays (M6 U12a): an
/// editor's hot reload says which, since only a restart is heard as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScoreAdded {
    /// The document failed validation. Any score already registered stays in use.
    Rejected,
    /// Nothing of its ID plays: the next request starts it.
    New,
    /// It plays on as the new version, swapped in place: the clock and the stems it plays kept, the levels and the
    /// phase asked taken from the new version.
    InPlace,
    /// It plays no longer: its segment or a transition's isn't in the new version with the same stems, or its tempo
    /// changed. It ended over its fade, as a stop ends it, and the next request starts the new version.
    Restarted,
}

/// A score, with each phase's segment and stems.
struct LoadedScore {
    score: Score,
    /// Each phase's segment, by place, and its stems as a mask: bit `n` set, the segment's stem `n` plays.
    phases: Vec<(usize, u8)>,
    /// Each phase's name, hashed, for [`MusicRequest::instead`].
    names: Vec<Name>,
    /// The intensity's name, hashed, if the score has one.
    intensity: Option<Name>,
}

impl LoadedScore {
    /// `score` with each phase's segment and stems, and its names hashed.
    fn new(score: Score) -> Self {
        let phases = score
            .phases
            .iter()
            .map(|phase| {
                // `Score::check` held every name to a segment and each played name to one of its stems.
                let segment = score.segment(&phase.segment).unwrap_or(0);
                let stems = &score.segments[segment];
                let mask = phase
                    .play
                    .iter()
                    .filter_map(|name| stems.stem(name))
                    .fold(0, |mask, stem| mask | 1 << stem);
                (segment, mask)
            })
            .collect();
        let names = score.phases.iter().map(|phase| Name::new(&phase.name)).collect();
        let intensity = score.intensity.as_ref().map(|intensity| Name::new(&intensity.on));
        Self { score, phases, names, intensity }
    }

    /// The place in `new` of this score's segment `segment`, if `new` has a segment of its name whose stems are the
    /// same by name and sound, in the same order: what the mixer's stems of it can go on playing as (U12a).
    fn same_stems_in(&self, segment: usize, new: &Self) -> Option<usize> {
        let at = new.score.segment(&self.score.segments[segment].name)?;
        let (old, new) = (self.stems(segment), new.stems(at));
        let same = old.len() == new.len()
            && old.iter().zip(new).all(|(old, new)| old.name == new.name && old.sound == new.sound);
        same.then_some(at)
    }

    /// The phase `request` plays: its `instead`, if the score has that, or its `phase`.
    fn phase_of(&self, request: MusicRequest<'_>) -> Option<usize> {
        let instead = request.instead.and_then(|name| self.names.iter().position(|&known| known == name));
        instead.or_else(|| self.score.phase(request.phase))
    }

    fn beat_seconds(&self) -> f64 {
        60.0 / f64::from(self.score.tempo_bpm)
    }

    /// `beats` of the score's, as time.
    fn seconds(&self, beats: f64) -> Duration {
        Duration::from_secs_f64(beats.max(0.0) * self.beat_seconds())
    }

    fn fade(&self) -> Duration {
        self.seconds(f64::from(self.score.fade_beats))
    }

    /// The segment's stems, by place.
    fn stems(&self, segment: usize) -> &[Stem] {
        &self.score.segments[segment].stems
    }

    /// The intensity the stems' curves read: the frame's, or else the score's default.
    fn intensity(&self, parameters: &FrameParameters) -> f32 {
        match (&self.score.intensity, self.intensity) {
            (Some(intensity), Some(name)) => parameters.number(name).unwrap_or(intensity.default),
            _ => 0.0,
        }
    }

    /// Each of `segment`'s stems' level at `intensity`, in decibels.
    fn levels(&self, segment: usize, intensity: f32) -> [f32; MAX_STEMS] {
        let mut levels = [0.0; MAX_STEMS];
        for (level, stem) in levels.iter_mut().zip(self.stems(segment)) {
            *level = along(&stem.intensity, intensity);
        }
        levels
    }

    /// The gain of stem `stem` under `mask` at `level`: silence at the floor, however loud the score.
    fn gain_of(&self, mask: u8, stem: usize, level: f32) -> f32 {
        if mask & (1 << stem) != 0 {
            add_db(self.score.volume_db, level).min(MAX_VOLUME_DB)
        } else {
            SILENCE_DB
        }
    }

    /// `segment`'s stems as they start under `mask` at `levels`: on the stack, past the segment's own count never
    /// read.
    fn starts(&self, segment: usize, mask: u8, levels: &[f32; MAX_STEMS]) -> [StemStart; MAX_STEMS] {
        let stems = self.stems(segment);
        std::array::from_fn(|index| {
            let stem = stems.get(index).unwrap_or(&stems[0]);
            StemStart { sound: stem.sound, gain_db: self.gain_of(mask, index, levels[index]) }
        })
    }
}

/// A curve of `points` at `x`, straight between points and held past its ends: none is 0 dB.
fn along(points: &[CurvePoint], x: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return 0.0 };
    if x <= first.at {
        return first.value;
    }
    if x >= last.at {
        return last.value;
    }
    let pair = points.windows(2).find(|pair| x <= pair[1].at).unwrap_or(&points[points.len() - 2..]);
    let (low, high) = (pair[0], pair[1]);
    low.value + (high.value - low.value) * ((x - low.at) / (high.at - low.at))
}

/// A stem's fade under way, in beats of the music's clock: from the line it begins on to where it's done.
#[derive(Clone, Copy, Debug)]
struct Fade {
    from: u64,
    to: f64,
}

/// A transition under way (M6 U9).
#[derive(Clone, Copy, Debug)]
enum Move {
    /// The segment's stems readied, waiting for their streamed stems' first frames: its phase's mask, the
    /// transition by place in the score's (none takes the defaults), and its stems' levels at the intensity they
    /// were readied at.
    Readied { segment: usize, mask: u8, transition: Option<usize>, levels: [f32; MAX_STEMS], intensity: f32 },
    /// Entered on the beat `line`: the stems it left, of the segment `left`, are silent from the beat `done` on,
    /// and `back` is how they played, to go back to if it's called off before its line.
    Entered { done: f64, left: usize, line: u64, back: Back },
}

/// How a segment's stems played as a transition left them (M6 U9, after its review).
#[derive(Clone, Copy, Debug)]
struct Back {
    origin: u64,
    mask: u8,
    intensity: f32,
    levels: [f32; MAX_STEMS],
}

/// What was asked once a called-off transition's phase is forgotten: no phase's, so asking it again moves again.
const FORGOTTEN: (u64, Option<Name>) = (0, None);

/// The score playing.
struct Playing {
    score: AssetId,
    /// Readied, and told to play on a later frame ([`AudioBackend::load_music`]).
    started: bool,
    /// The segment playing, by place, or the one a transition entered.
    segment: usize,
    /// The beat its first bar starts on: 0 for the one the score started with, a transition's line for another.
    origin: u64,
    /// Its stems up, or going up at the bar.
    mask: u8,
    /// What was last asked for: the phase's name hashed and the one in its place, so a frame asking the same
    /// compares two numbers.
    asked: (u64, Option<Name>),
    /// The intensity its stems' levels were last sent at, and those levels, in decibels.
    intensity: f32,
    levels: [f32; MAX_STEMS],
    /// Each stem's last fade asked, on the bar of a phase change: while it waits for its line, one before it may
    /// still be under way in the mixer.
    fades: [Option<Fade>; MAX_STEMS],
    moving: Option<Move>,
    /// The beat of its clock the last score's stems are surely silent by, which they fade out over in real time
    /// from before this clock started: no transition is readied, and no other score started, before it.
    settled: f64,
}

/// A transition's stems just ended, its left ones or one called off (after U9's reviews): their sounds, and the real
/// seconds until their rings are surely back. Kept by [`Music`], so they outlast the score that ended them.
#[derive(Clone, Copy, Debug)]
struct Ending {
    sounds: [AssetId; MAX_STEMS],
    count: usize,
    left: f64,
}

/// The stems just ended: two at most in [`RINGS_BACK_SECONDS`], a third taking the place of the nearest back.
type Endings = [Option<Ending>; 2];

/// Counts `stems`, just ended, as on their way back for [`RINGS_BACK_SECONDS`]: in a free place, or in place of the
/// one nearest back.
fn end_stems(endings: &mut Endings, stems: &[Stem]) {
    let left = |place: &Option<Ending>| place.map_or(0.0, |ending| ending.left);
    let place = usize::from(left(&endings[0]) > left(&endings[1]));
    let sounds = std::array::from_fn(|index| stems.get(index).unwrap_or(&stems[0]).sound);
    endings[place] = Some(Ending { sounds, count: stems.len(), left: RINGS_BACK_SECONDS });
}

/// The real seconds until every stem just ended has its ring back.
fn ending_left(endings: &Endings) -> f64 {
    endings.iter().flatten().map(|ending| ending.left).fold(0.0, f64::max)
}

impl Playing {
    /// Whether the last score's stems are surely silent by `beats` of its clock.
    fn settled(&self, beats: Option<f64>) -> bool {
        self.settled <= 0.0 || beats.is_some_and(|beats| beats >= self.settled)
    }

    /// Whether it holds two sets of stems, its own and a transition's or the last score's still fading, by `beats`
    /// of its clock: no other score starts then, which would make a third.
    fn holds_two(&self, beats: Option<f64>) -> bool {
        self.moving.is_some() || !self.settled(beats)
    }

    /// What still sounds once it ends over its score's fade at `beats` of its clock, as [`Music::fading`] keeps it:
    /// its stems, and with them a transition's left stems (ended over the same fade), its readied stems' rings on
    /// their way back, a transition's stems just ended (left, or called off) whose rings may not be back yet, or the
    /// last score's stems still fading. `ending` is the real seconds until the stems just ended have their rings back.
    fn ended(&self, loaded: &LoadedScore, beats: Option<f64>, ending: f64) -> [f64; 2] {
        let fade = loaded.fade().as_secs_f64() + RINGS_BACK_SECONDS;
        let other = match self.moving {
            // Stems just ended are back by the time the left ones have faded.
            Some(Move::Entered { .. }) => fade,
            Some(Move::Readied { .. }) => ending.max(RINGS_BACK_SECONDS),
            None if self.settled(beats) => ending,
            // `settled` holds the rings' return already, and a transition waited for it.
            None => (self.settled - beats.unwrap_or(0.0)) * loaded.beat_seconds(),
        };
        [fade, other]
    }
}

/// What `request` asks for, as [`Playing::asked`] keeps it.
fn asked(request: MusicRequest<'_>) -> (u64, Option<Name>) {
    (fnv1a(request.phase.as_bytes()), request.instead)
}

/// The segment and stems `request` would move `playing` to now, if it asks for a transition that can be readied:
/// the music has started, none is under way, and the last score's stems are silent by `beats`, the clock as the
/// frame before read it.
fn transition_to(
    loaded: &LoadedScore,
    playing: &Playing,
    request: MusicRequest<'_>,
    beats: Option<f64>,
) -> Option<(usize, u8)> {
    if asked(request) == playing.asked || playing.moving.is_some() || !playing.started {
        return None;
    }
    let (segment, mask) = loaded.phases[loaded.phase_of(request)?];
    (segment != playing.segment && playing.settled(beats)).then_some((segment, mask))
}

/// A transition's stinger to start (M6 U9): its cue, on the music clock's `beat`, `wait` seconds from now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stinger {
    pub cue: AssetId,
    pub beat: u64,
    pub wait: f64,
}

/// What a frame of [`Music::update`] asks of the voices (M6 U9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MusicStep {
    /// The rings still needed for the requested score or segment, zero if it could start.
    pub rings: usize,
    /// A transition's stinger, to start on the clock.
    pub stinger: Option<Stinger>,
    /// The stingers waiting on the music's clock end: it stopped or started again, where they'd never sound or sound
    /// on another score's beat, or the transition they were for was called off (after U9's review).
    pub end_stingers: bool,
}

/// What [`Music::update`] did, for the stats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MusicCounts {
    pub phase_changes: u64,
    pub unknown_phases: u64,
    /// Transitions entered (M6 U9).
    pub transitions: u64,
}

/// The scores, and the one playing.
#[derive(Default)]
pub(crate) struct Music {
    scores: HashMap<AssetId, LoadedScore>,
    playing: Option<Playing>,
    /// Missing content waits for registration. A busy mixer instead waits a few output frames.
    failed: Option<AssetId>,
    retry: u8,
    /// The music's clock in beats, as the last update read it.
    beats: Option<f64>,
    /// Said that a segment's stems couldn't be readied (M6 U9).
    warned_segment: bool,
    /// The sets of stems ended that may still sound while no score plays (M6 U9, after its review): each one's real
    /// seconds until it's surely silent and its rings are back, counted down by the frames heard since
    /// ([`Self::heard`]), 0 for none. A stop leaves its score's stems and, with them, a transition's or the last
    /// score's. A new score starts while one at most still sounds, and its transitions wait for that one.
    fading: [f64; 2],
    /// The stems just ended, a transition's left ones or one called off, whose rings may not be back yet (after U9's
    /// reviews), counted down by [`Self::heard`] whichever score plays: [`Self::rings_coming`].
    ending: Endings,
    pub counts: MusicCounts,
}

impl Music {
    /// Whether `sound` is a stem of a segment whose stems the mixer holds for the score playing (M6 U12a): the one
    /// playing or entered, the one a transition left or readied, and the stems just ended whose rings are on their
    /// way back ([`Self::rings_coming`]). A stem playing holds the sound it started with, so the editor's audition
    /// restarts the score for one of these recooked, and swaps in place for any other.
    pub(crate) fn holds(&self, sound: AssetId) -> bool {
        let Some(playing) = &self.playing else { return false };
        let Some(score) = self.scores.get(&playing.score) else { return false };
        let moving = match playing.moving {
            Some(Move::Readied { segment, .. }) => Some(segment),
            Some(Move::Entered { left, .. }) => Some(left),
            None => None,
        };
        [Some(playing.segment), moving]
            .into_iter()
            .flatten()
            .any(|segment| score.stems(segment).iter().any(|stem| stem.sound == sound))
            || self.rings_coming().any(|ringing| ringing == sound)
    }

    /// Adds `score` as `id`, replacing any of that ID, and says what became of it if it plays (U12a's hot reload).
    /// One re-added as it plays is swapped in place where it can be ([`ScoreAdded::InPlace`]): the same tempo and
    /// beats a bar, and every segment whose stems are the mixer's now (the one playing and the one a transition left) in
    /// the new version by name, with the same stems by name and sound in the same order. Stems just ended play out
    /// their own sounds whichever version plays, so they don't stop a swap.
    /// Then the clock and the stems play on, each stem up moving to its new level (the score's volume, its curve)
    /// as the intensity moves it, and the phase asked is taken again from the new version at the next request, on
    /// its bar; a transition readied and not yet entered is dropped, unheard, and readied again from the new version.
    /// Otherwise it ends over its fade, as a stop does (after U9's review), and the next request starts the new one
    /// at its phase ([`ScoreAdded::Restarted`]).
    pub fn add_score(&mut self, id: AssetId, score: Score, backend: &mut impl AudioBackend) -> ScoreAdded {
        let new = LoadedScore::new(score);
        let added = match (&mut self.playing, self.scores.get(&id)) {
            (Some(playing), Some(old)) if playing.score == id => {
                if playing.swap(old, &new, backend) {
                    ScoreAdded::InPlace
                } else {
                    self.stop(backend);
                    ScoreAdded::Restarted
                }
            }
            _ => ScoreAdded::New,
        };
        if self.failed == Some(id) {
            self.failed = None;
            self.retry = 0;
        }
        self.scores.insert(id, new);
        added
    }

    /// Every score added, by ID (M6 U12b).
    pub(crate) fn scores(&self) -> impl Iterator<Item = (AssetId, &Score)> + '_ {
        self.scores.iter().map(|(&id, loaded)| (id, &loaded.score))
    }

    /// Seconds per beat on the current clock, for pending stingers.
    pub(crate) fn beat_seconds(&self) -> Option<f64> {
        self.scores.get(&self.playing.as_ref()?.score).map(LoadedScore::beat_seconds)
    }

    /// Ends the score playing over its fade, keeping what still sounds in [`Self::fading`]. Whether one played.
    pub(crate) fn stop(&mut self, backend: &mut impl AudioBackend) -> bool {
        let Some(playing) = self.playing.take() else { return false };
        let loaded = self.scores.get(&playing.score);
        // Read before the clock stops with the music.
        let beats = backend.music_beats();
        backend.stop_music(loaded.map_or(Duration::ZERO, LoadedScore::fade));
        let ending = ending_left(&self.ending);
        self.fading = loaded.map_or([0.0; 2], |loaded| playing.ended(loaded, beats, ending));
        self.beats = None;
        true
    }

    /// Advances fading stems by the audible time since the last frame. Call before [`Self::update`].
    pub fn heard(&mut self, dt: f32) {
        if self.retry > 0 {
            self.retry -= 1;
            if self.retry == 0 {
                self.failed = None;
            }
        }
        if !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        let dt = f64::from(dt);
        for fading in &mut self.fading {
            *fading = (*fading - dt).max(0.0);
        }
        for ending in &mut self.ending {
            *ending = ending
                .map(|ending| Ending { left: ending.left - dt, ..ending })
                .filter(|ending| ending.left > 0.0);
        }
    }

    /// Whether a score other than the one playing may start: not while that one holds two sets of stems, by the
    /// clock as the frame before read it, nor while two sets ended still sound.
    fn room_for_a_score(&self) -> bool {
        match &self.playing {
            Some(playing) => !playing.holds_two(self.beats),
            None => self.fading.iter().any(|&left| left <= 0.0),
        }
    }

    /// The sounds of the stems a transition left, or one called off, whose rings are on their way back (M6 U9, after
    /// its reviews): ended, but maybe not yet freed, whichever score plays now. So a ring the next segment, score or
    /// line waits for isn't taken from a line for nothing.
    pub fn rings_coming(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.ending.iter().flatten().flat_map(|ending| ending.sounds[..ending.count].iter().copied())
    }

    /// The score playing, or loaded to play once its stems are ready (after U9's reviews).
    #[must_use]
    pub fn playing(&self) -> Option<AssetId> {
        self.playing.as_ref().map(|playing| playing.score)
    }

    /// Forgets the score playing, which the mixer ended with its mix (M6 U2): the next request starts it again.
    pub fn forget_playing(&mut self) {
        self.playing = None;
        self.failed = None;
        self.retry = 0;
        self.beats = None;
        // The mixer ended every stem at once. Their rings aren't counted as on their way back, as those of the voices
        // `set_mix` ends aren't: a change of mix is a load, not a frame of play.
        self.fading = [0.0; 2];
        self.ending = [None; 2];
    }

    /// One frame: starts, changes or ends the music as `request` asks, its stems' levels at `parameters`'
    /// intensity. A score or segment starts only while the output plays and `rings_needed` says
    /// every ring it needs is free. Another score waits while the one playing holds
    /// two sets of stems, which goes on to end its transition, or while two sets ended still sound; but a transition
    /// not yet heard, readied or entered before its line, it calls off ([`Playing::call_off`]) and starts once the
    /// stems left allow.
    pub fn update<B: AudioBackend>(
        &mut self,
        request: Option<MusicRequest<'_>>,
        parameters: &FrameParameters,
        plays: bool,
        backend: &mut B,
        rings_needed: impl FnOnce(&[Stem], &B) -> usize,
    ) -> MusicStep {
        let mut step = MusicStep::default();
        let Some(request) = request else {
            step.end_stingers = self.stop(backend);
            self.beats = None;
            return step;
        };
        // A failed request must not leave an earlier score orphaned, even if the player
        // returned to it briefly before requesting the unavailable score again.
        if self.failed == Some(request.score) {
            step.end_stingers = self.stop(backend);
            return step;
        }
        let room = self.room_for_a_score();
        match &mut self.playing {
            Some(playing) if playing.score == request.score || !room => {
                // Another score waits for this one's transition to end, but for one not yet heard, which it calls
                // off (after U9's review).
                let ours = playing.score == request.score;
                let loaded = &self.scores[&playing.score];
                // A streamed stem's first frames first, so the first beat comes with its sound (M6 U8b).
                if plays && !playing.started && backend.music_ready() {
                    playing.started = true;
                    backend.play_music();
                }
                // Decisions to ready a transition use the previous frame's clock. Lines use the clock now.
                let (before, beats) = (self.beats, backend.music_beats());
                let ending = &mut self.ending;
                if !ours && playing.call_off(loaded, beats, backend, ending) {
                    step.end_stingers = true;
                }
                if plays || !matches!(playing.moving, Some(Move::Readied { .. })) {
                    step.stinger = playing.advance(loaded, beats, backend, &mut self.counts, ending);
                }
                // Advancing can finish a fade, allowing another segment on this very update.
                if plays
                    && ours
                    && let Some((segment, _)) = transition_to(loaded, playing, request, before)
                {
                    step.rings = rings_needed(loaded.stems(segment), backend);
                }
                let change = Change { request, before, beats, may_start: plays && step.rings == 0 };
                let warned = &mut self.warned_segment;
                if ours
                    && let Some(stinger) =
                        playing.change_phase(loaded, change, backend, &mut self.counts, ending, warned)
                {
                    step.stinger = Some(stinger);
                }
                playing.follow_intensity(loaded, parameters, beats, backend);
                self.beats = beats;
            }
            _ if plays && room => {
                if let Some(loaded) = self.scores.get(&request.score) {
                    let segment = loaded.phase_of(request).map_or(0, |phase| loaded.phases[phase].0);
                    step.rings = rings_needed(loaded.stems(segment), backend);
                    if step.rings > 0 {
                        return step;
                    }
                }
                self.start(request, parameters, backend);
                step.end_stingers = true;
                self.beats = None;
            }
            _ => {}
        }
        step
    }

    /// Readies `request`'s score at its phase, ending what played before over its own fade.
    fn start(
        &mut self,
        request: MusicRequest<'_>,
        parameters: &FrameParameters,
        backend: &mut impl AudioBackend,
    ) {
        let Some(loaded) = self.scores.get(&request.score) else {
            self.stop(backend);
            self.failed = Some(request.score);
            self.retry = 0;
            tracing::warn!(target: LOG_TARGET, score = %request.score, "no music: the score isn't loaded");
            return;
        };
        let (segment, mask) = match loaded.phase_of(request) {
            Some(phase) => loaded.phases[phase],
            None => {
                self.counts.unknown_phases += 1;
                (0, 0)
            }
        };
        let intensity = loaded.intensity(parameters);
        let levels = loaded.levels(segment, intensity);
        let stems = loaded.starts(segment, mask, &levels);
        // What still sounds once the score playing ends, or what a stop left (after U9's review).
        let (fade, sounding) = match &self.playing {
            Some(playing) => self.scores.get(&playing.score).map_or((Duration::ZERO, [0.0; 2]), |last| {
                (last.fade(), playing.ended(last, self.beats, ending_left(&self.ending)))
            }),
            None => (Duration::ZERO, self.fading),
        };
        let count = loaded.stems(segment).len();
        match backend.load_music(loaded.score.tempo_bpm, &stems[..count], fade) {
            Ok(()) => {
                self.fading = [0.0; 2];
                self.playing = Some(Playing {
                    score: request.score,
                    started: false,
                    segment,
                    origin: 0,
                    mask,
                    asked: asked(request),
                    intensity,
                    levels,
                    fades: [None; MAX_STEMS],
                    moving: None,
                    settled: sounding[0].max(sounding[1]) / loaded.beat_seconds(),
                });
            }
            Err(error) => {
                self.playing = None;
                self.fading = sounding;
                self.failed = Some(request.score);
                self.retry = match error {
                    StartError::MixerFull => 15,
                    StartError::UnknownSound(_) => 0,
                };
                tracing::warn!(target: LOG_TARGET, score = %request.score, %error, "no music");
            }
        }
    }
}

/// What a frame asks of the score playing: `request`, with the clock as the frame before read it and as it reads
/// now, and whether stems may start.
#[derive(Clone, Copy)]
struct Change<'a> {
    request: MusicRequest<'a>,
    before: Option<f64>,
    beats: Option<f64>,
    may_start: bool,
}

impl Playing {
    /// Takes a transition under way on (M6 U9): enters its segment once its stems are ready and the clock runs, and
    /// ends the stems it left once they're silent. The stinger to start, if it entered one with one.
    fn advance(
        &mut self,
        loaded: &LoadedScore,
        beats: Option<f64>,
        backend: &mut impl AudioBackend,
        counts: &mut MusicCounts,
        ending: &mut Endings,
    ) -> Option<Stinger> {
        match (self.moving, beats) {
            (Some(Move::Readied { .. }), Some(now)) if backend.segment_ready() => {
                self.enter(loaded, now, backend, counts)
            }
            (Some(Move::Entered { done, left, .. }), Some(now)) if now >= done => {
                backend.end_left_segment();
                self.moving = None;
                end_stems(ending, loaded.stems(left));
                None
            }
            _ => None,
        }
    }

    /// Calls off a transition not yet heard, for another score asked (M6 U9, after its review): one readied is
    /// dropped, its rings going back; one entered with its line still [`LEAD_SECONDS`] ahead of `beats` ends its
    /// stems unheard and puts back the stems it left as they played, its stinger to end with them. Past that, it plays
    /// out. Its phase is forgotten, so asking for it again moves again. Whether an entry was called off.
    fn call_off(
        &mut self,
        loaded: &LoadedScore,
        beats: Option<f64>,
        backend: &mut impl AudioBackend,
        ending: &mut Endings,
    ) -> bool {
        match self.moving {
            Some(Move::Readied { .. }) => {
                backend.drop_readied_segment();
                (self.moving, self.asked) = (None, FORGOTTEN);
                false
            }
            Some(Move::Entered { line, left, back, .. })
                if beats.is_none_or(|now| now + LEAD_SECONDS / loaded.beat_seconds() < line as f64) =>
            {
                let count = loaded.stems(left).len();
                let gains: [f32; MAX_STEMS] =
                    std::array::from_fn(|stem| loaded.gain_of(back.mask, stem, back.levels[stem]));
                backend.call_off_entry(&gains[..count]);
                // Their rings come back once the mixer reads the stops, as a transition's left stems' do.
                end_stems(ending, loaded.stems(self.segment));
                (self.segment, self.origin, self.mask) = (left, back.origin, back.mask);
                (self.intensity, self.levels, self.fades) = (back.intensity, back.levels, [None; MAX_STEMS]);
                (self.moving, self.asked) = (None, FORGOTTEN);
                true
            }
            _ => false,
        }
    }

    /// Enters the readied segment on the first line of the segment playing at least [`LEAD_SECONDS`] after `now`.
    fn enter(
        &mut self,
        loaded: &LoadedScore,
        now: f64,
        backend: &mut impl AudioBackend,
        counts: &mut MusicCounts,
    ) -> Option<Stinger> {
        let Some(Move::Readied { segment, mask, transition, levels, intensity }) = self.moving else {
            return None;
        };
        let score = &loaded.score;
        let transition = transition.map(|place| &score.transitions[place]);
        let on = transition.map_or(Boundary::Bar, |transition| transition.on);
        let fade_beats = transition.and_then(|transition| transition.fade_beats).unwrap_or(score.fade_beats);
        let every = match on {
            Boundary::Bar => score.beats_per_bar,
            Boundary::Beat => 1,
        };
        let line = next_line(Some(now), self.origin, every, loaded.beat_seconds());
        backend.enter_segment(line, loaded.seconds(f64::from(fade_beats)));
        counts.transitions += 1;
        let (left, back) = (
            self.segment,
            Back { origin: self.origin, mask: self.mask, intensity: self.intensity, levels: self.levels },
        );
        (self.segment, self.origin, self.mask) = (segment, line, mask);
        (self.intensity, self.levels, self.fades) = (intensity, levels, [None; MAX_STEMS]);
        let done = line as f64 + f64::from(fade_beats);
        self.moving = Some(Move::Entered { done, left, line, back });
        let stinger = transition.and_then(|transition| transition.stinger)?;
        Some(Stinger { cue: stinger, beat: line, wait: (line as f64 - now) * loaded.beat_seconds() })
    }

    /// Follows `change`'s request: a phase of the segment playing fades the stems it changes on its next bar line; a
    /// phase of another readies a transition to it, entered at once if its stems are ready. A change that can't be
    /// taken yet (a transition under way, the last score's stems still fading, no room for its stems) waits, asked
    /// again the next frame.
    fn change_phase(
        &mut self,
        loaded: &LoadedScore,
        change: Change<'_>,
        backend: &mut impl AudioBackend,
        counts: &mut MusicCounts,
        ending: &mut Endings,
        warned: &mut bool,
    ) -> Option<Stinger> {
        let asked = asked(change.request);
        if asked == self.asked {
            return None;
        }
        let Some(index) = loaded.phase_of(change.request) else {
            // The stems stay as they were.
            self.asked = asked;
            counts.unknown_phases += 1;
            return None;
        };
        let (segment, mask) = loaded.phases[index];
        let readied = matches!(self.moving, Some(Move::Readied { .. }));
        if segment == self.segment && !readied {
            self.asked = asked;
            counts.phase_changes += 1;
            self.fade_to(loaded, mask, change.beats, backend);
            return None;
        }
        if !change.may_start || transition_to(loaded, self, change.request, change.before).is_none() {
            return None;
        }
        let segments = &loaded.score.segments;
        let (from, to) = (&segments[self.segment].name, &segments[segment].name);
        let transition = loaded
            .score
            .transitions
            .iter()
            .position(|transition| transition.from == *from && transition.to == *to);
        let levels = loaded.levels(segment, self.intensity);
        let stems = loaded.starts(segment, mask, &levels);
        match backend.ready_segment(&stems[..loaded.stems(segment).len()]) {
            Ok(()) => {
                self.asked = asked;
                counts.phase_changes += 1;
                let intensity = self.intensity;
                self.moving = Some(Move::Readied { segment, mask, transition, levels, intensity });
                self.advance(loaded, change.beats, backend, counts, ending)
            }
            // No ring or no room in the mixer for now: asked again.
            Err(StartError::MixerFull) => None,
            Err(error) => {
                self.asked = asked;
                if !std::mem::replace(warned, true) {
                    tracing::warn!(target: LOG_TARGET, score = %self.score, %error, "a segment's stems can't play: the music stays where it is");
                }
                None
            }
        }
    }

    /// Fades the stems `mask` changes from the segment's on its next bar line.
    fn fade_to(
        &mut self,
        loaded: &LoadedScore,
        mask: u8,
        beats: Option<f64>,
        backend: &mut impl AudioBackend,
    ) {
        if mask == self.mask {
            return;
        }
        let bar = next_line(beats, self.origin, loaded.score.beats_per_bar, loaded.beat_seconds());
        let fade = loaded.fade();
        for stem in 0..loaded.stems(self.segment).len() {
            if (mask ^ self.mask) & (1 << stem) != 0 {
                backend.fade_stem(stem, loaded.gain_of(mask, stem, self.levels[stem]), bar, fade);
                self.fades[stem] =
                    Some(Fade { from: bar, to: bar as f64 + f64::from(loaded.score.fade_beats) });
            }
        }
        self.mask = mask;
    }

    /// Moves the stems up in the segment playing to their levels at the frame's intensity (M6 U9), where it moved:
    /// over [`INTENSITY_TWEEN`], or a stem whose fade is under way by that fade's rest. A readied segment takes its
    /// levels as it enters.
    fn follow_intensity(
        &mut self,
        loaded: &LoadedScore,
        parameters: &FrameParameters,
        beats: Option<f64>,
        backend: &mut impl AudioBackend,
    ) {
        if loaded.intensity.is_none() || matches!(self.moving, Some(Move::Readied { .. })) {
            return;
        }
        let intensity = loaded.intensity(parameters);
        if intensity == self.intensity {
            return;
        }
        self.intensity = intensity;
        for (stem, curve) in loaded.stems(self.segment).iter().enumerate() {
            let level = along(&curve.intensity, intensity);
            if curve.intensity.is_empty() || level == self.levels[stem] {
                continue;
            }
            self.levels[stem] = level;
            if self.mask & (1 << stem) == 0 {
                continue;
            }
            self.move_stem(loaded, stem, loaded.gain_of(self.mask, stem, level), beats, backend);
        }
    }

    /// Moves stem `stem` of the segment playing to `gain`: over [`INTENSITY_TWEEN`], or where its fade is under way
    /// by that fade's rest, so it lands where the fade would.
    fn move_stem(
        &mut self,
        loaded: &LoadedScore,
        stem: usize,
        gain: f32,
        beats: Option<f64>,
        backend: &mut impl AudioBackend,
    ) {
        match (self.fades[stem], beats) {
            // Not begun: the same fade, to the new level.
            (Some(fade), now) if now.is_none_or(|now| now < fade.from as f64) => {
                backend.fade_stem(stem, gain, fade.from, loaded.seconds(fade.to - fade.from as f64));
            }
            // Part way: the rest of it, from now.
            (Some(fade), Some(now)) if now < fade.to => {
                backend.fade_stem(stem, gain, 0, loaded.seconds(fade.to - now))
            }
            _ => {
                self.fades[stem] = None;
                backend.fade_stem(stem, gain, 0, INTENSITY_TWEEN);
            }
        }
    }

    /// Plays on as `new`, the score `old` re-added (M6 U12a), if every segment whose stems the mixer holds for it is
    /// in `new` with the same stems and the tempo and beats a bar are the same, since bar and beat lines are counted
    /// by them: see [`Music::add_score`]. Whether it did; if not, nothing changed.
    fn swap(&mut self, old: &LoadedScore, new: &LoadedScore, backend: &mut impl AudioBackend) -> bool {
        if old.score.tempo_bpm != new.score.tempo_bpm || old.score.beats_per_bar != new.score.beats_per_bar {
            return false;
        }
        let Some(segment) = old.same_stems_in(self.segment, new) else { return false };
        let left = match self.moving {
            Some(Move::Entered { left, .. }) => match old.same_stems_in(left, new) {
                Some(left) => Some(left),
                None => return false,
            },
            _ => None,
        };
        match &mut self.moving {
            // Not heard yet: readied again from the new version by the next request.
            Some(Move::Readied { .. }) => {
                backend.drop_readied_segment();
                self.moving = None;
            }
            Some(Move::Entered { left: at, back, .. }) => {
                *at = left.unwrap_or(*at);
                back.levels = new.levels(*at, back.intensity);
            }
            None => {}
        }
        self.segment = segment;
        let beats = backend.music_beats();
        let levels = new.levels(segment, self.intensity);
        for (stem, &level) in levels.iter().enumerate().take(new.stems(segment).len()) {
            let (was, now) =
                (old.gain_of(self.mask, stem, self.levels[stem]), new.gain_of(self.mask, stem, level));
            if self.mask & (1 << stem) != 0 && was != now {
                self.move_stem(new, stem, now, beats, backend);
            }
        }
        self.levels = levels;
        // The phase asked may play other stems in the new version: taken again, on its bar, at the next request.
        self.asked = FORGOTTEN;
        true
    }
}

/// The first line of a grid of `every` beats from `origin` at least [`LEAD_SECONDS`] after `beats`, in beats:
/// `origin` itself while the clock hasn't run, or if it's that far ahead still.
fn next_line(beats: Option<f64>, origin: u64, every: u32, beat_seconds: f64) -> u64 {
    let Some(beats) = beats else { return origin };
    let every = f64::from(every);
    let earliest = beats + LEAD_SECONDS / beat_seconds - origin as f64;
    origin + ((earliest.max(0.0) / every).ceil() * every) as u64
}

#[cfg(test)]
mod tests {
    use sapphire_assets::cue::{Bus, Cue, CueNode, HitstopResponse};
    use sapphire_assets::cue::{CurvePoint, Limit, LimitRule};
    use sapphire_assets::mix::{DuckFollow, DuckRule, DuckTarget, Mix};
    use sapphire_assets::score::{Intensity, Phase, Segment, Transition};
    use sapphire_assets::sound::DecodedSound;
    use sapphire_assets::voice::{VoiceLine, VoiceLines};

    use super::*;
    use crate::backend::{BusId, DeviceState, VoiceSlot};
    use crate::mock::{MockBackend, MockCall};
    use crate::rng::CueRng;
    use crate::system::{AudioFrame, AudioSystem, BUS_FADE, CueTarget, LineRequest, Listener};
    use crate::voice::LineKey;

    const SCORE: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-000000000001");
    const STEMS: [AssetId; 3] = [
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a0"),
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a1"),
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a2"),
    ];
    const LINE_EN: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b0");
    const LINE_JA: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b1");
    /// The boss segment's stems (M6 U9), and the stinger into it, a cue of its own sound.
    const BOSS_STEMS: [AssetId; 2] = [
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c0"),
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c1"),
    ];
    const STINGER: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c2");
    const VOLUME_DB: f32 = -6.0;
    /// The boss's drive at no intensity: 12 dB down.
    const DRIVE_QUIET_DB: f32 = VOLUME_DB - 12.0;
    /// The transition into the boss's fade, two beats.
    const A_SECOND: Duration = Duration::from_secs(1);
    /// A beat at 120 beats a minute, and the score's fade.
    const HALF_A_SECOND: Duration = Duration::from_millis(500);

    /// The main segment of three stems, as a version 2 score was, and a boss's of two (M6 U9), entered on the next
    /// beat with a stinger and left on the bar, whose drive follows the intensity: 12 dB down at none, up at 1.
    fn score() -> Score {
        let phase = |name: &str, segment: &str, play: &[&str]| Phase {
            name: name.to_owned(),
            segment: segment.to_owned(),
            play: play.iter().map(|&stem| stem.to_owned()).collect(),
        };
        let stem = |name: &str, sound, intensity: &[(f32, f32)]| Stem {
            name: name.to_owned(),
            sound,
            intensity: intensity.iter().map(|&(at, value)| CurvePoint { at, value }).collect(),
        };
        let main =
            ["pad", "drums", "lead"].iter().zip(STEMS).map(|(name, sound)| stem(name, sound, &[])).collect();
        let boss =
            vec![stem("bell", BOSS_STEMS[0], &[]), stem("drive", BOSS_STEMS[1], &[(0.0, -12.0), (1.0, 0.0)])];
        Score {
            tempo_bpm: 120.0,
            beats_per_bar: 4,
            segments: vec![
                Segment { name: "main".to_owned(), bars: 4, stems: main },
                Segment { name: "boss".to_owned(), bars: 2, stems: boss },
            ],
            phases: vec![
                phase("waiting", "main", &["pad"]),
                phase("running", "main", &["pad", "drums", "lead"]),
                phase("cleared", "main", &["pad", "lead"]),
                phase("furious", "boss", &["bell", "drive"]),
                phase("winded", "boss", &["bell"]),
            ],
            transitions: vec![Transition {
                from: "main".to_owned(),
                to: "boss".to_owned(),
                on: Boundary::Beat,
                stinger: Some(STINGER),
                fade_beats: Some(2.0),
            }],
            intensity: Some(Intensity { on: "intensity".to_owned(), default: 0.0 }),
            fade_beats: 1.0,
            volume_db: VOLUME_DB,
        }
    }

    /// The plain mix with the music down 10 dB, at once, while any voice line plays.
    fn ducking_mix() -> Mix {
        let mut mix = Mix::plain();
        mix.ducking.push(DuckRule {
            when: "voice".to_owned(),
            follow: DuckFollow::Presence,
            attack: 0.0,
            release: 0.0,
            duck: vec![DuckTarget { bus: "music".to_owned(), gain_db: -10.0 }],
        });
        mix
    }

    fn music_bus() -> BusId {
        BusId::category(Bus::Music)
    }

    /// The score's stems, and a line in each of two languages, each a cue of its own sound.
    fn system() -> AudioSystem<MockBackend> {
        let mut system = AudioSystem::new(MockBackend::new());
        system.set_mix(&ducking_mix()).unwrap();
        let sound = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.25; 480] };
        for id in STEMS.into_iter().chain(BOSS_STEMS).chain([LINE_EN, LINE_JA, STINGER]) {
            system.add_sound(id, &sound);
            let cue = Cue {
                play: CueNode::one_of(vec![id]),
                volume_db: [0.0, 0.0],
                pitch: [1.0, 1.0],
                attenuation: None,
                bus: if id == STINGER { Bus::Music } else { Bus::Voice },
                hitstop: HitstopResponse::Ignore,
                // One stinger at a time.
                limit: (id == STINGER).then_some(Limit { max: 1, rule: LimitRule::RefuseNew }),
                ..Cue::default()
            };
            system.add_cue(id, cue);
        }
        system.add_score(SCORE, score());
        system.backend_mut().take_calls();
        system
    }

    fn update(
        system: &mut AudioSystem<MockBackend>,
        phase: Option<&str>,
        lines: &[LineRequest],
    ) -> Vec<MockCall> {
        ask(system, phase.map(|phase| MusicRequest { score: SCORE, phase, instead: None }), lines)
    }

    fn ask(
        system: &mut AudioSystem<MockBackend>,
        music: Option<MusicRequest<'_>>,
        lines: &[LineRequest],
    ) -> Vec<MockCall> {
        let frame = AudioFrame {
            lines,
            music,
            rooms: crate::Rooms::NONE,
            ..AudioFrame::new(1.0 / 60.0, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
        system.backend_mut().take_calls()
    }

    /// A boss's named phase (M3 Z5a) plays in place of the phase asked for where the score has it, by its
    /// name's hash; where it hasn't, the phase asked for plays, and nothing counts as unknown.
    #[test]
    fn a_phase_in_place_of_the_one_asked_plays_only_if_the_score_has_it() {
        let mut system = system();
        let running = |instead: Option<&str>| {
            Some(MusicRequest { score: SCORE, phase: "running", instead: instead.map(Name::intern) })
        };
        // Started at a boss's phase the score hasn't: `running`, all three.
        assert!(matches!(ask(&mut system, running(Some("enraged")), &[])[..], [MockCall::LoadMusic { .. }]));
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB, VOLUME_DB, VOLUME_DB]);
        assert_eq!(ask(&mut system, running(Some("enraged")), &[]), [MockCall::PlayMusic]);

        // One it has: `cleared`'s stems, here, standing in for a boss's, on the next bar line.
        system.backend_mut().set_music_beats(Some(1.0));
        assert_eq!(
            ask(&mut system, running(Some("cleared")), &[]),
            [MockCall::FadeStem { stem: 1, gain_db: SILENCE_DB, beat: 4, fade: HALF_A_SECOND }]
        );
        assert_eq!(ask(&mut system, running(Some("cleared")), &[]), [], "the same ask asks nothing");
        // And back to `running` when it's gone.
        assert_eq!(
            ask(&mut system, running(None), &[]),
            [MockCall::FadeStem { stem: 1, gain_db: VOLUME_DB, beat: 4, fade: HALF_A_SECOND }]
        );
        assert_eq!(system.stats().music_unknown_phases, 0);
        assert_eq!(system.stats().music_phase_changes, 2);
    }

    /// M6 U8b, after its second review: a backend with no rings (the mock, or a mixer that streams its own way) is
    /// no pool. A score of streamed stems starts on it as a decoded one does, a frame after it loads, a streamed line
    /// asked on its frame starts with it, and nothing is ended or held back for rings it hasn't got.
    #[test]
    fn a_backend_with_no_rings_starts_a_streamed_score() {
        let mut system = system();
        let cooked = std::sync::Arc::new(sapphire_assets::sound::Sound {
            sample_rate: 48_000,
            channels: 1,
            frames: 96_000,
            vorbis: vec![0],
            mouth: None,
        });
        for id in STEMS.into_iter().chain([LINE_EN]) {
            system.add_streamed_sound(id, std::sync::Arc::clone(&cooked));
        }
        system.add_voice_lines(&voice_lines("en", LINE_EN)).unwrap();
        assert!(system.set_voice_language("en"));
        system.backend_mut().take_calls();
        assert_eq!(system.stats().streams.rings, 0, "the mock has no rings");
        // A streamed line asked on the score's frame: neither waits for the other, nor for rings.
        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let calls = update(&mut system, Some("waiting"), &dodge);
        assert!(calls.contains(&MockCall::LoadMusic { tempo_bpm: 120.0, fade: Duration::ZERO }), "{calls:?}");
        assert!(
            calls.iter().any(|call| matches!(call, MockCall::StartVoice { sound: LINE_EN, .. })),
            "the line starts with the score: {calls:?}"
        );
        assert_eq!(update(&mut system, Some("waiting"), &[]), [MockCall::PlayMusic], "a frame later");
        let stats = system.stats();
        assert_eq!((stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit), (0, 0, 0));
    }

    /// M6 U8b, after its third review: the conversation's line starting on a stream is placed first, so it is ahead
    /// of the frame's other asks for a ring: asked on the same frame as a streamed line, and after it in the frame's
    /// voices, it is the one the backend starts first.
    #[test]
    fn the_conversations_streamed_line_is_placed_first() {
        let mut system = system();
        let cooked = std::sync::Arc::new(sapphire_assets::sound::Sound {
            sample_rate: 48_000,
            channels: 1,
            frames: 96_000,
            vorbis: vec![0],
            mouth: None,
        });
        for id in [LINE_EN, LINE_JA] {
            system.add_streamed_sound(id, std::sync::Arc::clone(&cooked));
        }
        let lines = vec![
            VoiceLine { key: "perfect-dodge".to_owned(), cue: LINE_EN },
            VoiceLine { key: "talk".to_owned(), cue: LINE_JA },
        ];
        system.add_voice_lines(&VoiceLines { locale: "en".to_owned(), lines }).unwrap();
        assert!(system.set_voice_language("en"));
        system.backend_mut().take_calls();
        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let talk = crate::SpeechRequest {
            line: LineKey::of("talk"),
            serial: 1,
            target: CueTarget::Flat,
            held: false,
        };
        let frame = AudioFrame {
            lines: &dodge,
            speech: Some(talk),
            ..AudioFrame::new(1.0 / 60.0, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
        let started: Vec<AssetId> = system
            .backend_mut()
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::StartVoice { sound, .. } => Some(sound),
                _ => None,
            })
            .collect();
        assert_eq!(started, [LINE_JA, LINE_EN], "the conversation's line first");
    }

    #[test]
    fn a_phase_change_fades_the_stems_it_changes_on_the_next_bar_line() {
        let mut system = system();
        let loaded = [MockCall::LoadMusic { tempo_bpm: 120.0, fade: Duration::ZERO }];
        assert_eq!(update(&mut system, Some("waiting"), &[]), loaded);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB, SILENCE_DB, SILENCE_DB], "only the pad plays while it waits");
        assert_eq!(update(&mut system, Some("waiting"), &[]), [MockCall::PlayMusic], "a frame later");

        // Mid-bar: the next bar line is beat 8.
        system.backend_mut().set_music_beats(Some(5.3));
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [
                MockCall::FadeStem { stem: 1, gain_db: VOLUME_DB, beat: 8, fade: HALF_A_SECOND },
                MockCall::FadeStem { stem: 2, gain_db: VOLUME_DB, beat: 8, fade: HALF_A_SECOND },
            ]
        );
        // 15 ms short of a bar line can't be sure of it: the one after.
        system.backend_mut().set_music_beats(Some(7.97));
        assert_eq!(
            update(&mut system, Some("cleared"), &[]),
            [MockCall::FadeStem { stem: 1, gain_db: SILENCE_DB, beat: 12, fade: HALF_A_SECOND }]
        );
        assert_eq!(update(&mut system, Some("cleared"), &[]), [], "the same phase asks nothing");
        assert_eq!(system.stats().music_phase_changes, 2);

        // A phase the score lacks leaves the stems as they were, and counts once.
        assert_eq!(update(&mut system, Some("boss-2"), &[]), []);
        assert_eq!(update(&mut system, Some("boss-2"), &[]), []);
        assert_eq!(system.stats().music_unknown_phases, 1);
    }

    #[test]
    fn music_starts_only_where_its_heard_and_ends_with_its_fade() {
        let mut system = system();
        system.backend_mut().set_state(DeviceState::NoDevice);
        assert_eq!(update(&mut system, Some("running"), &[]), []);
        system.backend_mut().set_state(DeviceState::Running);
        assert!(matches!(update(&mut system, Some("running"), &[])[..], [MockCall::LoadMusic { .. }]));
        assert_eq!(update(&mut system, None, &[]), [MockCall::StopMusic { fade: HALF_A_SECOND }]);
        assert_eq!(update(&mut system, None, &[]), []);
    }

    #[test]
    fn a_score_that_cant_start_isnt_tried_every_frame() {
        let mut system = system();
        system.backend_mut().remove_sound(STEMS[2]);
        system.backend_mut().take_calls();
        assert_eq!(update(&mut system, Some("running"), &[]), []);
        assert_eq!(update(&mut system, Some("running"), &[]), []);
    }

    fn voice_lines(locale: &str, cue: AssetId) -> VoiceLines {
        VoiceLines {
            locale: locale.to_owned(),
            lines: vec![VoiceLine { key: "perfect-dodge".to_owned(), cue }],
        }
    }

    #[test]
    fn a_line_speaks_the_voice_language_and_the_music_goes_down_under_it() {
        let mut system = system();
        system.add_voice_lines(&voice_lines("en", LINE_EN)).unwrap();
        system.add_voice_lines(&voice_lines("ja", LINE_JA)).unwrap();
        assert!(system.set_voice_language("ja"));
        update(&mut system, Some("running"), &[]);

        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let calls = update(&mut system, Some("running"), &dodge);
        let started = calls.iter().find_map(|call| match *call {
            MockCall::StartVoice { slot, sound, bus, .. } => Some((slot, sound, bus)),
            _ => None,
        });
        let (slot, sound, bus) = started.expect("the line starts");
        assert_eq!((sound, bus), (LINE_JA, BusId::category(Bus::Voice)));
        assert!(calls.contains(&MockCall::SetBusGain { bus: music_bus(), gain_db: -10.0, fade: BUS_FADE }));
        assert_eq!(update(&mut system, Some("running"), &[]), [], "still speaking, still down");
        system.backend_mut().finish(slot);
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [MockCall::SetBusGain { bus: music_bus(), gain_db: 0.0, fade: BUS_FADE }]
        );

        let missing = [LineRequest { line: LineKey::of("not-recorded"), target: CueTarget::Flat }];
        update(&mut system, Some("running"), &missing);
        assert_eq!((system.stats().lines_asked, system.stats().lines_missing), (1, 1));
    }

    #[test]
    fn the_music_follows_the_players_volume_and_ducks_under_it() {
        let mut system = system();
        system.add_voice_lines(&voice_lines("en", LINE_EN)).unwrap();
        assert!(system.set_voice_language("en"));
        update(&mut system, Some("running"), &[]);
        assert_eq!(update(&mut system, Some("running"), &[]), [MockCall::PlayMusic]);

        // The music's own volume: every sound's is the master's (M6 U10).
        system.set_bus_volume(Bus::Music, 0.5);
        let half = 20.0 * 0.5_f32.log10();
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [MockCall::SetBusGain { bus: music_bus(), gain_db: half, fade: BUS_FADE }],
            "the music turns down with its volume"
        );
        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let calls = update(&mut system, Some("running"), &dodge);
        let slot = calls.iter().find_map(|call| match *call {
            MockCall::StartVoice { slot, .. } => Some(slot),
            _ => None,
        });
        let ducked = MockCall::SetBusGain { bus: music_bus(), gain_db: half - 10.0, fade: BUS_FADE };
        assert!(calls.contains(&ducked), "{calls:?}");

        // Off is silent, under a line or not, and never past silence.
        system.set_bus_volume(Bus::Music, 0.0);
        let calls = update(&mut system, Some("running"), &[]);
        let silent = MockCall::SetBusGain { bus: music_bus(), gain_db: SILENCE_DB, fade: BUS_FADE };
        assert!(calls.contains(&silent), "{calls:?}");
        system.set_bus_volume(Bus::Music, 1.0);
        system.backend_mut().finish(slot.expect("the line starts"));
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [MockCall::SetBusGain { bus: music_bus(), gain_db: 0.0, fade: BUS_FADE }]
        );
    }

    /// A frame asking for `phase` with the frame's intensity at `intensity`, if it has one (M6 U9).
    fn ask_at(system: &mut AudioSystem<MockBackend>, phase: &str, intensity: Option<f32>) -> Vec<MockCall> {
        let parameters = intensity.map_or(FrameParameters::NONE, |value| {
            FrameParameters::NONE.with(Name::new("intensity"), crate::events::ParameterValue::Number(value))
        });
        let frame = AudioFrame {
            music: Some(MusicRequest { score: SCORE, phase, instead: None }),
            parameters,
            ..AudioFrame::new(1.0 / 60.0, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
        system.backend_mut().take_calls()
    }

    /// The score started at `waiting` and playing.
    fn playing() -> AudioSystem<MockBackend> {
        let mut system = system();
        assert!(matches!(update(&mut system, Some("waiting"), &[])[..], [MockCall::LoadMusic { .. }]));
        assert_eq!(update(&mut system, Some("waiting"), &[]), [MockCall::PlayMusic]);
        system
    }

    /// The stinger's start among `calls`: its voice's slot and the beat it waits for.
    fn stinger_of(calls: &[MockCall]) -> Option<(VoiceSlot, Option<u64>)> {
        calls.iter().find_map(|call| match *call {
            MockCall::StartVoice { slot, sound: STINGER, on_beat, .. } => Some((slot, on_beat)),
            _ => None,
        })
    }

    /// M6 U9, the row's: a change to a phase of another segment readies its stems and, decoded, enters it at once on
    /// the next line it names (a beat here), its stinger waiting on the clock for the same beat and its fade the
    /// transition's own; the stems it left end once they're silent. Back again takes the defaults: the bar of the
    /// segment playing, counted from its own first bar, no stinger, the score's fade.
    #[test]
    fn a_transition_lands_its_segment_and_stinger_on_its_line() {
        let mut system = playing();
        system.backend_mut().set_music_beats(Some(5.3));
        let calls = update(&mut system, Some("furious"), &[]);
        assert_eq!(calls[..2], [MockCall::ReadySegment, MockCall::EnterSegment { beat: 6, fade: A_SECOND }]);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB, DRIVE_QUIET_DB], "the boss's stems, the drive at no intensity");
        let (_, on_beat) = stinger_of(&calls).expect("the stinger starts");
        assert_eq!(on_beat, Some(6), "on the transition's beat: {calls:?}");
        let stats = system.stats();
        assert_eq!((stats.music_phase_changes, stats.music_transitions), (1, 1));
        assert_eq!((stats.music_stingers, stats.music_stingers_refused), (1, 0));

        // The main segment's stems fade over the transition's two beats from beat 6: silent from beat 8.
        system.backend_mut().set_music_beats(Some(7.9));
        assert_eq!(update(&mut system, Some("furious"), &[]), []);
        system.backend_mut().set_music_beats(Some(8.0));
        assert_eq!(update(&mut system, Some("furious"), &[]), [MockCall::EndLeftSegment]);

        // The boss's bars run from beat 6: 6, 10, 14.
        system.backend_mut().set_music_beats(Some(9.2));
        let calls = update(&mut system, Some("running"), &[]);
        assert_eq!(calls, [MockCall::ReadySegment, MockCall::EnterSegment { beat: 10, fade: HALF_A_SECOND }]);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB; 3]);
        // And a phase change within it fades on its bars from 10.
        system.backend_mut().set_music_beats(Some(10.8));
        assert_eq!(
            update(&mut system, Some("cleared"), &[]),
            [MockCall::FadeStem { stem: 1, gain_db: SILENCE_DB, beat: 14, fade: HALF_A_SECOND }]
        );
        let stats = system.stats();
        assert_eq!((stats.music_phase_changes, stats.music_transitions, stats.music_stingers), (3, 2, 1));
    }

    /// A stinger is silent until its line, so a rule its bus sets off holds off until then too.
    #[test]
    fn a_stinger_ducks_from_its_line_on() {
        let sfx = BusId::category(Bus::Sfx);
        let ducked = |calls: &[MockCall]| {
            calls.iter().rev().find_map(|call| match *call {
                MockCall::SetBusGain { bus, gain_db, .. } if bus == sfx => Some(gain_db),
                _ => None,
            })
        };
        let mut mix = ducking_mix();
        mix.ducking[0].when = "music".to_owned();
        mix.ducking[0].duck[0].bus = "sfx".to_owned();
        let mut system = system();
        system.set_mix(&mix).unwrap();
        for _ in 0..2 {
            update(&mut system, Some("waiting"), &[]);
        }
        system.backend_mut().set_music_beats(Some(5.3));
        let calls = update(&mut system, Some("furious"), &[]);
        assert_eq!(stinger_of(&calls).map(|(_, beat)| beat), Some(Some(6)));
        assert_eq!(ducked(&calls), None, "nothing sounds yet: {calls:?}");
        system.backend_mut().set_music_beats(Some(5.9));
        assert_eq!(ducked(&update(&mut system, Some("furious"), &[])), None);
        system.backend_mut().set_music_beats(Some(6.01));
        assert_eq!(ducked(&update(&mut system, Some("furious"), &[])), Some(-10.0));
    }

    /// A stinger's cue stays while its score is held, whoever else lets go of it: a language whose line speaks by it,
    /// or a zone that plays it too. Without it the next transition would have none.
    #[test]
    fn a_stingers_cue_outlasts_its_other_uses() {
        let mut system = playing();
        let line = VoiceLine { key: "toll".to_owned(), cue: STINGER };
        system.add_voice_lines(&VoiceLines { locale: "fr".to_owned(), lines: vec![line] }).unwrap();
        assert!(system.remove_voice_lines("fr"));
        assert!(!system.remove_cue(STINGER), "the score names it");
        system.backend_mut().set_music_beats(Some(5.3));
        assert!(stinger_of(&update(&mut system, Some("furious"), &[])).is_some());
        assert_eq!(system.stats().music_stingers_refused, 0);
    }

    #[test]
    fn a_stinger_waits_for_the_beat_even_at_double_pitch() {
        let mut system = playing();
        system.add_cue(
            STINGER,
            Cue { play: CueNode::Sound(STINGER), bus: Bus::Music, pitch: [2.0; 2], ..Cue::default() },
        );
        system.backend_mut().set_music_beats(Some(1.2));
        let (slot, beat) = stinger_of(&update(&mut system, Some("furious"), &[])).expect("stinger");
        assert_eq!(beat, Some(2));
        system.backend_mut().set_music_beats(Some(1.8));
        for _ in 0..18 {
            update(&mut system, Some("furious"), &[]);
        }
        assert!(update(&mut system, None, &[]).contains(&MockCall::StopVoice { slot, fade: STOP_FADE }));
    }

    /// M6 U9: a readied segment whose streamed stems' rings aren't yet full waits to enter, the line taken from
    /// when they are; one transition is under way at a time, so a change asked meanwhile waits for it to end, the
    /// stems it left ended first.
    #[test]
    fn a_transition_waits_for_its_stems_and_for_the_one_before() {
        let mut system = playing();
        system.backend_mut().hold_segment(true);
        system.backend_mut().set_music_beats(Some(1.2));
        assert_eq!(update(&mut system, Some("furious"), &[]), [MockCall::ReadySegment]);
        system.backend_mut().set_music_beats(Some(1.5));
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [],
            "waiting for the boss, even for the main segment"
        );
        system.backend_mut().hold_segment(false);
        system.backend_mut().set_music_beats(Some(2.97));
        system.backend_mut().set_state(DeviceState::Suspended);
        assert!(update(&mut system, Some("running"), &[]).is_empty());
        system.backend_mut().set_state(DeviceState::Running);
        let calls = update(&mut system, Some("running"), &[]);
        // 15 ms short of beat 3 can't be sure of it: beat 4.
        assert_eq!(calls[0], MockCall::EnterSegment { beat: 4, fade: A_SECOND });
        assert_eq!(stinger_of(&calls).map(|(_, beat)| beat), Some(Some(4)));
        system.backend_mut().set_music_beats(Some(5.0));
        assert_eq!(update(&mut system, Some("running"), &[]), [], "the main segment's stems still fading");
        system.backend_mut().set_music_beats(Some(6.0));
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [
                MockCall::EndLeftSegment,
                MockCall::ReadySegment,
                MockCall::EnterSegment { beat: 8, fade: HALF_A_SECOND }
            ]
        );
        assert_eq!(system.stats().music_transitions, 2);
    }

    /// M6 U9, after its review: a second score, the first's under another ID.
    const OTHER: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-000000000002");

    #[test]
    fn an_invalid_score_cannot_displace_the_registered_version() {
        let mut system = playing();
        let mut invalid = score();
        invalid.segments.clear();
        let error = system.try_add_score(SCORE, invalid.clone()).expect_err("a phase without any segment");
        assert!(error.to_string().contains("segments"));
        assert_eq!(system.add_score(SCORE, invalid), ScoreAdded::Rejected);
        assert_eq!(system.music_playing(), Some(SCORE));
        assert!(system.backend_mut().take_calls().is_empty());
        system.backend_mut().set_music_beats(Some(1.0));
        assert!(stinger_of(&update(&mut system, Some("furious"), &[])).is_some());
    }

    #[test]
    fn an_unavailable_replacement_fades_the_original_and_recovers_on_registration() {
        let mut system = playing();
        let other = Some(MusicRequest { score: OTHER, phase: "waiting", instead: None });
        assert_eq!(ask(&mut system, other, &[]), [MockCall::StopMusic { fade: HALF_A_SECOND }]);
        assert_eq!(system.music_playing(), None);
        assert!(ask(&mut system, other, &[]).is_empty());
        system.add_score(OTHER, score());
        assert!(matches!(ask(&mut system, other, &[])[..], [MockCall::LoadMusic { .. }]));
        assert_eq!(ask(&mut system, other, &[]), [MockCall::PlayMusic]);
    }

    #[test]
    fn a_full_mixer_is_retried_but_missing_content_waits_for_registration() {
        let mut system = system();
        system.backend_mut().fail_music = Some(StartError::MixerFull);
        assert!(update(&mut system, Some("waiting"), &[]).is_empty());
        assert_eq!(system.music_playing(), None);
        assert!(update(&mut system, Some("waiting"), &[]).is_empty());
        assert!(
            (0..30).any(|_| matches!(
                update(&mut system, Some("waiting"), &[])[..],
                [MockCall::LoadMusic { .. }]
            ))
        );
        assert_eq!(update(&mut system, Some("waiting"), &[]), [MockCall::PlayMusic]);

        system.add_score(OTHER, score());
        let other = Some(MusicRequest { score: OTHER, phase: "waiting", instead: None });
        system.backend_mut().fail_music = Some(StartError::UnknownSound(STEMS[0]));
        assert!((0..60).all(|_| ask(&mut system, other, &[]).is_empty()));
        assert_eq!(system.music_playing(), None);
    }

    /// M6 U9, after its review: a new score never makes a third set of stems. Asked while a transition is under way,
    /// it waits for the stems the transition left to end; asked as a score stops, its first transition waits for the
    /// stopped one's fade; and asked as a score stops mid-transition, with two sets still sounding, it waits for them.
    #[test]
    fn a_new_score_waits_for_the_stems_still_sounding() {
        let mut system = playing();
        system.add_score(OTHER, score());
        let other = |phase| Some(MusicRequest { score: OTHER, phase, instead: None });
        system.backend_mut().set_music_beats(Some(5.3));
        let calls = update(&mut system, Some("furious"), &[]);
        assert_eq!(calls[..2], [MockCall::ReadySegment, MockCall::EnterSegment { beat: 6, fade: A_SECOND }]);
        // The main segment's stems fade until beat 8: the other score waits, the transition going on.
        system.backend_mut().set_music_beats(Some(6.5));
        assert_eq!(ask(&mut system, other("waiting"), &[]), []);
        system.backend_mut().set_music_beats(Some(8.0));
        assert_eq!(ask(&mut system, other("waiting"), &[]), [MockCall::EndLeftSegment]);
        let calls = ask(&mut system, other("waiting"), &[]);
        assert_eq!(calls[0], MockCall::LoadMusic { tempo_bpm: 120.0, fade: HALF_A_SECOND }, "{calls:?}");
        assert_eq!(ask(&mut system, other("waiting"), &[]), [MockCall::PlayMusic]);

        // Stopped, and the first score asked at once: the first score's left stems, ended three frames before, may
        // not have their rings back for one frame more, so two sets still sound. Then it starts, and its first
        // transition waits for the other's half second of fade, and the rings' return, 1.15 beats less the two
        // frames between.
        assert_eq!(ask(&mut system, None, &[]), [MockCall::StopMusic { fade: HALF_A_SECOND }]);
        system.backend_mut().set_music_beats(None);
        assert_eq!(update(&mut system, Some("waiting"), &[]), []);
        assert!(matches!(update(&mut system, Some("waiting"), &[])[..], [MockCall::LoadMusic { .. }]));
        assert_eq!(update(&mut system, Some("waiting"), &[]), [MockCall::PlayMusic]);
        system.backend_mut().set_music_beats(Some(1.0));
        assert_eq!(update(&mut system, Some("furious"), &[]), []);
        assert_eq!(
            update(&mut system, Some("furious"), &[]),
            [],
            "the stopped score's stems may still sound"
        );
        system.backend_mut().set_music_beats(Some(1.2));
        assert_eq!(update(&mut system, Some("furious"), &[]), [], "as the frame before read the clock");
        let calls = update(&mut system, Some("furious"), &[]);
        assert_eq!(calls[..2], [MockCall::ReadySegment, MockCall::EnterSegment { beat: 2, fade: A_SECOND }]);

        // Stopped mid-transition, its stinger waiting ended: its stems and those it left fade, and the other score
        // waits for both, 0.575 s.
        assert_eq!(ask(&mut system, None, &[])[0], MockCall::StopMusic { fade: HALF_A_SECOND });
        let waited = (1..=40).find(|_| !ask(&mut system, other("waiting"), &[]).is_empty());
        assert_eq!(waited, Some(35), "35 frames of a sixtieth of a second");
    }

    /// M6 U9, after its line review's third round: a third set of stems ended takes the place of the one with less
    /// time left, whichever place that is, and the other is kept.
    #[test]
    fn stems_ended_past_two_take_the_place_nearest_back() {
        let stems = |sounds: &[AssetId]| -> Vec<Stem> {
            sounds.iter().map(|&sound| Stem { name: String::new(), sound, intensity: Vec::new() }).collect()
        };
        let (main, boss, third) = (stems(&STEMS), stems(&BOSS_STEMS), stems(&[STINGER]));
        for nearer in 0..2 {
            let mut endings: Endings = [None; 2];
            end_stems(&mut endings, &main);
            end_stems(&mut endings, &boss);
            assert!(endings.iter().all(Option::is_some), "a free place first");
            for (place, ending) in endings.iter_mut().enumerate() {
                ending.as_mut().unwrap().left = if place == nearer { 0.02 } else { 0.05 };
            }
            let kept = endings[1 - nearer].unwrap().sounds;
            end_stems(&mut endings, &third);
            let replaced = endings[nearer].unwrap();
            assert_eq!(
                (replaced.sounds[..replaced.count].to_vec(), replaced.left),
                (vec![STINGER], RINGS_BACK_SECONDS)
            );
            let other = endings[1 - nearer].unwrap();
            assert_eq!((other.sounds, other.left), (kept, 0.05), "the other kept");
        }
    }

    #[test]
    fn the_next_segment_checks_its_rings_on_the_beat_a_fade_ends() {
        let mut system = playing();
        system.backend_mut().set_music_beats(Some(5.3));
        update(&mut system, Some("furious"), &[]);
        system.backend_mut().set_music_beats(Some(8.0));
        let stem = sapphire_assets::sound::Sound {
            sample_rate: 48_000,
            channels: 1,
            frames: 96_000,
            vorbis: vec![0],
            mouth: None,
        };
        system.add_streamed_sound(STEMS[0], std::sync::Arc::new(stem));
        system.backend_mut().take_calls();
        system.backend_mut().stream_stats.rings = 1;
        system.backend_mut().stream_stats.open = 1;
        assert_eq!(update(&mut system, Some("running"), &[]), [MockCall::EndLeftSegment]);
        system.backend_mut().stream_stats.open = 0;
        system.backend_mut().stream_stats.free = 1;
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [MockCall::ReadySegment, MockCall::EnterSegment { beat: 10, fade: HALF_A_SECOND }]
        );
    }

    /// M6 U9, after its line review's second round: both places of the stems just ended fill, a transition's left
    /// stems ended on the update that enters the next, and that one called off the update after for another score:
    /// the main segment's stems twice, left and then entered again. Both count as on their way back, and still do
    /// once the other score plays, until 75 ms have been heard.
    #[test]
    fn stems_just_ended_fill_both_places_whichever_score_plays() {
        let mut backend = MockBackend::new();
        let sound = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.25; 480] };
        for id in STEMS.into_iter().chain(BOSS_STEMS) {
            backend.add_sound(id, &sound);
        }
        let mut music = Music::default();
        music.add_score(SCORE, score(), &mut backend);
        music.add_score(OTHER, score(), &mut backend);
        let frame = |music: &mut Music, backend: &mut MockBackend, score, phase| {
            let request = Some(MusicRequest { score, phase, instead: None });
            music.update(request, &FrameParameters::NONE, true, backend, |_, _| 0);
            backend.take_calls()
        };
        frame(&mut music, &mut backend, SCORE, "waiting");
        assert_eq!(frame(&mut music, &mut backend, SCORE, "waiting"), [MockCall::PlayMusic]);
        backend.set_music_beats(Some(5.3));
        frame(&mut music, &mut backend, SCORE, "furious");
        // The main segment's stems end on beat 8, and the move back enters at once, for the boss's bar at 10.
        backend.set_music_beats(Some(8.0));
        let calls = frame(&mut music, &mut backend, SCORE, "running");
        assert_eq!(
            calls,
            [
                MockCall::EndLeftSegment,
                MockCall::ReadySegment,
                MockCall::EnterSegment { beat: 10, fade: HALF_A_SECOND }
            ]
        );
        assert_eq!(music.rings_coming().collect::<Vec<_>>(), STEMS);
        backend.set_music_beats(Some(8.1));
        assert_eq!(frame(&mut music, &mut backend, OTHER, "waiting"), [MockCall::CallOffEntry]);
        let both: Vec<AssetId> = STEMS.into_iter().chain(STEMS).collect();
        assert_eq!(music.rings_coming().collect::<Vec<_>>(), both);
        let calls = frame(&mut music, &mut backend, OTHER, "waiting");
        assert!(matches!(calls[..], [MockCall::LoadMusic { .. }]), "{calls:?}");
        assert_eq!(music.rings_coming().collect::<Vec<_>>(), both, "the other score plays");
        music.heard(0.074);
        assert_eq!(music.rings_coming().count(), 6);
        music.heard(0.002);
        assert_eq!(music.rings_coming().count(), 0, "75 ms heard");
    }

    /// M6 U9, after its second review: a score asked while the one playing has a transition readied, not yet entered,
    /// drops it, so nothing of it sounds, and starts the next frame, crossfading from the stems playing. The phase is
    /// forgotten, so the first score asked again for it before the other starts readies it again.
    #[test]
    fn a_new_score_drops_a_transition_readied() {
        let mut system = playing();
        system.add_score(OTHER, score());
        let other = |phase| Some(MusicRequest { score: OTHER, phase, instead: None });
        system.backend_mut().hold_segment(true);
        system.backend_mut().set_music_beats(Some(1.2));
        assert_eq!(update(&mut system, Some("furious"), &[]), [MockCall::ReadySegment]);
        assert_eq!(ask(&mut system, other("waiting"), &[]), [MockCall::DropReadiedSegment]);
        assert_eq!(
            update(&mut system, Some("furious"), &[]),
            [MockCall::ReadySegment],
            "asked again, it moves again"
        );
        assert_eq!(ask(&mut system, other("waiting"), &[]), [MockCall::DropReadiedSegment]);
        assert_eq!(
            ask(&mut system, other("waiting"), &[]),
            [MockCall::LoadMusic { tempo_bpm: 120.0, fade: HALF_A_SECOND }],
            "from the stems that played"
        );
        assert_eq!(system.stats().music_transitions, 0);
    }

    /// M6 U9, after its second review: a score asked while the one playing has entered a transition whose line is
    /// still more than [`LEAD_SECONDS`] ahead calls it off: the stems it entered end unheard, the ones it left play on
    /// as they were, its stinger waiting for the line ends, and the new score starts the next frame. Closer to the line
    /// than that, the transition plays out, and the new score waits for its left stems to end.
    #[test]
    fn a_new_score_calls_off_a_transition_before_its_line() {
        let other = |phase| Some(MusicRequest { score: OTHER, phase, instead: None });
        let entered = |asked: f64| {
            let mut system = playing();
            system.add_score(OTHER, score());
            system.backend_mut().set_music_beats(Some(5.3));
            let calls = update(&mut system, Some("furious"), &[]);
            assert_eq!(
                calls[..2],
                [MockCall::ReadySegment, MockCall::EnterSegment { beat: 6, fade: A_SECOND }]
            );
            let (stinger, _) = stinger_of(&calls).expect("the stinger waits for beat 6");
            system.backend_mut().set_music_beats(Some(asked));
            (system, stinger)
        };
        // A quarter of a second ahead.
        let (mut system, stinger) = entered(5.5);
        let calls = ask(&mut system, other("waiting"), &[]);
        assert_eq!(calls, [MockCall::CallOffEntry, MockCall::StopVoice { slot: stinger, fade: STOP_FADE }]);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(
            gains,
            [VOLUME_DB, SILENCE_DB, SILENCE_DB],
            "the main segment's stems, as `waiting` had them"
        );
        let calls = ask(&mut system, other("waiting"), &[]);
        assert_eq!(calls, [MockCall::LoadMusic { tempo_bpm: 120.0, fade: HALF_A_SECOND }]);

        // 40 ms ahead, inside the lead: it plays out.
        let (mut system, _) = entered(5.92);
        assert_eq!(ask(&mut system, other("waiting"), &[]), []);
        system.backend_mut().set_music_beats(Some(8.0));
        assert_eq!(ask(&mut system, other("waiting"), &[]), [MockCall::EndLeftSegment]);
        assert!(matches!(ask(&mut system, other("waiting"), &[])[0], MockCall::LoadMusic { .. }));
    }

    /// M6 U9, after its second review: a stop on the frame after a transition's left stems end keeps their rings'
    /// 75 ms with the stopped stems, so a score asked at once waits for them, four frames.
    #[test]
    fn a_stop_just_after_the_left_stems_end_keeps_their_rings() {
        let mut system = playing();
        system.add_score(OTHER, score());
        system.backend_mut().set_music_beats(Some(5.3));
        update(&mut system, Some("furious"), &[]);
        system.backend_mut().set_music_beats(Some(8.0));
        assert_eq!(update(&mut system, Some("furious"), &[]), [MockCall::EndLeftSegment]);
        assert_eq!(update(&mut system, None, &[])[0], MockCall::StopMusic { fade: HALF_A_SECOND });
        let other = Some(MusicRequest { score: OTHER, phase: "waiting", instead: None });
        let started = (1..=10).find(|_| !ask(&mut system, other, &[]).is_empty());
        assert_eq!(started, Some(4));
    }

    /// M6 U9, after its review: a score added again as it plays, mid-transition, that can't be swapped in place (its
    /// tempo changed: M6 U12a) ends as a stop does, so neither its segment nor the transition it readied is read from
    /// the new version, which may have neither; the next request starts the new one.
    #[test]
    fn a_score_added_again_as_it_plays_starts_again() {
        let mut system = playing();
        system.backend_mut().hold_segment(true);
        system.backend_mut().set_music_beats(Some(1.2));
        assert_eq!(update(&mut system, Some("furious"), &[]), [MockCall::ReadySegment]);
        let mut one = score();
        one.segments.truncate(1);
        one.phases.retain(|phase| phase.segment == "main");
        one.transitions.clear();
        one.tempo_bpm = 96.0;
        assert_eq!(system.add_score(SCORE, one), ScoreAdded::Restarted);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::StopMusic { fade: HALF_A_SECOND }]);
        system.backend_mut().hold_segment(false);
        // Its readied stems' rings come back first.
        let started = (1..=10).find(|_| !update(&mut system, Some("running"), &[]).is_empty());
        assert_eq!(started, Some(5));
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB; 3]);
        assert_eq!(update(&mut system, Some("running"), &[]), [MockCall::PlayMusic]);
    }

    /// M6 U12a: a score added again as it plays with the stems it plays unchanged by name and sound (a save of its
    /// volume, say) plays on as the new version: nothing stops, the stems up move to their new level over a voice's
    /// tween, the phase asked is taken again with nothing to move, and a transition after it takes the new version's
    /// levels. One whose playing segment's stems changed restarts.
    #[test]
    fn a_score_added_again_as_it_plays_swaps_in_place_where_its_stems_are_the_same() {
        let mut system = playing();
        system.backend_mut().set_music_beats(Some(1.2));
        let louder = Score { volume_db: VOLUME_DB + 3.0, ..score() };
        assert_eq!(system.add_score(SCORE, louder.clone()), ScoreAdded::InPlace);
        let pad = MockCall::FadeStem { stem: 0, gain_db: VOLUME_DB + 3.0, beat: 0, fade: INTENSITY_TWEEN };
        assert_eq!(system.backend_mut().take_calls(), [pad], "only the stem up moves, and nothing stops");
        assert_eq!(update(&mut system, Some("waiting"), &[]), [], "the same phase moves nothing");
        assert_eq!(system.add_score(SCORE, louder), ScoreAdded::InPlace);
        assert_eq!(system.backend_mut().take_calls(), [], "the same score again moves nothing");
        let calls = update(&mut system, Some("furious"), &[]);
        assert_eq!(calls[..2], [MockCall::ReadySegment, MockCall::EnterSegment { beat: 2, fade: A_SECOND }]);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(
            gains,
            [VOLUME_DB + 3.0, DRIVE_QUIET_DB + 3.0],
            "the boss's stems at the new version's levels"
        );

        // Mid-transition, the main segment's stems still fading out: both segments are the same, so it swaps.
        assert_eq!(system.add_score(SCORE, score()), ScoreAdded::InPlace);
        assert!(
            !system.backend_mut().take_calls().iter().any(|call| matches!(call, MockCall::StopMusic { .. }))
        );
        // A boss whose drive is another sound restarts.
        let mut other = score();
        other.segments[1].stems[1].sound = STEMS[0];
        assert_eq!(system.add_score(SCORE, other), ScoreAdded::Restarted);
        let (stinger, _) = stinger_of(&calls).expect("the transition's stinger");
        let stop = MockCall::StopVoice { slot: stinger, fade: STOP_FADE };
        assert_eq!(
            system.backend_mut().take_calls(),
            [MockCall::StopMusic { fade: HALF_A_SECOND }, stop],
            "and its stinger, still waiting for its line, with it"
        );
        assert_eq!(system.stats().music_transitions, 1);
    }

    /// M6 U12a: which sounds the mixer holds for the score playing, whose voices keep the sound they started with:
    /// none while none plays; the playing segment's stems; a readied segment's; once entered, the entered and the
    /// left one's; the left one's still while its rings are on their way back, and not after; never a sound that's
    /// no stem.
    #[test]
    fn the_music_holds_the_stems_of_the_segments_it_keeps() {
        let system = system();
        assert!(!system.music_holds(STEMS[0]), "nothing plays");
        let mut system = playing();
        assert!(
            system.music_holds(STEMS[0]) && system.music_holds(STEMS[2]),
            "the playing segment's, up or not"
        );
        assert!(!system.music_holds(BOSS_STEMS[0]), "another segment's");
        assert!(!system.music_holds(LINE_EN), "a sound that's no stem");

        system.backend_mut().hold_segment(true);
        system.backend_mut().set_music_beats(Some(1.2));
        assert_eq!(update(&mut system, Some("furious"), &[]), [MockCall::ReadySegment]);
        assert!(system.music_holds(BOSS_STEMS[1]), "a readied segment's");
        system.backend_mut().hold_segment(false);
        let calls = update(&mut system, Some("furious"), &[]);
        assert!(calls.contains(&MockCall::EnterSegment { beat: 2, fade: A_SECOND }));
        assert!(system.music_holds(BOSS_STEMS[0]), "the entered segment's");
        assert!(system.music_holds(STEMS[1]), "the segment it left, its stems fading");

        system.backend_mut().set_music_beats(Some(4.6));
        assert!(update(&mut system, Some("winded"), &[]).contains(&MockCall::EndLeftSegment));
        assert!(system.music_holds(STEMS[1]), "the ending segment's, its rings on their way back");
        for _ in 0..10 {
            update(&mut system, Some("winded"), &[]);
        }
        assert!(!system.music_holds(STEMS[1]), "its rings back, it holds none of them");
        assert!(system.music_holds(BOSS_STEMS[1]), "the one playing still");
        assert!(!system.music_holds(LINE_EN));
    }

    /// M6 U12a: a transition readied and not yet heard when its score is swapped in place is dropped, and readied again
    /// from the new version, at its levels.
    #[test]
    fn a_swap_readies_a_waiting_transition_again_from_the_new_version() {
        let mut system = playing();
        system.backend_mut().hold_segment(true);
        system.backend_mut().set_music_beats(Some(1.2));
        assert_eq!(update(&mut system, Some("furious"), &[]), [MockCall::ReadySegment]);
        let mut quieter = score();
        quieter.segments[1].stems[0].intensity = vec![CurvePoint { at: 0.0, value: -3.0 }];
        assert_eq!(system.add_score(SCORE, quieter), ScoreAdded::InPlace);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::DropReadiedSegment]);
        system.backend_mut().hold_segment(false);
        let calls = update(&mut system, Some("furious"), &[]);
        assert_eq!(calls[..2], [MockCall::ReadySegment, MockCall::EnterSegment { beat: 2, fade: A_SECOND }]);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB - 3.0, DRIVE_QUIET_DB]);
    }

    /// A stem its intensity takes to the silence floor is silent, in a score turned up too.
    #[test]
    fn a_stem_at_the_floor_is_silent_however_loud_its_score() {
        let mut system = playing();
        let mut loud = Score { volume_db: 6.0, ..score() };
        loud.segments[1].stems[1].intensity =
            vec![CurvePoint { at: 0.0, value: SILENCE_DB }, CurvePoint { at: 1.0, value: 0.0 }];
        assert_eq!(system.add_score(SCORE, loud), ScoreAdded::InPlace);
        system.backend_mut().take_calls();
        system.backend_mut().set_music_beats(Some(1.0));
        ask_at(&mut system, "furious", None);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [6.0, SILENCE_DB]);
        let drive = |gain_db: f32| MockCall::FadeStem { stem: 1, gain_db, beat: 0, fade: INTENSITY_TWEEN };
        assert_eq!(ask_at(&mut system, "furious", Some(1.0)), [drive(6.0)]);
        assert_eq!(ask_at(&mut system, "furious", Some(0.0)), [drive(SILENCE_DB)]);
    }

    /// M6 U9: the boss's drive follows the frame's intensity as it moves, over a voice's tween while no fade is under
    /// way; a fade not yet begun keeps its bar and takes the new level, and one part way takes the rest of its time.
    #[test]
    fn the_stems_follow_the_intensity_live() {
        let mut system = playing();
        system.backend_mut().set_music_beats(Some(1.0));
        assert!(stinger_of(&ask_at(&mut system, "furious", None)).is_some());
        let drive =
            |gain_db: f32, beat: u64, fade: Duration| MockCall::FadeStem { stem: 1, gain_db, beat, fade };
        assert_eq!(ask_at(&mut system, "furious", Some(0.5)), [drive(VOLUME_DB - 6.0, 0, INTENSITY_TWEEN)]);
        assert_eq!(ask_at(&mut system, "furious", Some(0.5)), [], "the same intensity moves nothing");
        assert_eq!(
            ask_at(&mut system, "furious", Some(2.0)),
            [drive(VOLUME_DB, 0, INTENSITY_TWEEN)],
            "held at its end"
        );

        // Down on the boss's next bar, 6, its bars from beat 2, the main segment's stems ended by now; then back up
        // on it.
        system.backend_mut().set_music_beats(Some(4.6));
        let winded = ask_at(&mut system, "winded", Some(2.0));
        assert_eq!(winded, [MockCall::EndLeftSegment, drive(SILENCE_DB, 6, HALF_A_SECOND)]);
        assert_eq!(ask_at(&mut system, "winded", Some(0.0)), [], "a stem that's down moves nothing yet");
        assert_eq!(ask_at(&mut system, "furious", Some(0.0)), [drive(DRIVE_QUIET_DB, 6, HALF_A_SECOND)]);
        assert_eq!(ask_at(&mut system, "furious", Some(0.5)), [drive(VOLUME_DB - 6.0, 6, HALF_A_SECOND)]);
        // A quarter of a beat into the fade: the rest of its half second.
        system.backend_mut().set_music_beats(Some(6.25));
        let rest = Duration::from_secs_f64(0.375);
        assert_eq!(ask_at(&mut system, "furious", Some(1.0)), [drive(VOLUME_DB, 0, rest)]);
        system.backend_mut().set_music_beats(Some(7.5));
        assert_eq!(ask_at(&mut system, "furious", Some(0.0)), [drive(DRIVE_QUIET_DB, 0, INTENSITY_TWEEN)]);
        assert_eq!(system.stats().music_transitions, 1);
    }

    /// M6 U9: a stinger is a cue, held to its limits: one its limit refuses is counted, and the transition goes on.
    /// A stinger still waiting for its line ends with the music, whose clock it would never hear.
    #[test]
    fn a_stinger_is_held_to_its_cue_and_ends_with_the_music() {
        let mut system = playing();
        system.backend_mut().set_music_beats(Some(1.0));
        let (first, _) = stinger_of(&update(&mut system, Some("furious"), &[])).unwrap();
        system.backend_mut().set_music_beats(Some(5.0));
        update(&mut system, Some("running"), &[]);
        system.backend_mut().set_music_beats(Some(9.0));
        update(&mut system, Some("running"), &[]);
        system.backend_mut().set_music_beats(Some(10.5));
        let calls = update(&mut system, Some("furious"), &[]);
        assert!(calls.contains(&MockCall::EnterSegment { beat: 11, fade: A_SECOND }), "{calls:?}");
        assert_eq!(stinger_of(&calls), None, "the first stinger still plays, and its cue allows one");
        let stats = system.stats();
        assert_eq!((stats.music_transitions, stats.music_stingers, stats.music_stingers_refused), (3, 1, 1));

        // Played out, the next one starts; and ended with the music before its line.
        system.backend_mut().finish(first);
        system.backend_mut().set_music_beats(Some(13.0));
        update(&mut system, Some("running"), &[]);
        system.backend_mut().set_music_beats(Some(17.5));
        update(&mut system, Some("running"), &[]);
        system.backend_mut().set_music_beats(Some(19.0));
        let calls = update(&mut system, Some("furious"), &[]);
        let (waiting, beat) = stinger_of(&calls).expect("a stinger");
        assert_eq!(beat, Some(20));
        let calls = update(&mut system, None, &[]);
        assert!(calls.contains(&MockCall::StopVoice { slot: waiting, fade: STOP_FADE }), "{calls:?}");
    }

    /// Line 51's review: cues taken out of the mixer (a zone's ambience left, a voice language's lines) leave a sound
    /// a score's stem shares, which `SoundUses::of` allows, so the score's next start still finds it; a sound no score
    /// holds goes with its cue.
    #[test]
    fn cues_taken_out_keep_the_sounds_a_score_holds() {
        let mut system = system();
        assert_eq!(system.remove_cues(&[STEMS[0], LINE_EN]), 2);
        let calls = system.backend_mut().take_calls();
        assert!(calls.contains(&MockCall::RemoveSound(LINE_EN)), "{calls:?}");
        assert!(
            !calls.contains(&MockCall::RemoveSound(STEMS[0])),
            "the pad's sound, a stem's, stays: {calls:?}"
        );
        assert!(!system.holds_cue(STEMS[0]) && !system.holds_cue(LINE_EN), "both cues out");
        assert!(matches!(update(&mut system, Some("running"), &[])[..], [MockCall::LoadMusic { .. }]));
    }
}
