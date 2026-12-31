//! [`AudioSystem`]: cues, lines and music in, voices out, once a frame.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::cue::{
    Attenuation, Bus, Cue, HitstopResponse, LimitRule, MAX_START_SOUNDS, MAX_VOLUME_DB, SILENCE_DB,
};
use sapphire_assets::mix::{DuckFollow, Mix, MixError, OcclusionCurve, OutputProfile, Reverb, VoiceGroup};
use sapphire_assets::mouth::MouthCurve;
use sapphire_assets::score::Score;
use sapphire_assets::sound::{DecodedSound, Sound};
use sapphire_assets::voice::VoiceLines;
use sapphire_core::Name;
use sapphire_math::Vec3;
use sapphire_time::Stopwatch;

use crate::LOG_TARGET;
use crate::backend::{
    AudioBackend, BusId, BusParams, DeviceState, DeviceStatus, MixRefused, STOP_FADE, StartError,
    VIRTUAL_FADE, VoiceParams, VoiceSlot, VoiceStart,
};
use crate::events::{
    BlendPath, Choices, CueParameters, CuePlan, EmitterParameters, Followed, FrameParameters, Inputs,
    ParameterValue,
};
use crate::latency::{HeardPlayhead, MAX_DEVICE_LATENCY, MAX_OUTPUT_DELAY, OutputLatency};
use crate::master::DynamicRange;
use crate::mix::MixState;
use crate::music::{Music, MusicRequest, MusicStep, ScoreAdded};
use crate::rng::{CueRandom, CueRng};
use crate::rooms::{Rooms, Space};
use crate::stream::StreamStats;
use crate::voice::{LineKey, Spoken, VoiceRoute, VoiceRouteError};

/// The most voices mixed at once (M6 U3, Desktop-High's real voices): [`VoiceCaps::real`] at most. Past it,
/// what ranks lowest goes virtual or ends.
pub const MAX_VOICES: usize = 64;

/// The most virtual voices kept at once (M6 U3, the desktop tiers'): [`VoiceCaps::virtual_voices`] at most.
pub const MAX_VIRTUAL_VOICES: usize = 256;

/// A one-shot shorter than this many seconds ends rather than going virtual (M6 U3): by the time it could come
/// back, it would mostly be over.
pub const SHORTEST_VIRTUAL_SECONDS: f64 = 2.0;

/// The mixer's slots: twice [`MAX_VOICES`], so as many voices as it mixes can fade out while as many start.
pub(crate) const MAX_SLOTS: usize = 2 * MAX_VOICES;

/// Voices live at once, real and virtual, and so the room the system keeps for them.
const MAX_LIVE: usize = MAX_VOICES + MAX_VIRTUAL_VOICES;

/// How many decibels a real voice counts above its gain against a virtual one of the same priority (M6 U3), so
/// two voices about as loud don't swap places frame after frame.
const KEEP_REAL_DB: f32 = 3.0;

/// How many voices the mixer mixes and keeps (M6 U3): the quality tier's, spec §5.15.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceCaps {
    /// Voices mixed at once, 1 to [`MAX_VOICES`].
    pub real: u16,
    /// Voices kept at once without being mixed, waiting to come back, 0 to [`MAX_VIRTUAL_VOICES`].
    pub virtual_voices: u16,
}

impl VoiceCaps {
    /// The most there are room for: Desktop-High's.
    pub const MAX: Self = Self { real: MAX_VOICES as u16, virtual_voices: MAX_VIRTUAL_VOICES as u16 };

    /// The caps brought within what there's room for.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            real: self.real.clamp(1, MAX_VOICES as u16),
            virtual_voices: self.virtual_voices.min(MAX_VIRTUAL_VOICES as u16),
        }
    }
}

impl Default for VoiceCaps {
    fn default() -> Self {
        Self::MAX
    }
}

/// Emitters tracked at once: the actors a frame reports, and those gone with voices still ringing.
pub const MAX_EMITTERS: usize = 64;

/// A voice moves only when its gain changes by this many decibels, ...
const GAIN_STEP_DB: f32 = 0.05;
/// ... its pan by this, ...
const PAN_STEP: f32 = 0.005;
/// ... its pitch by this, ...
const PITCH_STEP: f32 = 0.001;
/// ... or its low-pass by this share of an octave (M6 U6): smaller steps are all smoothed away, and each costs
/// the audio thread a command.
const LOW_PASS_STEP: f32 = 0.02;

/// How long a bus's gain takes to reach what a frame asks: enough to hide the steps between frames. How fast
/// a duck or a snapshot moves is the mix's own.
pub(crate) const BUS_FADE: Duration = Duration::from_millis(30);

/// The name a game asks for its pause snapshot by: the shipped mix's, which holds the world where it is.
pub const PAUSE_SNAPSHOT: Name = Name::new("pause");

/// An actor sounds can be attached to, named however the caller likes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EmitterId(pub u32);

/// An emitter this frame. Make one with [`Self::new`] and set what else it needs, so a field added later breaks
/// no caller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emitter {
    pub id: EmitterId,
    /// Where it stands, in meters.
    pub position: Vec3,
    /// Whether its owner's clock is stopped by hitstop: attached voices do what their cue's
    /// `hitstop` says. An emitter no frame reports any more is out of hitstop.
    pub hitstop: bool,
    /// Whether its owner's world stands still, as a fight does under a conversation: its loops wait where they are, whatever
    /// their cue's `hitstop` says, and go on once it doesn't. What plays once rings out.
    pub held: bool,
    /// How closed it is to the listener (M6 U6), 0 open to 1 closed, as its caller last measured: its attached
    /// voices close toward it by the mix's [`OcclusionCurve`], over its attack or release while one of them
    /// sounds and at once while none does. A value that isn't a number is open, and one outside 0 to 1 is held
    /// to it. The system casts nothing: the stage measures this (`sapphire_stage::audio`).
    pub occlusion: f32,
    /// Its own parameters (M6 U4b), which its voices' curves, blends and starting switches read first, before the
    /// frame's and their start's: a car's engine speed, a fire's size.
    pub parameters: EmitterParameters,
    /// How much of its voices is heard (M6 U7), 0 silent to 1 whole, on top of everything else: a zone's bed faded
    /// at its edge. A value that isn't a number is whole, and one outside 0 to 1 is held to it. The voices' own
    /// tween smooths a frame's step.
    pub share: f32,
}

impl Emitter {
    /// An emitter at `position`, open to the listener, with no parameters of its own.
    #[must_use]
    pub const fn new(id: EmitterId, position: Vec3, hitstop: bool) -> Self {
        Self {
            id,
            position,
            hitstop,
            held: false,
            occlusion: 0.0,
            parameters: EmitterParameters::NONE,
            share: 1.0,
        }
    }

    /// Its [`Self::share`] in decibels, from [`SILENCE_DB`] up to 0.
    fn share_db(&self) -> f32 {
        if self.share.is_nan() { 0.0 } else { decibels_of(self.share.min(1.0)) }
    }
}

/// Where the sound is heard from: the camera, usually.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub position: Vec3,
    /// The way it faces. Need not be normalized.
    pub forward: Vec3,
    /// Its up. Need not be normalized, or square to `forward`.
    pub up: Vec3,
}

impl Default for Listener {
    fn default() -> Self {
        Self { position: Vec3::ZERO, forward: Vec3::NEG_Z, up: Vec3::Y }
    }
}

/// Where a cue plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CueTarget {
    /// Nowhere: flat and centered, at its volume.
    Flat,
    /// At a point in the world, staying there.
    At(Vec3),
    /// On an emitter, following it and answering its hitstop. The emitter must be in this frame's
    /// [`AudioFrame::emitters`] or still be tracked for a voice on it.
    On(EmitterId),
}

/// One cue to play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CueRequest {
    /// The cue, added with [`AudioSystem::add_cue`].
    pub cue: AssetId,
    pub target: CueTarget,
    /// What its tree's switches and blends read (M6 U4a): a footstep's [`SURFACE`](crate::SURFACE).
    pub parameters: CueParameters,
    /// Starts nothing where this cue is already looping on its emitter: see [`Self::going`].
    pub going: bool,
}

impl CueRequest {
    /// `cue` at `target`, with no parameters.
    #[must_use]
    pub const fn new(cue: AssetId, target: CueTarget) -> Self {
        Self { cue, target, parameters: CueParameters::NONE, going: false }
    }

    /// The same, with `name` set to `value`: [`MAX_CUE_PARAMETERS`](crate::MAX_CUE_PARAMETERS) at most, past
    /// which a debug build asserts and a release build leaves the value out, as
    /// [`Parameters::with`](crate::Parameters::with) does.
    #[must_use]
    pub fn with(self, name: Name, value: ParameterValue) -> Self {
        Self { parameters: self.parameters.with(name, value), ..self }
    }

    /// The same, asked for each frame for as long as something lasts. A loop of this cue that already plays on its emitter
    /// is the one that's meant, and goes on. One the mixer had no room for starts once it has. That may be in the middle
    /// of what it's the sound of, so such a loop always fades in, over [`VIRTUAL_FADE`].
    #[must_use]
    pub const fn going(self) -> Self {
        Self { going: true, ..self }
    }
}

/// One voice line to speak, in the chosen voice language: a cue that language's
/// [`VoiceLines`] name for its key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineRequest {
    pub line: LineKey,
    pub target: CueTarget,
}

/// The line a conversation says now (M5 C6), asked for every frame it's shown: one at a time, spoken in the
/// chosen voice language as a [`LineRequest`] is, and cut when another is asked for or none is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeechRequest {
    pub line: LineKey,
    /// Which showing of a line this is, however the caller counts: a new number starts its line from the
    /// beginning, even the same line again, and the same number goes on with the one speaking.
    pub serial: u64,
    pub target: CueTarget,
    /// Held where it is, as a pause holds a conversation: the voice waits, and its playhead with it.
    pub held: bool,
}

/// A voice line a frame's update started (M6 U14): which, and how long it plays, in real seconds, at the pitch
/// it started at. What a caption lasts by: a line asked for and not heard (not in the voice language, refused
/// by its cue's limit, or with no output playing) isn't one. A known stream refused a ring still gets its
/// take's timing (M6 U8b). The length is the sound's over the cue's pitch
/// alone: it leaves out the voice bus's mix pitch and a hitstop's freeze, which is right while the mix bends
/// only sfx and ambience and lines play flat, as the shipped mix does; a mix that bends voices, or a line
/// frozen in hitstop, would end its caption before its line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardLine {
    pub line: LineKey,
    pub seconds: f32,
}

/// The most [`HeardLine`]s an update keeps room for without allocating: far more lines than a frame asks for.
const HEARD_LINES: usize = 16;

/// A start an update made of one of its frame's [`AudioFrame::cues`] (M6 U12a): which request, by its place there,
/// and the sounds its tree picked, in the order its walk reached them. What an editor's audition lists of each start;
/// a request refused (its limit, its group's, the mixer's room, a cue or an emitter nobody added) made none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StartedCue {
    pub request: usize,
    pub cue: AssetId,
    sounds: [AssetId; MAX_START_SOUNDS],
    len: usize,
}

impl StartedCue {
    /// The sounds it picked, one a voice: one for a list, several for a layer.
    #[must_use]
    pub fn sounds(&self) -> &[AssetId] {
        &self.sounds[..self.len]
    }
}

/// Kept in request order even when the mixer has to start higher-ranked voices first.
struct Proposed {
    id: VoiceId,
    cue: AssetId,
    request: Option<usize>,
    choices: Choices,
}

/// The most [`StartedCue`]s an update keeps room for without allocating (M6 U12a): past it, a start plays and isn't
/// listed.
const STARTED_CUES: usize = 32;

/// A voice the mixer keeps, as [`AudioSystem::playing`] lists it (M6 U12b): what an editor's "what's playing" shows,
/// and a device's over live link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayingVoice {
    pub cue: AssetId,
    pub sound: AssetId,
    /// Its category, whose bus it plays on.
    pub bus: Bus,
    /// Mixed, or kept virtual (M6 U3), waiting to come back.
    pub real: bool,
    /// Its cue's priority.
    pub priority: u8,
    /// Its gain as it's heard now, its cue's pick, curves, attenuation and occlusion together, before its bus's.
    pub gain_db: f32,
    /// The occlusion it's heard through (M6 U6), 0 open to 1 closed: only while the mix occludes, and only for a
    /// voice on an emitter.
    pub occlusion: Option<f32>,
    /// It follows live parameters (M6 U4b), or holds what it sounds like.
    pub following: bool,
    pub looped: bool,
    /// Seconds into its sound.
    pub seconds: f64,
}

/// A bus's level as its meter last read it (M6 U12b), in decibels of full scale, its gain included: the highest
/// sample since the update before, and the running RMS. At [`SILENCE_DB`] for a bus that's silent or paused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BusLevel {
    pub peak_db: f32,
    pub rms_db: f32,
}

impl BusLevel {
    /// Nothing heard.
    pub const SILENT: Self = Self { peak_db: SILENCE_DB, rms_db: SILENCE_DB };
}

/// The voices the mixer keeps, by category (M6 U12b), in [`Bus::ALL`]'s order: as [`AudioSystem::playing`] lists
/// them, as of the last update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceCounts {
    pub real: [u32; Bus::ALL.len()],
    pub virtual_voices: [u32; Bus::ALL.len()],
    /// Voices ended that keep their slot until they've faded: in [`AudioStats::voices`], in no category.
    pub ending: u32,
}

/// What a conversation's line is saying (M5 C6): the sound its voice plays, and how far into it the ear is
/// (M6 U15): the voice's playhead as it was the output's latency ago, by the system's own count of the real seconds
/// it has played, never asked of the audio thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speaking {
    /// The [`SpeechRequest::serial`] it was asked by.
    pub serial: u64,
    pub sound: AssetId,
    /// Seconds into the sound as it's heard: negative until its first frame reaches the ear.
    pub seconds: f32,
}

/// Everything a frame tells the audio system.
#[derive(Clone, Copy, Debug)]
pub struct AudioFrame<'a> {
    /// Real seconds since the last frame.
    pub dt: f32,
    pub listener: Listener,
    /// The world clock's speed: 1 is normal, and less drives the mix's snapshots that follow it
    /// ([`SnapshotDriver::WorldTimeScale`](sapphire_assets::mix::SnapshotDriver::WorldTimeScale)).
    pub world_time_scale: f32,
    /// The snapshots the game asks for by name this frame (M6 U2): [`PAUSE_SNAPSHOT`] while it's paused. A name
    /// the mix hasn't does nothing.
    pub snapshots: &'a [Name],
    /// The emitters that exist this frame.
    pub emitters: &'a [Emitter],
    /// The cues to start this frame.
    pub cues: &'a [CueRequest],
    /// A zone's ambience's cues to start this frame, after the cues (M6 U7): their picks come from the stream
    /// [`AudioSystem::update_apart`] is given for them, so whatever the ambience asks, refused or not, moves no
    /// fight cue's picks.
    pub ambience: &'a [CueRequest],
    /// The voice lines to start this frame, after the cues.
    pub lines: &'a [LineRequest],
    /// The line a conversation says, after the lines: none, and what one was saying is cut.
    pub speech: Option<SpeechRequest>,
    /// The score and phase to play, or none: what played fades out.
    pub music: Option<MusicRequest<'a>>,
    /// Where the listener and the emitters stand among the zone's rooms (M6 U5): the listener's chooses the reverb,
    /// and a voice reaches it from the same space. [`Rooms::NONE`] plays none.
    pub rooms: Rooms<'a>,
    /// The game's parameters this frame (M6 U4b): what every voice's curves, blends and starting switches read
    /// after its emitter's own and before its start's. [`FrameParameters::NONE`] gives none.
    pub parameters: FrameParameters,
}

impl AudioFrame<'_> {
    /// A frame of `dt` seconds heard by `listener`, with nothing else in it: the world at its normal speed, and no
    /// snapshot, emitter, cue, line, speech, music, room or parameter (M6 U4b). Fill the rest by struct update,
    /// `AudioFrame { cues, ..AudioFrame::new(dt, listener) }`, so a field added later moves no caller.
    #[must_use]
    pub const fn new(dt: f32, listener: Listener) -> Self {
        Self {
            dt,
            listener,
            world_time_scale: 1.0,
            snapshots: &[],
            emitters: &[],
            cues: &[],
            ambience: &[],
            lines: &[],
            speech: None,
            music: None,
            rooms: Rooms::NONE,
            parameters: FrameParameters::NONE,
        }
    }
}

/// Why [`AudioSystem::set_mix`] left the last mix playing: the mix doesn't check, or the backend has no room for
/// it.
#[derive(Debug, thiserror::Error)]
pub enum SetMixError {
    #[error(transparent)]
    Mix(#[from] MixError),
    #[error(transparent)]
    Refused(#[from] MixRefused),
}

/// The system's counters (rule R9). [`Self::update`] is what spec §3.2's "Audio update" row budgets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioStats {
    /// The last [`AudioSystem::update`] took this long, on the calling thread.
    pub update: Duration,
    /// The longest update since [`AudioSystem::take_peak`].
    pub update_peak: Duration,
    /// Voices the mixer holds now: those it mixes, and those fading out that keep their slot until they've ended.
    pub voices: u32,
    /// Voices kept without being mixed now (M6 U3), each waiting to come back where it would be.
    pub virtual_voices: u32,
    /// Starts that played a voice, real or virtual, all told: one a start, however many sounds its tree picked (M6
    /// U4a), counted by the first of them the caps let in.
    pub cues_played: u64,
    /// Cues dropped because the output isn't playing (suspended, no device), one a request.
    pub dropped_no_output: u64,
    /// Voices that didn't play (M6 U3), one a sound picked: a start refused by its own limit or its group's or the
    /// mixer's room counts each of its sounds, and so does one ranked below everything the [`VoiceCaps`] keep,
    /// stolen before it began, or with the mixer full.
    pub dropped_voice_limit: u64,
    /// Cues dropped for naming a cue, a sound or an emitter nobody added, or asking for a loop off an emitter, one
    /// a request (a sound nobody added, one a voice).
    pub dropped_unknown: u64,
    /// Voices ended before their time to make room (M6 U3), one a voice: by a limit's rule, or outranked with no
    /// virtual room.
    pub voices_stolen: u64,
    /// Voices that went virtual, all told (M6 U3): those outranked as they played, and those asked for that had
    /// no real room yet.
    pub voices_virtualized: u64,
    /// Virtual voices that came back, all told (M6 U3).
    pub voices_revived: u64,
    /// Lines asked for that the voice language has, all told: each plays as a cue does.
    pub lines_asked: u64,
    /// Lines the voice language lacks (or asked for with no table speaking the language chosen) that the base
    /// language speaks instead (M6 U13a), all told: the first fallback.
    pub lines_in_base: u64,
    /// Lines neither the voice language nor the base language has, all told: the last fallback, the subtitle
    /// alone.
    pub lines_missing: u64,
    /// Lines whose cue or sound didn't load or decode (M6 Z3), all told: each left out of its table at load, so it
    /// falls back as a line its language lacks does, the others of its language speaking as they are.
    pub lines_unloaded: u64,
    /// Changes to a phase the score has, all told.
    pub music_phase_changes: u64,
    /// Changes to a phase the score lacks, which leave the stems as they were.
    pub music_unknown_phases: u64,
    /// Transitions from one of the score's segments to another entered (M6 U9), all told: of
    /// [`Self::music_phase_changes`], those that moved to another segment.
    pub music_transitions: u64,
    /// Transitions' stingers started on the music's clock (M6 U9), all told: each a start its cue's limits let in. One
    /// the tier's caps then leave no voice for counts here and in [`Self::dropped_voice_limit`], not as refused.
    pub music_stingers: u64,
    /// Stingers their cue's limits, its voice group's or the room for live voices refused, or whose cue isn't loaded
    /// (M6 U9), all told: the transition goes on without them.
    pub music_stingers_refused: u64,
    /// Changes of the reverb the listener's room plays (M6 U5), to one or to none, all told.
    pub room_changes: u64,
    /// Rooms entered naming a reverb the mix hasn't, which play none (M6 U5), all told.
    pub reverbs_unknown: u64,
    /// Starts of a cue naming a voice group the mix hasn't, all told (fixed after M6 U3's review): it plays, and no
    /// group limits it. A request refused before it plays (an emitter not in the frame, a limit) counts only as
    /// that. The content check refuses such a cue against the tree's mixes.
    pub groups_unknown: u64,
    /// The output's own counters.
    pub device: DeviceStatus,
    /// The bytes of decoded sound the mixer holds (M6 U1): [`AudioBackend::decoded_bytes`], kept with each
    /// [`AudioSystem::add_sound`]. The streams' rings are in it (M6 U8a), and in [`StreamStats::ring_bytes`] alone.
    pub decoded_bytes: u64,
    /// What the streams have done (M6 U8a): open, underruns, their rings' bytes, the streamed sounds' Ogg bytes and
    /// the audio-IO worker's time.
    pub streams: StreamStats,
    /// What measuring the emitters' occlusion did (M6 U6). The system measures nothing and leaves this empty:
    /// whoever measures (`sapphire_stage::audio`) fills it in what it reports, so the overlay shows it with the
    /// rest.
    pub occlusion: OcclusionStats,
    /// Voices that follow live parameters now (M6 U4b), real or virtual: those of a cue with curves, and those
    /// under a blend. Only they read parameters as they play; every other voice costs what it did before.
    pub voices_following: u32,
    /// What a zone's ambience asked of the mixer (M6 U7). The system plays it as any other sound and leaves this
    /// empty: whoever chooses it (`sapphire_stage::audio`) fills it in what it reports, as occlusion's.
    pub ambience: AmbienceStats,
    /// How late what plays is heard (M6 U15), as of the last update: [`AudioSystem::output_latency`].
    pub latency: OutputLatency,
}

/// What measuring the emitters' [`Emitter::occlusion`] did (M6 U6, rule R9), against the measurer's own budget a
/// frame: counted where it's measured, never in the physics world's per-step tally.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OcclusionStats {
    /// The most rays a frame may cast: the quality tier's.
    pub budget: u32,
    /// Rays cast in the last frame.
    pub rays_last_frame: u32,
    /// Rays cast, all told.
    pub rays: u64,
    /// Audible emitters left to keep their last value because the frame's budget was spent, all told, one a frame.
    pub rays_skipped: u64,
    /// Audible emitters closed with no ray because they stand in another space than the listener's (M6 U5's
    /// rooms), all told, one a frame.
    pub closed_by_room: u64,
    /// Shapes those rays tested past the broadphase, all told: the closest thing to their cost.
    pub narrow_tests: u64,
}

/// What a zone's ambience asked of the mixer (M6 U7, rule R9): its looped beds and emitters handed over in the
/// last frame, and its scatterers' one-shots, all told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AmbienceStats {
    /// Beds handed to the mixer in the last frame: in their window of hours and within their edge.
    pub beds: u32,
    /// Emitters handed to the mixer in the last frame: in their window of hours and within their cue's reach.
    pub emitters: u32,
    /// Of those beds and emitters, the ones whose cue streams, each holding a ring while it's real.
    pub streamed: u32,
    /// Beds and emitters in their window and reach that the frame's caps left out, in the last frame.
    pub left_out: u32,
    /// One-shots the scatterers asked for, all told.
    pub scattered: u64,
    /// One-shots a scatterer's clock passed that weren't asked for, all told: out of its hours, out of the
    /// listener's reach, or past a frame's few after the clock leapt.
    pub scatter_skipped: u64,
}

/// A voice's position, as it was asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Flat,
    At(Vec3),
    On(EmitterId),
}

/// The player's volumes (M4 A2), each a share of full: every sound's, and on top of it each kind's. The
/// effects' is the world's buses' and the interface's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volumes {
    pub all: f32,
    pub music: f32,
    pub effects: f32,
    pub voice: f32,
}

impl Volumes {
    /// Everything at full, as a mix starts.
    pub const FULL: Self = Self { all: 1.0, music: 1.0, effects: 1.0, voice: 1.0 };
}

impl Default for Volumes {
    fn default() -> Self {
        Self::FULL
    }
}

/// A voice's serial, in the order they were asked for: its age, and how a conversation finds its line's voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct VoiceId(u64);

/// Where a voice stands with the mixer (M6 U3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Asked for this frame, and not yet placed.
    Asked,
    /// Mixed, in this slot.
    Real(VoiceSlot),
    /// Kept without being mixed, its playhead counted on.
    Virtual,
    /// A known stream refused a ring. Its caption still gets the take's length (M6 U8b).
    DroppedStream,
    /// Ended or refused this frame, and about to be forgotten.
    Gone,
}

/// A live voice: real, virtual or just asked for.
#[derive(Clone, Copy, Debug)]
struct Voice {
    id: VoiceId,
    mode: Mode,
    /// The start it's one of (M6 U4a): its first voice's serial. A start's voices are pushed together and only
    /// ever removed, so they sit side by side; a start counts once toward a limit while any of them lives, by its
    /// first live one ([`counts_start`]), and one made room for goes with all of them.
    start: VoiceId,
    /// A layer of this start played, even if it finished before a pending layer could start.
    counted: bool,
    /// Stream rate and ring capacity at the last real start. A reload affects only future starts.
    stream: Option<(u32, usize)>,
    /// The cue it plays, which its own limit counts by.
    cue: AssetId,
    sound: AssetId,
    place: Place,
    /// Index in the current emitter list, refreshed after each change to that list.
    emitter_slot: Option<u16>,
    /// The cue's priority: higher keeps a real voice first.
    priority: u8,
    /// Its voice group, by place in the mix's groups.
    group: Option<u16>,
    /// Plays round and round until its emitter goes.
    looped: bool,
    /// Fades in as it starts: asked for as one to keep [going](CueRequest::going).
    fades_in: bool,
    /// Its sound's length in seconds.
    length: f64,
    /// The conversation's line: ranked first, never virtual, and outside every limit.
    protected: bool,
    /// What it sounds like now, real or not.
    params: VoiceParams,
    /// Its category, whose bus it plays on.
    bus: Bus,
    /// How far into its sound it has played, by the system's own count of the real seconds it has played,
    /// never asked of the audio thread: what a ducking rule reads its mouth curve at (M6 U2), and a
    /// conversation's playhead (M5 C6).
    seconds: f64,
    attenuation: Option<Attenuation>,
    hitstop: HitstopResponse,
    /// The gain and pitch the cue picked.
    gain_db: f32,
    pitch: f32,
    /// What it sounds like while it follows nothing: what its tree took off its gain at the start, its blends'
    /// shares (M6 U4a), and no curves; or, once its cue was replaced while it followed, where its shares and
    /// curves had it then (M6 U4b).
    holds: Followed,
    /// The blends above its sound, whose shares it follows as it plays (M6 U4b).
    blends: BlendPath,
    /// What its start was asked with: what its curves and blends read when nothing live names a parameter.
    asked: CueParameters,
    /// Whether it follows live parameters (M6 U4b): its cue has curves, or a blend is above it, until its cue is
    /// added again with another tree or curves, when it holds where they had it.
    follows: bool,
    /// What the backend was last told, while it's real.
    sent: VoiceParams,
    /// The pitch it was last sent carried its bus's bend (a snapshot's, M6 U2): the bend's end is sent exactly,
    /// however little of it was left (M6 U12b), so no voice stays a little off its own pitch.
    bent: bool,
    /// Waiting where it is: what the backend was told, while it's real.
    frozen: bool,
    /// Of the freeze it was sent last, the seconds of its fade still to play ([`STOP_FADE`]), which its playhead
    /// counts (M6 U2, fixed after its review).
    playing_out: f32,
    /// Held by its speech's caller ([`SpeechRequest::held`]), whatever hitstop says.
    held: bool,
    /// What its slot's voice has sat out, holding its place for want of a stream's frames, as the backend said at the
    /// last update (M6 Z3): its sound didn't play then, so neither does its playhead.
    sat_out: Duration,
    /// Of what it sat out, the seconds its playhead is yet to hold back by: a buffer sat out can run ahead of the
    /// frame's seconds.
    sat_out_owed: f64,
    /// The beat of the music's clock it waits for while its playhead is short of its start (M6 U9): a transition's
    /// stinger, its playhead set back by the wait.
    beat: Option<u64>,
}

impl Voice {
    fn live(&self) -> bool {
        !matches!(self.mode, Mode::Gone | Mode::DroppedStream)
    }

    /// Whether it can wait unheard and come back: a loop, or a sound long enough to be worth it.
    fn can_wait(&self) -> bool {
        !self.protected && (self.looped || self.length >= SHORTEST_VIRTUAL_SECONDS)
    }

    /// Whether it's heard at all where it is.
    fn audible(&self) -> bool {
        self.params.gain_db > SILENCE_DB
    }

    fn playing(&self) -> bool {
        matches!(self.mode, Mode::Real(_) | Mode::Virtual)
    }
}

/// The voices before `index` that belong to its start, nearest first: at most a start's sounds less one.
fn start_before(voices: &[Voice], index: usize) -> impl Iterator<Item = &Voice> {
    let start = voices[index].start;
    voices[..index].iter().rev().take_while(move |voice| voice.start == start)
}

/// Whether the voice at `index` stands for its start (M6 U4a): it's live and the first of its start that is, so a
/// start counts toward its limits for as long as any of its voices lives, whichever of them ends first.
fn counts_start(voices: &[Voice], index: usize) -> bool {
    voices[index].live() && start_before(voices, index).all(|voice| !voice.live())
}

/// The start of the voice at `index` as one, judged against another (M6 U4a): its live voice with the best claim
/// ([`standing`]), as loud as the loudest of them, so a blend whose first voice is its quiet side counts as loud
/// as it's heard.
fn judged(voices: &[Voice], index: usize) -> Voice {
    let start = voices[index].start;
    let first = index - start_before(voices, index).count();
    let sides = voices[first..].iter().take_while(|voice| voice.start == start).filter(|voice| voice.live());
    let mut best = sides.clone().min_by(|a, b| standing(a, b)).copied().unwrap_or(voices[index]);
    best.params.gain_db = sides.map(|voice| voice.params.gain_db).fold(best.params.gain_db, f32::max);
    best
}

/// Whether `a` has a better claim than `b` on being mixed: the conversation's line first, then what's heard,
/// then the higher priority, then the louder (a real voice by [`KEEP_REAL_DB`] more), then the older.
fn standing(a: &Voice, b: &Voice) -> std::cmp::Ordering {
    let loudness = |voice: &Voice| {
        voice.params.gain_db + if matches!(voice.mode, Mode::Real(_)) { KEEP_REAL_DB } else { 0.0 }
    };
    b.protected
        .cmp(&a.protected)
        .then(b.audible().cmp(&a.audible()))
        .then(b.priority.cmp(&a.priority))
        .then(loudness(b).total_cmp(&loudness(a)))
        .then(a.id.cmp(&b.id))
}

/// The conversation's line, as asked and as spoken.
#[derive(Clone, Debug)]
struct Speech {
    serial: u64,
    /// The group survives the lead while longer layers finish.
    start: Option<VoiceId>,
    /// The voice saying it and its sound, until it ends or is cut: none if it never started.
    voice: Option<(VoiceId, AssetId)>,
    /// Its playheads, so it's read as heard (M6 U15): on past its voice's end for the latency, emptied by a cut.
    heard: HeardPlayhead,
}

