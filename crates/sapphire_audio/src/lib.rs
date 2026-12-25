//! Audio (spec §5.15, layer L3): cues in, sound out, with the mix in step with the game's clocks.
//!
//! ```text
//! AudioFrame (plain data, once a frame): listener, emitters, world time scale, snapshots asked
//!     │                                    for, cue and line requests, the score and its phase
//! AudioSystem: picks variation, attenuates and pans, moves the mix's snapshots and ducks, drives
//!     │        hitstop, routes lines by the voice language, fades stems on the bar
//!     │  AudioBackend: plain numbers per voice and bus, and the mix's buses made once
//!     ├── KiraBackend<CpalOutput>: kira's mixer on the audio device, each voice the engine's own
//!     ├── KiraBackend<OfflineOutput>: the same mixer, rendered by a test with no device
//!     └── MockBackend: writes down what was asked
//! ```
//!
//! # Owns
//!
//! - The [`AudioBackend`] trait, kira's backend and the mock, and what pulls kira's audio
//!   ([`CpalOutput`], [`OfflineOutput`]).
//! - **The voice** (M6 U1): every sound plays as the engine's own sound on kira's public `Sound` trait,
//!   holding its samples in their authored channels as 16-bit integers where they fit, with its own
//!   low-pass, and counted in [`AudioStats::decoded_bytes`].
//! - **Streams** (M6 U8a): a sound added to be streamed ([`AudioSystem::add_streamed_sound`]) stays its cooked file,
//!   and each voice of it reads a ring of a pool of [`MAX_STREAMS`] that one audio-IO worker keeps filled, decoding
//!   the file as it plays; it plays what the whole sound would, sample for sample, and counts in [`StreamStats`].
//!   Which sounds stream is one rule over the cooked fields ([`Holding::of`], M6 U8b): a score's stems and the voice
//!   lines' sounds, but for one under [`SHORTEST_STREAMED`] and a loop whose lead-in passes [`LONGEST_LEAD_IN`].
//! - **Cue playback** ([`AudioSystem`]): a [`Cue`](sapphire_assets::cue::Cue)'s variation, picked
//!   from randomness the caller owns ([`CueRandom`], [`CueRng`]), and voices placed by distance and
//!   side from the [`Listener`], following their [`Emitter`] by [`EmitterId`].
//! - **The cue's tree** (M6 U4a): each start walks its [`CueNode`](sapphire_assets::cue::CueNode)s, random, sequence,
//!   layer, switch and blend, laid out flat as the cue is added, reading the [`CueParameters`] it was asked with,
//!   and draws the same count of numbers whatever the tree; the sounds it reaches are its voices, counted once
//!   toward a limit.
//! - **Live parameters and curves** (M6 U4b): a cue's [`CueCurve`](sapphire_assets::cue::CueCurve)s move its voices'
//!   volume, pitch, low-pass and send as they play, and a blend's share follows its parameter, each reading its
//!   emitter's [`EmitterParameters`], then the frame's [`FrameParameters`], then its start's [`CueParameters`]. A
//!   voice following none looks nothing up, but every voice carries what following needs, so each is larger than
//!   U4a's (spec §5.15's "As built (M6 U4b)" says by how much and how it's priced). All of it on the calling
//!   thread, in [`AudioSystem::update`].
//! - **The mix** (M6 U2): a [`Mix`](sapphire_assets::mix::Mix) document's bus tree under the five categories,
//!   each bus's effects and reverb sends, made once on the mixer ([`AudioSystem::set_mix`]); its snapshots,
//!   offsets to buses moved by attack, release and priority, asked for by name ([`AudioFrame::snapshots`],
//!   [`PAUSE_SNAPSHOT`]) or following the world clock, as the perfect dodge's slow motion does; its ducking
//!   rules, following the cooked mouth curve of each voice line at its playhead; and its output profiles
//!   ([`AudioSystem::set_output_profile`]). With no mix given it's [`Mix::plain`](sapphire_assets::mix::Mix::plain).
//! - **Voice limits** (M6 U3): each voice ranked by its cue's priority and how loud it is at the listener;
//!   a cue's own [`Limit`](sapphire_assets::cue::Limit) and its mix voice group's, by Unreal's rules; the
//!   quality tier's [`VoiceCaps`] on voices mixed and kept; and virtual voices, kept unmixed with their
//!   playhead counted on, that come back where they would be, fading in over [`VIRTUAL_FADE`].
//! - **Occlusion** (M6 U6): each [`Emitter`] carries how closed it is to the listener, 0 to 1, as its caller
//!   measured it; its voices move toward that by the mix's [`OcclusionCurve`](sapphire_assets::mix::OcclusionCurve),
//!   a low-pass and a gain over an attack and a release, through the voice's own low-pass. A voice flat or at a
//!   point is never occluded. [`AudioSystem::has_voice`] says which emitters are worth measuring.
//! - **Clock-aware audio:** snapshots driven by the world time scale, and each actor's hitstop, which ducks or
//!   freezes the voices attached to it as their cue says. The inputs are plain numbers per frame.
//! - **Music** (M3 A1): a [`Score`](sapphire_assets::score::Score)'s stems loop together on the
//!   music bus from one kira clock, and a phase asked for by name ([`MusicRequest`]) fades the stems
//!   it changes on the clock's next bar line, at least [`LEAD_SECONDS`] ahead, in the mixer's own time. A phase
//!   in another segment (M6 U9) moves by the score's transition: the new segment's stems start on the next bar
//!   or beat line, the old ones fade from it, and the transition's stinger, a cue on the music bus, lands on the
//!   same line. The score's intensity, a frame parameter, sets each stem's level along its curve, eased over
//!   [`INTENSITY_TWEEN`].
//! - **Voice lines** (M3 A1): [`VoiceRoute`] holds each language's
//!   [`VoiceLines`](sapphire_assets::voice::VoiceLines) and answers a [`LineKey`] in the voice
//!   language the player chose, which is not the text's, or where that lacks the line in the base language
//!   (M6 U13a, [`Spoken`]), each fallback counted in [`AudioStats`]; the mix's ducking rules take the music down
//!   under it.
//!   Each update says which lines it started and how long each plays ([`AudioSystem::heard_lines`], M6 U14),
//!   which is what a caption lasts.
//! - **A conversation's line** (M5 C6): one [`SpeechRequest`] at a time, started, held by a pause and cut
//!   by the next or by none, with its playhead counted here in the real seconds its voice has played
//!   ([`AudioSystem::speaking`]), so a face can read the sound's mouth curve at it without asking the
//!   audio thread anything. It's read as heard (M6 U15): where the playhead was the [`OutputLatency`] ago, the
//!   master's look-ahead, the device's latency as its callbacks say and the player's audio delay.
//! - **Stats** ([`AudioStats`], rule R9): the update's time against spec §3.2's budget, voices,
//!   dropped cues, lines and phase changes, and what the device has done ([`DeviceStatus`]).
//!
//! # Does not own
//!
//! - Cooked sounds and cue documents: `sapphire_assets`, as plain data, so the cooker links no
//!   mixer. Loading them: the app, through its asset server.
//! - ECS: the app or `sapphire_gameplay` fills an [`AudioFrame`] however it likes.
//! - The OS's audio session (iOS's category and interruptions, Android's context under SDL's entry):
//!   `sapphire_platform`, whose results the app hands to [`AudioSystem::set_background`] and
//!   [`AudioSystem::set_interrupted`].
//! - Measuring occlusion: the stage casts its rays against the collision world (`sapphire_stage::audio`) and
//!   fills [`Emitter::occlusion`] and [`AudioStats::occlusion`]. This crate has no physics.
//! - What phase a fight is in, and which lines a game speaks when: the caller says, by name and key.
//!   The simulation never waits on audio, and nothing here reaches it.
//!
//! # Threads and cost
//!
//! kira mixes on the device's callback, never on a job thread, and [`AudioSystem::update`] only
//! writes lock-free commands to it. Nothing here runs until an app makes a system: an app without
//! audio has no thread, no device and no cost but the code's size.
//!
//! The audio-IO worker (`sapphire-audio-io`, M6 U8a) is one thread for every stream, started with the first streamed
//! sound, so an app that streams nothing has none. It wakes every [`STREAM_WAKE`], and at once when a stream opens,
//! tops every ring up and sleeps; the audio thread only reads rings and never wakes it. Its scheduling class is the
//! app's, through [`KiraBackend::set_stream_start`].
//!
//! A warmed cue allocates a little on the calling thread, all of it a voice's command buffers and kira's
//! box for it: see
//! `tests/allocations.rs`, which holds it to a bound, and holds the mixing path to none. Cues fired
//! from a fixed step (rule R6) should be queued for the frame's update rather than played there.