impl Speech {
    const fn new(serial: u64) -> Self {
        Self { serial, start: None, voice: None, heard: HeardPlayhead::new() }
    }

    /// Cut: its voice is gone, and so is what's heard of it.
    fn cut(&mut self) {
        self.start = None;
        self.voice = None;
        self.heard = HeardPlayhead::new();
    }
}

/// What a bus was last sent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SentBus {
    gain_db: f32,
    low_pass_hz: f32,
    paused: bool,
    /// Of the pause it was sent last, the seconds of its fade still to play: kira plays a pausing track's voices on
    /// until the fade is done, so their playheads count them (M6 U2, fixed after its review).
    playing_out: f32,
}

/// A tracked emitter.
#[derive(Clone, Copy, Debug)]
struct Tracked {
    emitter: Emitter,
    /// In this frame's list.
    reported: bool,
    /// The occlusion its voices are heard through (M6 U6), moving toward [`Emitter::occlusion`] by the mix's
    /// attack and release.
    occlusion: f32,
}

impl Tracked {
    /// `emitter`, reported this frame, heard through the occlusion it was heard through before.
    fn reported(emitter: Emitter, occlusion: f32) -> Self {
        Self { emitter, reported: true, occlusion }
    }
}

/// An emitter's occlusion as a number from 0 to 1: one that isn't a number is open.
fn occlusion_of(emitter: &Emitter) -> f32 {
    if emitter.occlusion.is_nan() { 0.0 } else { emitter.occlusion.clamp(0.0, 1.0) }
}

/// What `curve` does to a voice heard through `occlusion`, 0 to 1: the decibels it takes off, and its low-pass,
/// open (not a number's [`f32::INFINITY`]) at 0, from the curve's open cutoff to its closed one along the log of
/// frequency.
pub(crate) fn occluded(curve: &OcclusionCurve, occlusion: f32) -> (f32, f32) {
    if occlusion <= 0.0 {
        return (0.0, f32::INFINITY);
    }
    let low_pass_hz = curve.open_hz * (curve.closed_hz / curve.open_hz).powf(occlusion);
    (curve.closed_db * occlusion, low_pass_hz)
}

/// `heard` moved toward `target` by `dt` seconds of `curve`'s attack as it closes or release as it opens, each
/// the seconds for all the way: at once for none. Within [`OCCLUSION_DUST`] of it, it's there, so rounding never
/// adds a frame to an attack.
fn toward(curve: &OcclusionCurve, heard: f32, target: f32, dt: f32) -> f32 {
    let seconds = if target > heard { curve.attack } else { curve.release };
    if seconds <= 0.0 {
        return target;
    }
    let step = dt / seconds + OCCLUSION_DUST;
    if target > heard { (heard + step).min(target) } else { (heard - step).max(target) }
}

/// How near its target an emitter's heard occlusion is as good as there (M6 U6).
const OCCLUSION_DUST: f32 = 1e-6;

/// Plays cues on a backend: picks their variation, places them relative to the listener, and keeps
/// them in step with the world's clock and each actor's hitstop. See the [crate docs](crate).
pub struct AudioSystem<B: AudioBackend> {
    backend: B,
    /// Each cue, with its tree laid out for starts and what that remembers (M6 U4a).
    cues: HashMap<AssetId, (Cue, CuePlan)>,
    /// Each sound's length in seconds, kept with [`Self::add_sound`].
    lengths: HashMap<AssetId, f64>,
    /// Real, virtual and just asked for, oldest first.
    voices: Vec<Voice>,
    /// The voices' places in [`Self::voices`], best claim first: room kept for the ranking each frame.
    order: Vec<u16>,
    /// Slots of voices told to end, kept until they have.
    ending: Vec<VoiceSlot>,
    /// The sounds [`Self::add_streamed_sound`] made streamed (M6 U8b): each voice of one holds a ring.
    streamed: HashMap<AssetId, (u32, usize)>,
    /// Of [`Self::ending`], the slots of streamed lines ended to give their rings to a score or the conversation's
    /// line (M6 U8b): rings on their way back.
    yielded: Vec<VoiceSlot>,
    /// The rings a score waits for this frame, every ring its stems take, while fewer are free (M6 U8b): it starts
    /// once they are.
    music_rings: usize,
    /// The conversation's line waits for a ring (M6 U8b), refused one as it was placed.
    speech_rings: bool,
    /// While a score or the conversation's line waits for rings, no other voice opens a stream (M6 U8b): they're
    /// theirs as they free.
    rings_owed: bool,
    /// Slots no voice holds, as a stack.
    free_slots: Vec<VoiceSlot>,
    next_id: u64,
    frame_id: u64,
    proposed: Vec<Proposed>,
    caps: VoiceCaps,
    /// The mix's voice groups, by place (M6 U3).
    groups: Vec<VoiceGroup>,
    emitters: Vec<Tracked>,
    /// The mix's snapshots and ducking rules, as they stand (M6 U2).
    mix: MixState,
    /// Each bus as last sent, by place.
    sent: Vec<SentBus>,
    /// Apply the saved music level before the first voice or score starts on a fresh mix.
    prime_music: bool,
    /// Each ducking rule's level this frame, 0 to 1.
    levels: Vec<f32>,
    /// The mouth curves of the sounds that have one, which ducking rules follow (M6 U2).
    mouths: HashMap<AssetId, MouthCurve>,
    music: Music,
    voice: VoiceRoute,
    /// The conversation's line (M5 C6).
    speech: Option<Speech>,
    /// Real seconds the output has played, by the updates' `dt` while it runs (M6 U15): the clock a line's heard
    /// playhead is kept by.
    played: f64,
    /// The player's audio delay (M6 U15), on top of what the device says.
    output_delay: Duration,
    /// The lines the last update started, and their lengths (M6 U14).
    heard: Vec<HeardLine>,
    /// The frame's cue requests the last update started, and what each picked (M6 U12a).
    started: Vec<StartedCue>,
    background: bool,
    interrupted: bool,
    /// What the player's volume takes off every voice.
    volume_db: f32,
    /// What the player's volume for each bus takes off its voices on top (M4 A2), by [`Bus::index`].
    bus_volume_db: [f32; Bus::ALL.len()],
    /// The mix's reverbs, which rooms name (M6 U5).
    reverbs: Vec<Reverb>,
    /// Each bus's level to the room's reverb, by place: its category's.
    room_db: Vec<Option<f32>>,
    /// The listener's room, as last placed: its reverb, by place in [`Self::reverbs`], none if it plays none, and
    /// its fade.
    room: Option<(usize, f32)>,
    /// Where the listener stood this frame, among the rooms: in which, and in what space.
    listener_room: Option<usize>,
    listener_space: Space,
    /// How many reverbs the room's plays on.
    reverb_slots: u8,
    /// How the mix closes a voice on an occluded emitter (M6 U6): none occludes nothing.
    occlusion: Option<OcclusionCurve>,
    /// The output profile asked for (M6 U10), kept through a change of mix.
    profile: OutputProfile,
    /// The frame's parameters, as the last update was given them (M6 U4b).
    parameters: FrameParameters,
    /// Moves on each time a cue or sound is added or removed (M6 U12b): what a pushed pack's reload notes by.
    generation: u64,
    stats: AudioStats,
    /// A dropped cue's reason has been logged once.
    warned_unknown: bool,
    /// Said once that a cue names a voice group the mix hasn't ([`AudioStats::groups_unknown`]).
    warned_group: bool,
    warned_no_output: bool,
}

impl<B: AudioBackend> AudioSystem<B> {
    /// A system with nothing loaded, on `backend`, under [`Mix::plain`] until [`Self::set_mix`].
    pub fn new(backend: B) -> Self {
        let plain = Mix::plain();
        Self {
            backend,
            cues: HashMap::new(),
            lengths: HashMap::new(),
            // The conversation's line is outside the room the rest share.
            voices: Vec::with_capacity(MAX_LIVE + 1),
            order: Vec::with_capacity(MAX_LIVE + 1),
            ending: Vec::with_capacity(MAX_SLOTS),
            streamed: HashMap::new(),
            yielded: Vec::with_capacity(crate::MAX_STREAMS),
            music_rings: 0,
            speech_rings: false,
            rings_owed: false,
            free_slots: (0..MAX_SLOTS as u32).rev().map(VoiceSlot).collect(),
            next_id: 0,
            frame_id: 0,
            proposed: Vec::with_capacity(MAX_LIVE + 1),
            caps: VoiceCaps::MAX,
            groups: Vec::new(),
            emitters: Vec::with_capacity(MAX_EMITTERS),
            sent: sent_of(&plain),
            prime_music: true,
            levels: Vec::new(),
            mix: MixState::new(&plain),
            mouths: HashMap::new(),
            music: Music::default(),
            voice: VoiceRoute::new(),
            speech: None,
            played: 0.0,
            output_delay: Duration::ZERO,
            heard: Vec::with_capacity(HEARD_LINES),
            started: Vec::with_capacity(STARTED_CUES),
            background: false,
            interrupted: false,
            volume_db: 0.0,
            bus_volume_db: [0.0; Bus::ALL.len()],
            reverbs: Vec::new(),
            room_db: vec![None; plain.buses.len()],
            room: None,
            listener_room: None,
            listener_space: Space::Outdoors,
            reverb_slots: 2,
            occlusion: None,
            profile: OutputProfile::Home,
            parameters: FrameParameters::NONE,
            generation: 0,
            stats: AudioStats::default(),
            warned_unknown: false,
            warned_group: false,
            warned_no_output: false,
        }
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Plays everything through `mix` from now on (M6 U2): its buses, snapshots, ducking rules and profiles,
    /// under the output profile asked for last. Load-time work, before the music and voices it's for: what plays
    /// ends, and music starts again at its next request. A mix that doesn't check, or that the backend has no room
    /// for, changes nothing: the last mix plays on, and so does what plays on it (the backend's refusal fixed
    /// after M6 U2's review, which found the system playing a mix the backend had kept the last in place of).
    pub fn set_mix(&mut self, mix: &Mix) -> Result<(), SetMixError> {
        mix.check()?;
        self.backend.set_mix(mix)?;
        // The backend ended what played on the last mix's buses with them; their slots come back as they finish.
        self.stop_voices();
        if self.profile != OutputProfile::Home {
            self.backend.set_output_profile(self.profile);
        }
        self.music.forget_playing();
        self.mix = MixState::new(mix);
        self.sent = sent_of(mix);
        self.prime_music = true;
        self.levels = vec![0.0; mix.ducking.len()];
        self.groups.clone_from(&mix.groups);
        self.reverbs.clone_from(&mix.reverbs);
        self.room_db = (0..mix.buses.len()).map(|bus| mix.room_db(bus)).collect();
        self.occlusion = mix.occlusion;
        // The new mix's room plays nothing until the next update places the listener.
        (self.room, self.listener_room) = (None, None);
        Ok(())
    }

    /// How many reverbs the room's plays on (M6 U5), 1 or 2: the quality tier's. Two crossfade on a change of room;
    /// one is retuned, at half the cost.
    pub fn set_reverb_slots(&mut self, slots: u8) {
        let slots = slots.clamp(1, 2);
        if slots != self.reverb_slots {
            self.reverb_slots = slots;
            self.backend.set_reverb_slots(slots);
        }
    }

    /// How many voices are mixed and kept from the next update on (M6 U3), brought within [`VoiceCaps::MAX`]:
    /// the quality tier's. Lowering them sends what ranks lowest virtual, or ends it.
    pub fn set_voice_caps(&mut self, caps: VoiceCaps) {
        self.caps = caps.clamped();
    }

    pub fn voice_caps(&self) -> VoiceCaps {
        self.caps
    }

    /// Plays the mix through `profile`'s volume and effects (M6 U2), or `Home`'s if the mix has none for it, and
    /// its dynamic range relative to `profile`'s loudness (M6 U10). The profile stays through [`Self::set_mix`].
    pub fn set_output_profile(&mut self, profile: OutputProfile) {
        if profile != self.profile {
            self.profile = profile;
            self.backend.set_output_profile(profile);
        }
    }

    /// The output profile asked for last: `Home` until another is.
    #[must_use]
    pub const fn output_profile(&self) -> OutputProfile {
        self.profile
    }

    /// Plays the whole mix through `range` (M6 U10), the player's choice, relative to the output profile's
    /// loudness. A new system plays [`DynamicRange::Wide`], the mix as it is.
    pub fn set_dynamic_range(&mut self, range: DynamicRange) {
        self.backend.set_dynamic_range(range);
    }

    /// How late the mix leaves for the device past when it was asked (M6 U10): the master limiter's look-ahead,
    /// which a device's own latency adds to ([`Self::output_latency`]).
    #[must_use]
    pub fn mix_latency(&self) -> Duration {
        self.backend.mix_latency()
    }

    /// How late what the mixer plays is heard (M6 U15), by its parts: the master's look-ahead, the device's latency as
    /// of the last update up to [`MAX_DEVICE_LATENCY`], and the player's [`Self::set_output_delay`]. What
    /// [`Self::speaking`] reads a line behind its playhead by.
    #[must_use]
    pub fn output_latency(&self) -> OutputLatency {
        OutputLatency {
            mix: self.backend.mix_latency(),
            device: self.stats.device.latency.min(MAX_DEVICE_LATENCY),
            delay: self.output_delay,
        }
    }

    /// The player's audio delay (M6 U15): what an output's own latency leaves out, as a Bluetooth headset's often
    /// is, up to [`MAX_OUTPUT_DELAY`]. Zero, as a new system has it, is the device's word alone.
    pub fn set_output_delay(&mut self, delay: Duration) {
        self.output_delay = delay.min(MAX_OUTPUT_DELAY);
    }

    /// Gives a sound's mouth curve, for the ducking rules that follow a voice line's envelope (M6 U2). Load-time
    /// work, beside [`Self::add_sound`].
    pub fn add_mouth(&mut self, sound: AssetId, mouth: MouthCurve) {
        self.mouths.insert(sound, mouth);
    }

    /// A replacement sound no longer supplies a curve. Ducking follows voice presence from now on.
    pub fn clear_mouth(&mut self, sound: AssetId) {
        self.mouths.remove(&sound);
    }

    /// The mouth curve given for `sound`, if any: what a face reads at [`Speaking::seconds`].
    #[must_use]
    pub fn mouth(&self, sound: AssetId) -> Option<&MouthCurve> {
        self.mouths.get(&sound)
    }

    /// Makes a cue playable, its random nodes and sequences remembering nothing yet and its curves laid out.
    /// Load-time work, as is [`Self::add_sound`] for each of its sounds.
    ///
    /// A cue added again over one with voices playing (an editor's hot reload, U12a; M6 U4b): with the same tree
    /// and curves (a priority or a limit edited, say), its voices go on following. With either changed, each
    /// voice following keeps what it sounds like: its blends' shares and its curves' volume, pitch, low-pass and
    /// send as they are now become what it holds, and it stops following, since its place in the old tree needn't
    /// be one in the new. Nothing jumps; only a new start follows the new cue.
    pub fn add_cue(&mut self, id: AssetId, cue: Cue) {
        let plan = CuePlan::new(&cue);
        let changed =
            self.cues.get(&id).is_some_and(|(old, _)| old.play != cue.play || old.curves != cue.curves);
        if changed {
            for index in 0..self.voices.len() {
                let voice = &self.voices[index];
                if voice.cue == id && voice.follows {
                    let held = self.followed(voice);
                    let voice = &mut self.voices[index];
                    (voice.holds, voice.follows) = (held, false);
                }
            }
        }
        self.proposed.retain(|start| start.cue != id);
        self.cues.insert(id, (cue, plan));
        self.generation += 1;
    }

    /// Makes a decoded sound playable.
    pub fn add_sound(&mut self, id: AssetId, sound: &DecodedSound) {
        let frames = sound.samples.len() / sound.channels.max(1) as usize;
        self.lengths.insert(id, frames as f64 / f64::from(sound.sample_rate.max(1)));
        self.streamed.remove(&id);
        self.generation += 1;
        self.backend.add_sound(id, sound);
        self.stats.decoded_bytes = self.backend.decoded_bytes();
    }

    /// Makes a cooked sound playable by streaming it (M6 U8a), as [`AudioBackend::add_streamed_sound`] says: its
    /// voices play as a decoded sound's do, each holding one of [`MAX_STREAMS`](crate::MAX_STREAMS) rings while it
    /// plays. Load-time work: the first one makes the rings and starts the audio-IO worker.
    pub fn add_streamed_sound(&mut self, id: AssetId, sound: Arc<Sound>) {
        self.lengths.insert(id, f64::from(sound.frames) / f64::from(sound.sample_rate.max(1)));
        let capacity = crate::stream::RING_SAMPLES / sound.channels.clamp(1, 2) as usize;
        self.streamed.insert(id, (sound.sample_rate, capacity));
        self.generation += 1;
        self.backend.add_streamed_sound(id, sound);
        self.stats.decoded_bytes = self.backend.decoded_bytes();
        self.stats.streams = self.backend.streams();
    }

    /// Whether [`Self::add_cue`] gave it the cue `id` (M6 U12b: what a pushed pack's reload adds again).
    #[must_use]
    pub fn holds_cue(&self, id: AssetId) -> bool {
        self.cues.contains_key(&id)
    }

    /// Every cue [`Self::add_cue`] gave it, and every sound added, in no order (M6 U12b: what a pushed pack's reload
    /// compares).
    pub fn held(&self) -> (impl Iterator<Item = AssetId> + '_, impl Iterator<Item = AssetId> + '_) {
        (self.cues.keys().copied(), self.lengths.keys().copied())
    }

    /// How far in the mix's snapshot called `name` is, 0 to 1, as of the last update (M6 U12b: what the mix desk's
    /// toggle moves): none if the mix has none.
    #[must_use]
    pub fn snapshot_depth(&self, name: Name) -> Option<f32> {
        self.mix.depth(name)
    }

    /// The bus at `bus`'s place as the snapshots bend it now (M6 U12b): its low-pass cutoff (infinite when open)
    /// and its voices' pitch, with every bus above it. A missing bus returns an open filter and pitch 1.
    #[must_use]
    pub fn bus_bend(&self, bus: usize) -> (f32, f32) {
        let now = self.mix.now_or_neutral(bus);
        (now.low_pass_hz, now.pitch)
    }

    /// Every cue [`Self::add_cue`] gave it, with the cue (M6 U12b: what a pushed pack's reload weighs each sound's
    /// use by, as the stage's load does).
    pub fn held_cues(&self) -> impl Iterator<Item = (AssetId, &Cue)> + '_ {
        self.cues.iter().map(|(&id, (cue, _))| (id, cue))
    }

    /// Every score [`Self::add_score`] gave it, with the score (M6 U12b).
    pub fn held_scores(&self) -> impl Iterator<Item = (AssetId, &Score)> + '_ {
        self.music.scores()
    }

    /// Ends the score playing over its fade, as a stop does, and the next request starts it again (M6 U12b): what a
    /// pushed stem the music holds needs, since a stem's voices hold the sound they started with.
    pub fn restart_music(&mut self) {
        self.sync_stingers();
        if self.music.stop(&mut self.backend) {
            self.end_waiting_stingers();
        }
    }

    /// A count that moves each time a cue or sound is added or removed: a change says [`Self::held`] may list
    /// something else, even with as many of each as before.
    #[must_use]
    pub fn held_generation(&self) -> u64 {
        self.generation
    }

    /// Whether the sound `id` was added, and streams ([`Self::add_streamed_sound`]) rather than being held whole: none
    /// if it wasn't added (M6 U12b: a pushed sound is added again as it was held).
    #[must_use]
    pub fn streams_sound(&self, id: AssetId) -> Option<bool> {
        self.lengths.contains_key(&id).then(|| self.streamed.contains_key(&id))
    }

    /// The score playing, or loaded to play once its stems are ready (after U9's reviews).
    #[must_use]
    pub fn music_playing(&self) -> Option<AssetId> {
        self.music.playing()
    }

    /// Makes a score playable, once its stems' sounds are added. Load-time work. One added again as it plays (U12a's
    /// hot reload) plays on as the new version, swapped in place, where its stems can (the same tempo, and the
    /// segments it holds stems of in the new version with the same stems): its clock kept, its stems moving to their
    /// new levels, its phase taken again from the new version at the next request. Where they can't, it ends over its
    /// fade, as a stop does, and the next request starts the new one at its phase once the old one's stems allow: a
    /// few frames for a readied segment's rings, up to its fade and 75 ms mid-transition. What it did, for a tool to
    /// say. Invalid documents leave the current version playing and return [`ScoreAdded::Rejected`].
    pub fn add_score(&mut self, id: AssetId, score: Score) -> ScoreAdded {
        self.try_add_score(id, score).unwrap_or_else(|error| {
            tracing::warn!(target: LOG_TARGET, score = %id, %error, "invalid score");
            ScoreAdded::Rejected
        })
    }

    /// Like [`Self::add_score`], returning the document error directly on invalid input.
    pub fn try_add_score(
        &mut self,
        id: AssetId,
        score: Score,
    ) -> Result<ScoreAdded, sapphire_assets::score::DocumentProblem> {
        score.check()?;
        self.sync_stingers();
        let added = self.music.add_score(id, score, &mut self.backend);
        if added == ScoreAdded::Restarted {
            self.end_waiting_stingers();
        }
        Ok(added)
    }

    /// Makes one language's voice lines speakable, once their cues are added. Load-time work.
    pub fn add_voice_lines(&mut self, lines: &VoiceLines) -> Result<(), VoiceRouteError> {
        self.voice.add(lines)
    }

    /// Counts `lines` the loader left out of their tables because their cue or sound didn't load or decode (M6 Z3):
    /// [`AudioStats::lines_unloaded`]. Load-time work.
    pub fn count_unloaded_lines(&mut self, lines: u64) {
        self.stats.lines_unloaded += lines;
    }

    /// Takes one language's voice lines out of the mixer (M6 U13b: its pack is to be deleted), with every voice they
    /// play, stopped at once as [`Self::stop_voices`] stops them (the conversation's line too, if it's one of theirs),
    /// their cues, and each sound and mouth curve no cue left and no score uses. A streamed sound's cooked file goes from the
    /// backend here, and from a stream playing it when its ring is let go. The language stays chosen, so the next
    /// line asked for in it is the base language's, counted in `lines_in_base`. Whether it had lines. Load-time work,
    /// on the caller's thread: the audio thread only finishes the stopped voices.
    pub fn remove_voice_lines(&mut self, locale: &str) -> bool {
        let Some(mut cues) = self.voice.remove(locale) else { return false };
        // A cue another language's line or a score's transition names stays.
        cues.retain(|&cue| !self.named(cue));
        self.drop_cues(&cues);
        tracing::info!(target: LOG_TARGET, locale, cues = cues.len(), "a voice language's lines left the mixer");
        true
    }

    /// Takes cues out of the mixer (M6 line 51: a zone's ambience it no longer stands in or is coming to), each as
    /// [`Self::remove_cue`] does. How many it took out.
    pub fn remove_cues(&mut self, cues: &[AssetId]) -> usize {
        cues.iter().filter(|&&cue| self.remove_cue(cue)).count()
    }

    /// Takes cue `id` out of the mixer (M6 line 51), as [`Self::remove_voice_lines`] takes a language's: every voice
    /// it plays stopped at once, the cue, and each sound and mouth curve no cue left and no score uses. Whether it
    /// had it; one a voice line names, or a score as a stinger, stays. Allocates nothing, so a frame may let go of a
    /// cue whose last voice has ended: load-time work, on the caller's thread, the audio thread only finishing the
    /// voices it stopped.
    pub fn remove_cue(&mut self, id: AssetId) -> bool {
        if !self.cues.contains_key(&id) || self.named(id) {
            return false;
        }
        self.drop_cues(&[id]);
        true
    }

    /// Whether a voice line speaks by `cue`, or a score plays it as a stinger.
    fn named(&self, cue: AssetId) -> bool {
        self.voice.speaks_by(cue)
            || self.music.scores().any(|(_, score)| score.stingers().any(|stinger| stinger == cue))
    }

    /// Stops every voice of `cues` and takes them out, with each sound and mouth curve no cue left and no score uses.
    /// Allocates nothing.
    fn drop_cues(&mut self, cues: &[AssetId]) {
        for index in 0..self.voices.len() {
            if cues.contains(&self.voices[index].cue) {
                self.end_voice(index, STOP_FADE);
            }
        }
        self.voices.retain(|voice| !cues.contains(&voice.cue));
        if let Some(speech) = &mut self.speech
            && speech.voice.is_some_and(|(id, _)| self.voices.iter().all(|voice| voice.id != id))
        {
            speech.cut();
        }
        for id in cues {
            let Some((cue, _)) = self.cues.remove(id) else { continue };
            self.generation += 1;
            cue.play.each_sound(&mut |sound| {
                // A sound a cue left, or a score's stem, uses stays: a stem may share a sound with an ambience loop
                // (`SoundUses::of`), and its next start would find it gone (line 51's review). One met before is gone.
                let used = self.cues.values().any(|(other, _)| other.play.plays(sound))
                    || self.music.scores().any(|(_, score)| score.sounds().any(|stem| stem == sound));
                if used || self.lengths.remove(&sound).is_none() {
                    return;
                }
                self.backend.remove_sound(sound);
                self.streamed.remove(&sound);
                self.mouths.remove(&sound);
                self.generation += 1;
            });
        }
        self.stats.decoded_bytes = self.backend.decoded_bytes();
        self.stats.streams = self.backend.streams();
    }

    /// Chooses the voice language, apart from the text's; whether any lines are in it. The next line asked for
    /// is routed by it, and a line already playing plays on to its end in the language it started in.
    pub fn set_voice_language(&mut self, locale: &str) -> bool {
        self.voice.set_language(locale)
    }

    /// Names the base language (M6 U13a), which speaks a line the voice language lacks; whether any lines are
    /// in it. None is named until this is called, and then a missing line is the subtitle's alone.
    pub fn set_voice_base_language(&mut self, locale: &str) -> bool {
        self.voice.set_base_language(locale)
    }

    /// The lines by language, the one chosen and the base.
    pub fn voice_route(&self) -> &VoiceRoute {
        &self.voice
    }

    /// The app went to the background or came back (spec §6.5): the mixer stops or starts asking
    /// the device for audio. Voices wait where they were, and cues asked for meanwhile are dropped, from
    /// this call on, whatever the output has got round to.
    pub fn set_background(&mut self, background: bool) {
        self.set_suspension(background, self.interrupted);
    }

    /// The player's volume, a share of full: the mix's last gain (M6 U10), after the dynamic range and the
    /// limiter, so the slider moves what's heard by exactly its decibels whatever the range. The kinds' volumes
    /// ([`Self::set_bus_volume`]) stay on their buses, before the range, which evens out a rebalanced mix as a
    /// night mode should.
    pub fn set_volume(&mut self, volume: f32) {
        let volume_db = decibels_of(volume);
        if volume_db != self.volume_db {
            self.volume_db = volume_db;
            self.backend.set_output_volume(volume_db);
        }
    }

    /// The player's volumes (M4 A2): [`Self::set_volume`]'s, and each bus's.
    pub fn set_volumes(&mut self, volumes: Volumes) {
        self.set_volume(volumes.all);
        for bus in Bus::ALL {
            let volume = match bus {
                Bus::Sfx | Bus::Ambience | Bus::Ui => volumes.effects,
                Bus::Music => volumes.music,
                Bus::Voice => volumes.voice,
            };
            self.set_bus_volume(bus, volume);
        }
    }

    /// The player's volume for one bus (M4 A2), a share of full under [`Self::set_volume`]'s: its voices, and for
    /// the music its stems, follow at the next update.
    pub fn set_bus_volume(&mut self, bus: Bus, volume: f32) {
        self.bus_volume_db[bus.index()] = decibels_of(volume);
    }

    /// Folds the whole mix to mono, or back (M4 A2): for a player who hears with one ear, or through one
    /// speaker, so nothing panned away is lost.
    pub fn set_mono(&mut self, mono: bool) {
        self.backend.set_mono(mono);
    }

    /// The OS took audio away or gave it back (iOS: calls, Siri).
    pub fn set_interrupted(&mut self, interrupted: bool) {
        self.set_suspension(self.background, interrupted);
    }

    /// Polls can miss an entire interruption. A successful OS reactivation still needs an explicit
    /// stream restart unless leaving suspension will already send one.
    pub fn set_audio_session(&mut self, interrupted: bool, reactivated: bool) {
        if reactivated && !interrupted && !self.interrupted && !self.background {
            self.backend.resume();
        }
        self.set_interrupted(interrupted);
    }

    fn set_suspension(&mut self, background: bool, interrupted: bool) {
        let (was, now) = (self.background || self.interrupted, background || interrupted);
        (self.background, self.interrupted) = (background, interrupted);
        if was != now {
            tracing::info!(target: LOG_TARGET, background, interrupted, "audio {}", if now { "suspended" } else { "resumed" });
            if now {
                self.backend.suspend();
            } else {
                self.backend.resume();
            }
        }
    }

    /// Ends every voice playing, at once as far as anyone hears: a new fight has no use for the last
    /// one's sounds. Their slots come back as they finish, and cues go on playing as usual, this
    /// frame's among them. Suspended, they end as the mixer next runs.
    pub fn stop_voices(&mut self) {
        for index in 0..self.voices.len() {
            self.end_voice(index, STOP_FADE);
        }
        self.voices.clear();
        self.speech_rings = false;
        // A conversation's line is cut too, and not started again while it's asked for by the same serial.
        if let Some(speech) = &mut self.speech {
            speech.cut();
        }
    }

    /// Ends the voice at `index` in [`Self::voices`] for good, fading over `fade` if it's real, and marks it
    /// gone: its slot waits in [`Self::ending`] until the mixer has let it go.
    fn end_voice(&mut self, index: usize, fade: Duration) {
        let voice = &mut self.voices[index];
        if let Mode::Real(slot) = voice.mode {
            self.backend.stop_voice(slot, fade);
            self.ending.push(slot);
        }
        voice.mode = Mode::Gone;
    }

    /// What the conversation's line is saying, as of the last [`Self::update`], as it's heard (M6 U15): where its
    /// playhead was the [`Self::output_latency`] ago, so negative until its first frame reaches the ear, and on for
    /// that long past its voice's end. None once that's passed or it has been cut, or if it never started (no such
    /// line in the voice language, no output).
    #[must_use]
    pub fn speaking(&self) -> Option<Speaking> {
        let speech = self.speech.as_ref()?;
        let latency = self.output_latency().total().as_secs_f64();
        let (sound, seconds) = speech.heard.heard(self.played, latency)?;
        Some(Speaking { serial: speech.serial, sound, seconds: seconds as f32 })
    }

    /// The voice lines the last [`Self::update`] started, in the order asked, each with how long it plays: what a
    /// caption lasts by (M6 U14).
    #[must_use]
    pub fn heard_lines(&self) -> &[HeardLine] {
        &self.heard
    }

    /// How many voices of cue `id` play now, and how many of them follow its parameters (M6 U12a): as the voices are
    /// this moment, a stop or a new mix's ended ones gone, where [`Self::stats`] is as of the last update and counts
    /// every cue's. The editor's audition says by it whether a cue it reloads has voices following or holding.
    #[must_use]
    pub fn cue_voices(&self, id: AssetId) -> (usize, usize) {
        self.voices
            .iter()
            .filter(|voice| voice.cue == id)
            .fold((0, 0), |(voices, following), voice| (voices + 1, following + usize::from(voice.follows)))
    }

    /// Whether `sound` is a stem of a segment the mixer holds for the score playing (M6 U12a): the one playing, one
    /// a transition left or readied, and one ending. Those voices hold the sound they started with.
    #[must_use]
    pub fn music_holds(&self, sound: AssetId) -> bool {
        self.music.holds(sound)
    }

    /// The frame's cue requests the last [`Self::update`] started, in the order asked, each with the sounds it picked
    /// (M6 U12a): 32 at most, the rest playing unlisted rather than allocate.
    #[must_use]
    pub fn started_cues(&self) -> &[StartedCue] {
        &self.started
    }

    /// Every voice the mixer keeps, real and virtual, oldest first, as of the last [`Self::update`] (M6 U12b): what an
    /// editor's "what's playing" lists, and a device's over live link. Allocates nothing; voices ending, which keep
    /// their slots until they've faded, aren't among them ([`VoiceCounts::ending`]).
    pub fn playing(&self) -> impl Iterator<Item = PlayingVoice> + '_ {
        self.voices.iter().filter(|voice| voice.playing()).map(|voice| PlayingVoice {
            cue: voice.cue,
            sound: voice.sound,
            bus: voice.bus,
            real: matches!(voice.mode, Mode::Real(_)),
            priority: voice.priority,
            gain_db: voice.params.gain_db,
            // Read only while the mix occludes (M6 U6): with no curve, an emitter's first value is kept unheard.
            occlusion: match voice.place {
                Place::On(id) if self.occludes() => self.heard_occlusion(id),
                _ => None,
            },
            following: voice.follows,
            looped: voice.looped,
            seconds: voice.seconds,
        })
    }

    /// The voices the mixer keeps by category, real and virtual, and those ending (M6 U12b), as of the last
    /// [`Self::update`]: [`Self::playing`]'s, counted. Allocates nothing.
    #[must_use]
    pub fn voice_counts(&self) -> VoiceCounts {
        let mut counts = VoiceCounts { ending: self.ending.len() as u32, ..VoiceCounts::default() };
        for voice in self.playing() {
            let count = if voice.real { &mut counts.real } else { &mut counts.virtual_voices };
            count[voice.bus.index()] += 1;
        }
        counts
    }

    /// Each bus's level as its meter reads now (M6 U12b), by place in the mix's buses: none for a backend with no
    /// meters. See [`Self::bus_level`].
    pub fn bus_levels(&self) -> impl ExactSizeIterator<Item = Option<BusLevel>> + '_ {
        (0..self.sent.len()).map(|bus| self.bus_level(bus))
    }

    /// The bus at `bus`'s place in the mix's buses as its meter reads now (M6 U12b): the peak since the meter was
    /// last read (which this takes: one reader, the desk as it draws or a device's report as it's asked; with no
    /// block since, the last read's again) and the RMS over the last tenth of a second, both measured before the bus's
    /// gain and with the gain last sent the bus added, so it's what the bus plays out. A bus paused, or under one, is
    /// silent at once, though kira plays it out over the pause's fade, since a paused track's effects don't run and
    /// its meter would hold its last reading. Allocates nothing.
    #[must_use]
    pub fn bus_level(&self, bus: usize) -> Option<BusLevel> {
        let reading = self.backend.meter(BusId(u16::try_from(bus).ok()?))?;
        let paused =
            (0..self.sent.len()).any(|other| self.sent[other].paused && self.mix.is_under(bus, other));
        if paused {
            return Some(BusLevel::SILENT);
        }
        let gain_db = self.sent.get(bus)?.gain_db;
        let level = |linear: f32| {
            if linear > 0.0 { (20.0 * linear.log10() + gain_db).max(SILENCE_DB) } else { SILENCE_DB }
        };
        Some(BusLevel { peak_db: level(reading.peak), rms_db: level(reading.rms) })
    }

    /// The counters, as of the last [`Self::update`].
    pub fn stats(&self) -> AudioStats {
        self.stats
    }

    /// Counts a start dropped while the output doesn't play, a cue's or the ambience's, and says so once.
    fn drop_no_output(&mut self, state: DeviceState) {
        self.stats.dropped_no_output += 1;
        if !self.warned_no_output {
            self.warned_no_output = true;
            tracing::warn!(target: LOG_TARGET, %state, "dropping cues while the output doesn't play");
        }
    }

    /// Starts a new window for [`AudioStats::update_peak`].
    pub fn take_peak(&mut self) -> Duration {
        std::mem::take(&mut self.stats.update_peak)
    }

    /// One frame: takes the emitters, moves the mix's snapshots and ducks, starts the frame's cues and lines,
    /// follows the music's phase, and brings every voice and bus up to date. Picks come from `random`, in request
    /// order: the cues, then the lines, then the conversation's line, then a transition's stinger (M6 U9), each start
    /// one number for the sounds, one for the volume and one for the pitch, whatever the cue's tree and ranges. A
    /// frame's [`AudioFrame::ambience`] picks from `random` here too, after the cues: [`Self::update_apart`] gives it
    /// a stream of its own.
    pub fn update(&mut self, frame: &AudioFrame<'_>, random: &mut impl CueRandom) {
        self.update_with::<_, CueRng>(frame, random, None);
    }

    /// [`Self::update`], the frame's [`AudioFrame::ambience`] picked from `ambience` (M6 U7), a stream of its
    /// own: the fight's picks from `random` are the same whatever the ambience asks.
    pub fn update_apart(
        &mut self,
        frame: &AudioFrame<'_>,
        random: &mut impl CueRandom,
        ambience: &mut impl CueRandom,
    ) {
        self.update_with(frame, random, Some(ambience));
    }

    fn update_with<R: CueRandom, A: CueRandom>(
        &mut self,
        frame: &AudioFrame<'_>,
        random: &mut R,
        mut ambience: Option<&mut A>,
    ) {
        profiling::scope!("AudioSystem::update");
        let timer = Stopwatch::start();
        self.stats.device = self.backend.status();
        self.stats.decoded_bytes = self.backend.decoded_bytes();
        self.stats.streams = self.backend.streams();
        // What was asked comes first: `CpalOutput` stops on a thread of its own and reads `Running` for
        // a while after, when a voice started now would sound, or wait to sound on the way back. The
        // stats keep the output's own word.
        let suspended = self.background || self.interrupted;
        let state = if suspended { DeviceState::Suspended } else { self.stats.device.state };
        self.parameters = frame.parameters;
        if self.prime_music {
            self.prime_music = false;
            let music = BusId::category(Bus::Music);
            let sent = &mut self.sent[music.index()];
            let gain = add_db(sent.gain_db, self.bus_volume_db[Bus::Music.index()]);
            if gain != sent.gain_db {
                self.backend.set_bus_gain(music, gain, Duration::ZERO);
                sent.gain_db = gain;
            }
        }

        if state == DeviceState::Running {
            self.reap_voices();
        }
        self.advance_voices(frame.dt, state);
        self.sync_stingers();
        // A suspended frame need not report emitters. Resume from the next live report.
        if state != DeviceState::Suspended {
            self.track_emitters(frame.emitters);
            self.follow_occlusion(frame.dt);
            self.end_loops_left_behind();
        }
        self.advance_speech();
        self.step_mix(frame);
        self.follow_room(&frame.rooms, &frame.listener);
        // Limits compare this frame's gains, including moves and changes of parameters on
        // incumbents. New voices get the same calculation in start_picked.
        if state.plays() {
            for index in 0..self.voices.len() {
                self.voices[index].params = self.params_of(&self.voices[index], frame);
            }
        }
        self.started.clear();
        self.frame_id = self.frame_id.wrapping_add(1);
        for (index, request) in frame.cues.iter().enumerate() {
            if state.plays() {
                if self.start_cue(request, frame, random, None).is_some()
                    && let Some(start) = self.proposed.last_mut()
                {
                    start.request = Some(index);
                }
            } else {
                self.drop_no_output(state);
            }
        }
        for request in frame.ambience {
            if !state.plays() {
                self.drop_no_output(state);
                continue;
            }
            match ambience.as_deref_mut() {
                Some(ambience) => self.start_cue(request, frame, ambience, None),
                None => self.start_cue(request, frame, random, None),
            };
        }
        self.heard.clear();
        let mut lines = [None; HEARD_LINES];
        let mut pending = lines.iter_mut();
        for request in frame.lines {
            let Some(cue) = self.route_line(request.line) else { continue };
            if state.plays() {
                let started = self.start_cue(&CueRequest::new(cue, request.target), frame, random, None);
                if let Some((id, _)) = started
                    && let Some(slot) = pending.next()
                {
                    *slot = Some((request.line, id));
                }
            } else {
                self.stats.dropped_no_output += 1;
            }
        }
        self.follow_speech(frame.speech, state, frame, random);
        if state == DeviceState::Running {
            self.music.heard(frame.dt);
        }
        let step = self.music.update(
            frame.music,
            &frame.parameters,
            state.plays(),
            &mut self.backend,
            |stems, backend| {
                let wanted = stems.iter().filter(|stem| self.streamed.contains_key(&stem.sound)).count();
                if wanted == 0 {
                    return 0;
                }
                // A backend with no rings (the mock, or a mixer streaming its own way) has no pool to wait for.
                let StreamStats { rings, free, .. } = backend.streams();
                if rings > 0 && wanted > free as usize { wanted } else { 0 }
            },
        );
        self.music_rings = step.rings;
        self.follow_stingers(step, frame, random);
        self.stats.music_phase_changes = self.music.counts.phase_changes;
        self.stats.music_unknown_phases = self.music.counts.unknown_phases;
        self.stats.music_transitions = self.music.counts.transitions;
        if state.plays() {
            self.place_voices();
            // Count a known stream refused a ring for captions only, before forgetting it.
            for (line, id) in lines.into_iter().flatten() {
                self.hear_line(line, id);
            }
            self.voices.retain(Voice::live);
            self.confirm_starts();
        }
        self.follow_bus_gains(frame.dt, state.plays().then_some(&frame.rooms));
        self.hear_speech(frame.dt, state);
        self.stats.latency = self.output_latency();

        let real = self.voices.iter().filter(|voice| matches!(voice.mode, Mode::Real(_))).count();
        self.stats.voices = (real + self.ending.len()) as u32;
        self.stats.voices_following = self.voices.iter().filter(|voice| voice.follows).count() as u32;
        self.stats.virtual_voices = (self.voices.len() - real) as u32;
        self.stats.update = timer.elapsed();
        self.stats.update_peak = self.stats.update_peak.max(self.stats.update);
    }

    /// Starts a transition's stinger on the music's clock (M6 U9), as a cue played flat: each of its start's voices
    /// waits for the line, its playhead set back by the wait. A music clock stopped or started again ends any stinger
    /// still waiting on it, which would never sound, or sound on another score's beat, and so does a transition
    /// called off before its line.
    fn follow_stingers(&mut self, step: MusicStep, frame: &AudioFrame<'_>, random: &mut impl CueRandom) {
        if step.end_stingers {
            self.end_waiting_stingers();
        }
        let Some(stinger) = step.stinger else { return };
        let Some((id, _)) =
            self.start_cue(&CueRequest::new(stinger.cue, CueTarget::Flat), frame, random, None)
        else {
            self.stats.music_stingers_refused += 1;
            return;
        };
        self.stats.music_stingers += 1;
        // A start's voices are pushed together, last.
        for voice in self.voices.iter_mut().rev().take_while(|voice| voice.start == id) {
            (voice.beat, voice.seconds) = (Some(stinger.beat), -stinger.wait);
        }
    }

    /// Read the old clock before a stop or replacement. Waiting is in music beats, independent
    /// of pitch. Only the part of this frame past the beat moves the sample cursor.
    fn sync_stingers(&mut self) {
        if !self.voices.iter().any(|voice| voice.beat.is_some()) {
            return;
        }
        let Some(now) = self.backend.music_beats() else { return };
        let Some(seconds) = self.music.beat_seconds() else { return };
        for voice in &mut self.voices {
            let Some(beat) = voice.beat else { continue };
            let elapsed = (now - beat as f64) * seconds;
            if elapsed < 0.0 {
                voice.seconds = elapsed;
            } else {
                voice.beat = None;
                let pitch =
                    if matches!(voice.mode, Mode::Real(_)) { voice.sent.pitch } else { voice.params.pitch };
                voice.seconds = elapsed * f64::from(pitch);
                if voice.mode == Mode::Virtual && voice.seconds >= voice.length {
                    voice.mode = Mode::Gone;
                }
            }
        }
        self.voices.retain(Voice::live);
    }

    /// Ends the stingers still waiting on the music's clock, stopped or started again: they'd never sound, or sound
    /// on another score's beat.
    fn end_waiting_stingers(&mut self) {
        for index in 0..self.voices.len() {
            let voice = &self.voices[index];
            if voice.beat.is_some() {
                self.end_voice(index, STOP_FADE);
            }
        }
        self.voices.retain(Voice::live);
    }

    /// The cue that speaks `line` by the voice route's fallback, the chosen language's or the base's, counted by
    /// which answered; none, counted too, if neither has it.
    fn route_line(&mut self, line: LineKey) -> Option<AssetId> {
        let spoken = self.voice.line(line);
        let counter = match spoken {
            Spoken::Chosen(_) => &mut self.stats.lines_asked,
            Spoken::Base(_) => &mut self.stats.lines_in_base,
            Spoken::Unvoiced => &mut self.stats.lines_missing,
        };
        *counter += 1;
        spoken.cue()
    }

    /// The mixer may still have refused every layer. Keep only actual starts in the tree's
    /// history and the audition list. A protected line waiting for a ring is still pending.
    fn confirm_starts(&mut self) {
        let voices = &self.voices;
        self.proposed.retain(|start| {
            let first = voices.partition_point(|voice| voice.start < start.id);
            let mut group = voices[first..].iter().take_while(|voice| voice.start == start.id);
            if !group.clone().any(Voice::playing) {
                return group.next().is_some();
            }
            if let Some((_, plan)) = self.cues.get_mut(&start.cue) {
                plan.confirm(&start.choices);
            }
            if let Some(request) = start.request
                && self.started.len() < STARTED_CUES
            {
                let mut listed =
                    StartedCue { request, cue: start.cue, sounds: [start.cue; MAX_START_SOUNDS], len: 0 };
                for voice in group.filter(|voice| voice.playing()).take(MAX_START_SOUNDS) {
                    listed.sounds[listed.len] = voice.sound;
                    listed.len += 1;
                }
                self.started.push(listed);
            }
            false
        });
    }

    /// Keeps the line `line`, whose voice `id` just started, among [`Self::heard_lines`]: its sound's length over
    /// the voice's pitch. Past [`HEARD_LINES`] in a frame, the rest go unheard rather than allocate.
    fn hear_line(&mut self, line: LineKey, id: VoiceId) {
        let Some(voice) = self.voices.iter().find(|voice| voice.id == id) else { return };
        if (voice.playing() || voice.mode == Mode::DroppedStream) && self.heard.len() < HEARD_LINES {
            let pitch = self.playable_pitch(voice, voice.pitch * self.followed(voice).pitch);
            let seconds = (voice.length / f64::from(pitch.max(f32::MIN_POSITIVE))) as f32;
            self.heard.push(HeardLine { line, seconds });
        }
    }

    fn track_emitters(&mut self, emitters: &[Emitter]) {
        for tracked in &mut self.emitters {
            tracked.reported = false;
        }
        for &emitter in emitters {
            if let Some(tracked) = self.emitters.iter_mut().find(|tracked| tracked.emitter.id == emitter.id) {
                *tracked = Tracked::reported(emitter, tracked.occlusion);
            }
        }
        // Out of the frame's list: gone, though its voices ring on where it stood, unfrozen.
        let voices = &self.voices;
        self.emitters.retain_mut(|tracked| {
            if !tracked.reported {
                tracked.emitter.hitstop = false;
            }
            // Missing loops end in this update. They need no slot, even while the backend fades them.
            tracked.reported
                || voices.iter().any(|voice| !voice.looped && voice.place == Place::On(tracked.emitter.id))
        });
        // Reclaim retired entries before admitting replacements. Preserve request order under
        // overload and update existing entries above even when no new entries will fit.
        for &emitter in emitters {
            if let Some(tracked) = self.emitters.iter_mut().find(|tracked| tracked.emitter.id == emitter.id) {
                // Repeated IDs retain the existing last-report-wins position/hitstop policy,
                // including newly admitted entries and reports later in an overloaded frame.
                *tracked = Tracked::reported(emitter, tracked.occlusion);
            } else if self.emitters.len() < MAX_EMITTERS {
                self.emitters.push(Tracked::reported(emitter, occlusion_of(&emitter)));
            }
        }
        for voice in &mut self.voices {
            if let Place::On(id) = voice.place {
                voice.emitter_slot = Self::emitter_slot(&self.emitters, id);
            }
        }
    }

    fn emitter_slot(emitters: &[Tracked], id: EmitterId) -> Option<u16> {
        const { assert!(MAX_EMITTERS <= u16::MAX as usize) };
        emitters.iter().position(|tracked| tracked.emitter.id == id).map(|index| index as u16)
    }

    fn tracked(&self, voice: &Voice) -> Option<&Tracked> {
        voice.emitter_slot.map(|slot| &self.emitters[usize::from(slot)])
    }

    /// Moves each emitter's heard occlusion toward what was measured (M6 U6), `dt` real seconds on: by the mix's
    /// attack or release while a voice on it sounds, so a ray's flip is a glide, and at once while none does, so a
    /// cue starting on it now starts as closed as it is. Before the frame's cues start, which aren't voices yet.
    fn follow_occlusion(&mut self, dt: f32) {
        let Some(curve) = self.occlusion else { return };
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let mut sounding = [false; MAX_EMITTERS];
        for slot in self.voices.iter().filter_map(|voice| voice.emitter_slot) {
            sounding[usize::from(slot)] = true;
        }
        for (tracked, sounding) in self.emitters.iter_mut().zip(sounding) {
            let target = occlusion_of(&tracked.emitter);
            tracked.occlusion = if sounding { toward(&curve, tracked.occlusion, target, dt) } else { target };
        }
    }

    /// Whether the mix occludes anything (M6 U6): with no curve, measuring an emitter's occlusion changes nothing
    /// heard.
    #[must_use]
    pub fn occludes(&self) -> bool {
        self.occlusion.is_some()
    }

    /// How far from the listener `cue` can be heard (M6 U7): its attenuation's `far`, past which it's silent,
    /// infinite for a cue heard everywhere (flat, with no attenuation), and none for one nobody added, which plays
    /// nothing. What a zone's ambience hands the mixer an emitter within.
    #[must_use]
    pub fn cue_reach(&self, cue: AssetId) -> Option<f32> {
        let cue = &self.cues.get(&cue)?.0;
        Some(cue.attenuation.map_or(f32::INFINITY, |attenuation| attenuation.far))
    }

    /// How many slots a group can use alongside `others` (distinct emitters), including the
    /// group's existing emitters. Gone emitters with voices still ringing keep their slot, as in
    /// tracking. The group calls this before deciding which loops it can start.
    #[must_use]
    pub fn emitter_slots(
        &self,
        others: &[Emitter],
        limit: usize,
        in_group: impl Fn(EmitterId) -> bool,
    ) -> usize {
        let mut slots = MAX_EMITTERS.saturating_sub(others.len());
        if slots.saturating_sub(self.emitters.len()) >= limit {
            return limit;
        }
        for tracked in &self.emitters {
            let id = tracked.emitter.id;
            if !in_group(id)
                && !others.iter().any(|e| e.id == id)
                && self.voices.iter().any(|voice| !voice.looped && voice.place == Place::On(id))
            {
                slots = slots.saturating_sub(1);
            }
        }
        slots.min(limit)
    }

    /// Whether a voice on `emitter` plays (M6 U6), real or virtual, as of the last update: what measures occlusion
    /// spends nothing on an emitter with none. A virtual voice counts because it comes back real once it ranks loud
    /// enough, and its rank is its gain heard through its emitter's occlusion, so that must stay measured. Allocates
    /// nothing.
    #[must_use]
    pub fn has_voice(&self, emitter: EmitterId) -> bool {
        self.voices.iter().any(|voice| {
            voice.place == Place::On(emitter) && matches!(voice.mode, Mode::Real(_) | Mode::Virtual)
        })
    }

    /// The occlusion voices on `emitter` are heard through (M6 U6), 0 to 1, as of the last update: none for one
    /// not tracked.
    #[must_use]
    pub fn heard_occlusion(&self, emitter: EmitterId) -> Option<f32> {
        self.emitters.iter().find(|tracked| tracked.emitter.id == emitter).map(|tracked| tracked.occlusion)
    }

    /// Frees the slots of the voices the mixer has let go: those played out, and those told to end.
    fn reap_voices(&mut self) {
        let (backend, free_slots) = (&mut self.backend, &mut self.free_slots);
        self.voices.retain(|voice| {
            let Mode::Real(slot) = voice.mode else { return true };
            let finished = backend.voice_finished(slot);
            if finished {
                free_slots.push(slot);
            }
            !finished
        });
        let yielded = &mut self.yielded;
        self.ending.retain(|&slot| {
            let finished = backend.voice_finished(slot);
            if finished {
                free_slots.push(slot);
                yielded.retain(|&given| given != slot);
            }
            !finished
        });
    }

    /// Moves every voice's playhead on by the real seconds since the last update, as fast as it plays, unless it
    /// waits: frozen or held, on a paused bus, the output not running, or its stream short of frames (M6 Z3). A voice told to wait plays on through
    /// the fade to its stop, the freeze's or its bus's pause's, and its playhead counts that much of the wait
    /// (fixed after M6 U2's review: it fell behind what was heard by the fade, each pause and each freeze). A
    /// virtual one-shot whose playhead has passed its end has ended unheard; a loop goes round.
    fn advance_voices(&mut self, dt: f32, state: DeviceState) {
        if state != DeviceState::Running || !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        for voice in &mut self.voices {
            let bus = BusId::category(voice.bus).index();
            let mut played = dt;
            if voice.frozen {
                played = played.min(voice.playing_out);
            }
            if self.mix.now(bus).held {
                played = played.min(self.sent[bus].playing_out);
            }
            voice.playing_out = (voice.playing_out - dt).max(0.0);
            if played <= 0.0 || voice.beat.is_some() {
                continue;
            }
            match voice.mode {
                Mode::Real(slot) => {
                    // A stream short of frames holds its place (M6 Z3), and its playhead, which its mouth reads
                    // (`speaking`), holds with it. A bark's caption runs on its take's length (`heard_lines`).
                    let sat_out = self.backend.voice_sat_out(slot);
                    voice.sat_out_owed += sat_out.saturating_sub(voice.sat_out).as_secs_f64();
                    voice.sat_out = sat_out;
                    let held_back = voice.sat_out_owed.min(f64::from(played));
                    voice.sat_out_owed -= held_back;
                    voice.seconds += (f64::from(played) - held_back) * f64::from(voice.sent.pitch);
                    if voice.looped && voice.length > 0.0 {
                        voice.seconds %= voice.length;
                    }
                }
                Mode::Virtual => {
                    voice.seconds += f64::from(played) * f64::from(voice.params.pitch);
                    if voice.looped && voice.length > 0.0 {
                        voice.seconds %= voice.length;
                    } else if voice.seconds >= voice.length {
                        voice.mode = Mode::Gone;
                    }
                }
                Mode::Asked | Mode::Gone | Mode::DroppedStream => {}
            }
        }
        for sent in &mut self.sent {
            sent.playing_out = (sent.playing_out - dt).max(0.0);
        }
        self.voices.retain(Voice::live);
    }

    /// Ends each loop whose emitter this frame didn't report: it plays only while what makes it is there.
    fn end_loops_left_behind(&mut self) {
        for index in 0..self.voices.len() {
            let voice = &self.voices[index];
            if voice.looped && !self.tracked(voice).is_some_and(|tracked| tracked.reported) {
                self.end_voice(index, STOP_FADE);
            }
        }
        self.voices.retain(Voice::live);
    }

    /// Ends the conversation's line once its voice has.
    fn advance_speech(&mut self) {
        let Some(speech) = &mut self.speech else { return };
        let Some((id, _)) = speech.voice else { return };
        if !self.voices.iter().any(|voice| voice.id == id) {
            // Played out: heard on for the latency yet.
            speech.voice = None;
            speech.heard.end(self.played);
        }
    }

    /// Keeps the conversation's line's playhead by the output's clock, which runs `dt` while it plays (M6 U15): at
    /// the update's end, where [`Self::speaking`] reads it.
    fn hear_speech(&mut self, dt: f32, state: DeviceState) {
        if state == DeviceState::Running && dt > 0.0 && dt.is_finite() {
            self.played += f64::from(dt);
        }
        let Some(speech) = &mut self.speech else { return };
        let Some((id, sound)) = speech.voice else { return };
        match self.voices.iter().find(|voice| voice.id == id && voice.live()) {
            Some(voice) => speech.heard.push(self.played, sound, voice.seconds),
            // Ended where it stands (a virtual one-shot past its end): heard on for the latency, as one played out.
            None => speech.heard.end(self.played),
        }
    }

    /// Moves the mix's snapshots toward what the frame asks, and sends each bus's filter and pause where they
    /// changed: before the frame's voices start, so they start bent as the bus is.
    fn step_mix(&mut self, frame: &AudioFrame<'_>) {
        self.mix.step_snapshots(frame.snapshots, frame.world_time_scale, frame.dt);
        for (bus, sent) in self.sent.iter_mut().enumerate() {
            let now = self.mix.now(bus);
            if self.mix.filtered(bus) && now.low_pass_hz != sent.low_pass_hz {
                self.backend.set_bus(BusId(bus as u16), BusParams { low_pass_hz: now.low_pass_hz });
                sent.low_pass_hz = now.low_pass_hz;
            }
            if now.paused != sent.paused {
                self.backend.pause_bus(
                    BusId(bus as u16),
                    now.paused,
                    Duration::from_secs_f32(now.pause_fade),
                );
                sent.paused = now.paused;
                sent.playing_out = if now.paused { now.pause_fade } else { 0.0 };
            }
        }
    }

    /// Plays the reverb of the listener's room (M6 U5), crossfading from the last when it changes: over the fade of
    /// the room entered, or of the room left for none. A room whose reverb the mix hasn't plays none, counted.
    fn follow_room(&mut self, rooms: &Rooms<'_>, listener: &Listener) {
        let at = rooms.at(listener.position);
        self.listener_space = rooms.space_at(listener.position);
        let room = at.map(|index| &rooms.rooms[index]);
        let reverb = room
            .and_then(|room| self.reverbs.iter().position(|reverb| Name::new(&reverb.name) == room.reverb));
        if at != self.listener_room {
            self.listener_room = at;
            if room.is_some() && reverb.is_none() {
                self.stats.reverbs_unknown += 1;
                if self.stats.reverbs_unknown == 1 {
                    tracing::warn!(target: LOG_TARGET, "the listener's room names a reverb the mix hasn't: it plays none");
                }
            }
        }
        if reverb == self.room.map(|(playing, _)| playing) {
            if let (Some((_, fade)), Some(room)) = (&mut self.room, room) {
                *fade = room.fade;
            }
            return;
        }
        // The room entered's fade, or for none the room left's.
        let fade = match (reverb, room, self.room) {
            (Some(_), Some(room), _) => room.fade,
            (None, _, Some((_, fade))) => fade,
            _ => 0.0,
        };
        self.backend.set_room(reverb.map(|reverb| &self.reverbs[reverb]), seconds(fade));
        self.room = reverb.map(|reverb| (reverb, fade));
        self.stats.room_changes += 1;
    }

    /// `voice`'s level to the room's reverb (M6 U5): its bus's, moving with the bus's gain, if a room's reverb
    /// plays and the voice is in the listener's space; nothing otherwise. A voice in no place is at the listener.
    fn send_of(&self, voice: &Voice, rooms: &Rooms<'_>) -> f32 {
        let bus = BusId::category(voice.bus).index();
        let (Some(_), Some(level)) = (self.room, self.room_db[bus]) else { return SILENCE_DB };
        let space = self.position_of(voice).map_or(self.listener_space, |position| rooms.space_at(position));
        if space != self.listener_space {
            return SILENCE_DB;
        }
        add_db(level, self.sent[bus].gain_db)
    }

    /// Where `voice` sounds from: none for one played flat.
    fn position_of(&self, voice: &Voice) -> Option<Vec3> {
        match voice.place {
            Place::Flat => None,
            Place::At(position) => Some(position),
            Place::On(_) => self.tracked(voice).map(|tracked| tracked.emitter.position),
        }
    }

    /// Starts the line a conversation asks for, cutting the one it said before, or holds or lets go of the
    /// one it's saying: every voice of its start (M6 U4a), the sounds layered with the line's own among them.
    fn follow_speech(
        &mut self,
        asked: Option<SpeechRequest>,
        state: DeviceState,
        frame: &AudioFrame<'_>,
        random: &mut impl CueRandom,
    ) {
        if let (Some(speech), Some(asked)) = (&self.speech, asked)
            && speech.serial == asked.serial
        {
            // The line's voice is its start's first, so its serial is the start's.
            if let Some(start) = speech.start {
                for voice in self.voices.iter_mut().filter(|voice| voice.start == start) {
                    voice.held = asked.held;
                }
            }
            return;
        }
        if let Some(start) = self.speech.take().and_then(|speech| speech.start) {
            self.speech_rings = false;
            for index in (0..self.voices.len()).rev() {
                if self.voices[index].start == start {
                    self.end_voice(index, STOP_FADE);
                    self.voices.remove(index);
                }
            }
        }
        let Some(asked) = asked else { return };
        let mut speech = Speech::new(asked.serial);
        if let Some(cue) = self.route_line(asked.line) {
            if state.plays() {
                let request = CueRequest::new(cue, asked.target);
                speech.voice = self.start_cue(&request, frame, random, Some(asked.held));
                speech.start = speech.voice.map(|(start, _)| start);
            } else {
                self.stats.dropped_no_output += 1;
            }
        }
        self.speech = Some(speech);
    }

    /// Asks for `request`'s voices, one a sound its tree picks, placed with the rest at the end of the update: the
    /// conversation's line if `speech` says whether it's held. Its own limit and its group's make room or refuse
    /// it first, counting the start once, and then the mixer's room takes all of its voices or none. The first
    /// voice's serial and the sound it picked, if it was let in. What its tree remembers, avoid-repeat's last
    /// picks and a sequence's next, moves on only if it was.
    fn start_cue(
        &mut self,
        request: &CueRequest,
        frame: &AudioFrame<'_>,
        random: &mut impl CueRandom,
        speech: Option<bool>,
    ) -> Option<(VoiceId, AssetId)> {
        if request.going && self.loops_already(request) {
            return None;
        }
        let started = self.start_picked(request, frame, random, speech);
        if let Some((_, plan)) = self.cues.get_mut(&request.cue) {
            if let Some((id, _)) = started {
                // A storm may displace more starts in one update than the mixer can keep.
                if self.proposed.len() == MAX_LIVE + 1 {
                    self.proposed.retain(|start| {
                        self.voices.binary_search_by_key(&start.id, |voice| voice.start).is_ok()
                    });
                }
                self.proposed.push(Proposed { id, cue: request.cue, request: None, choices: plan.propose() });
            } else {
                plan.settle(false);
            }
        }
        started
    }

    /// Whether `request` is for a loop that plays on its emitter, or was let in there this frame.
    fn loops_already(&self, request: &CueRequest) -> bool {
        let CueTarget::On(id) = request.target else { return false };
        self.voices.iter().any(|voice| {
            voice.looped
                && voice.cue == request.cue
                && voice.place == Place::On(id)
                && (voice.playing() || voice.mode == Mode::Asked)
        })
    }

    /// [`Self::start_cue`], its tree's memory left to settle.
    fn start_picked(
        &mut self,
        request: &CueRequest,
        frame: &AudioFrame<'_>,
        random: &mut impl CueRandom,
        speech: Option<bool>,
    ) -> Option<(VoiceId, AssetId)> {
        let emitter_slot = match request.target {
            CueTarget::On(id) => Self::emitter_slot(&self.emitters, id),
            CueTarget::Flat | CueTarget::At(_) => None,
        };
        let emitter = emitter_slot.map(|slot| &self.emitters[usize::from(slot)].emitter.parameters);
        let Some((cue, plan)) = self.cues.get_mut(&request.cue) else {
            self.count_unknown(|| format!("cue {} isn't loaded", request.cue));
            return None;
        };
        // Always the same three numbers, whatever the cue's tree and ranges, so one cue's shape moves no other's
        // picks.
        let (pick, volume, pitch) = (random.next_u32(), random.next_unit(), random.next_unit());
        let inputs = Inputs { emitter, frame: &self.parameters, start: &request.parameters };
        plan.begin_frame(self.frame_id);
        let picks = plan.pick(pick, &inputs);
        let curved = plan.has_curves();
        let Some(&first) = picks.as_slice().first() else {
            self.count_unknown(|| format!("cue {} picked no sound", request.cue));
            return None;
        };
        let place = match request.target {
            CueTarget::Flat => Place::Flat,
            CueTarget::At(position) => Place::At(position),
            CueTarget::On(id) => Place::On(id),
        };
        let group =
            cue.group.as_deref().and_then(|name| self.groups.iter().position(|group| group.name == name));
        let unknown_group = group.is_none() && cue.group.is_some();
        let [quiet, loud] = cue.volume_db;
        let [slow, fast] = cue.pitch;
        let gain_db = quiet + (loud - quiet) * volume;
        let id = VoiceId(self.next_id);
        let mut voice = Voice {
            id,
            mode: Mode::Asked,
            start: id,
            counted: false,
            stream: None,
            cue: request.cue,
            sound: first.sound,
            place,
            emitter_slot,
            priority: cue.priority,
            group: group.map(|group| group as u16),
            looped: cue.looped,
            fades_in: request.going,
            length: self.lengths.get(&first.sound).copied().unwrap_or_default(),
            protected: speech.is_some(),
            params: VoiceParams::NEUTRAL,
            bus: cue.bus,
            seconds: 0.0,
            attenuation: cue.attenuation,
            hitstop: cue.hitstop,
            gain_db,
            pitch: slow + (fast - slow) * pitch,
            holds: Followed { tree_db: first.tree_db, ..Followed::NONE },
            blends: first.blends,
            asked: request.parameters,
            follows: curved || !first.blends.is_empty(),
            sent: VoiceParams::NEUTRAL,
            bent: false,
            frozen: false,
            playing_out: 0.0,
            held: speech.unwrap_or(false),
            sat_out: Duration::ZERO,
            sat_out_owed: 0.0,
            beat: None,
        };
        let limit = cue.limit;
        if let Place::On(id) = place
            && emitter_slot.is_none()
        {
            self.count_unknown(|| format!("emitter {id:?} isn't in this frame"));
            return None;
        }
        if voice.looped && !matches!(place, Place::On(_)) {
            self.count_unknown(|| format!("cue {} loops, so it plays only on an emitter", request.cue));
            return None;
        }
        voice.frozen = self.is_frozen(&voice);
        voice.params = self.params_of(&voice, frame);
        // The start is judged by its loudest voice, as one already playing is (`judged`).
        let mut new = voice;
        for side in &picks.as_slice()[1..] {
            let side = Voice {
                sound: side.sound,
                holds: Followed { tree_db: side.tree_db, ..Followed::NONE },
                blends: side.blends,
                follows: curved || !side.blends.is_empty(),
                ..voice
            };
            new.params.gain_db = new.params.gain_db.max(self.params_of(&side, frame).gain_db);
        }
        // The conversation's line is outside the room the rest share; the sounds layered with it aren't.
        let sharing = picks.as_slice().len() - usize::from(voice.protected);
        // Plan all three limits together. A refusal must not have stopped an earlier victim.
        let mut victims = [false; MAX_LIVE + 1];
        let let_in = (voice.protected
            || (limit.is_none_or(|limit| {
                self.make_room(&mut victims, &new, limit.max.into(), Some(limit.rule), |other| {
                    other.cue == voice.cue
                })
            }) && group.is_none_or(|group| {
                let limit = self.groups[group].limit;
                self.make_room(&mut victims, &new, limit.max.into(), Some(limit.rule), |other| {
                    other.group == voice.group
                })
            })))
            && (sharing == 0 || self.make_room(&mut victims, &new, MAX_LIVE + 1 - sharing, None, |_| true));
        if !let_in {
            self.stats.dropped_voice_limit += picks.as_slice().len() as u64;
            return None;
        }
        for index in (0..self.voices.len()).rev() {
            if victims[index] {
                self.steal(index);
            }
        }
        if unknown_group {
            // A typo in a group's name is no limit at all: each start let in is counted, and it's said once
            // (fixed after M6 U3's review, counted once it plays since its fix's review).
            self.stats.groups_unknown += 1;
            if !self.warned_group {
                self.warned_group = true;
                let name = self.cues.get(&request.cue).and_then(|(cue, _)| cue.group.as_deref());
                tracing::warn!(target: LOG_TARGET, cue = %request.cue, group = ?name, "a cue names a voice group the mix hasn't: no group limits it");
            }
        }
        for (index, side) in picks.as_slice().iter().enumerate() {
            let mut voice = voice;
            if index > 0 {
                voice.id = VoiceId(self.next_id);
                (voice.protected, voice.sound) = (false, side.sound);
                voice.length = self.lengths.get(&side.sound).copied().unwrap_or_default();
                voice.holds = Followed { tree_db: side.tree_db, ..Followed::NONE };
                voice.blends = side.blends;
                voice.follows = curved || !side.blends.is_empty();
                voice.params = self.params_of(&voice, frame);
            }
            self.next_id += 1;
            self.voices.push(voice);
        }
        Some((voice.id, voice.sound))
    }

    /// Makes room for `new` among the live voices `counts` picks, `max` at most, by `rule`: whether it may play.
    /// A limit's rule counts starts, each by the first of its voices still live; no rule is the room kept for live
    /// voices, counting each, where what has the worst claim goes if the new one's is better. A start is judged by
    /// its loudest voice, `new` as well, and whatever goes takes its whole start with it. The conversation's line
    /// counts toward no limit and is never what goes.
    fn make_room(
        &self,
        victims: &mut [bool],
        new: &Voice,
        max: usize,
        rule: Option<LimitRule>,
        counts: impl Fn(&Voice) -> bool,
    ) -> bool {
        loop {
            let members = |voices: &[Voice], index: usize| {
                let voice = &voices[index];
                let stands = if rule.is_some() { counts_start(voices, index) } else { voice.live() };
                !victims[index] && stands && !voice.protected && counts(voice)
            };
            if (0..self.voices.len()).filter(|&index| members(&self.voices, index)).count() < max {
                return true;
            }
            // Each judged as its start: as loud as its loudest voice, and with the best claim any of them has.
            let candidates = (0..self.voices.len())
                .filter(|&index| members(&self.voices, index))
                .map(|index| (index, judged(&self.voices, index)));
            let victim = match rule {
                Some(LimitRule::RefuseNew) => return false,
                Some(LimitRule::StopOldest) => candidates.min_by_key(|(_, voice)| voice.start),
                Some(LimitRule::StopQuietest) => candidates.min_by(|(_, a), (_, b)| {
                    a.params.gain_db.total_cmp(&b.params.gain_db).then(a.start.cmp(&b.start))
                }),
                Some(LimitRule::StopLowestPriority) => {
                    candidates.min_by_key(|(_, voice)| (voice.priority, voice.start))
                }
                None => candidates.max_by(|(_, a), (_, b)| standing(a, b)),
            };
            let Some((index, ref victim)) = victim else { return false };
            let refused = match rule {
                Some(LimitRule::StopQuietest) => new.params.gain_db <= victim.params.gain_db,
                Some(LimitRule::StopLowestPriority) => new.priority < victim.priority,
                None => standing(new, victim).is_ge(),
                Some(LimitRule::RefuseNew | LimitRule::StopOldest) => false,
            };
            if refused {
                return false;
            }
            let start = self.voices[index].start;
            for (remove, voice) in victims.iter_mut().zip(&self.voices) {
                *remove |= voice.start == start && !voice.protected;
            }
        }
    }

    /// Commits one voice of a displaced start. A voice asked for this frame never starts.
    fn steal(&mut self, index: usize) {
        let voice = &self.voices[index];
        match voice.mode {
            Mode::Asked => self.stats.dropped_voice_limit += 1,
            Mode::Real(_) | Mode::Virtual => self.stats.voices_stolen += 1,
            Mode::Gone | Mode::DroppedStream => {}
        }
        self.end_voice(index, STOP_FADE);
        self.voices.remove(index);
    }

    /// Whether `voice`'s bus bends its pitch now: a snapshot's pitch, not yet wholly out.
    fn bends(&self, voice: &Voice) -> bool {
        self.mix.now(BusId::category(voice.bus).index()).pitch != 1.0
    }

    /// Whether `voice` should wait where it is: held by its speech, a loop whose emitter is held, or frozen by its
    /// emitter's hitstop.
    fn is_frozen(&self, voice: &Voice) -> bool {
        voice.held
            || (voice.looped && self.tracked(voice).is_some_and(|tracked| tracked.emitter.held))
            || (self.in_hitstop(voice) && voice.hitstop == HitstopResponse::Freeze)
    }

    fn count_unknown(&mut self, message: impl FnOnce() -> String) {
        self.stats.dropped_unknown += 1;
        if !self.warned_unknown {
            self.warned_unknown = true;
            tracing::warn!(target: LOG_TARGET, "dropping a cue: {}", message());
        }
    }

    /// Brings every voice up to date and decides which are mixed (M6 U3): ranked by [`standing`], the first
    /// [`VoiceCaps::real`] are real and the next [`VoiceCaps::virtual_voices`] that can wait are virtual, and the
    /// rest end. A voice going virtual fades out over [`VIRTUAL_FADE`] and one coming back fades in over it, where
    /// it would be. The backend hears changes in voice order unless starts compete for slots or stream rings.
    /// Then rank decides, the conversation's line first.
    fn place_voices(&mut self) {
        let voices = &self.voices;
        self.order.clear();
        self.order.extend(0..voices.len() as u16);
        self.order.sort_unstable_by(|&a, &b| standing(&voices[usize::from(a)], &voices[usize::from(b)]));
        let (mut real, mut waiting) = (0, 0);
        let (mut starts, mut streams) = (0, 0);
        let mut wants = [false; MAX_LIVE + 1];
        let mut keeps = [false; MAX_LIVE + 1];
        for &index in &self.order {
            let voice = &self.voices[usize::from(index)];
            if real < self.caps.real {
                real += 1;
                if !matches!(voice.mode, Mode::Real(_)) {
                    starts += 1;
                    streams += usize::from(self.streamed.contains_key(&voice.sound));
                }
                wants[usize::from(index)] = true;
                keeps[usize::from(index)] = true;
            } else if voice.can_wait() && waiting < self.caps.virtual_voices {
                waiting += 1;
                keeps[usize::from(index)] = true;
            }
        }
        self.rings_owed = self.music_rings > 0 || self.speech_rings;
        self.speech_rings = false;
        let compete = starts > self.free_slots.len() || streams > 1;
        for place in 0..self.voices.len() {
            let index = if compete { usize::from(self.order[place]) } else { place };
            self.place(index, wants[index], keeps[index]);
        }
        self.yield_rings();
    }

    /// Gives the rings a score or the conversation's line waits for (M6 U8b): when fewer are free or on their way
    /// back than they want, the lowest-standing streamed voices other than the conversation's line end, as stolen
    /// ones do, and give theirs. One that can wait goes virtual and comes back as rings free, counted in
    /// `voices_virtualized`; a line under [`SHORTEST_VIRTUAL_SECONDS`] ends, counted in `voices_stolen`.
    fn yield_rings(&mut self) {
        let wanted = self.music_rings + usize::from(self.speech_rings);
        if wanted == 0 {
            return;
        }
        let StreamStats { rings, open, .. } = self.backend.streams();
        if rings == 0 {
            return;
        }
        // A ring given back but not yet freed is on its way too. The count can be off for a frame, and puts itself
        // right the next: a yielded voice stopped but not yet reaped counts twice, and a voice going virtual by the
        // caps, whose ring comes back after its fade, not at all.
        // So is a ring a transition's left stems gave back (after U9's review), whose voices stop on the audio thread
        // a callback after the frame that ends them; counted until they surely have, even once they have.
        let leaving = self.music.rings_coming().filter(|sound| self.streamed.contains_key(sound)).count();
        let coming = rings.saturating_sub(open) as usize + self.yielded.len() + leaving;
        for _ in coming..wanted {
            let voices = &self.voices;
            let lowest = (0..voices.len())
                .filter(|&index| {
                    let voice = &voices[index];
                    matches!(voice.mode, Mode::Real(_)) && !voice.protected && voice.stream.is_some()
                })
                .max_by(|&a, &b| standing(&voices[a], &voices[b]));
            let Some(index) = lowest else { return };
            let Mode::Real(slot) = voices[index].mode else { return };
            let waits = voices[index].can_wait();
            self.end_voice(index, STOP_FADE);
            self.yielded.push(slot);
            if waits {
                self.voices[index].mode = Mode::Virtual;
                self.stats.voices_virtualized += 1;
            } else {
                self.stats.voices_stolen += 1;
            }
        }
    }

    /// Takes the voice at `index` real if `real`, virtual if only `kept`, or ends it, telling the backend.
    fn place(&mut self, index: usize, real: bool, kept: bool) {
        let voice = &self.voices[index];
        let frozen = self.is_frozen(voice);
        let bending = self.bends(voice);
        // Copy only the fields used here. The full voice also owns cue and stream state.
        let (mode, params, sent, was_frozen) = (voice.mode, voice.params, voice.sent, voice.frozen);
        // A bend's end is sent exactly, however little of it was left (M6 U12b). It keys on the bus back at
        // exactly 1, so were a second snapshot still holding a pitch as one released, the last step under
        // `PITCH_STEP` would go unsent until that one ended too; only `slow_motion` bends pitch today.
        let unbent = voice.bent && !bending && params.pitch != sent.pitch;
        // A freeze plays out over its fade, and a voice that sounds counts it, real or virtual, so a virtual
        // voice's playhead is held as a real one's is (fixed after M6 U2's review). A virtual voice coming back
        // starts frozen, silent, so it has none to play.
        let reviving = matches!(mode, Mode::Virtual) && real;
        if frozen != was_frozen && matches!(mode, Mode::Real(_) | Mode::Virtual) && !reviving {
            self.voices[index].playing_out = if frozen { STOP_FADE.as_secs_f32() } else { 0.0 };
        }
        match (mode, real, kept) {
            (Mode::Real(slot), true, _) => {
                if frozen != was_frozen {
                    self.backend.freeze_voice(slot, frozen);
                }
                if moved(params, sent) || unbent {
                    self.backend.set_voice(slot, params);
                    self.voices[index].sent = params;
                    self.voices[index].bent = bending;
                }
                self.voices[index].frozen = frozen;
            }
            (Mode::Real(_), false, true) => {
                self.end_voice(index, VIRTUAL_FADE);
                self.voices[index].mode = Mode::Virtual;
                self.voices[index].frozen = frozen;
                self.stats.voices_virtualized += 1;
            }
            (Mode::Real(_), false, false) => {
                self.end_voice(index, STOP_FADE);
                self.stats.voices_stolen += 1;
            }
            (Mode::Asked | Mode::Virtual, true, _) => self.start(index, frozen, kept),
            (Mode::Asked, false, true) => {
                self.voices[index].mode = Mode::Virtual;
                self.voices[index].frozen = frozen;
                self.count_played(index);
                self.stats.voices_virtualized += 1;
            }
            (Mode::Virtual, false, true) => self.voices[index].frozen = frozen,
            (Mode::Asked, false, false) => {
                self.voices[index].mode = Mode::Gone;
                self.stats.dropped_voice_limit += 1;
            }
            (Mode::Virtual, false, false) => {
                self.voices[index].mode = Mode::Gone;
                self.stats.voices_stolen += 1;
            }
            (Mode::Gone | Mode::DroppedStream, ..) => {}
        }
    }

    /// A start counts once across all its layers, including a lead waiting for a ring.
    fn count_played(&mut self, index: usize) {
        if self.voices[index].counted {
            return;
        }
        self.stats.cues_played += 1;
        let start = self.voices[index].start;
        let first = index - start_before(&self.voices, index).count();
        for voice in self.voices[first..].iter_mut().take_while(|voice| voice.start == start) {
            voice.counted = true;
        }
    }

    /// Starts the voice at `index` in the mixer: one just asked for from its sound's start, a virtual one where
    /// it would be by now, fading in. With no slot or no room in the mixer it waits virtual if it may, `kept`.
    fn start(&mut self, index: usize, frozen: bool, kept: bool) {
        let voice = self.voices[index];
        let revived = voice.mode == Mode::Virtual;
        // A stinger short of its line waits for it on the music's clock (M6 U9), even coming back.
        let on_beat = voice.beat;
        let fade_in = if voice.fades_in { VIRTUAL_FADE } else { Duration::ZERO };
        let once =
            VoiceStart { looped: voice.looped, fade_in, on_beat, ..VoiceStart::once(voice.params, frozen) };
        let start = if revived && on_beat.is_none() {
            let from_seconds =
                if voice.looped && voice.length > 0.0 { voice.seconds % voice.length } else { voice.seconds };
            VoiceStart { from_seconds, fade_in: VIRTUAL_FADE, ..once }
        } else {
            once
        };
        // A ring freeing is for the score or the conversation's line waiting for it.
        let refused = self.rings_owed && !voice.protected && self.streamed.contains_key(&voice.sound);
        let result = match self.free_slots.pop() {
            None => Err(StartError::MixerFull),
            Some(slot) if refused => {
                self.free_slots.push(slot);
                Err(StartError::MixerFull)
            }
            Some(slot) => {
                let started = self.backend.start_voice(slot, voice.sound, BusId::category(voice.bus), start);
                if started.is_err() {
                    self.free_slots.push(slot);
                }
                started.map(|()| slot)
            }
        };
        self.voices[index].frozen = frozen;
        match result {
            Ok(slot) => {
                self.voices[index].mode = Mode::Real(slot);
                self.voices[index].stream = self.streamed.get(&voice.sound).copied();
                // The slot's voice is new: it has sat nothing out.
                (self.voices[index].sat_out, self.voices[index].sat_out_owed) = (Duration::ZERO, 0.0);
                self.voices[index].sent = voice.params;
                self.voices[index].bent = self.bends(&voice);
                if revived {
                    self.voices[index].length = self.lengths.get(&voice.sound).copied().unwrap_or_default();
                    self.stats.voices_revived += 1;
                } else {
                    self.count_played(index);
                }
            }
            // The conversation's line is never dropped for want of a ring: it waits to start, its playhead with it,
            // while another streamed voice gives it one.
            Err(StartError::MixerFull)
                if voice.protected
                    && self.streamed.contains_key(&voice.sound)
                    && self.stats.streams.rings > 0 =>
            {
                self.speech_rings = true;
            }
            Err(StartError::MixerFull) if kept && voice.can_wait() => {
                if !revived {
                    self.voices[index].mode = Mode::Virtual;
                    self.count_played(index);
                    self.stats.voices_virtualized += 1;
                }
            }
            Err(error) => {
                self.voices[index].mode = Mode::Gone;
                match error {
                    StartError::UnknownSound(_) => self.count_unknown(|| error.to_string()),
                    StartError::MixerFull if revived => self.stats.voices_stolen += 1,
                    StartError::MixerFull => {
                        if self.streamed.contains_key(&voice.sound) && self.stats.streams.rings > 0 {
                            self.voices[index].mode = Mode::DroppedStream;
                        }
                        self.stats.dropped_voice_limit += 1;
                    }
                }
            }
        }
    }

    /// Moves the ducks toward the voices playing now, the frame's among them, and brings each bus's gain to its own
    /// volume with the snapshots' and the ducks' on top. The music's carries the
    /// player's volume too, as every voice does, since its stems' gains are the score's. A gain moving sends
    /// only steps a voice would; one come to rest is sent exactly.
    fn follow_bus_gains(&mut self, dt: f32, rooms: Option<&Rooms<'_>>) {
        let (mix, voices, mouths) = (&self.mix, &self.voices, &self.mouths);
        for (level, (when, follow)) in self.levels.iter_mut().zip(mix.rules()) {
            // The loudest of the rule's voices: a line by its mouth at its playhead, anything else by being there.
            *level = voices
                .iter()
                .filter(|voice| {
                    let bus = BusId::category(voice.bus).index();
                    // A stinger waiting for its line isn't heard yet.
                    matches!(voice.mode, Mode::Real(_))
                        && voice.beat.is_none()
                        && !voice.frozen
                        && mix.is_under(bus, when)
                        && !mix.now(bus).held
                })
                .map(|voice| match (follow, mouths.get(&voice.sound)) {
                    (DuckFollow::Envelope { full_at }, Some(mouth)) => {
                        (mouth.at(voice.seconds as f32).open / full_at).min(1.0)
                    }
                    _ => 1.0,
                })
                .fold(0.0, f32::max);
        }
        self.mix.step_ducks(&self.levels, dt);
        let mut sends_changed = [false; Bus::ALL.len()];
        let music = BusId::category(Bus::Music).index();
        for (bus, sent) in self.sent.iter_mut().enumerate() {
            let player_db = if bus == music { self.bus_volume_db[Bus::Music.index()] } else { 0.0 };
            let rest_db = add_db(self.mix.volume_db(bus), player_db);
            let gain_db = add_db(rest_db, self.mix.now(bus).gain_db);
            let moved = gain_moved(gain_db, sent.gain_db) || (gain_db == rest_db && gain_db != sent.gain_db);
            if moved {
                self.backend.set_bus_gain(BusId(bus as u16), gain_db, BUS_FADE);
                sent.gain_db = gain_db;
                if bus < sends_changed.len() && self.room_db[bus].is_some() {
                    sends_changed[bus] = true;
                }
            }
        }
        // Placement determines who actually ducked the bus. Its pre-fader sends must follow
        // that gain change in this same update, even when the previous gain was silence.
        let Some(rooms) = rooms else { return };
        if self.room.is_none() || !sends_changed.contains(&true) {
            return;
        }
        for index in 0..self.voices.len() {
            let voice = &self.voices[index];
            let Mode::Real(slot) = voice.mode else { continue };
            if !sends_changed[voice.bus.index()] {
                continue;
            }
            let send_db = add_db(self.send_of(voice, rooms), self.followed(voice).send_db);
            let voice = &mut self.voices[index];
            voice.params.send_db = send_db;
            if voice.sent.send_db != send_db {
                voice.sent.send_db = send_db;
                self.backend.set_voice(slot, voice.sent);
            }
        }
    }

    fn in_hitstop(&self, voice: &Voice) -> bool {
        self.tracked(voice).is_some_and(|tracked| tracked.emitter.hitstop)
    }

    fn playable_pitch(&self, voice: &Voice, pitch: f32) -> f32 {
        let stream = match voice.mode {
            Mode::Real(_) => voice.stream,
            _ => self.streamed.get(&voice.sound).copied(),
        };
        let Some((source, capacity)) = stream else { return pitch };
        let rate = self.stats.device.sample_rate;
        let output = if rate == 0 { 48_000 } else { rate };
        crate::voice_sound::stream_pitch(pitch, source, output, capacity)
    }

    /// The current gain, placement and share sent to the listener's room.
    fn params_of(&self, voice: &Voice, frame: &AudioFrame<'_>) -> VoiceParams {
        let (params, followed) = self.heard(voice, &frame.listener);
        let send_db = add_db(self.send_of(voice, &frame.rooms), followed.send_db);
        VoiceParams { send_db, ..params }
    }

    /// What its curves and blends make of `voice` now (M6 U4b), read from its emitter's parameters, then the
    /// frame's, then its start's: for one that follows none, what it holds (`Voice::holds`), with no lookup.
    fn followed(&self, voice: &Voice) -> Followed {
        if !voice.follows {
            return voice.holds;
        }
        let Some((_, plan)) = self.cues.get(&voice.cue) else { return voice.holds };
        let emitter = self.tracked(voice).map(|tracked| &tracked.emitter.parameters);
        plan.follow(&voice.blends, &Inputs { emitter, frame: &self.parameters, start: &voice.asked })
    }

    /// What `voice` should sound like now, sending nothing, and what its curves and blends made of it.
    fn heard(&self, voice: &Voice, listener: &Listener) -> (VoiceParams, Followed) {
        let followed = self.followed(voice);
        let position = self.position_of(voice);
        // The music bus carries the player's music volume itself, for the score's stems
        // ([`Self::follow_bus_gains`]), so a cue on it takes it there and not again here (M4 A8). The overall
        // volume is the master's (M6 U10).
        let volume_db = match voice.bus {
            Bus::Music => 0.0,
            bus => self.bus_volume_db[bus.index()],
        };
        // What the cue asks for, its pick and its curves together, never passes the loudest a cue may ask for.
        let asked_db = add_db(voice.gain_db, followed.gain_db).min(MAX_VOLUME_DB);
        let mut gain_db = add_db(add_db(asked_db, followed.tree_db), volume_db);
        let mut pan = 0.0;
        if let (Some(position), Some(attenuation)) = (position, voice.attenuation) {
            let (distance, side) = relative(listener, position);
            gain_db = add_db(gain_db, attenuation.gain_db(distance));
            // Inside the near radius the sound surrounds the listener, so it eases to the center.
            let inside = if attenuation.near > 0.0 { (distance / attenuation.near).min(1.0) } else { 1.0 };
            pan = side * inside;
        }
        // An emitter's share (M6 U7), a bed's fade at its edge.
        if let Some(tracked) = self.tracked(voice) {
            gain_db = add_db(gain_db, tracked.emitter.share_db());
        }
        if let HitstopResponse::Duck(db) = voice.hitstop
            && self.in_hitstop(voice)
        {
            gain_db = add_db(gain_db, db);
        }
        let pitch = voice.pitch * self.mix.now(BusId::category(voice.bus).index()).pitch * followed.pitch;
        let pitch = self.playable_pitch(voice, pitch);
        // Only a voice on an emitter is occluded (M6 U6): one flat or at a point has nothing measured for it. The
        // lower of its cutoff and the curves' wins (M6 U4b).
        let mut low_pass_hz = followed.low_pass_hz;
        if let (Some(curve), Some(tracked)) = (&self.occlusion, self.tracked(voice)) {
            let (occluded_db, occluded_hz) = occluded(curve, tracked.occlusion);
            gain_db = add_db(gain_db, occluded_db);
            low_pass_hz = low_pass_hz.min(occluded_hz);
        }
        (VoiceParams { gain_db, pan, pitch, low_pass_hz, ..VoiceParams::NEUTRAL }, followed)
    }
}