mod backend;
mod events;
mod floor;
mod kira_backend;
mod latency;
pub mod loudness;
mod master;
mod meter;
mod mix;
mod mock;
mod music;
mod output;
mod ring;
mod rng;
mod room_reverb;
mod rooms;
mod stream;
mod system;
mod voice;
mod voice_sound;

pub use backend::{
    AudioBackend, BusId, BusParams, DeviceState, DeviceStatus, MixRefused, STOP_FADE, StartError, StemStart,
    VIRTUAL_FADE, VoiceParams, VoiceSlot, VoiceStart,
};
pub use events::{
    CueParameters, EmitterParameters, FrameParameters, GUST, HOUR, INDOORS, MAX_CUE_PARAMETERS,
    MAX_EMITTER_PARAMETERS, MAX_FRAME_PARAMETERS, PRECIPITATION, ParameterValue, Parameters, SURFACE,
    THUNDER, WETNESS, WIND, WIND_SPEED,
};
pub use kira_backend::KiraBackend;
pub use latency::{MAX_DEVICE_LATENCY, MAX_OUTPUT_DELAY, OutputLatency};
pub use master::{DynamicRange, LIMITER_CEILING_DB, LIMITER_LOOK_AHEAD, LIMITER_RELEASE, MAX_RATE, Master};
pub use meter::{BusMeter, METER_SECONDS, MeterReading};
pub use mock::{MockBackend, MockCall};
pub use music::{INTENSITY_TWEEN, LEAD_SECONDS, MusicRequest, ScoreAdded};
pub use output::{CpalOutput, OfflineOutput, Output, device_opens};
pub use rng::{CueRandom, CueRng};
pub use rooms::{Room, RoomShape, Rooms, Space};
pub use stream::{
    Holding, LONGEST_LEAD_IN, MAX_STREAMS, RING_SAMPLES, SEEK_FRAMES, SHORTEST_STREAMED, STREAM_WAKE,
    SoundUse, SoundUses, StreamStats, UsedBy, WholeBecause,
};
pub use system::{
    AmbienceStats, AudioFrame, AudioStats, AudioSystem, BusLevel, CueRequest, CueTarget, Emitter, EmitterId,
    HeardLine, LineRequest, Listener, MAX_EMITTERS, MAX_VIRTUAL_VOICES, MAX_VOICES, OcclusionStats,
    PAUSE_SNAPSHOT, PlayingVoice, SHORTEST_VIRTUAL_SECONDS, SetMixError, Speaking, SpeechRequest, StartedCue,
    VoiceCaps, VoiceCounts, Volumes,
};
pub use voice::{LineKey, Spoken, VoiceRoute, VoiceRouteError};

/// `tracing` target for everything this crate logs.
const LOG_TARGET: &str = "sapphire::audio";