/// Each of `mix`'s buses as a new mixer has it: at its own volume, open and playing.
fn sent_of(mix: &Mix) -> Vec<SentBus> {
    mix.buses
        .iter()
        .map(|bus| SentBus {
            gain_db: bus.volume_db.max(SILENCE_DB),
            low_pass_hz: f32::INFINITY,
            paused: false,
            playing_out: 0.0,
        })
        .collect()
}

/// A share of full volume in decibels. Below [`SILENCE_DB`] the mixer's silent anyway, and it's finite
/// whatever it's given: see `VoiceParams`.
fn decibels_of(volume: f32) -> f32 {
    if volume > 0.0 { (20.0 * volume.log10()).clamp(SILENCE_DB, 0.0) } else { SILENCE_DB }
}

/// `seconds` as a duration, none for one that isn't a positive number.
fn seconds(seconds: f32) -> Duration {
    Duration::from_secs_f32(if seconds.is_finite() { seconds.max(0.0) } else { 0.0 })
}

/// Distance to `position` and how far to the listener's right it lies, -1 to 1.
fn relative(listener: &Listener, position: Vec3) -> (f32, f32) {
    let offset = position - listener.position;
    let distance = offset.length();
    if !distance.is_finite() {
        return (f32::INFINITY, 0.0);
    }
    let right = listener.forward.cross(listener.up).normalize_or_zero();
    if distance <= f32::EPSILON || right == Vec3::ZERO {
        return (distance, 0.0);
    }
    (distance, (offset.dot(right) / distance).clamp(-1.0, 1.0))
}

/// The silence floor represents zero amplitude. No boost can bring it back.
pub(crate) fn add_db(a: f32, b: f32) -> f32 {
    if a > SILENCE_DB && b > SILENCE_DB { (a + b).max(SILENCE_DB) } else { SILENCE_DB }
}

fn gain_moved(now: f32, sent: f32) -> bool {
    (now - sent).abs() > GAIN_STEP_DB || (now <= SILENCE_DB) != (sent <= SILENCE_DB)
}

fn moved(now: VoiceParams, sent: VoiceParams) -> bool {
    gain_moved(now.gain_db, sent.gain_db)
        || (now.pan - sent.pan).abs() > PAN_STEP
        || (now.pitch - sent.pitch).abs() > PITCH_STEP
        || gain_moved(now.send_db, sent.send_db)
        || low_pass_moved(now.low_pass_hz, sent.low_pass_hz)
}

/// Whether a voice's low-pass has moved far enough to tell the mixer (M6 U6): by [`LOW_PASS_STEP`] of an octave,
/// or between open and a cutoff.
fn low_pass_moved(now: f32, sent: f32) -> bool {
    match (now.is_finite(), sent.is_finite()) {
        (true, true) => (now / sent).log2().abs() > LOW_PASS_STEP,
        (finite_now, finite_sent) => finite_now != finite_sent,
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::cue::{
        AttenuationCurve, BlendNode, BlendPoint, CueCurve, CueNode, CurvePoint, CurveTarget, Limit,
    };

    use super::*;
    use crate::mock::{MockBackend, MockCall};

    const FRAME: f32 = 1.0 / 60.0;
    const SOUND_A: AssetId = AssetId::from_text("4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c");
    const SOUND_B: AssetId = AssetId::from_text("0e1f2a3b-4c5d-4e6f-8a9b-0c1d2e3f4a5b");
    const CUE: AssetId = AssetId::from_text("11111111-2222-4333-8444-555555555555");
    const ACTOR: EmitterId = EmitterId(7);

    fn decoded() -> DecodedSound {
        DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.5; 480] }
    }

    fn plain_cue() -> Cue {
        Cue {
            play: CueNode::one_of(vec![SOUND_A]),
            volume_db: [0.0, 0.0],
            pitch: [1.0, 1.0],
            attenuation: None,
            bus: Bus::Sfx,
            hitstop: HitstopResponse::Ignore,
            ..Cue::default()
        }
    }

    fn placed_cue() -> Cue {
        Cue {
            attenuation: Some(Attenuation { near: 1.0, far: 21.0, curve: AttenuationCurve::Linear }),
            ..plain_cue()
        }
    }

    fn system_with(cue: Cue) -> AudioSystem<MockBackend> {
        let mut system = AudioSystem::new(MockBackend::new());
        system.add_sound(SOUND_A, &decoded());
        system.add_sound(SOUND_B, &decoded());
        system.add_cue(CUE, cue);
        system.backend_mut().take_calls();
        system
    }

    /// A frame at normal speed, with a listener at the origin facing -Z.
    fn frame<'a>(emitters: &'a [Emitter], cues: &'a [CueRequest]) -> AudioFrame<'a> {
        AudioFrame { emitters, cues, ..AudioFrame::new(FRAME, Listener::default()) }
    }

    /// The game's mix, as shipped.
    fn shipped() -> Mix {
        Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap()
    }

    fn music_bus() -> BusId {
        BusId::category(Bus::Music)
    }

    fn play(target: CueTarget) -> [CueRequest; 1] {
        [CueRequest::new(CUE, target)]
    }

    fn actor_at(position: Vec3) -> Emitter {
        Emitter::new(ACTOR, position, false)
    }

    /// The parameters of the first voice started since the last `take_calls`.
    fn started(system: &mut AudioSystem<MockBackend>) -> VoiceParams {
        system
            .backend_mut()
            .take_calls()
            .into_iter()
            .find_map(|call| match call {
                MockCall::StartVoice { params, .. } => Some(params),
                _ => None,
            })
            .expect("a voice started")
    }

    /// M6 U8a: a streamed sound is added as its cooked file, which the mock records, and a cue plays it as any
    /// other, its length known from the cook and nothing decoded.
    #[test]
    fn a_streamed_sound_plays_as_any_other() {
        let mut system = AudioSystem::new(MockBackend::new());
        let sound =
            Sound { sample_rate: 48_000, channels: 2, frames: 96_000, vorbis: Vec::new(), mouth: None };
        system.add_streamed_sound(SOUND_A, Arc::new(sound));
        assert_eq!(system.backend_mut().take_calls(), [MockCall::AddStreamedSound(SOUND_A)]);
        assert_eq!(system.lengths[&SOUND_A], 2.0);
        system.add_cue(CUE, plain_cue());
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        assert_eq!(started(&mut system), VoiceParams::NEUTRAL);
        assert_eq!((system.stats().voices, system.stats().decoded_bytes), (1, 0));
    }

    #[test]
    fn a_streamed_cue_and_its_playhead_share_the_combined_pitch_limit() {
        let mut system = AudioSystem::new(MockBackend::new());
        let mut mix = shipped();
        mix.snapshots[0].buses[0].pitch = Some(4.0);
        mix.snapshots[0].attack = 0.0;
        system.set_mix(&mix).unwrap();
        let sound =
            Sound { sample_rate: 48_000, channels: 2, frames: 960_000, vorbis: Vec::new(), mouth: None };
        system.add_streamed_sound(SOUND_A, Arc::new(sound));
        system.add_cue(
            CUE,
            Cue {
                pitch: [8.0; 2],
                curves: vec![wet_curve(CurveTarget::Pitch, vec![point(0.0, 8.0)])],
                ..plain_cue()
            },
        );
        let mut rng = CueRng::new(1);
        let cues = play(CueTarget::Flat);
        let first = AudioFrame { world_time_scale: 0.2, ..frame(&[], &cues) };
        system.update(&first, &mut rng);
        assert_eq!(started(&mut system).pitch, 63.0);
        system.update(&AudioFrame { cues: &[], ..first }, &mut rng);
        assert!((system.voices[0].seconds - f64::from(FRAME) * 63.0).abs() < 1e-6);
    }

    #[test]
    fn a_flat_cue_plays_as_authored() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        assert_eq!(started(&mut system), VoiceParams::NEUTRAL);
        assert_eq!(system.stats().cues_played, 1);
        assert_eq!(system.stats().voices, 1);
    }

    #[test]
    fn the_seed_pins_every_pick() {
        let cue = Cue {
            play: CueNode::one_of(vec![SOUND_A, SOUND_B]),
            volume_db: [-6.0, 0.0],
            pitch: [0.8, 1.2],
            ..plain_cue()
        };
        let picks = |seed| {
            let mut system = system_with(cue.clone());
            let mut rng = CueRng::new(seed);
            let mut seen = Vec::new();
            for _ in 0..8 {
                system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
                seen.extend(system.backend_mut().take_calls().into_iter().filter_map(|call| match call {
                    MockCall::StartVoice { sound, params, .. } => Some((sound, params.gain_db, params.pitch)),
                    _ => None,
                }));
            }
            seen
        };
        let first = picks(3);
        assert_eq!(first.len(), 8);
        assert_eq!(first, picks(3), "one seed, one sequence");
        assert_ne!(first, picks(4));
        assert!(first.iter().any(|pick| pick.0 == SOUND_A) && first.iter().any(|pick| pick.0 == SOUND_B));
        for (_, gain, pitch) in &first {
            assert!((-6.0..=0.0).contains(gain), "{gain}");
            assert!((0.8..=1.2).contains(pitch), "{pitch}");
        }
    }

    #[test]
    fn a_placed_cue_fades_with_distance() {
        // near 1, far 21, linear in decibels: at 11 m, halfway, -30 dB.
        let rows =
            [(0.5, 0.0), (1.0, 0.0), (11.0, SILENCE_DB * 0.5), (21.0, SILENCE_DB), (500.0, SILENCE_DB)];
        for (meters, gain) in rows {
            let mut system = system_with(placed_cue());
            let mut rng = CueRng::new(1);
            let at = Vec3::new(0.0, 0.0, -meters);
            system.update(&frame(&[], &play(CueTarget::At(at))), &mut rng);
            let params = started(&mut system);
            assert!((params.gain_db - gain).abs() < 1e-3, "{meters} m: {params:?}");
            assert_eq!(params.pan, 0.0, "straight ahead");
        }
    }

    #[test]
    fn the_listeners_right_is_the_pan_whichever_way_it_faces() {
        let mut rng = CueRng::new(1);
        let start = |listener: Listener, position: Vec3, rng: &mut CueRng| {
            let mut system = system_with(placed_cue());
            let cues = play(CueTarget::At(position));
            system.update(&AudioFrame { listener, ..frame(&[], &cues) }, rng);
            started(&mut system).pan
        };
        let facing_away = Listener::default();
        assert!((start(facing_away, Vec3::new(5.0, 0.0, 0.0), &mut rng) - 1.0).abs() < 1e-5);
        assert!((start(facing_away, Vec3::new(-5.0, 0.0, 0.0), &mut rng) + 1.0).abs() < 1e-5);
        // Turned round, what was right is left.
        let facing_back = Listener { forward: Vec3::Z, ..facing_away };
        assert!((start(facing_back, Vec3::new(5.0, 0.0, 0.0), &mut rng) + 1.0).abs() < 1e-5);
        // Moved beyond the sound, it is on the other side.
        let moved_past = Listener { position: Vec3::new(10.0, 0.0, 0.0), ..facing_away };
        assert!((start(moved_past, Vec3::new(5.0, 0.0, 0.0), &mut rng) + 1.0).abs() < 1e-5);
        // Within the near radius it eases to the center; on top of the listener it is centered.
        let close = start(facing_away, Vec3::new(0.5, 0.0, 0.0), &mut rng);
        assert!((close - 0.5).abs() < 1e-5, "{close}");
        assert_eq!(start(facing_away, Vec3::ZERO, &mut rng), 0.0);
    }

    #[test]
    fn the_players_volume_reaches_a_voice_playing_and_one_to_come() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        assert_eq!(started(&mut system).gain_db, 0.0);
        // The master's last gain (M6 U10), once: no voice and no bus moves for it.
        system.set_volume(0.5);
        system.set_volume(0.5);
        let calls = system.backend_mut().take_calls();
        let [MockCall::SetOutputVolume(volume_db)] = calls[..] else { panic!("{calls:?}") };
        assert!((volume_db + 6.02).abs() < 0.01, "{volume_db}");
        system.update(&frame(&[], &[]), &mut rng);
        assert_eq!(system.backend_mut().take_calls(), []);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        assert_eq!(started(&mut system).gain_db, 0.0);
        // Off is silent, and nothing a setting says can reach the mixer as a bad number.
        for volume in [0.0, -1.0, f32::NAN] {
            system.set_volume(volume);
            assert_eq!(system.volume_db, SILENCE_DB, "{volume}");
        }
        system.set_volume(3.0);
        assert_eq!(system.volume_db, 0.0);
        let calls = system.backend_mut().take_calls();
        assert_eq!(calls, [MockCall::SetOutputVolume(SILENCE_DB), MockCall::SetOutputVolume(0.0)]);
    }

    /// An emitter's share (M6 U7, a bed's at its edge) is its gain in decibels, from 0 at a whole share down to
    /// silence at none; a share that isn't a number takes nothing away, and one past 1 adds nothing.
    #[test]
    fn an_emitters_share_is_its_gain_down() {
        let at = |share: f32| Emitter { share, ..Emitter::new(EmitterId(1), Vec3::ZERO, false) }.share_db();
        assert_eq!(at(1.0), 0.0);
        assert!((at(0.5) + 6.0206).abs() < 1e-3, "{}", at(0.5));
        assert_eq!(at(0.0), SILENCE_DB);
        assert_eq!(at(-1.0), SILENCE_DB);
        assert_eq!(at(f32::NAN), 0.0);
        assert_eq!(at(4.0), 0.0);
    }

    #[test]
    fn each_kinds_volume_reaches_its_buses_on_top_of_every_sounds() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        assert_eq!(started(&mut system).gain_db, 0.0);
        // The voices' and the music's leave an effect alone.
        system.set_volumes(Volumes { voice: 0.1, music: 0.1, ..Volumes::FULL });
        system.update(&frame(&[], &[]), &mut rng);
        let calls = system.backend_mut().take_calls();
        let [MockCall::SetBusGain { bus, gain_db, .. }] = calls[..] else { panic!("{calls:?}") };
        assert_eq!(bus, music_bus());
        assert!((gain_db + 20.0).abs() < 0.01, "{gain_db}");
        // The effects' is on the voice, every sound's on the master after it (M6 U10).
        system.set_volumes(Volumes { all: 0.5, effects: 0.5, ..Volumes::FULL });
        system.update(&frame(&[], &[]), &mut rng);
        let calls = system.backend_mut().take_calls();
        let [
            MockCall::SetOutputVolume(all_db),
            MockCall::SetVoice { params, .. },
            MockCall::SetBusGain { bus, gain_db, .. },
        ] = calls[..]
        else {
            panic!("{calls:?}")
        };
        assert!((all_db + 6.02).abs() < 0.01, "{all_db}");
        assert_eq!(bus, music_bus());
        assert!((params.gain_db + 6.02).abs() < 0.01, "{params:?}");
        assert_eq!(gain_db, 0.0, "the music back at full, under every sound's on the master");
        assert_eq!(Volumes::default(), Volumes::FULL);
    }

    #[test]
    fn mono_reaches_the_mixer() {
        let mut system = system_with(plain_cue());
        system.set_mono(true);
        system.set_mono(false);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::SetMono(true), MockCall::SetMono(false)]);
    }

    #[test]
    fn a_voice_follows_its_emitter() {
        let mut system = system_with(placed_cue());
        let mut rng = CueRng::new(1);
        let near = [actor_at(Vec3::new(0.0, 0.0, -1.0))];
        system.update(&frame(&near, &play(CueTarget::On(ACTOR))), &mut rng);
        assert_eq!(started(&mut system).gain_db, 0.0);
        let far = [actor_at(Vec3::new(0.0, 0.0, -11.0))];
        system.update(&frame(&far, &[]), &mut rng);
        let calls = system.backend_mut().take_calls();
        let [MockCall::SetVoice { params, .. }] = calls[..] else { panic!("{calls:?}") };
        assert!((params.gain_db - SILENCE_DB * 0.5).abs() < 1e-3, "{params:?}");
        // A frame in which nothing moved sends nothing.
        system.update(&frame(&far, &[]), &mut rng);
        assert_eq!(system.backend().calls(), &[]);
    }

    #[test]
    fn an_emitter_gone_leaves_its_voices_ringing_where_it_stood() {
        let mut system = system_with(placed_cue());
        let mut rng = CueRng::new(1);
        let there = [actor_at(Vec3::new(0.0, 0.0, -11.0))];
        system.update(&frame(&there, &play(CueTarget::On(ACTOR))), &mut rng);
        system.backend_mut().take_calls();
        system.update(&frame(&[], &[]), &mut rng);
        assert_eq!(system.backend().calls(), &[], "no change of place or gain");
        assert_eq!(system.stats().voices, 1);
        // Played out, it is forgotten: a new cue on it has no emitter to follow.
        system.backend_mut().finish(VoiceSlot(0));
        system.update(&frame(&[], &[]), &mut rng);
        system.update(&frame(&[], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_eq!(system.stats().voices, 0);
        assert_eq!(system.stats().dropped_unknown, 1);
    }

    fn emitter_set(start: u32) -> Vec<Emitter> {
        (start..start + MAX_EMITTERS as u32).map(|id| Emitter::new(EmitterId(id), Vec3::X, false)).collect()
    }

    #[test]
    fn replacement_emitters_can_play_on_their_first_frame_at_capacity() {
        for overlap in [0, 32] {
            let mut system = system_with(plain_cue());
            let mut rng = CueRng::new(1);
            system.update(&frame(&emitter_set(0), &[]), &mut rng);
            let replacement = emitter_set(MAX_EMITTERS as u32 - overlap);
            system
                .update(&frame(&replacement, &play(CueTarget::On(replacement.last().unwrap().id))), &mut rng);
            assert_eq!((system.stats().cues_played, system.stats().dropped_unknown), (1, 0));
            assert_eq!(system.emitters.len(), MAX_EMITTERS);
        }
    }

    #[test]
    fn ringing_emitters_keep_their_slots_until_the_voice_can_be_reaped() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        let old = emitter_set(0);
        system.update(&frame(&old, &play(CueTarget::On(old[0].id))), &mut rng);
        let replacement = emitter_set(MAX_EMITTERS as u32);
        system.update(&frame(&replacement, &[]), &mut rng);
        assert!(system.emitters.iter().any(|tracked| tracked.emitter.id == old[0].id));
        assert!(!system.emitters.iter().any(|tracked| tracked.emitter.id == replacement.last().unwrap().id));
        system.backend_mut().finish(VoiceSlot(0));
        system.backend_mut().set_state(DeviceState::Suspended);
        system.update(&frame(&replacement, &[]), &mut rng);
        assert!(system.emitters.iter().any(|tracked| tracked.emitter.id == old[0].id));
        system.backend_mut().set_state(DeviceState::Running);
        system.update(&frame(&replacement, &play(CueTarget::On(replacement.last().unwrap().id))), &mut rng);
        assert_eq!((system.stats().cues_played, system.stats().dropped_unknown), (2, 0));
        assert!(!system.emitters.iter().any(|tracked| tracked.emitter.id == old[0].id));
    }

    #[test]
    fn repeated_emitter_reports_keep_the_last_state_even_at_capacity() {
        let mut system = system_with(placed_cue());
        let mut rng = CueRng::new(1);
        let mut emitters = emitter_set(0);
        let last = Emitter { position: Vec3::NEG_X, hitstop: true, ..emitters[0] };
        emitters.push(last);
        system.update(&frame(&emitters, &play(CueTarget::On(last.id))), &mut rng);
        assert_eq!(started(&mut system).pan, -1.0);
        assert_eq!(
            system.emitters.iter().find(|tracked| tracked.emitter.id == last.id).unwrap().emitter,
            last
        );
    }

    #[test]
    fn excess_emitters_are_admitted_in_frame_order() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        let mut emitters = emitter_set(0);
        emitters.push(Emitter { id: EmitterId(1000), ..emitters[0] });
        system.update(&frame(&emitters, &play(CueTarget::On(EmitterId(1000)))), &mut rng);
        assert_eq!(system.stats().dropped_unknown, 1);
        assert_eq!(system.emitters.len(), MAX_EMITTERS);
    }

    #[test]
    fn a_time_scale_below_one_dips_the_world_but_not_the_interface() {
        // The shipped mix's `slow_motion`: v0.2.0's numbers.
        let (floor_scale, floor_low_pass_hz, floor_pitch) = (0.2, 900.0, 0.75);
        let mut system = system_with(plain_cue());
        system.set_mix(&shipped()).unwrap();
        let ui = AssetId::from_text("22222222-2222-4333-8444-555555555555");
        system.add_cue(ui, Cue { bus: Bus::Ui, ..plain_cue() });
        let mut rng = CueRng::new(1);
        let both = [CueRequest::new(CUE, CueTarget::Flat), CueRequest::new(ui, CueTarget::Flat)];
        system.update(&frame(&[], &both), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(!calls.iter().any(|call| matches!(call, MockCall::SetBus { .. })), "{calls:?}");

        let slow = AudioFrame { world_time_scale: floor_scale, ..frame(&[], &[]) };
        for _ in 0..600 {
            system.update(&slow, &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        let last_of_bus = |bus: Bus| {
            calls.iter().rev().find_map(|call| match *call {
                MockCall::SetBus { bus: seen, params } if seen == BusId::category(bus) => Some(params),
                _ => None,
            })
        };
        let low_pass = last_of_bus(Bus::Sfx).expect("the world's bus dips").low_pass_hz;
        assert!((low_pass - floor_low_pass_hz).abs() < 1.0, "{low_pass}");
        assert_eq!(last_of_bus(Bus::Ambience).map(|params| params.low_pass_hz), Some(low_pass));
        assert_eq!(last_of_bus(Bus::Ui), None, "the interface stays as it is");

        let last_of_voice = |slot: VoiceSlot| {
            calls.iter().rev().find_map(|call| match *call {
                MockCall::SetVoice { slot: seen, params } if seen == slot => Some(params),
                _ => None,
            })
        };
        let world = last_of_voice(VoiceSlot(0)).expect("the world's voice bends");
        assert!((world.pitch - floor_pitch).abs() < 2e-3, "{world:?}");
        assert_eq!(last_of_voice(VoiceSlot(1)), None, "the interface's doesn't");

        // A voice started in the dip starts dipped.
        let cues = play(CueTarget::Flat);
        system.update(&AudioFrame { cues: &cues, ..slow }, &mut rng);
        assert!((started(&mut system).pitch - floor_pitch).abs() < 2e-3);

        // Back at speed, everything comes all the way back.
        for _ in 0..600 {
            system.update(&frame(&[], &[]), &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        let open = MockCall::SetBus { bus: BusId::category(Bus::Sfx), params: BusParams::OPEN };
        assert!(calls.contains(&open), "{calls:?}");
    }

    /// M6 U12b: slow motion let go, the world's voices are sent their own pitch exactly, however little of the
    /// bend was left when it went: never left a little flat, as once the last of a release moved by less than
    /// [`PITCH_STEP`]. The first plays through the dip; the second starts late in the release, within a step of its
    /// own pitch, so it never moves a step before the bend goes and only its start says it was bent.
    #[test]
    fn a_bends_end_is_sent_exactly() {
        let mut system = system_with(plain_cue());
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        let slow = AudioFrame { world_time_scale: 0.2, ..frame(&[], &[]) };
        for _ in 0..60 {
            system.update(&slow, &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        let bent = |call: &MockCall| matches!(call, MockCall::SetVoice { params, .. } if params.pitch < 0.76);
        assert!(calls.iter().any(bent), "the dip bends the first: {calls:?}");
        for _ in 0..88 {
            system.update(&frame(&[], &[]), &mut rng);
        }
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        let late = started(&mut system).pitch;
        assert!(late < 1.0 && 1.0 - late < PITCH_STEP, "within a step of its own: {late}");
        for _ in 0..600 {
            system.update(&frame(&[], &[]), &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        for slot in [VoiceSlot(0), VoiceSlot(1)] {
            let last = calls.iter().rev().find_map(|call| match *call {
                MockCall::SetVoice { slot: seen, params } if seen == slot => Some(params.pitch),
                _ => None,
            });
            assert_eq!(last, Some(1.0), "{slot:?}: {calls:?}");
        }
    }

    #[test]
    fn a_removed_bus_reads_as_neutral() {
        let mut system = system_with(plain_cue());
        let mut mix = Mix::plain();
        let mut child = mix.buses[0].clone();
        child.name = "sfx/hits".to_owned();
        let index = mix.buses.len();
        mix.buses.push(child);
        system.set_mix(&mix).unwrap();
        assert_eq!(system.bus_bend(index), system.bus_bend(0));
        system.set_mix(&Mix::plain()).unwrap();
        assert_eq!(system.bus_bend(index), (f32::INFINITY, 1.0));
        assert_eq!(system.bus_bend(0), (f32::INFINITY, 1.0));
    }

    /// M6 U2: a mix that doesn't check changes nothing, and one that does ends what played on the last.
    #[test]
    fn a_mix_is_checked_before_it_replaces_the_last() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        system.backend_mut().take_calls();
        let mut bad = shipped();
        bad.buses[0].volume_db = f32::NAN;
        assert!(system.set_mix(&bad).is_err());
        assert_eq!(system.backend_mut().take_calls(), []);
        system.set_mix(&shipped()).unwrap();
        let buses = shipped().buses.len();
        assert_eq!(
            system.backend_mut().take_calls(),
            [MockCall::SetMix { buses }, MockCall::StopVoice { slot: VoiceSlot(0), fade: STOP_FADE }]
        );
        system.set_output_profile(OutputProfile::Portable);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::SetOutputProfile(OutputProfile::Portable)]);
    }

    /// A mix the backend has no room for is refused whole (M6 U2, fixed after its review): what plays goes on, and
    /// the system keeps playing the last mix's snapshots on the last mix's buses.
    #[test]
    fn a_mix_the_backend_refuses_leaves_the_last_playing() {
        let mut system = system_with(plain_cue());
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        system.backend_mut().take_calls();
        let mut unpaused = shipped();
        unpaused.snapshots.retain(|snapshot| snapshot.name != "pause");
        system.backend_mut().refuse_mixes(true);
        assert!(matches!(system.set_mix(&unpaused), Err(SetMixError::Refused(MixRefused))));
        let buses = unpaused.buses.len();
        assert_eq!(system.backend_mut().take_calls(), [MockCall::SetMix { buses }], "nothing stopped");
        let paused = [PAUSE_SNAPSHOT];
        system.update(&AudioFrame { snapshots: &paused, ..frame(&[], &[]) }, &mut rng);
        let calls = system.backend_mut().take_calls();
        let sfx = MockCall::PauseBus {
            bus: BusId::category(Bus::Sfx),
            paused: true,
            fade: Duration::from_secs_f32(0.05),
        };
        assert!(calls.contains(&sfx), "the last mix's pause, on its buses: {calls:?}");
        assert!(!calls.iter().any(|call| matches!(call, MockCall::StopVoice { .. })), "{calls:?}");
        assert_eq!(system.stats().voices, 1, "the voice plays on");
    }

    /// M6 U2: the shipped `pause` holds the world's buses and the voices', fading as it says, and lets them go on;
    /// a voice on a held bus keeps its playhead where it is.
    #[test]
    fn the_pause_snapshot_holds_the_world_and_lets_it_go() {
        let mut system = speaker(1.0);
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        say(&mut system, greet(1, false), &mut rng);
        system.backend_mut().take_calls();
        let paused = [PAUSE_SNAPSHOT];
        system
            .update(&AudioFrame { snapshots: &paused, speech: greet(1, false), ..frame(&[], &[]) }, &mut rng);
        let calls = system.backend_mut().take_calls();
        let pauses: Vec<_> = calls
            .iter()
            .filter_map(|call| match *call {
                MockCall::PauseBus { bus, paused, fade } => Some((bus, paused, fade)),
                _ => None,
            })
            .collect();
        let attack = Duration::from_secs_f32(0.05);
        let world = [Bus::Sfx, Bus::Ambience, Bus::Voice].map(|bus| (BusId::category(bus), true, attack));
        assert_eq!(pauses, world, "{calls:?}");
        let held = seconds(&system).unwrap();
        for _ in 0..10 {
            system.update(
                &AudioFrame { snapshots: &paused, speech: greet(1, false), ..frame(&[], &[]) },
                &mut rng,
            );
        }
        // It plays on through the pause's fade out, as kira plays a pausing track, and then waits with its bus.
        let waited = seconds(&system).unwrap() - held;
        assert!((waited - 0.05).abs() < 1e-5, "the line played {waited} s into its pause");
        assert!(!system.backend().calls().iter().any(|call| matches!(call, MockCall::PauseBus { .. })));
        // The music goes down and darkens rather than stopping.
        let music = system.backend().calls().iter().rev().find_map(|call| match *call {
            MockCall::SetBus { bus, params } if bus == music_bus() => Some(params.low_pass_hz),
            _ => None,
        });
        assert!(music.is_some_and(|hz| hz < 2_500.0), "{music:?}");
        system.backend_mut().take_calls();
        say(&mut system, greet(1, false), &mut rng);
        let release = Duration::from_secs_f32(0.2);
        let resumed = system.backend_mut().take_calls();
        for bus in [Bus::Sfx, Bus::Ambience, Bus::Voice] {
            let call = MockCall::PauseBus { bus: BusId::category(bus), paused: false, fade: release };
            assert!(resumed.contains(&call), "{resumed:?}");
        }
        say(&mut system, greet(1, false), &mut rng);
        assert!(seconds(&system).unwrap() > held);
    }

    /// M6 U2: a ducking rule takes its buses down while a line's mouth is open, by how open, and lets them back up
    /// in a gap; a voice with no mouth curve ducks them all the way while it plays.
    #[test]
    fn a_line_ducks_the_music_by_its_mouth_and_lets_it_up_in_a_gap() {
        // A line of 0.5 s spoken, 0.5 s silent, 0.5 s spoken.
        let rate = 48_000;
        let samples: Vec<f32> = (0..rate * 3 / 2)
            .map(|frame| {
                let spoken = !(rate / 2..rate).contains(&frame);
                if spoken { 0.5 * (frame as f32 * 0.05).sin() } else { 0.0 }
            })
            .collect();
        let sound = DecodedSound { sample_rate: rate as u32, channels: 1, samples };
        let mouth = MouthCurve::analyze(&sound);
        let mut system = speaker(1.0);
        system.set_mix(&shipped()).unwrap();
        system.add_mouth(SOUND_A, mouth);
        let mut rng = CueRng::new(1);
        let mut music_gain = 0.0;
        let mut gains = Vec::new();
        for _ in 0..80 {
            say(&mut system, greet(1, false), &mut rng);
            for call in system.backend_mut().take_calls() {
                if let MockCall::SetBusGain { bus, gain_db, .. } = call
                    && bus == music_bus()
                {
                    music_gain = gain_db;
                }
            }
            gains.push(music_gain);
        }
        // Down by the rule's 9 dB while it speaks, back up in the gap, and down again.
        let at = |seconds: f32| gains[(seconds * 60.0) as usize];
        assert!((at(0.4) + 9.0).abs() < 0.2, "{gains:?}");
        assert!(at(0.9) > -0.5, "{gains:?}");
        assert!((at(1.3) + 9.0).abs() < 0.2, "{gains:?}");
        // Removing the curve while a voice plays makes its presence enough, even in the silent gap.
        let mut system = speaker(1.0);
        system.set_mix(&shipped()).unwrap();
        system.add_mouth(SOUND_A, MouthCurve::analyze(&sound));
        for _ in 0..40 {
            say(&mut system, greet(1, false), &mut rng);
        }
        system.clear_mouth(SOUND_A);
        assert!(system.mouth(SOUND_A).is_none());
        for _ in 0..16 {
            say(&mut system, greet(1, false), &mut rng);
        }
        let last = system.backend().calls().iter().rev().find_map(|call| match *call {
            MockCall::SetBusGain { bus, gain_db, .. } if bus == music_bus() => Some(gain_db),
            _ => None,
        });
        assert!(last.is_some_and(|gain| (gain + 9.0).abs() < 0.1), "{last:?}");
    }

    #[test]
    fn hitstop_ducks_or_freezes_only_its_own_actors_voices() {
        let duck = AssetId::from_text("33333333-2222-4333-8444-555555555555");
        let freeze = AssetId::from_text("44444444-2222-4333-8444-555555555555");
        let mut system = system_with(plain_cue());
        system.add_cue(duck, Cue { hitstop: HitstopResponse::Duck(-12.0), ..plain_cue() });
        system.add_cue(freeze, Cue { hitstop: HitstopResponse::Freeze, ..plain_cue() });
        let mut rng = CueRng::new(1);
        let other = EmitterId(8);
        let at = Vec3::ZERO;
        let calm = [actor_at(at), Emitter::new(other, at, false)];
        let cues = [
            CueRequest::new(CUE, CueTarget::On(ACTOR)),    // slot 0: plays on
            CueRequest::new(duck, CueTarget::On(ACTOR)),   // slot 1: ducks
            CueRequest::new(freeze, CueTarget::On(ACTOR)), // slot 2: freezes
            CueRequest::new(freeze, CueTarget::On(other)), // slot 3: not in hitstop
            CueRequest::new(freeze, CueTarget::Flat),      // slot 4: on no actor
        ];
        system.update(&frame(&calm, &cues), &mut rng);
        assert_eq!(system.stats().voices, 5);
        system.backend_mut().take_calls();

        let stopped = [Emitter { hitstop: true, ..calm[0] }, calm[1]];
        system.update(&frame(&stopped, &[]), &mut rng);
        assert_eq!(
            system.backend_mut().take_calls(),
            [
                MockCall::SetVoice {
                    slot: VoiceSlot(1),
                    params: VoiceParams { gain_db: -12.0, ..VoiceParams::NEUTRAL }
                },
                MockCall::FreezeVoice { slot: VoiceSlot(2), frozen: true },
            ]
        );
        // Nothing more while it lasts.
        system.update(&frame(&stopped, &[]), &mut rng);
        assert_eq!(system.backend().calls(), &[]);

        // A cue that fires during the hitstop starts as its response says.
        let fired =
            [CueRequest::new(duck, CueTarget::On(ACTOR)), CueRequest::new(freeze, CueTarget::On(ACTOR))];
        system.update(&frame(&stopped, &fired), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(matches!(
            calls[0],
            MockCall::StartVoice { params: VoiceParams { gain_db: -12.0, .. }, frozen: false, .. }
        ));
        assert!(matches!(calls[1], MockCall::StartVoice { frozen: true, .. }));

        // The hitstop ends: every voice comes back as it was.
        system.update(&frame(&calm, &[]), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(calls.contains(&MockCall::FreezeVoice { slot: VoiceSlot(2), frozen: false }), "{calls:?}");
        assert!(calls.contains(&MockCall::SetVoice { slot: VoiceSlot(1), params: VoiceParams::NEUTRAL }));
    }

    #[test]
    fn a_frozen_voice_thaws_when_its_actor_is_gone() {
        let mut system = system_with(Cue { hitstop: HitstopResponse::Freeze, ..plain_cue() });
        let mut rng = CueRng::new(1);
        let stopped = [Emitter { hitstop: true, ..actor_at(Vec3::ZERO) }];
        system.update(&frame(&stopped, &play(CueTarget::On(ACTOR))), &mut rng);
        system.backend_mut().take_calls();
        system.update(&frame(&[], &[]), &mut rng);
        assert_eq!(
            system.backend_mut().take_calls(),
            [MockCall::FreezeVoice { slot: VoiceSlot(0), frozen: false }]
        );
    }

    /// A fight starts over, and what the last one left ringing goes. Nothing brings it back: a frozen
    /// voice told to thaw would resume, and cancel its stop.
    #[test]
    fn stopping_voices_ends_them_for_good_and_new_cues_play() {
        let freeze = AssetId::from_text("44444444-2222-4333-8444-555555555555");
        let mut system = system_with(placed_cue());
        system.add_cue(freeze, Cue { hitstop: HitstopResponse::Freeze, ..placed_cue() });
        let mut rng = CueRng::new(1);
        let stopped = [Emitter { hitstop: true, ..actor_at(Vec3::new(0.0, 0.0, -1.0)) }];
        let frozen_too =
            [CueRequest::new(CUE, CueTarget::On(ACTOR)), CueRequest::new(freeze, CueTarget::On(ACTOR))];
        system.update(&frame(&stopped, &frozen_too), &mut rng);
        assert_eq!(system.stats().voices, 2);
        system.backend_mut().take_calls();

        system.stop_voices();
        assert_eq!(
            system.backend_mut().take_calls(),
            [
                MockCall::StopVoice { slot: VoiceSlot(0), fade: STOP_FADE },
                MockCall::StopVoice { slot: VoiceSlot(1), fade: STOP_FADE }
            ]
        );
        system.stop_voices();
        assert_eq!(system.backend().calls(), &[], "told once");

        // The actor thaws and moves far away, and a cue of the new fight plays in the same frame.
        let thawed = [actor_at(Vec3::new(0.0, 0.0, -11.0))];
        system.update(&frame(&thawed, &play(CueTarget::Flat)), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(matches!(calls[..], [MockCall::StartVoice { slot: VoiceSlot(2), .. }]), "{calls:?}");
        assert_eq!(system.stats().voices, 3, "they hold their slots until they've ended");

        system.backend_mut().finish(VoiceSlot(0));
        system.backend_mut().finish(VoiceSlot(1));
        system.update(&frame(&thawed, &[]), &mut rng);
        assert_eq!(system.stats().voices, 1);
        assert_eq!(system.stats().cues_played, 3);
    }

    #[test]
    fn slots_come_back_when_voices_finish_and_excess_cues_are_counted() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        for _ in 0..MAX_VOICES {
            system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        }
        assert_eq!(system.stats().voices as usize, MAX_VOICES);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        assert_eq!((system.stats().voices as usize, system.stats().dropped_voice_limit), (MAX_VOICES, 1));
        system.backend_mut().finish(VoiceSlot(3));
        system.backend_mut().take_calls();
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(matches!(calls[..], [MockCall::StartVoice { slot: VoiceSlot(3), .. }]), "{calls:?}");
        assert_eq!(system.stats().dropped_voice_limit, 1);
    }

    #[test]
    fn what_nobody_added_is_counted_not_fatal() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        let missing = AssetId::from_text("99999999-2222-4333-8444-555555555555");
        system.update(&frame(&[], &[CueRequest::new(missing, CueTarget::Flat)]), &mut rng);
        assert_eq!(system.stats().dropped_unknown, 1);
        // A cue naming a sound that never loaded, and an emitter nobody reported.
        system.add_cue(missing, Cue { play: CueNode::one_of(vec![missing]), ..plain_cue() });
        system.update(&frame(&[], &[CueRequest::new(missing, CueTarget::Flat)]), &mut rng);
        assert_eq!(system.stats().dropped_unknown, 2);
        system.update(&frame(&[], &play(CueTarget::On(EmitterId(99)))), &mut rng);
        assert_eq!(system.stats().dropped_unknown, 3);
        assert_eq!(system.stats().voices, 0);
        // Failing to start kept the slot.
        for _ in 0..MAX_VOICES {
            system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        }
        assert_eq!(system.stats().voices as usize, MAX_VOICES);
    }

    #[test]
    fn a_session_restart_reaches_a_running_mixer_once() {
        let mut system = system_with(plain_cue());
        system.set_audio_session(false, true);
        system.set_audio_session(false, false);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::Resume]);
        system.set_audio_session(true, false);
        system.set_audio_session(false, true);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::Suspend, MockCall::Resume]);
        system.set_background(true);
        system.set_audio_session(false, true);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::Suspend]);
    }

    #[test]
    fn background_and_interruptions_suspend_once_and_resume_when_both_end() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        system.set_background(true);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::Suspend]);
        system.set_background(true);
        system.set_interrupted(true);
        assert_eq!(system.backend().calls(), &[], "already suspended");
        // A call ends while the app is still in the background.
        system.set_interrupted(false);
        assert_eq!(system.backend().calls(), &[]);
        system.set_background(false);
        assert_eq!(system.backend_mut().take_calls(), [MockCall::Resume]);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        assert_eq!(system.stats().cues_played, 1);
    }

    /// `CpalOutput`'s worker stops the stream when it gets to it, so its status reads `Running` for a
    /// while after it was asked to stop. What may play goes by what was asked.
    #[test]
    fn a_suspension_counts_from_the_asking_not_from_the_output_catching_up() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        let cues = play(CueTarget::Flat);
        system.update(&frame(&[], &cues), &mut rng);
        assert_eq!(system.stats().cues_played, 1);

        // An interruption, in the foreground, and an output that hasn't got there.
        system.set_interrupted(true);
        system.backend_mut().set_state(DeviceState::Running);
        system.backend_mut().take_calls();
        let rng_before = rng.clone();
        for _ in 0..3 {
            system.update(&frame(&[], &cues), &mut rng);
        }
        assert_eq!(system.stats().cues_played, 1, "no new voice");
        assert_eq!(system.stats().dropped_no_output, 3);
        assert_eq!(system.backend().calls(), &[], "and what's there is left alone");
        assert_eq!(rng, rng_before, "a dropped cue takes no numbers");
        assert_eq!(system.stats().device.state, DeviceState::Running, "the output's own word is kept");

        // It ends before the output caught up: the output is asked to run, and that's enough.
        system.set_interrupted(false);
        system.backend_mut().set_state(DeviceState::Running);
        system.update(&frame(&[], &cues), &mut rng);
        assert_eq!(system.stats().cues_played, 2);

        // Going back, the output's word counts too: it hasn't started yet.
        system.set_interrupted(true);
        system.set_interrupted(false);
        system.backend_mut().set_state(DeviceState::Suspended);
        system.update(&frame(&[], &cues), &mut rng);
        assert_eq!(system.stats().dropped_no_output, 4);
        system.backend_mut().set_state(DeviceState::Running);
        system.update(&frame(&[], &cues), &mut rng);
        assert_eq!(system.stats().cues_played, 3);

        // Both at once: one ending leaves the other in force.
        system.set_background(true);
        system.set_interrupted(true);
        system.set_background(false);
        system.backend_mut().set_state(DeviceState::Running);
        system.update(&frame(&[], &cues), &mut rng);
        assert_eq!(system.stats().dropped_no_output, 5);
        system.set_background(true);
        system.set_interrupted(false);
        system.backend_mut().set_state(DeviceState::Running);
        system.update(&frame(&[], &cues), &mut rng);
        assert_eq!(system.stats().dropped_no_output, 6);
        system.set_background(false);
        system.update(&frame(&[], &cues), &mut rng);
        assert_eq!(system.stats().cues_played, 4);
    }

    #[test]
    fn cues_are_dropped_and_voices_left_alone_while_the_output_is_not_playing() {
        for state in [DeviceState::Suspended, DeviceState::NoDevice] {
            let mut system = system_with(plain_cue());
            let mut rng = CueRng::new(1);
            system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
            system.backend_mut().take_calls();
            system.backend_mut().set_state(state);
            // Even a finished-looking voice stays until the mixer runs again.
            system.backend_mut().finish(VoiceSlot(0));
            let mut rng_after = rng.clone();
            let cues = play(CueTarget::Flat);
            let slow = AudioFrame { world_time_scale: 0.2, ..frame(&[], &cues) };
            system.update(&slow, &mut rng_after);
            assert_eq!(system.stats().dropped_no_output, 1, "{state}");
            assert_eq!(system.stats().voices, 1, "{state}");
            assert_eq!(rng_after, rng, "a dropped cue takes no numbers, so later picks don't move");
            assert!(system.backend().calls().iter().all(|call| matches!(call, MockCall::SetBus { .. })));
            // Back up: it plays again, and the voice is reaped.
            system.backend_mut().set_state(DeviceState::Running);
            system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng_after);
            assert_eq!((system.stats().voices, system.stats().cues_played), (1, 2), "{state}");
        }
    }

    #[test]
    fn the_update_is_timed_and_its_peak_kept_until_taken() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        system.update(&frame(&[], &play(CueTarget::Flat)), &mut rng);
        let stats = system.stats();
        assert!(stats.update > Duration::ZERO);
        assert!(stats.update_peak >= stats.update);
        assert_eq!(system.take_peak(), stats.update_peak);
        assert_eq!(system.stats().update_peak, Duration::ZERO);
    }

    /// A system that speaks `greet` in English as [`CUE`], a voice at `pitch`.
    fn speaker(pitch: f32) -> AudioSystem<MockBackend> {
        let mut system = system_with(Cue { pitch: [pitch, pitch], bus: Bus::Voice, ..plain_cue() });
        let line = sapphire_assets::voice::VoiceLine { key: "greet".to_owned(), cue: CUE };
        system.add_voice_lines(&VoiceLines { locale: "en".to_owned(), lines: vec![line] }).unwrap();
        assert!(system.set_voice_language("en"));
        system
    }

    fn say(system: &mut AudioSystem<MockBackend>, speech: Option<SpeechRequest>, rng: &mut CueRng) {
        system.update(&AudioFrame { speech, ..frame(&[], &[]) }, rng);
    }

    fn greet(serial: u64, held: bool) -> Option<SpeechRequest> {
        Some(SpeechRequest { line: LineKey::of("greet"), serial, target: CueTarget::Flat, held })
    }

    fn seconds(system: &AudioSystem<MockBackend>) -> Option<f32> {
        system.speaking().map(|speaking| speaking.seconds)
    }

    /// M5 C6: a line starts once, its playhead runs with the real seconds at the voice's pitch, a pause holds
    /// both, and the next line, or none, cuts it.
    #[test]
    fn a_conversations_line_speaks_once_holds_on_a_pause_and_is_cut_by_the_next() {
        let mut system = speaker(1.25);
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(matches!(
            calls[..],
            [MockCall::StartVoice { slot: VoiceSlot(0), sound: SOUND_A, frozen: false, .. }]
        ));
        let speaking = system.speaking().unwrap();
        assert_eq!((speaking.serial, speaking.sound, speaking.seconds), (1, SOUND_A, 0.0));
        for _ in 0..30 {
            say(&mut system, greet(1, false), &mut rng);
        }
        assert!(
            system.backend_mut().take_calls().iter().all(|call| !matches!(call, MockCall::StartVoice { .. }))
        );
        let played = seconds(&system).unwrap();
        assert!((played - 30.0 * FRAME * 1.25).abs() < 1e-5, "{played}");

        // A pause: the voice waits, and so does its playhead, over the frames it's held, but for the freeze's fade
        // to its stop, which it plays.
        say(&mut system, greet(1, true), &mut rng);
        assert!(
            system.backend().calls().contains(&MockCall::FreezeVoice { slot: VoiceSlot(0), frozen: true })
        );
        let held = seconds(&system).unwrap() + STOP_FADE.as_secs_f32() * 1.25;
        for _ in 0..10 {
            say(&mut system, greet(1, true), &mut rng);
        }
        assert!((seconds(&system).unwrap() - held).abs() < 1e-5, "{:?} against {held}", seconds(&system));
        say(&mut system, greet(1, false), &mut rng);
        assert!(
            system.backend().calls().contains(&MockCall::FreezeVoice { slot: VoiceSlot(0), frozen: false })
        );
        assert!((seconds(&system).unwrap() - held).abs() < 1e-5);
        system.backend_mut().take_calls();

        // The same line again, as a new showing: the old voice stops and a new one starts from nothing.
        say(&mut system, greet(2, false), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(calls.contains(&MockCall::StopVoice { slot: VoiceSlot(0), fade: STOP_FADE }));
        assert!(calls.iter().any(|call| matches!(call, MockCall::StartVoice { .. })));
        assert_eq!(system.speaking().map(|speaking| (speaking.serial, speaking.seconds)), Some((2, 0.0)));
        // The conversation's end cuts it.
        say(&mut system, None, &mut rng);
        assert!(
            system.backend_mut().take_calls().iter().any(|call| matches!(call, MockCall::StopVoice { .. }))
        );
        assert_eq!(system.speaking(), None);
        assert_eq!((system.stats().lines_asked, system.stats().lines_missing), (2, 0));
    }

    /// A suspended output holds the playhead; a voice played out, or stopped by a start over, ends the line,
    /// and the same showing never starts again. A line with no voice is counted, once.
    #[test]
    fn a_line_ends_with_its_voice_and_waits_out_a_suspension() {
        let mut system = speaker(1.0);
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        say(&mut system, greet(1, false), &mut rng);
        let before = seconds(&system).unwrap();
        system.backend_mut().set_state(DeviceState::Suspended);
        for _ in 0..5 {
            say(&mut system, greet(1, false), &mut rng);
        }
        assert_eq!(seconds(&system), Some(before));
        system.backend_mut().set_state(DeviceState::Running);
        say(&mut system, greet(1, false), &mut rng);
        system.backend_mut().finish(VoiceSlot(0));
        say(&mut system, greet(1, false), &mut rng);
        assert_eq!(system.speaking(), None);
        say(&mut system, greet(1, false), &mut rng);
        assert_eq!((system.speaking(), system.stats().lines_asked), (None, 1));

        say(&mut system, greet(2, false), &mut rng);
        assert!(system.speaking().is_some());
        system.stop_voices();
        say(&mut system, greet(2, false), &mut rng);
        assert_eq!((system.speaking(), system.stats().lines_asked), (None, 2));

        let missing = Some(SpeechRequest { line: LineKey::of("farewell"), ..greet(3, false).unwrap() });
        say(&mut system, missing, &mut rng);
        say(&mut system, missing, &mut rng);
        assert_eq!((system.speaking(), system.stats().lines_missing), (None, 1));
    }

    /// English's `won`: 20 ms of sound, twice `greet`'s.
    const WON: AssetId = AssetId::from_text("77777777-2222-4333-8444-555555555555");
    const JA_GREET: AssetId = AssetId::from_text("88888888-2222-4333-8444-555555555555");

    /// English, the base, says `greet` with [`SOUND_A`] and `won` with [`WON`]; Japanese says `greet` alone, with
    /// [`SOUND_B`]. English is chosen.
    fn bilingual() -> AudioSystem<MockBackend> {
        let voiced = |sound| Cue { play: CueNode::one_of(vec![sound]), bus: Bus::Voice, ..plain_cue() };
        let mut system = system_with(voiced(SOUND_A));
        system.add_sound(WON, &DecodedSound { samples: vec![0.5; 960], ..decoded() });
        system.add_cue(WON, voiced(WON));
        system.add_cue(JA_GREET, voiced(SOUND_B));
        let line = |key: &str, cue| sapphire_assets::voice::VoiceLine { key: key.to_owned(), cue };
        let english =
            VoiceLines { locale: "en".to_owned(), lines: vec![line("greet", CUE), line("won", WON)] };
        let japanese = VoiceLines { locale: "ja".to_owned(), lines: vec![line("greet", JA_GREET)] };
        system.add_voice_lines(&english).unwrap();
        system.add_voice_lines(&japanese).unwrap();
        assert!(system.set_voice_base_language("en"));
        assert!(system.set_voice_language("en"));
        system.backend_mut().take_calls();
        system
    }

    fn line_counts(system: &AudioSystem<MockBackend>) -> (u64, u64, u64) {
        let stats = system.stats();
        (stats.lines_asked, stats.lines_in_base, stats.lines_missing)
    }

    /// M6 U13a: switching English to Japanese speaks Japanese from the next line. A line Japanese lacks speaks
    /// English's take, heard for that take's length, and one neither has speaks nothing; each fallback has its
    /// own counter.
    #[test]
    fn a_switched_language_speaks_from_the_next_line_and_each_fallback_is_counted() {
        let mut system = bilingual();
        let mut rng = CueRng::new(1);
        let asked = |keys: &[&str]| -> Vec<LineRequest> {
            keys.iter().map(|key| LineRequest { line: LineKey::of(key), target: CueTarget::Flat }).collect()
        };
        let greet = asked(&["greet"]);
        system.update(&AudioFrame { lines: &greet, ..frame(&[], &[]) }, &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A], "English, as chosen");
        assert_eq!(line_counts(&system), (1, 0, 0));

        assert!(system.set_voice_language("ja"));
        let three = asked(&["greet", "won", "farewell"]);
        system.update(&AudioFrame { lines: &three, ..frame(&[], &[]) }, &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_B, WON]);
        assert_eq!(line_counts(&system), (2, 1, 1), "greet in Japanese, won in English, farewell in neither");
        let heard: Vec<_> = system.heard_lines().iter().map(|heard| (heard.line, heard.seconds)).collect();
        assert_eq!(heard.len(), 2, "{heard:?}");
        assert_eq!(heard[0].0, LineKey::of("greet"));
        assert_eq!(heard[1].0, LineKey::of("won"));
        assert!((heard[0].1 - 0.01).abs() < 1e-6 && (heard[1].1 - 0.02).abs() < 1e-6, "{heard:?}");

        // A language nothing speaks: the base has every line it has.
        assert!(!system.set_voice_language("fr"));
        system.update(&AudioFrame { lines: &greet, ..frame(&[], &[]) }, &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A]);
        assert_eq!(line_counts(&system), (2, 2, 1));
    }

    /// M6 U13a: a conversation's line playing when the language changes plays on in the language it started in;
    /// the next line speaks the new one, and a line it lacks the base's.
    #[test]
    fn a_line_playing_when_the_language_changes_plays_on() {
        let mut system = bilingual();
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A]);
        assert!(system.set_voice_language("ja"));
        for _ in 0..3 {
            say(&mut system, greet(1, false), &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        assert!(stopped(&calls).is_empty() && started_sounds(&calls).is_empty(), "{calls:?}");
        assert_eq!(system.speaking().map(|speaking| speaking.sound), Some(SOUND_A));

        say(&mut system, greet(2, false), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_B]);
        let won = Some(SpeechRequest { line: LineKey::of("won"), ..greet(3, false).unwrap() });
        say(&mut system, won, &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [WON]);
        assert_eq!(line_counts(&system), (2, 1, 0));
    }

    /// M6 U13b: a language's lines taken out while one of them plays stop it at once, take its cue and sound out of
    /// the mixer (and nothing English uses), and the next line asked for in the language still chosen is the
    /// base's, counted, with no restart.
    #[test]
    fn a_removed_language_stops_its_voices_and_its_lines_fall_back_to_the_base() {
        let mut system = bilingual();
        let mut rng = CueRng::new(1);
        assert!(system.set_voice_language("ja"));
        say(&mut system, greet(1, false), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_B]);
        assert_eq!(system.speaking().map(|speaking| speaking.sound), Some(SOUND_B));

        assert!(system.remove_voice_lines("ja"));
        let calls = system.backend_mut().take_calls();
        assert_eq!(stopped(&calls), [(VoiceSlot(0), STOP_FADE)], "{calls:?}");
        assert!(calls.contains(&MockCall::RemoveSound(SOUND_B)), "{calls:?}");
        assert!(!calls.iter().any(|call| matches!(call, MockCall::RemoveSound(sound) if *sound != SOUND_B)));
        assert_eq!(system.speaking(), None, "the conversation's Japanese line is cut");
        assert!(!system.voice_route().has("ja") && system.voice_route().has("en"));
        assert!(!system.remove_voice_lines("ja"), "nothing left to take out");

        // The language stays chosen; a new showing of the line speaks English's take, counted as the base's.
        say(&mut system, greet(2, false), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A]);
        assert_eq!(line_counts(&system), (1, 1, 0));
    }

    /// Three seconds of sound: long enough to wait virtual.
    const LONG: AssetId = AssetId::from_text("55555555-2222-4333-8444-555555555555");
    const OTHER: AssetId = AssetId::from_text("66666666-2222-4333-8444-555555555555");

    /// A system with [`CUE`] as `cue` and [`OTHER`] as `other`, both on [`LONG`] if `long`.
    fn rivals(cue: Cue, other: Cue, long: bool) -> AudioSystem<MockBackend> {
        let mut system = system_with(plain_cue());
        system
            .add_sound(LONG, &DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.5; 144_000] });
        let sounds = |cue: Cue| if long { Cue { play: CueNode::one_of(vec![LONG]), ..cue } } else { cue };
        system.add_cue(CUE, sounds(cue));
        system.add_cue(OTHER, sounds(other));
        system.backend_mut().take_calls();
        system
    }

    fn ask(system: &mut AudioSystem<MockBackend>, cue: AssetId, target: CueTarget, rng: &mut CueRng) {
        system.update(&frame(&[], &[CueRequest::new(cue, target)]), rng);
    }

    fn stopped(calls: &[MockCall]) -> Vec<(VoiceSlot, Duration)> {
        calls
            .iter()
            .filter_map(|call| match *call {
                MockCall::StopVoice { slot, fade } => Some((slot, fade)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_single_slot_goes_to_the_best_claim_including_decoded_speech() {
        let mut system = speaker(1.0);
        system.add_cue(OTHER, Cue { priority: 255, play: CueNode::Sound(SOUND_B), ..plain_cue() });
        system.free_slots.truncate(1);
        let cues = [CueRequest::new(OTHER, CueTarget::Flat)];
        system.update(&AudioFrame { speech: greet(1, false), ..frame(&[], &cues) }, &mut CueRng::new(1));
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A]);
    }

    #[test]
    fn a_quietest_limit_follows_the_incumbents_new_position() {
        let mut rng = CueRng::new(1);
        for (from, to, steals) in [(1.0, 19.0, 1), (19.0, 1.0, 0)] {
            let mut system = system_with(Cue {
                limit: Some(Limit { max: 1, rule: LimitRule::StopQuietest }),
                ..placed_cue()
            });
            system.update(&frame(&[actor_at(Vec3::NEG_Z * from)], &play(CueTarget::On(ACTOR))), &mut rng);
            system.update(
                &frame(&[actor_at(Vec3::NEG_Z * to)], &play(CueTarget::At(Vec3::NEG_Z * 5.0))),
                &mut rng,
            );
            assert_eq!(system.stats().voices_stolen, steals);
        }
    }

    #[test]
    fn a_boost_cannot_undo_silence_and_a_bad_position_can_recover() {
        let mut system = system_with(Cue { volume_db: [MAX_VOLUME_DB; 2], ..placed_cue() });
        let mut rng = CueRng::new(1);
        let here = actor_at(Vec3::NEG_Z);
        system.set_bus_volume(Bus::Sfx, 0.0);
        system.update(&frame(&[here], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_eq!(started(&mut system).gain_db, SILENCE_DB);
        system.set_bus_volume(Bus::Sfx, 1.0);
        for emitter in [actor_at(Vec3::NEG_Z * 21.0), Emitter { share: 0.0, ..here }, actor_at(Vec3::NAN)] {
            system.update(&frame(&[emitter], &[]), &mut rng);
            assert_eq!(system.voices[0].params.gain_db, SILENCE_DB);
            assert!(system.voices[0].params.pan.is_finite());
        }
        system.update(&frame(&[here], &[]), &mut rng);
        assert_eq!(moved_to(&mut system).expect("back in range").gain_db, MAX_VOLUME_DB);
        assert!(gain_moved(SILENCE_DB, SILENCE_DB + 0.001));
        assert_eq!(add_db(SILENCE_DB, MAX_VOLUME_DB), SILENCE_DB);
    }

    /// M6 U3: a cue's own limit, by each of its rules.
    #[test]
    fn a_cues_limit_makes_room_by_its_rule() {
        let limited = |rule| Cue { limit: Some(Limit { max: 2, rule }), ..placed_cue() };
        let ahead = |meters: f32| CueTarget::At(Vec3::new(0.0, 0.0, -meters));
        let mut rng = CueRng::new(1);

        // Two play; the third ends the first, or doesn't play.
        for (rule, stolen, refused) in [(LimitRule::StopOldest, 1, 0), (LimitRule::RefuseNew, 0, 1)] {
            let mut system = system_with(limited(rule));
            for _ in 0..3 {
                ask(&mut system, CUE, CueTarget::Flat, &mut rng);
            }
            let calls = system.backend_mut().take_calls();
            let ends: &[_] = if stolen == 1 { &[(VoiceSlot(0), STOP_FADE)] } else { &[] };
            assert_eq!(stopped(&calls), ends, "{rule:?}");
            let stats = system.stats();
            assert_eq!(
                (stats.voices_stolen, stats.dropped_voice_limit, stats.cues_played),
                (stolen, refused, 3 - refused)
            );
        }

        // The quietest goes, unless it's the new one: at 1 m and 11 m, then 5 m, then 15 m.
        let mut system = system_with(limited(LimitRule::StopQuietest));
        for meters in [1.0, 11.0, 5.0] {
            ask(&mut system, CUE, ahead(meters), &mut rng);
        }
        assert_eq!(stopped(&system.backend_mut().take_calls()), [(VoiceSlot(1), STOP_FADE)]);
        ask(&mut system, CUE, ahead(15.0), &mut rng);
        assert_eq!((system.stats().voices_stolen, system.stats().dropped_voice_limit), (1, 1));
    }

    /// M6 U4a: a layer's sounds are one start's voices. They start together, count once toward a limit, and go
    /// together when the limit makes room; the start counts as one cue played.
    #[test]
    fn a_layers_voices_count_once_and_go_together() {
        let layered = Cue {
            play: CueNode::Layer(vec![CueNode::Sound(SOUND_A), CueNode::Sound(SOUND_B)]),
            limit: Some(Limit { max: 2, rule: LimitRule::StopOldest }),
            ..plain_cue()
        };
        let mut system = system_with(layered);
        let mut rng = CueRng::new(1);
        let starts = |calls: &[MockCall]| {
            calls
                .iter()
                .filter_map(|call| match *call {
                    MockCall::StartVoice { slot, sound, .. } => Some((slot, sound)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        let first = starts(&system.backend_mut().take_calls());
        assert_eq!(first, [(VoiceSlot(0), SOUND_A), (VoiceSlot(1), SOUND_B)]);
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        assert_eq!(starts(&system.backend_mut().take_calls()).len(), 2, "two starts are within a limit of 2");
        assert_eq!(system.stats().voices, 4);
        // The third ends the first start, both its voices.
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        let calls = system.backend_mut().take_calls();
        assert_eq!(stopped(&calls), [(VoiceSlot(1), STOP_FADE), (VoiceSlot(0), STOP_FADE)]);
        assert_eq!(starts(&calls).len(), 2);
        let stats = system.stats();
        assert_eq!((stats.cues_played, stats.voices_stolen, stats.dropped_voice_limit), (3, 2, 0));
    }

    fn started_sounds(calls: &[MockCall]) -> Vec<AssetId> {
        calls
            .iter()
            .filter_map(|call| match *call {
                MockCall::StartVoice { sound, .. } => Some(sound),
                _ => None,
            })
            .collect()
    }

    /// M6 U4a: a start counts toward its limit while any of its voices lives, so a layer's short sound ending
    /// leaves its long one still counted, and still what a rule makes room by.
    #[test]
    fn a_start_counts_toward_its_limit_until_its_last_voice_ends() {
        let layered = |rule| Cue {
            play: CueNode::Layer(vec![CueNode::Sound(SOUND_A), CueNode::Sound(LONG)]),
            limit: Some(Limit { max: 1, rule }),
            ..plain_cue()
        };
        let mut rng = CueRng::new(1);
        for rule in [LimitRule::RefuseNew, LimitRule::StopOldest] {
            let mut system = rivals(layered(rule), plain_cue(), false);
            ask(&mut system, CUE, CueTarget::Flat, &mut rng);
            assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A, LONG]);
            // The short one plays out, and 30 frames on the long one still plays.
            system.backend_mut().finish(VoiceSlot(0));
            for _ in 0..30 {
                system.update(&frame(&[], &[]), &mut rng);
            }
            assert_eq!(system.stats().voices, 1);
            system.backend_mut().take_calls();
            ask(&mut system, CUE, CueTarget::Flat, &mut rng);
            let calls = system.backend_mut().take_calls();
            let stats = system.stats();
            if matches!(rule, LimitRule::RefuseNew) {
                assert!(started_sounds(&calls).is_empty(), "{calls:?}");
                assert_eq!((stats.cues_played, stats.dropped_voice_limit), (1, 2), "a voice a sound refused");
            } else {
                assert_eq!(stopped(&calls), [(VoiceSlot(1), STOP_FADE)]);
                assert_eq!(started_sounds(&calls), [SOUND_A, LONG]);
                assert_eq!((stats.cues_played, stats.voices_stolen), (2, 1));
            }
        }
    }

    /// M6 U4a: a blend's start is one cue played by whichever of its voices the caps let in, and its limit holds
    /// by that one when the first is ranked out.
    #[test]
    fn a_blends_start_counts_by_whichever_voice_plays() {
        use sapphire_assets::cue::{BlendNode, BlendPoint};

        let point = |at, sound| BlendPoint { at, play: CueNode::Sound(sound) };
        let blended = Cue {
            play: CueNode::Blend(BlendNode {
                on: "speed".to_owned(),
                points: vec![point(0.0, SOUND_A), point(1.0, SOUND_B)],
            }),
            limit: Some(Limit { max: 1, rule: LimitRule::RefuseNew }),
            ..plain_cue()
        };
        let mut system = system_with(blended);
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 0 });
        let mut rng = CueRng::new(1);
        // Near the second point the second is much the louder, so the first is the one ranked out.
        let fast =
            CueRequest::new(CUE, CueTarget::Flat).with(Name::new("speed"), ParameterValue::Number(0.9));
        system.update(&frame(&[], &[fast]), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_B]);
        let stats = system.stats();
        assert_eq!((stats.cues_played, stats.dropped_voice_limit), (1, 1));
        system.update(&frame(&[], &[fast]), &mut rng);
        assert!(started_sounds(&system.backend_mut().take_calls()).is_empty());
        let stats = system.stats();
        assert_eq!((stats.cues_played, stats.dropped_voice_limit), (1, 3));
    }

    fn stream() -> Arc<Sound> {
        Arc::new(Sound { sample_rate: 48_000, channels: 1, frames: 96_000, vorbis: vec![0], mouth: None })
    }

    #[test]
    fn a_reloaded_sound_yields_a_ring_only_if_its_live_voice_streams() {
        for was_streamed in [true, false] {
            let mut system = system_with(Cue { looped: true, ..plain_cue() });
            if was_streamed {
                system.add_streamed_sound(SOUND_A, stream());
            }
            let here = [actor_at(Vec3::ZERO)];
            system.update(&frame(&here, &play(CueTarget::On(ACTOR))), &mut CueRng::new(1));
            if was_streamed {
                system.add_sound(SOUND_A, &decoded());
            } else {
                system.add_streamed_sound(SOUND_A, stream());
            }
            system.backend_mut().take_calls();
            system.backend_mut().stream_stats = StreamStats { rings: 1, open: 1, ..StreamStats::default() };
            system.music_rings = 1;
            system.yield_rings();
            assert_eq!(stopped(system.backend().calls()).len(), usize::from(was_streamed));
            if was_streamed {
                system.music_rings = 0;
                system.place_voices();
                assert!(matches!(system.voices[0].mode, Mode::Real(_)));
                assert!(system.voices[0].stream.is_none(), "revived with the decoded sound");
            }
        }
    }

    #[test]
    fn a_delayed_lead_counts_once_even_if_its_side_finished() {
        let mut system = speaker(1.);
        system.add_cue(
            CUE,
            Cue {
                play: CueNode::Layer(vec![CueNode::Sound(SOUND_A), CueNode::Sound(SOUND_B)]),
                bus: Bus::Voice,
                ..plain_cue()
            },
        );
        system.add_streamed_sound(SOUND_A, stream());
        system.backend_mut().stream_stats = StreamStats { rings: 1, open: 1, ..StreamStats::default() };
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_B]);
        assert_eq!(system.stats().cues_played, 1);
        system.backend_mut().finish(VoiceSlot(0));
        system.backend_mut().stream_stats = StreamStats { rings: 1, free: 1, ..StreamStats::default() };
        say(&mut system, greet(1, false), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A]);
        assert_eq!(system.stats().cues_played, 1);
    }

    /// M6 U4a: a layered line holds, lets go and is cut as one, every voice of its start and not its own alone.
    #[test]
    fn a_layered_lines_voices_hold_and_end_with_it() {
        let layered = Cue {
            play: CueNode::Layer(vec![CueNode::Sound(SOUND_A), CueNode::Sound(SOUND_B)]),
            bus: Bus::Voice,
            ..plain_cue()
        };
        let mut system = system_with(layered);
        let line = sapphire_assets::voice::VoiceLine { key: "greet".to_owned(), cue: CUE };
        system.add_voice_lines(&VoiceLines { locale: "en".to_owned(), lines: vec![line] }).unwrap();
        assert!(system.set_voice_language("en"));
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        assert_eq!(started_sounds(&system.backend_mut().take_calls()), [SOUND_A, SOUND_B]);
        for held in [true, false] {
            say(&mut system, greet(1, held), &mut rng);
            let calls = system.backend_mut().take_calls();
            for slot in [VoiceSlot(0), VoiceSlot(1)] {
                assert!(calls.contains(&MockCall::FreezeVoice { slot, frozen: held }), "{held}: {calls:?}");
            }
        }
        // The next line cuts both, and the conversation's end both of the next.
        say(&mut system, greet(2, false), &mut rng);
        let calls = system.backend_mut().take_calls();
        let mut ends: Vec<_> = stopped(&calls).into_iter().map(|(slot, _)| slot.0).collect();
        ends.sort_unstable();
        assert_eq!(ends, [0, 1]);
        assert_eq!(started_sounds(&calls), [SOUND_A, SOUND_B]);
        say(&mut system, None, &mut rng);
        let mut ends: Vec<_> =
            stopped(&system.backend_mut().take_calls()).into_iter().map(|(slot, _)| slot.0).collect();
        ends.sort_unstable();
        assert_eq!(ends, [2, 3]);
        assert_eq!(system.speaking(), None);
    }

    #[test]
    fn a_longer_layer_still_holds_and_ends_after_the_lead() {
        let mut system = speaker(1.0);
        system.add_cue(
            CUE,
            Cue {
                play: CueNode::Layer(vec![CueNode::Sound(SOUND_A), CueNode::Sound(SOUND_B)]),
                bus: Bus::Voice,
                ..plain_cue()
            },
        );
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        system.backend_mut().finish(VoiceSlot(0));
        system.backend_mut().take_calls();
        for held in [true, false] {
            say(&mut system, greet(1, held), &mut rng);
            assert!(
                system
                    .backend_mut()
                    .take_calls()
                    .contains(&MockCall::FreezeVoice { slot: VoiceSlot(1), frozen: held })
            );
        }
        say(&mut system, None, &mut rng);
        assert_eq!(stopped(&system.backend_mut().take_calls()), [(VoiceSlot(1), STOP_FADE)]);
    }

    #[test]
    fn captions_take_the_initial_pitch_curve_and_require_a_voice() {
        let mut system = speaker(1.0);
        let line = [LineRequest { line: LineKey::of("greet"), target: CueTarget::Flat }];
        let mut rng = CueRng::new(1);
        let cue = Cue {
            bus: Bus::Voice,
            curves: vec![wet_curve(CurveTarget::Pitch, vec![point(0.0, 0.5), point(1.0, 2.0)])],
            ..plain_cue()
        };
        system.add_cue(CUE, cue);
        for (wet, expected) in [(0.0, 0.02), (1.0, 0.005)] {
            let parameters = FrameParameters::NONE.with(WET, ParameterValue::Number(wet));
            system.update(&AudioFrame { lines: &line, parameters, ..frame(&[], &[]) }, &mut rng);
            assert!((system.heard_lines()[0].seconds - expected).abs() < 1e-6);
        }
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 0 });
        system.update(&AudioFrame { lines: &line, ..frame(&[], &[]) }, &mut rng);
        assert!(system.heard_lines().is_empty());
    }

    /// M6 U14: a frame's heard lines are the lines it started, each its sound's length over its cue's pitch; a
    /// line its cue's limit refuses isn't one, and the next update, asking none, clears them.
    #[test]
    fn a_heard_line_plays_its_length_over_its_pitch_and_a_refused_one_isnt_heard() {
        let mut system = speaker(2.0);
        system.add_cue(
            CUE,
            Cue {
                pitch: [2.0, 2.0],
                bus: Bus::Voice,
                limit: Some(Limit { max: 1, rule: LimitRule::RefuseNew }),
                ..plain_cue()
            },
        );
        let mut rng = CueRng::new(1);
        let greet = [LineRequest { line: LineKey::of("greet"), target: CueTarget::Flat }];
        system.update(&AudioFrame { lines: &greet, ..frame(&[], &[]) }, &mut rng);
        // `decoded` is 480 samples at 48 kHz: 10 ms, said in 5 at twice the pitch.
        let [heard] = system.heard_lines() else { panic!("{:?}", system.heard_lines()) };
        assert_eq!(heard.line, LineKey::of("greet"));
        assert!((heard.seconds - 0.005).abs() < 1e-6, "{heard:?}");
        // The first still plays, so the limit refuses a second: asked for, not heard.
        system.update(&AudioFrame { lines: &greet, ..frame(&[], &[]) }, &mut rng);
        assert!(system.heard_lines().is_empty(), "{:?}", system.heard_lines());
        assert_eq!((system.stats().lines_asked, system.stats().dropped_voice_limit), (2, 1));
        system.update(&frame(&[], &[]), &mut rng);
        assert!(system.heard_lines().is_empty());
    }

    /// M6 U14: with no output playing, a line asked for isn't heard; and a frame keeps the first
    /// [`HEARD_LINES`] it starts, allocating for no more.
    #[test]
    fn no_output_hears_no_line_and_a_frame_hears_sixteen_at_most() {
        let mut system = speaker(1.0);
        let mut rng = CueRng::new(1);
        let lines = [LineRequest { line: LineKey::of("greet"), target: CueTarget::Flat }; HEARD_LINES + 4];
        system.update(&AudioFrame { lines: &lines, ..frame(&[], &[]) }, &mut rng);
        assert_eq!(system.heard_lines().len(), HEARD_LINES);
        assert!(
            system.heard_lines().iter().all(|heard| (heard.seconds - 0.01).abs() < 1e-6),
            "{:?}",
            system.heard_lines()
        );
        assert_eq!(system.heard.capacity(), HEARD_LINES);
        for state in [DeviceState::Suspended, DeviceState::NoDevice] {
            system.backend_mut().set_state(state);
            system.update(&AudioFrame { lines: &lines[..1], ..frame(&[], &[]) }, &mut rng);
            assert!(system.heard_lines().is_empty(), "{state:?}: {:?}", system.heard_lines());
        }
    }

    /// M6 U4a: a start is as loud as its loudest voice to a limit, so a blend near its second point, its quiet side
    /// first, isn't refused for that side, nor stolen for it.
    #[test]
    fn a_start_is_as_loud_as_its_loudest_voice() {
        use sapphire_assets::cue::{BlendNode, BlendPoint};

        let point = |at, sound| BlendPoint { at, play: CueNode::Sound(sound) };
        let blended = |max| Cue {
            play: CueNode::Blend(BlendNode {
                on: "speed".to_owned(),
                points: vec![point(0.0, SOUND_A), point(1.0, SOUND_B)],
            }),
            limit: Some(Limit { max, rule: LimitRule::StopQuietest }),
            ..plain_cue()
        };
        let at = |speed| {
            CueRequest::new(CUE, CueTarget::Flat).with(Name::new("speed"), ParameterValue::Number(speed))
        };
        let mut rng = CueRng::new(1);
        // Halfway each side is 3 dB down; at 0.9 the first is 16 dB down and the second 0.1.
        let mut system = system_with(blended(1));
        system.update(&frame(&[], &[at(0.5)]), &mut rng);
        system.backend_mut().take_calls();
        system.update(&frame(&[], &[at(0.9)]), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert_eq!(stopped(&calls).len(), 2, "the even start gives way: {calls:?}");
        assert_eq!(started_sounds(&calls), [SOUND_A, SOUND_B]);
        // With two playing, the even one goes, not the one whose quiet side is first.
        let mut system = system_with(blended(2));
        system.update(&frame(&[], &[at(0.9)]), &mut rng);
        system.update(&frame(&[], &[at(0.5)]), &mut rng);
        system.backend_mut().take_calls();
        system.update(&frame(&[], &[at(0.9)]), &mut rng);
        let mut ends: Vec<_> =
            stopped(&system.backend_mut().take_calls()).into_iter().map(|(slot, _)| slot.0).collect();
        ends.sort_unstable();
        assert_eq!(ends, [2, 3]);
    }

    /// M6 U4a: the mixer's room takes all of a start's voices or none: with one place left among the live voices,
    /// a layer of two that outranks nothing is refused whole, and a single sound fits.
    #[test]
    fn the_mixers_room_takes_all_of_a_starts_voices_or_none() {
        const SINGLE: AssetId = AssetId::from_text("77777777-2222-4333-8444-555555555555");
        let mut system = system_with(plain_cue());
        system
            .add_sound(LONG, &DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.5; 144_000] });
        let long = |play, priority| Cue { play, priority, ..plain_cue() };
        system.add_cue(OTHER, long(CueNode::Sound(LONG), 200));
        system.add_cue(CUE, long(CueNode::Layer(vec![CueNode::Sound(LONG), CueNode::Sound(LONG)]), 10));
        system.add_cue(SINGLE, long(CueNode::Sound(LONG), 1));
        let mut rng = CueRng::new(1);
        let live = |system: &AudioSystem<MockBackend>| {
            let stats = system.stats();
            (stats.voices + stats.virtual_voices) as usize
        };
        system.update(&frame(&[], &vec![CueRequest::new(OTHER, CueTarget::Flat); MAX_LIVE - 1]), &mut rng);
        assert_eq!(live(&system), MAX_LIVE - 1);
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        assert_eq!((live(&system), system.stats().dropped_voice_limit), (MAX_LIVE - 1, 2), "neither voice");
        ask(&mut system, SINGLE, CueTarget::Flat, &mut rng);
        assert_eq!((live(&system), system.stats().dropped_voice_limit), (MAX_LIVE, 2));
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        assert_eq!((live(&system), system.stats().dropped_voice_limit), (MAX_LIVE, 4));
        assert_eq!(system.stats().voices_stolen, 0, "one eligible victim cannot make two places");
    }

    #[test]
    fn only_placed_starts_are_listed_and_move_the_sequence() {
        let mut system = AudioSystem::new(MockBackend::new());
        let play = CueNode::Sequence(vec![CueNode::Sound(SOUND_A), CueNode::Sound(SOUND_B)]);
        system.add_cue(CUE, Cue { play, ..plain_cue() });
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 0 });
        let mut rng = CueRng::new(1);
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        assert!(system.started_cues().is_empty(), "missing sound");
        system.add_sound(SOUND_A, &decoded());
        system.add_sound(SOUND_B, &decoded());
        let both = [CueRequest::new(CUE, CueTarget::Flat); 2];
        system.update(&frame(&[], &both), &mut rng);
        assert_eq!(system.started_cues().len(), 1);
        assert_eq!(system.started_cues()[0].sounds(), [SOUND_A]);
        system.backend_mut().finish(VoiceSlot(0));
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        assert_eq!(system.started_cues()[0].sounds(), [SOUND_B]);
    }

    /// M6 U4a: a start refused by its limit moves its sequence on by nothing, so asking every frame while one
    /// plays skips no step.
    #[test]
    fn a_refused_start_moves_no_sequence_on() {
        let stepped = Cue {
            play: CueNode::Sequence(vec![CueNode::Sound(SOUND_A), CueNode::Sound(SOUND_B)]),
            limit: Some(Limit { max: 1, rule: LimitRule::RefuseNew }),
            ..plain_cue()
        };
        let mut system = system_with(stepped);
        let mut rng = CueRng::new(1);
        let mut played = Vec::new();
        for frame_number in 0..9 {
            // The one playing ends every third frame.
            if frame_number % 3 == 2 {
                let slot = system.voices.iter().find_map(|voice| match voice.mode {
                    Mode::Real(slot) => Some(slot),
                    _ => None,
                });
                system.backend_mut().finish(slot.expect("one plays"));
            }
            ask(&mut system, CUE, CueTarget::Flat, &mut rng);
            played.extend(started_sounds(&system.backend_mut().take_calls()));
        }
        assert_eq!(played, [SOUND_A, SOUND_B, SOUND_A, SOUND_B]);
        assert_eq!(system.stats().dropped_voice_limit, 5);
    }

    /// M6 U4a: a start's tree reads the request's parameters, and the draws stay three whatever it reaches.
    #[test]
    fn a_switch_reads_the_requests_parameter_and_the_draws_stay_three() {
        use sapphire_assets::cue::{SwitchCase, SwitchNode};

        let switched = Cue {
            play: CueNode::Switch(SwitchNode {
                on: "surface".to_owned(),
                cases: vec![
                    SwitchCase { when: "stone".to_owned(), play: CueNode::Sound(SOUND_A) },
                    SwitchCase { when: "grass".to_owned(), play: CueNode::one_of(vec![SOUND_B, SOUND_A]) },
                ],
                default: "stone".to_owned(),
            }),
            ..plain_cue()
        };
        let mut system = system_with(switched);
        let mut rng = CueRng::new(3);
        let grass = CueRequest::new(CUE, CueTarget::Flat)
            .with(crate::SURFACE, ParameterValue::Case(Name::new("grass")));
        for request in [CueRequest::new(CUE, CueTarget::Flat), grass] {
            let mut copy = rng.clone();
            let (pick, ..) = (copy.next_u32(), copy.next_unit(), copy.next_unit());
            system.update(&frame(&[], &[request]), &mut rng);
            assert_eq!(rng, copy, "three numbers a start");
            let sound = system.backend_mut().take_calls().into_iter().find_map(|call| match call {
                MockCall::StartVoice { sound, .. } => Some(sound),
                _ => None,
            });
            let expected = if request == grass { [SOUND_B, SOUND_A][pick as usize % 2] } else { SOUND_A };
            assert_eq!(sound, Some(expected));
        }
    }

    /// M6 U3: a voice group's limit spans its cues, and the lowest priority goes, the newest only if it's lowest.
    #[test]
    fn a_groups_limit_spans_its_cues_and_keeps_the_higher_priority() {
        let grouped = |priority| Cue { priority, group: Some("steps".to_owned()), ..plain_cue() };
        let mut system = rivals(grouped(10), grouped(200), false);
        let mut mix = Mix::plain();
        let limit = Limit { max: 1, rule: LimitRule::StopLowestPriority };
        mix.groups.push(VoiceGroup { name: "steps".to_owned(), limit });
        system.set_mix(&mix).unwrap();
        system.backend_mut().take_calls();
        let mut rng = CueRng::new(1);
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        ask(&mut system, OTHER, CueTarget::Flat, &mut rng);
        assert_eq!(stopped(&system.backend_mut().take_calls()), [(VoiceSlot(0), STOP_FADE)]);
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        let stats = system.stats();
        assert_eq!((stats.voices_stolen, stats.dropped_voice_limit, stats.cues_played), (1, 1, 2));
        assert_eq!(stats.groups_unknown, 0);
        // A group the mix hasn't limits nothing, and each start naming it is counted (fixed after M6 U3's review).
        system.set_mix(&Mix::plain()).unwrap();
        for _ in 0..3 {
            ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        }
        assert_eq!((system.stats().cues_played, system.stats().groups_unknown), (5, 3));
        // One refused before it plays, at an emitter the frame hasn't, is counted as that and not as a start.
        ask(&mut system, CUE, CueTarget::On(EmitterId(99)), &mut rng);
        assert_eq!((system.stats().dropped_unknown, system.stats().groups_unknown), (1, 3));
    }

    /// M6 U3: past the real cap the lowest-ranked voice goes virtual, its playhead counted on, and comes back where
    /// it would be when there's room, fading in; a short one-shot outranked ends instead.
    #[test]
    fn past_the_cap_a_voice_waits_virtual_and_comes_back_where_it_would_be() {
        let mut system =
            rivals(Cue { priority: 10, ..plain_cue() }, Cue { priority: 200, ..plain_cue() }, true);
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 4 });
        let mut rng = CueRng::new(1);
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        ask(&mut system, OTHER, CueTarget::Flat, &mut rng);
        let calls = system.backend_mut().take_calls();
        assert_eq!(stopped(&calls), [(VoiceSlot(0), VIRTUAL_FADE)], "{calls:?}");
        assert!(calls.iter().any(|call| matches!(call, MockCall::StartVoice { slot: VoiceSlot(1), .. })));
        let stats = system.stats();
        assert_eq!((stats.voices, stats.virtual_voices, stats.voices_virtualized), (2, 1, 1));

        // A virtual voice costs the mixer nothing while it waits.
        system.backend_mut().finish(VoiceSlot(0));
        for _ in 0..30 {
            system.update(&frame(&[], &[]), &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        assert!(calls.is_empty(), "{calls:?}");
        assert_eq!(system.stats().voices, 1, "the faded slot is free");

        // The high one ends, and the low one comes back 32 frames in.
        system.backend_mut().finish(VoiceSlot(1));
        system.update(&frame(&[], &[]), &mut rng);
        let calls = system.backend_mut().take_calls();
        let [MockCall::StartVoice { slot, sound: LONG, from_seconds, fade_in, looped: false, .. }] =
            calls[..]
        else {
            panic!("{calls:?}")
        };
        assert_eq!((slot, fade_in), (VoiceSlot(1), VIRTUAL_FADE));
        assert!((from_seconds - 32.0 * f64::from(FRAME)).abs() < 1e-6, "{from_seconds}");
        let stats = system.stats();
        assert_eq!((stats.voices, stats.virtual_voices, stats.voices_revived), (1, 0, 1));

        // A one-shot too short to wait ends when it's outranked.
        let mut system =
            rivals(Cue { priority: 10, ..plain_cue() }, Cue { priority: 200, ..plain_cue() }, false);
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 4 });
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        ask(&mut system, OTHER, CueTarget::Flat, &mut rng);
        assert_eq!(stopped(&system.backend_mut().take_calls()), [(VoiceSlot(0), STOP_FADE)]);
        assert_eq!((system.stats().voices_stolen, system.stats().virtual_voices), (1, 0));
        // Nor does a low one asked for with no room play at all.
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        assert_eq!(system.stats().dropped_voice_limit, 1);
    }

    /// A virtual voice frozen by a hitstop counts the freeze's fade as a real one plays it (M6 U2, fixed after its
    /// review), so it comes back where a real one would be: `STOP_FADE` past the frames it wasn't held.
    #[test]
    fn a_virtual_loop_across_a_hitstop_keeps_a_real_ones_playhead() {
        let freezes =
            |priority| Cue { priority, hitstop: HitstopResponse::Freeze, looped: true, ..plain_cue() };
        let mut system = rivals(freezes(10), freezes(200), true);
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 4 });
        let mut rng = CueRng::new(1);
        let calm = [actor_at(Vec3::ZERO)];
        let stopped = [Emitter { hitstop: true, ..calm[0] }];
        let both = [CueRequest::new(CUE, CueTarget::On(ACTOR)), CueRequest::new(OTHER, CueTarget::On(ACTOR))];
        system.update(&frame(&calm, &both), &mut rng);
        let calls = system.backend_mut().take_calls();
        let [MockCall::StartVoice { slot: high, .. }] = calls[..] else { panic!("{calls:?}") };
        assert_eq!(system.stats().virtual_voices, 1, "the low one waits");

        const HELD: usize = 6;
        for at in 0..10 + HELD + 10 {
            let emitters: &[Emitter] = if (10..10 + HELD).contains(&at) { &stopped } else { &calm };
            system.update(&frame(emitters, &[]), &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        assert!(calls.contains(&MockCall::FreezeVoice { slot: high, frozen: true }), "{calls:?}");
        system.backend_mut().finish(high);
        system.update(&frame(&calm, &[]), &mut rng);
        let calls = system.backend_mut().take_calls();
        let Some(&MockCall::StartVoice { from_seconds, .. }) =
            calls.iter().find(|call| matches!(call, MockCall::StartVoice { .. }))
        else {
            panic!("{calls:?}")
        };
        // 27 frames since the asking, HELD of them frozen, of which the first played the freeze's fade out.
        let expected = (27 - HELD) as f64 * f64::from(FRAME) + STOP_FADE.as_secs_f64();
        assert!((from_seconds - expected).abs() < 1e-6, "back at {from_seconds}, a real one at {expected}");
    }

    /// M6 U3: a real voice keeps its place against a virtual one of the same priority until the other is clearly
    /// louder, so two about as loud don't trade places frame by frame.
    #[test]
    fn a_real_voice_keeps_its_place_against_one_about_as_loud() {
        let mut system = rivals(placed_cue(), placed_cue(), true);
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 4 });
        let mut rng = CueRng::new(1);
        let (first, second) = (EmitterId(1), EmitterId(2));
        let at = |id, meters: f32| Emitter::new(id, Vec3::new(0.0, 0.0, -meters), false);
        let both =
            [CueRequest::new(CUE, CueTarget::On(first)), CueRequest::new(OTHER, CueTarget::On(second))];
        system.update(&frame(&[at(first, 5.0), at(second, 6.0)], &both), &mut rng);
        system.backend_mut().take_calls();
        // 1 dB louder isn't enough; 6 dB is.
        let close = [at(first, 5.0), at(second, 4.7)];
        system.update(&frame(&close, &[]), &mut rng);
        assert!(stopped(&system.backend_mut().take_calls()).is_empty());
        let louder = [at(first, 5.0), at(second, 2.0)];
        system.update(&frame(&louder, &[]), &mut rng);
        assert_eq!(stopped(&system.backend_mut().take_calls()), [(VoiceSlot(0), VIRTUAL_FADE)]);
    }

    /// M6 U3: the conversation's line is mixed whatever else is asked for, and no limit counts it.
    #[test]
    fn the_conversations_line_outranks_everything() {
        let mut system = speaker(1.0);
        system.add_cue(OTHER, Cue { priority: u8::MAX, ..plain_cue() });
        system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 0 });
        let mut rng = CueRng::new(1);
        say(&mut system, greet(1, false), &mut rng);
        system.update(
            &AudioFrame { speech: greet(1, false), ..frame(&[], &[CueRequest::new(OTHER, CueTarget::Flat)]) },
            &mut rng,
        );
        assert!(system.speaking().is_some());
        assert_eq!((system.stats().voices, system.stats().dropped_voice_limit), (1, 1));
    }

    #[test]
    fn a_suspended_loop_follows_its_emitter_when_the_list_compacts_on_resume() {
        let mut system = system_with(Cue { looped: true, hitstop: HitstopResponse::Freeze, ..plain_cue() });
        let mut rng = CueRng::new(1);
        let here = [Emitter::new(EmitterId(999), Vec3::X, false), actor_at(Vec3::ZERO)];
        system.update(&frame(&here, &play(CueTarget::On(ACTOR))), &mut rng);
        system.set_interrupted(true);
        system.update(&frame(&[], &[]), &mut rng);
        assert!(system.has_voice(ACTOR));
        system.set_interrupted(false);
        let resumed = [Emitter { hitstop: true, ..here[1] }];
        system.update(&frame(&resumed, &[]), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(stopped(&calls).is_empty());
        assert!(calls.contains(&MockCall::FreezeVoice { slot: VoiceSlot(0), frozen: true }));
        system.update(&frame(&[], &[]), &mut rng);
        assert_eq!(stopped(&system.backend_mut().take_calls()), [(VoiceSlot(0), STOP_FADE)]);
    }

    /// M6 U3: a loop plays on an emitter, round and round, and ends when the emitter goes.
    #[test]
    fn a_loop_plays_on_its_emitter_until_it_goes() {
        let mut system = system_with(Cue { looped: true, ..plain_cue() });
        let mut rng = CueRng::new(1);
        ask(&mut system, CUE, CueTarget::Flat, &mut rng);
        assert_eq!((system.stats().dropped_unknown, system.stats().voices), (1, 0));
        let here = [actor_at(Vec3::ZERO)];
        system.update(&frame(&here, &play(CueTarget::On(ACTOR))), &mut rng);
        let calls = system.backend_mut().take_calls();
        assert!(matches!(calls[..], [MockCall::StartVoice { looped: true, .. }]), "{calls:?}");
        system.update(&frame(&here, &[]), &mut rng);
        system.update(&frame(&[], &[]), &mut rng);
        assert_eq!(stopped(&system.backend_mut().take_calls()), [(VoiceSlot(0), STOP_FADE)]);
        assert_eq!(system.stats().voices, 1, "fading out");
    }

    /// Kept going, a loop is one however often it's asked for: it goes on, and draws nothing from the cues' randomness.
    #[test]
    fn a_loop_asked_for_again_goes_on() {
        let mut system = system_with(Cue { looped: true, ..plain_cue() });
        let (mut rng, mut once) = (CueRng::new(1), CueRng::new(1));
        let here = [actor_at(Vec3::ZERO)];
        let request = CueRequest::new(CUE, CueTarget::On(ACTOR));
        let twice = [request.going(); 2];
        for _ in 0..5 {
            system.update(&frame(&here, &twice), &mut rng);
        }
        let calls = system.backend_mut().take_calls();
        let starts = calls.iter().filter(|call| matches!(call, MockCall::StartVoice { .. })).count();
        assert_eq!((starts, system.stats().voices, system.stats().cues_played), (1, 1, 1), "{calls:?}");
        for _ in 0..3 {
            once.next_u32();
        }
        assert_eq!(rng.next_u32(), once.next_u32());
        // Asked for as any cue is, it's another.
        system.update(&frame(&here, &[request]), &mut rng);
        assert_eq!(system.stats().voices, 2);
    }

    /// With every emitter taken a loop isn't heard, and one that's still asked for once there's room is.
    #[test]
    fn a_loop_there_was_no_room_for_starts_once_there_is() {
        let mut system = system_with(Cue { looped: true, ..plain_cue() });
        let mut rng = CueRng::new(1);
        let mut emitters = emitter_set(0);
        emitters.push(Emitter { id: EmitterId(1000), ..emitters[0] });
        let wanted = play(CueTarget::On(EmitterId(1000))).map(CueRequest::going);
        for _ in 0..3 {
            system.update(&frame(&emitters, &wanted), &mut rng);
        }
        assert_eq!((system.stats().voices, system.stats().dropped_unknown), (0, 3));
        emitters.remove(0);
        system.update(&frame(&emitters, &wanted), &mut rng);
        assert!(system.has_voice(EmitterId(1000)));
        let calls = system.backend_mut().take_calls();
        let [MockCall::StartVoice { fade_in, looped: true, .. }] = calls[..] else { panic!("{calls:?}") };
        assert_eq!(fade_in, VIRTUAL_FADE, "what it's the sound of is under way");
    }

    /// Where the world stands still a loop waits, whatever its cue does in a hitstop, and goes on from there. What plays
    /// once rings out.
    #[test]
    fn a_held_emitters_loops_wait_and_go_on() {
        for hitstop in [HitstopResponse::Ignore, HitstopResponse::Freeze] {
            let mut system = system_with(Cue { looped: true, hitstop, ..plain_cue() });
            system.add_cue(OTHER, Cue { hitstop: HitstopResponse::Freeze, ..plain_cue() });
            let mut rng = CueRng::new(1);
            let goes = [actor_at(Vec3::ZERO)];
            let held = [Emitter { held: true, ..goes[0] }];
            let both =
                [CueRequest::new(CUE, CueTarget::On(ACTOR)), CueRequest::new(OTHER, CueTarget::On(ACTOR))];
            system.update(&frame(&goes, &both), &mut rng);
            system.backend_mut().take_calls();
            for (emitters, frozen) in [(&held, true), (&goes, false)] {
                for _ in 0..3 {
                    system.update(&frame(emitters, &[]), &mut rng);
                }
                let calls = system.backend_mut().take_calls();
                assert_eq!(calls, [MockCall::FreezeVoice { slot: VoiceSlot(0), frozen }], "{hitstop:?}");
            }
        }
    }

    /// A loop's playhead goes round with its sound, so its mouth ducks the music each time round, not only the first.
    #[test]
    fn a_loop_ducks_by_its_mouth_every_time_round() {
        let rate = 48_000;
        let samples = (0..rate / 2).map(|frame| 0.5 * (frame as f32 * 0.05).sin()).collect();
        let sound = DecodedSound { sample_rate: rate, channels: 1, samples };
        let mut system = system_with(Cue { looped: true, bus: Bus::Voice, ..plain_cue() });
        system.add_sound(SOUND_A, &sound);
        system.add_mouth(SOUND_A, MouthCurve::analyze(&sound));
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        let here = [actor_at(Vec3::ZERO)];
        system.update(&frame(&here, &play(CueTarget::On(ACTOR))), &mut rng);
        // Half way through the sound, the first time round and the fourth.
        for frames in [15, 90] {
            for _ in 0..frames {
                system.update(&frame(&here, &[]), &mut rng);
            }
            let gain_db = system.backend().calls().iter().rev().find_map(|call| match *call {
                MockCall::SetBusGain { bus, gain_db, .. } if bus == music_bus() => Some(gain_db),
                _ => None,
            });
            assert!(gain_db.is_some_and(|gain| (gain + 9.0).abs() < 0.2), "{gain_db:?}");
            let voice = system.playing().next().expect("the loop plays on");
            assert!((voice.seconds - 0.25).abs() < 0.02, "{}", voice.seconds);
        }
    }

    /// M6 U3: the caps are held to what there's room for.
    #[test]
    fn the_caps_stay_within_the_room() {
        let mut system = system_with(plain_cue());
        assert_eq!(system.voice_caps(), VoiceCaps::MAX);
        system.set_voice_caps(VoiceCaps { real: 0, virtual_voices: 1_000 });
        assert_eq!(system.voice_caps(), VoiceCaps { real: 1, virtual_voices: MAX_VIRTUAL_VOICES as u16 });
    }

    /// M6 U5: a room 5 m ahead, of the shipped `shelter` unless named otherwise.
    fn shelter(reverb: &str) -> [crate::Room; 1] {
        [crate::Room {
            position: Vec3::new(0.0, 0.0, -5.0),
            shape: crate::RoomShape::Box { half_extents: Vec3::splat(2.0) },
            priority: 0,
            reverb: Name::new(reverb),
            outdoor: false,
            fade: 0.4,
        }]
    }

    fn at<'a>(
        listener: Vec3,
        rooms: &'a [crate::Room],
        emitters: &'a [Emitter],
        cues: &'a [CueRequest],
    ) -> AudioFrame<'a> {
        AudioFrame {
            listener: Listener { position: listener, ..Listener::default() },
            rooms: Rooms { rooms, origin: Vec3::ZERO },
            ..frame(emitters, cues)
        }
    }

    fn rooms_asked(calls: &[MockCall]) -> Vec<(Option<f32>, Duration)> {
        calls
            .iter()
            .filter_map(|call| match *call {
                MockCall::SetRoom { feedback, fade } => Some((feedback, fade)),
                _ => None,
            })
            .collect()
    }

    /// M6 U5: the listener's room plays its reverb from the frame it's entered, over its fade, once; leaving
    /// fades it out over the same.
    #[test]
    fn the_listeners_room_plays_its_reverb_and_leaving_fades_it_out() {
        let mut system = system_with(plain_cue());
        system.set_mix(&shipped()).unwrap();
        system.backend_mut().take_calls();
        let mut rng = CueRng::new(1);
        let rooms = shelter("shelter");
        let fade = Duration::from_secs_f32(0.4);
        system.update(&at(Vec3::ZERO, &rooms, &[], &[]), &mut rng);
        assert_eq!(rooms_asked(&system.backend_mut().take_calls()), []);
        for _ in 0..3 {
            system.update(&at(Vec3::new(0.5, 0.0, -5.0), &rooms, &[], &[]), &mut rng);
        }
        assert_eq!(rooms_asked(&system.backend_mut().take_calls()), [(Some(0.72), fade)]);
        system.update(&at(Vec3::ZERO, &rooms, &[], &[]), &mut rng);
        assert_eq!(rooms_asked(&system.backend_mut().take_calls()), [(None, fade)]);
        assert_eq!((system.stats().room_changes, system.stats().reverbs_unknown), (2, 0));
    }

    #[test]
    fn the_latest_room_controls_the_exit_fade_even_with_the_same_reverb() {
        let mut system = system_with(plain_cue());
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        let [first] = shelter("shelter");
        let second = crate::Room { position: Vec3::X * 5.0, fade: 0.1, ..first };
        let rooms = [first, second];
        for point in [first.position, second.position, Vec3::ZERO] {
            system.update(&at(point, &rooms, &[], &[]), &mut rng);
        }
        assert_eq!(
            rooms_asked(&system.backend_mut().take_calls()),
            [(Some(0.72), Duration::from_secs_f32(first.fade)), (None, Duration::from_secs_f32(second.fade)),]
        );
    }

    /// M6 U5: a room naming a reverb the mix hasn't plays none, counted once a visit.
    #[test]
    fn a_room_of_a_reverb_the_mix_hasnt_plays_none_and_is_counted() {
        let mut system = system_with(plain_cue());
        system.set_mix(&shipped()).unwrap();
        system.backend_mut().take_calls();
        let mut rng = CueRng::new(1);
        let rooms = shelter("cellar");
        for _ in 0..3 {
            system.update(&at(Vec3::new(0.0, 0.0, -5.0), &rooms, &[], &[]), &mut rng);
        }
        assert_eq!(rooms_asked(&system.backend_mut().take_calls()), []);
        assert_eq!((system.stats().room_changes, system.stats().reverbs_unknown), (0, 1));
    }

    #[test]
    fn a_room_send_follows_both_edges_of_a_duck_on_the_same_update() {
        let mut system = speaker(1.0);
        system.add_cue(OTHER, plain_cue());
        let mut mix = shipped();
        mix.ducking[0].attack = 0.0;
        mix.ducking[0].release = 0.0;
        system.set_mix(&mix).unwrap();
        system.backend_mut().take_calls();
        let mut rng = CueRng::new(1);
        let rooms = shelter("shelter");
        let effect = [CueRequest::new(OTHER, CueTarget::Flat)];
        let room = at(rooms[0].position, &rooms, &[], &[]);
        system.update(&AudioFrame { cues: &effect, speech: greet(1, false), ..room }, &mut rng);
        let bus = BusId::category(Bus::Sfx);
        for gain_db in [-4.0, 0.0] {
            let calls = system.backend_mut().take_calls();
            assert!(calls.contains(&MockCall::SetBusGain { bus, gain_db, fade: BUS_FADE }), "{calls:?}");
            let send = calls.iter().find_map(|call| match call {
                MockCall::SetVoice { slot: VoiceSlot(0), params } => Some(params.send_db),
                _ => None,
            });
            assert_eq!(send, Some(-10.0 + gain_db), "{calls:?}");
            system.update(&room, &mut rng);
        }
        assert!(system.backend().calls().is_empty());
    }

    /// M6 U5: a voice reaches the room's reverb by its bus's level, and only from the listener's space; with no
    /// room playing, none does.
    #[test]
    fn a_voice_reaches_the_reverb_from_the_listeners_space_by_its_bus() {
        let mut system = system_with(placed_cue());
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        let rooms = shelter("shelter");
        let mut send = |listener: Vec3, actor: Vec3| {
            let here = [actor_at(actor)];
            system.backend_mut().take_calls();
            system.update(&at(listener, &rooms, &here, &play(CueTarget::On(ACTOR))), &mut rng);
            let send = started(&mut system).send_db;
            system.stop_voices();
            send
        };
        let (room, inside) = (Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, -4.0));
        let sfx = shipped().room_db(Bus::Sfx.index()).unwrap();
        assert!((send(room, inside) - sfx).abs() < 0.01);
        assert_eq!(send(room, Vec3::new(0.0, 0.0, 3.0)), SILENCE_DB, "from outdoors");
        assert_eq!(send(Vec3::ZERO, inside), SILENCE_DB, "no room plays outdoors");
    }

    /// M6 U5: the tier's reverb count reaches the backend once a change, held to one or two.
    #[test]
    fn the_reverb_slots_reach_the_backend_once_a_change() {
        let mut system = system_with(plain_cue());
        system.set_reverb_slots(0);
        system.set_reverb_slots(1);
        system.set_reverb_slots(5);
        let calls = system.backend_mut().take_calls();
        assert_eq!(calls, [MockCall::SetReverbSlots(1), MockCall::SetReverbSlots(2)]);
    }

    const CURVE: OcclusionCurve =
        OcclusionCurve { open_hz: 16_000.0, closed_hz: 1_000.0, closed_db: -12.0, attack: 0.1, release: 0.2 };

    fn occluding(cue: Cue, curve: Option<OcclusionCurve>) -> AudioSystem<MockBackend> {
        let mut system = system_with(cue);
        system.set_mix(&Mix { occlusion: curve, ..Mix::plain() }).unwrap();
        system.backend_mut().take_calls();
        system
    }

    fn closed_by(occlusion: f32) -> Emitter {
        Emitter { occlusion, ..actor_at(Vec3::NEG_Z) }
    }

    /// The parameters of the last voice moved since the last `take_calls`, if one was.
    fn moved_to(system: &mut AudioSystem<MockBackend>) -> Option<VoiceParams> {
        system.backend_mut().take_calls().into_iter().rev().find_map(|call| match call {
            MockCall::SetVoice { params, .. } => Some(params),
            _ => None,
        })
    }

    #[track_caller]
    fn assert_heard_through(params: VoiceParams, occlusion: f32) {
        let (db, hz) = occluded(&CURVE, occlusion);
        assert!((params.gain_db - db).abs() < 1e-4, "{} dB at {occlusion}, not {db}", params.gain_db);
        assert!(
            params.low_pass_hz == hz || (params.low_pass_hz - hz).abs() < 1e-2,
            "{} Hz, not {hz}",
            params.low_pass_hz
        );
    }

    /// M6 U6: the curve, exactly: open at 0 with the low-pass out of the voice, the closed cutoff and gain at 1, and
    /// between them along the log of frequency and along decibels.
    #[test]
    fn occlusion_maps_through_the_curve_exactly() {
        assert_eq!(occluded(&CURVE, 0.0), (0.0, f32::INFINITY));
        let (db, hz) = occluded(&CURVE, 1.0);
        assert_eq!(db, -12.0);
        assert!((hz - 1_000.0).abs() < 1e-2, "{hz}");
        let (db, hz) = occluded(&CURVE, 0.5);
        assert_eq!(db, -6.0);
        assert!((hz - 4_000.0).abs() < 1e-1, "halfway is the geometric mean: {hz}");
        let (_, hz) = occluded(&CURVE, 0.25);
        assert!((hz - 8_000.0).abs() < 1e-1, "a quarter of the way is one octave of the four down: {hz}");
    }

    /// M6 U6: a voice sounding on an emitter follows its occlusion by the attack as it closes and the release as it
    /// opens, at a steady rate, the voice's gain and low-pass by the curve all the way.
    #[test]
    fn a_sounding_voice_closes_over_the_attack_and_opens_over_the_release() {
        let mut system = occluding(plain_cue(), Some(CURVE));
        let mut rng = CueRng::new(1);
        system.update(&frame(&[closed_by(0.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_heard_through(started(&mut system), 0.0);
        let mut expected = 0.0f32;
        let mut frames = 0;
        while expected < 1.0 {
            system.update(&frame(&[closed_by(1.0)], &[]), &mut rng);
            expected = (expected + FRAME / CURVE.attack + OCCLUSION_DUST).min(1.0);
            frames += 1;
            let heard = system.heard_occlusion(ACTOR).unwrap();
            assert!((heard - expected).abs() < 1e-5, "frame {frames}: {heard}, not {expected}");
            if let Some(params) = moved_to(&mut system) {
                assert_heard_through(params, heard);
            }
        }
        assert!(
            frames <= (CURVE.attack / FRAME).ceil() as usize,
            "closed within its attack: {frames} frames"
        );
        while expected > 0.0 {
            system.update(&frame(&[closed_by(0.0)], &[]), &mut rng);
            expected = (expected - FRAME / CURVE.release - OCCLUSION_DUST).max(0.0);
            frames += 1;
            let heard = system.heard_occlusion(ACTOR).unwrap();
            assert!((heard - expected).abs() < 1e-5, "frame {frames}: {heard}, not {expected}");
            if let Some(params) = moved_to(&mut system) {
                assert_heard_through(params, heard);
            }
        }
        assert_eq!(
            system.voices[0].sent.low_pass_hz,
            f32::INFINITY,
            "open again, the low-pass out of the voice"
        );
    }

    /// M6 U6: with nothing sounding on it, an emitter takes what was measured at once, so a cue starting on one
    /// behind a block starts closed; a voice flat or at a point is never occluded, and a mix with no curve occludes
    /// nothing.
    #[test]
    fn a_voice_starts_as_closed_as_its_emitter_and_only_on_one() {
        let mut system = occluding(plain_cue(), Some(CURVE));
        let mut rng = CueRng::new(1);
        let closed = [closed_by(1.0)];
        assert!(!system.has_voice(ACTOR));
        system.update(&frame(&closed, &play(CueTarget::On(ACTOR))), &mut rng);
        assert_heard_through(started(&mut system), 1.0);
        assert!(system.has_voice(ACTOR));
        system.stop_voices();
        for target in [CueTarget::Flat, CueTarget::At(Vec3::NEG_Z)] {
            system.update(&frame(&closed, &play(target)), &mut rng);
            assert_eq!(started(&mut system), VoiceParams::NEUTRAL, "{target:?}");
        }
        assert!(!system.has_voice(ACTOR), "voices elsewhere aren't the emitter's");

        let mut plain = occluding(plain_cue(), None);
        assert!(!plain.occludes() && system.occludes());
        plain.update(&frame(&closed, &play(CueTarget::On(ACTOR))), &mut rng);
        assert_eq!(started(&mut plain), VoiceParams::NEUTRAL);
        for nonsense in [f32::NAN, -3.0] {
            system.stop_voices();
            system.update(&frame(&[closed_by(nonsense)], &play(CueTarget::On(ACTOR))), &mut rng);
            assert_heard_through(started(&mut system), 0.0);
        }
        system.stop_voices();
        system.update(&frame(&[closed_by(7.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_heard_through(started(&mut system), 1.0);
    }

    const WET: Name = Name::new("wetness");

    fn point(at: f32, value: f32) -> CurvePoint {
        CurvePoint { at, value }
    }

    fn wet_curve(target: CurveTarget, points: Vec<CurvePoint>) -> CueCurve {
        CueCurve { on: "wetness".to_owned(), target, points, default: 0.0 }
    }

    /// A cue with every target on `wetness`: 0 to -12 dB, a rate of 1 to 0.5, open to 1 kHz from 0.5 on, and the
    /// send 0 to -6 dB.
    fn curved_cue() -> Cue {
        Cue {
            curves: vec![
                wet_curve(CurveTarget::Volume, vec![point(0.0, 0.0), point(1.0, -12.0)]),
                wet_curve(CurveTarget::Pitch, vec![point(0.0, 1.0), point(1.0, 0.5)]),
                wet_curve(CurveTarget::LowPass, vec![point(0.5, 20_000.0), point(1.0, 1_000.0)]),
                wet_curve(CurveTarget::Send, vec![point(0.0, 0.0), point(1.0, -6.0)]),
            ],
            ..plain_cue()
        }
    }

    fn wet(value: f32) -> EmitterParameters {
        EmitterParameters::NONE.with(WET, ParameterValue::Number(value))
    }

    fn wet_actor(value: f32) -> Emitter {
        Emitter { parameters: wet(value), ..actor_at(Vec3::NEG_Z) }
    }

    /// M6 U4b: a live voice follows each of its curves at its emitter's parameter, exactly at the curve's ends and
    /// between its points, each frame its value moves sending it one change; a value that stays sends nothing.
    #[test]
    fn a_live_voice_follows_its_curves() {
        let mut system = system_with(curved_cue());
        let mut rng = CueRng::new(1);
        system.update(&frame(&[wet_actor(0.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        let first = started(&mut system);
        assert_eq!((first.gain_db, first.pitch, first.low_pass_hz), (0.0, 1.0, f32::INFINITY));
        assert_eq!(system.stats().voices_following, 1);
        for (value, gain_db, pitch, hz) in [
            (0.25, -3.0, 0.875, f32::INFINITY),
            (0.75, -9.0, 0.625, 20_000.0_f32.sqrt() * 1_000.0_f32.sqrt()),
            (1.0, -12.0, 0.5, 1_000.0),
        ] {
            system.update(&frame(&[wet_actor(value)], &[]), &mut rng);
            let calls = system.backend_mut().take_calls();
            let sets: Vec<VoiceParams> = calls
                .iter()
                .filter_map(|call| match call {
                    MockCall::SetVoice { params, .. } => Some(*params),
                    _ => None,
                })
                .collect();
            let [params] = sets[..] else { panic!("at {value}: {calls:?}") };
            assert_eq!((params.gain_db, params.pitch), (gain_db, pitch), "at {value}");
            assert!(
                params.low_pass_hz == hz || (params.low_pass_hz / hz - 1.0).abs() < 1e-5,
                "at {value}: {}",
                params.low_pass_hz
            );
        }
        // Past its last point it's held there, so nothing moves and nothing is sent.
        system.update(&frame(&[wet_actor(4.0)], &[]), &mut rng);
        assert_eq!(moved_to(&mut system), None, "nothing moved, nothing sent");
    }

    /// M6 U4b: a voice reads its emitter's value first, then the frame's, then its start's, then the curve's default.
    #[test]
    fn a_voice_reads_its_emitter_then_the_frame_then_its_start() {
        let cue = Cue {
            curves: vec![CueCurve {
                default: 0.5,
                ..wet_curve(CurveTarget::Volume, vec![point(0.0, 0.0), point(1.0, -12.0)])
            }],
            ..plain_cue()
        };
        let mut system = system_with(cue);
        let mut rng = CueRng::new(1);
        let asked = [CueRequest::new(CUE, CueTarget::On(ACTOR)).with(WET, ParameterValue::Number(0.25))];
        let dry = actor_at(Vec3::NEG_Z);
        system.update(&frame(&[dry], &asked), &mut rng);
        assert_eq!(started(&mut system).gain_db, -3.0, "the start's");
        let rain = FrameParameters::NONE.with(WET, ParameterValue::Number(0.75));
        system.update(&AudioFrame { parameters: rain, ..frame(&[dry], &[]) }, &mut rng);
        assert_eq!(moved_to(&mut system).map(|params| params.gain_db), Some(-9.0), "the frame's");
        system.update(&AudioFrame { parameters: rain, ..frame(&[wet_actor(1.0)], &[]) }, &mut rng);
        assert_eq!(moved_to(&mut system).map(|params| params.gain_db), Some(-12.0), "the emitter's");
        system.update(&frame(&[dry], &[]), &mut rng);
        assert_eq!(moved_to(&mut system).map(|params| params.gain_db), Some(-3.0), "the start's again");

        system.stop_voices();
        system.update(&frame(&[dry], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_eq!(started(&mut system).gain_db, -6.0, "with none, the curve's default");
        system.update(&AudioFrame { parameters: rain, ..frame(&[], &play(CueTarget::Flat)) }, &mut rng);
        assert_eq!(started(&mut system).gain_db, -9.0, "a flat voice reads the frame's");
    }

    /// M6 U4b: the lower of a low-pass curve's cutoff and occlusion's wins, and their gains add.
    #[test]
    fn the_lower_cutoff_wins_against_occlusion() {
        let cue = Cue {
            curves: vec![
                wet_curve(CurveTarget::LowPass, vec![point(0.0, 20_000.0), point(1.0, 500.0)]),
                wet_curve(CurveTarget::Volume, vec![point(0.0, 0.0), point(1.0, -3.0)]),
            ],
            ..plain_cue()
        };
        let mut system = occluding(cue, Some(CURVE));
        let mut rng = CueRng::new(1);
        let closed = |wetness: f32| Emitter { parameters: wet(wetness), ..closed_by(1.0) };
        system.update(&frame(&[closed(0.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_heard_through(started(&mut system), 1.0);
        system.update(&frame(&[closed(1.0)], &[]), &mut rng);
        let params = moved_to(&mut system).expect("the curve moved it");
        assert!((params.low_pass_hz - 500.0).abs() < 1e-2, "the curve's is lower: {}", params.low_pass_hz);
        assert!((params.gain_db - (CURVE.closed_db - 3.0)).abs() < 1e-4, "{}", params.gain_db);
        let open = |wetness: f32| Emitter { parameters: wet(wetness), ..closed_by(0.0) };
        system.update(&frame(&[open(1.0)], &[]), &mut rng);
        for _ in 0..30 {
            system.update(&frame(&[open(1.0)], &[]), &mut rng);
        }
        system.backend_mut().take_calls();
        system.update(&frame(&[closed(1.0)], &[]), &mut rng);
        let params = moved_to(&mut system).expect("closing moved it");
        assert!(
            (params.low_pass_hz - 500.0).abs() < 1e-2,
            "still the curve's, under occlusion's opening: {}",
            params.low_pass_hz
        );
    }

    /// M6 U4b: a send curve moves what reaches the room's reverb, and sends nothing where nothing would.
    #[test]
    fn a_send_curve_moves_the_rooms_send() {
        let mut system = system_with(Cue { attenuation: placed_cue().attenuation, ..curved_cue() });
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        let rooms = shelter("shelter");
        let (room, inside) = (Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, -4.0));
        let sfx = shipped().room_db(Bus::Sfx.index()).unwrap();
        let here = |wetness| [Emitter { parameters: wet(wetness), ..actor_at(inside) }];
        system.backend_mut().take_calls();
        system.update(&at(room, &rooms, &here(1.0), &play(CueTarget::On(ACTOR))), &mut rng);
        assert!((started(&mut system).send_db - (sfx - 6.0)).abs() < 0.01);
        system.update(&at(Vec3::ZERO, &rooms, &here(1.0), &[]), &mut rng);
        assert_eq!(moved_to(&mut system).map(|params| params.send_db), Some(SILENCE_DB), "no room outdoors");
    }

    /// M6 U4b: a blend's voices follow its parameter live by equal power; a cue with no curves or blend follows
    /// nothing and sends nothing new.
    #[test]
    fn a_blend_moves_its_share_live() {
        let blend = CueNode::Blend(BlendNode {
            on: "wetness".to_owned(),
            points: vec![
                BlendPoint { at: 0.0, play: CueNode::Sound(SOUND_A) },
                BlendPoint { at: 1.0, play: CueNode::Sound(SOUND_B) },
            ],
        });
        let mut system = system_with(Cue { play: blend, ..plain_cue() });
        let mut rng = CueRng::new(1);
        system.update(&frame(&[wet_actor(0.5)], &play(CueTarget::On(ACTOR))), &mut rng);
        let starts: Vec<(AssetId, f32)> = system
            .backend_mut()
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::StartVoice { sound, params, .. } => Some((sound, params.gain_db)),
                _ => None,
            })
            .collect();
        let db = |share: f32| if share > 0.0 { (20.0 * share.log10()).max(SILENCE_DB) } else { SILENCE_DB };
        // Gains within a few ulps: the libm a test is built with can round differently from the one the code
        // runs on (x86-64's glibc and Apple's differ in the last place).
        let near = |got: &[f32], want: [f32; 2]| {
            got.len() == 2 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5)
        };
        let half = 0.5 * std::f32::consts::FRAC_PI_2;
        let sounds: Vec<AssetId> = starts.iter().map(|&(sound, _)| sound).collect();
        let gains: Vec<f32> = starts.iter().map(|&(_, gain)| gain).collect();
        assert_eq!(sounds, [SOUND_A, SOUND_B]);
        assert!(near(&gains, [db(half.cos()), db(half.sin())]), "{starts:?}");
        assert_eq!(system.stats().voices_following, 2);
        for wetness in [0.25_f32, 0.9, 1.0] {
            system.update(&frame(&[wet_actor(wetness)], &[]), &mut rng);
            let sets: Vec<f32> = system
                .backend_mut()
                .take_calls()
                .into_iter()
                .filter_map(|call| match call {
                    MockCall::SetVoice { params, .. } => Some(params.gain_db),
                    _ => None,
                })
                .collect();
            let angle = wetness * std::f32::consts::FRAC_PI_2;
            assert!(near(&sets, [db(angle.cos()), db(angle.sin())]), "at {wetness}: {sets:?}");
        }

        let mut plain = system_with(plain_cue());
        plain.update(&frame(&[wet_actor(0.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        plain.update(&frame(&[wet_actor(1.0)], &[]), &mut rng);
        assert_eq!(plain.stats().voices_following, 0);
        assert!(
            !plain.backend_mut().take_calls().iter().any(|call| matches!(call, MockCall::SetVoice { .. }))
        );
    }

    /// A looped blend of the two sounds along `wetness`, with [`curved_cue`]'s four curves on it.
    fn wet_bed(play: CueNode) -> Cue {
        Cue { play, looped: true, ..curved_cue() }
    }

    fn wet_blend() -> CueNode {
        CueNode::Blend(BlendNode {
            on: "wetness".to_owned(),
            points: vec![
                BlendPoint { at: 0.0, play: CueNode::Sound(SOUND_A) },
                BlendPoint { at: 1.0, play: CueNode::Sound(SOUND_B) },
            ],
        })
    }

    fn heard_now(system: &AudioSystem<MockBackend>) -> Vec<VoiceParams> {
        system.voices.iter().map(|voice| voice.params).collect()
    }

    /// M6 U4b: a cue added again with another tree while its looped blend plays (an editor's hot reload) leaves
    /// its voices sounding as they did: started dry, made wet, their shares and curves where the wet has them are
    /// held, the frame after and with the parameter moving on, rather than the old tree's places being read in
    /// the new one or the start's shares coming back. They stop following; a new start follows the new tree.
    #[test]
    fn a_replaced_cue_keeps_what_its_voices_sound_like() {
        let mut system = system_with(wet_bed(wet_blend()));
        let mut rng = CueRng::new(1);
        system.update(&frame(&[wet_actor(0.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        system.update(&frame(&[wet_actor(0.75)], &[]), &mut rng);
        let wet = heard_now(&system);
        assert_eq!(wet.len(), 2);
        assert!(wet[1].gain_db > wet[0].gain_db, "wet, the heavy loop is the louder: {wet:?}");
        assert!(wet[0].pitch < 1.0 && wet[0].low_pass_hz.is_finite(), "the curves are under way: {wet:?}");
        assert_eq!(system.stats().voices_following, 2);

        // A node ahead of the blend moves every place in the tree along by one.
        system.add_cue(CUE, wet_bed(CueNode::Layer(vec![CueNode::Sound(SOUND_B), wet_blend()])));
        system.backend_mut().take_calls();
        for wetness in [0.75, 0.0, 1.0] {
            system.update(&frame(&[wet_actor(wetness)], &[]), &mut rng);
            assert_eq!(heard_now(&system), wet, "at {wetness}, as they were");
            assert_eq!(system.stats().voices_following, 0);
        }
        assert!(
            !system.backend_mut().take_calls().iter().any(|call| matches!(call, MockCall::SetVoice { .. })),
            "nothing was sent"
        );
        system.update(&frame(&[wet_actor(1.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_eq!(system.stats().voices_following, 3, "the new start follows the new tree");
    }

    /// M6 U4b: a cue added again with the same tree and curves (its priority edited) leaves its voices following.
    #[test]
    fn a_cue_added_again_unchanged_keeps_its_voices_following() {
        let mut system = system_with(wet_bed(wet_blend()));
        let mut rng = CueRng::new(1);
        system.update(&frame(&[wet_actor(0.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        system.add_cue(CUE, Cue { priority: 200, ..wet_bed(wet_blend()) });
        system.backend_mut().take_calls();
        system.update(&frame(&[wet_actor(1.0)], &[]), &mut rng);
        assert_eq!(system.stats().voices_following, 2);
        let mut alone = system_with(wet_bed(wet_blend()));
        alone.update(&frame(&[wet_actor(0.0)], &play(CueTarget::On(ACTOR))), &mut CueRng::new(1));
        alone.update(&frame(&[wet_actor(1.0)], &[]), &mut CueRng::new(1));
        assert_eq!(heard_now(&system), heard_now(&alone), "as a cue never added again follows");

        // The same tree with one curve edited: the voices hold where they are, as with another tree.
        let wet_now = heard_now(&system);
        let mut edited = wet_bed(wet_blend());
        edited.curves[0] = wet_curve(CurveTarget::Volume, vec![point(0.0, 0.0), point(1.0, -3.0)]);
        system.add_cue(CUE, edited);
        for wetness in [1.0, 0.5] {
            system.update(&frame(&[wet_actor(wetness)], &[]), &mut rng);
            assert_eq!(
                heard_now(&system),
                wet_now,
                "at {wetness}, with only its curves edited, as they were"
            );
            assert_eq!(system.stats().voices_following, 0);
        }
    }

    /// M6 U4b: a cue replaced while its voice plays in a room holds what its send curve made of the room's send.
    #[test]
    fn a_replaced_cue_holds_its_send_into_the_room() {
        let cue = || Cue { attenuation: placed_cue().attenuation, looped: true, ..curved_cue() };
        let mut system = system_with(cue());
        system.set_mix(&shipped()).unwrap();
        let mut rng = CueRng::new(1);
        let rooms = shelter("shelter");
        let (room, inside) = (Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, -4.0));
        let sfx = shipped().room_db(Bus::Sfx.index()).unwrap();
        let here = |wetness| [Emitter { parameters: wet(wetness), ..actor_at(inside) }];
        system.update(&at(room, &rooms, &here(1.0), &play(CueTarget::On(ACTOR))), &mut rng);
        let sent = heard_now(&system)[0].send_db;
        assert!((sent - (sfx - 6.0)).abs() < 0.01, "the curve's 6 dB off the room's send: {sent}");

        let mut edited = cue();
        edited.curves[3] = wet_curve(CurveTarget::Send, vec![point(0.0, 0.0), point(1.0, -20.0)]);
        system.add_cue(CUE, edited);
        for wetness in [1.0, 0.0] {
            system.update(&at(room, &rooms, &here(wetness), &[]), &mut rng);
            assert_eq!(heard_now(&system)[0].send_db, sent, "at {wetness}, the send held");
        }
    }

    /// M6 U4b: a voice's volume, the cue's pick and its curves' together, never passes the loudest a cue may ask
    /// for, however loud each is alone.
    #[test]
    fn a_voices_volume_never_passes_the_loudest_a_cue_may_ask_for() {
        let loud = Cue {
            volume_db: [MAX_VOLUME_DB, MAX_VOLUME_DB],
            curves: vec![wet_curve(CurveTarget::Volume, vec![point(0.0, MAX_VOLUME_DB)])],
            ..plain_cue()
        };
        let mut system = system_with(loud);
        let mut rng = CueRng::new(1);
        system.update(&frame(&[wet_actor(0.0)], &play(CueTarget::On(ACTOR))), &mut rng);
        assert_eq!(started(&mut system).gain_db, MAX_VOLUME_DB);
    }

    /// M6 U15, after its review: a device's latency past [`MAX_DEVICE_LATENCY`] is a misreport, read as the bound in
    /// the estimate and its stats, while the device's own status keeps the figure it gave.
    #[test]
    fn a_device_latency_past_half_a_second_reads_as_half_a_second() {
        let mut system = system_with(plain_cue());
        let mut rng = CueRng::new(1);
        system.backend_mut().set_latency(Duration::from_secs(2));
        system.update(&frame(&[], &[]), &mut rng);
        assert_eq!(system.output_latency().device, MAX_DEVICE_LATENCY);
        assert_eq!(system.stats().latency.device, MAX_DEVICE_LATENCY);
        assert_eq!(
            system.stats().device.latency,
            Duration::from_secs(2),
            "the raw figure, for the stats line"
        );
        system.backend_mut().set_latency(Duration::from_millis(180));
        system.update(&frame(&[], &[]), &mut rng);
        assert_eq!(system.stats().latency.device, Duration::from_millis(180), "a Bluetooth device's own");
    }
}
