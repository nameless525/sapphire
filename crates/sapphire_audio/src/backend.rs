//! The [`AudioBackend`] trait: what the rest of the crate asks of a mixer.
//!
//! It is deliberately small and in plain numbers. The decisions (which sound, how loud at this
//! distance, what a snapshot does to a voice) are made above it, by
//! [`AudioSystem`](crate::AudioSystem), so game logic is tested against
//! [`MockBackend`](crate::MockBackend) with no device, and another mixer (FMOD in a private game
//! project, m2-plan §3) needs only these calls.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, SILENCE_DB};
use sapphire_assets::mix::{Mix, OutputProfile, Reverb};
use sapphire_assets::sound::{DecodedSound, Sound};

use crate::master::DynamicRange;
use crate::meter::MeterReading;
use crate::stream::StreamStats;

/// A voice's place in the backend: an index below twice [`MAX_VOICES`](crate::MAX_VOICES), so the voices a frame
/// lets go can fade while as many start, reused once [`AudioBackend::voice_finished`] has said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VoiceSlot(pub u32);

/// A bus of the mix (M6 U2): its place in the [`Mix`]'s buses, the five categories first, in [`Bus::ALL`]'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BusId(pub u16);

impl BusId {
    /// A category's bus, which every mix has in the same place.
    pub const fn category(bus: Bus) -> Self {
        Self(bus.index() as u16)
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// What a voice sounds like right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceParams {
    /// Gain in decibels. [`SILENCE_DB`] and below is silent.
    pub gain_db: f32,
    /// Left (-1) to right (1).
    pub pan: f32,
    /// Playback rate: 1 is the sound as authored.
    pub pitch: f32,
    /// The voice's own low-pass cutoff in hertz (M6 U1): one pole, so 6 dB an octave. Any value that isn't
    /// finite, [`f32::INFINITY`] as [`Self::NEUTRAL`] has it, takes the filter out.
    pub low_pass_hz: f32,
    /// Its level to the reverb of the room the listener stands in (M6 U5), in decibels from the voice as it's
    /// heard, its gain, pan and filter on it. [`SILENCE_DB`] and below sends nothing.
    pub send_db: f32,
}

impl VoiceParams {
    /// The sound as authored: full gain, centred, at its own pitch, unfiltered, sending nothing.
    pub const NEUTRAL: Self =
        Self { gain_db: 0.0, pan: 0.0, pitch: 1.0, low_pass_hz: f32::INFINITY, send_db: SILENCE_DB };
}

/// How long a voice ended for good takes to fade: short of hearing as a fade, and long enough not to click.
/// Hitstop's freezes fade as fast.
pub const STOP_FADE: Duration = Duration::from_millis(5);

/// How long a voice takes to fade out as it goes virtual, and back in as it comes back where it would be (M6
/// U3): long enough that a sound cut and resumed part way, a loop's middle say, doesn't click.
pub const VIRTUAL_FADE: Duration = Duration::from_millis(20);

/// How a voice begins (M6 U3): a cue's from its sound's start, or a virtual voice coming back where it would be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceStart {
    pub params: VoiceParams,
    /// Waiting where it starts until it's let go.
    pub frozen: bool,
    /// Seconds into its sound it starts at: within the sound, or for a loop, within one time round it.
    pub from_seconds: f64,
    /// Plays its whole sound round and round until it's stopped.
    pub looped: bool,
    /// How long it takes to come in: none for a sound from its start, whose own attack it is.
    pub fade_in: Duration,
    /// Waits, silent, for this beat of the music's clock (M6 U9): a transition's stinger, which starts on the line
    /// the new segment's stems do. None starts from the mixer's next buffer.
    pub on_beat: Option<u64>,
}

impl VoiceStart {
    /// A sound played once through from its start, as authored.
    #[must_use]
    pub const fn once(params: VoiceParams, frozen: bool) -> Self {
        Self { params, frozen, from_seconds: 0.0, looped: false, fade_in: Duration::ZERO, on_beat: None }
    }
}

/// What a snapshot's filter on a bus does to everything on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BusParams {
    /// The low-pass filter's cutoff in hertz. [`Self::OPEN`] takes the filter out.
    pub low_pass_hz: f32,
}

impl BusParams {
    /// The filter out of the signal.
    pub const OPEN: Self = Self { low_pass_hz: f32::INFINITY };
}

/// One of a score's stems, as [`AudioBackend::load_music`] readies it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StemStart {
    pub sound: AssetId,
    /// The gain it starts at: [`SILENCE_DB`] for a stem the phase
    /// doesn't play.
    pub gain_db: f32,
}

/// Where the output stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceState {
    /// Not started yet: asked to start, or asked for no device at all.
    #[default]
    Starting,
    /// The stream runs and the mixer's callback is called.
    Running,
    /// The app asked it to stop: the stream is paused, and voices wait where they were.
    Suspended,
    /// No device can be opened, or the one in use went away. Logged, not an error: the backend
    /// keeps trying, and the app runs on without sound.
    NoDevice,
}

impl DeviceState {
    /// Whether a new voice would be heard, now or as soon as the stream starts.
    pub const fn plays(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }
}

impl fmt::Display for DeviceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Suspended => "suspended",
            Self::NoDevice => "no device",
        })
    }
}

/// What the output has done since it started (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceStatus {
    pub state: DeviceState,
    /// Frames per second the mixer runs at.
    pub sample_rate: u32,
    /// Channels of the stream. 0 until one has opened.
    pub channels: u16,
    /// Audio callbacks so far.
    pub callbacks: u64,
    /// Frames the callbacks asked for.
    pub frames: u64,
    /// Underruns the device reported.
    pub xruns: u64,
    /// Total duration rendered, each callback at its own sample rate.
    pub audio_nanos: u64,
    /// Nanoseconds the callbacks took, all told: the mixer's own cost.
    pub mix_nanos: u64,
    /// The longest callback so far, in nanoseconds.
    pub mix_nanos_max: u64,
    /// Streams opened: more than 1 means the device was lost and came back.
    pub streams_opened: u32,
    /// Whether the device refused a stream the low-latency path it asked for, so sound plays on its
    /// normal one, tens of milliseconds later: Android's AAudio on the emulator always, and on a phone
    /// for some outputs. Not an error, and said once in the log.
    pub low_latency_refused: bool,
    /// How long after a callback its first frame is heard (M6 U15), as of the last callback: the OS's own figure
    /// where it gives one through the callback's timestamps (the device's buffer and its output's latency, on
    /// CoreAudio from the session or the device, on AAudio from its presentation timestamp), held to at least the
    /// callback's own block, which stands alone where the OS says nothing more. Zero before the first callback.
    pub latency: Duration,
    /// Whether the OS gave a figure at all (a millisecond or more), where false is the callback's block alone.
    pub latency_reported: bool,
}

impl DeviceStatus {
    /// The share of real time the mixer takes: its callbacks' time over the audio they made.
    pub fn mix_load(&self) -> f32 {
        if self.audio_nanos == 0 {
            return 0.0;
        }
        (self.mix_nanos as f64 / self.audio_nanos as f64) as f32
    }
}

/// Why a voice didn't start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    /// No [`AudioBackend::add_sound`] for that sound.
    UnknownSound(AssetId),
    /// The mixer has no room for another sound, or for a streamed sound (M6 U8a), every stream is open.
    MixerFull,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSound(id) => write!(f, "sound {id} isn't loaded"),
            Self::MixerFull => f.write_str("the mixer has no room for another sound"),
        }
    }
}

/// Why a backend didn't take a mix (fixed after M6 U2's review): it has no room for the mix's tracks, and keeps
/// the last mix, and everything playing on it, as they were. kira frees a dropped track's room only once its
/// renderer has run, so mixes set one after another with nothing rendered between them can reach its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the mixer has no room for the mix's tracks, and keeps the last mix")]
pub struct MixRefused;

/// A mixer. See the [crate docs](crate).
///
/// Every call but [`Self::add_sound`] is made during a frame, so none may wait on the device: the
/// audio callback must never be blocked by them or block them.
pub trait AudioBackend {
    /// Makes a decoded sound playable. Load-time work.
    fn add_sound(&mut self, id: AssetId, sound: &DecodedSound);

    /// Forgets a sound. Voices already playing it go on.
    fn remove_sound(&mut self, id: AssetId);

    /// Makes a sound playable by streaming it (M6 U8a), in place of any [`Self::add_sound`] gave the same id: its
    /// cooked file stays as it is, shared, never decoded whole, and each voice of it opens a stream that a worker
    /// decodes into as it plays. Load-time work: the first one makes the backend's streams.
    fn add_streamed_sound(&mut self, id: AssetId, sound: Arc<Sound>);

    /// Makes `mix`'s buses, sends and profiles (M6 U2), in place of the last mix's: before any voice plays or
    /// music loads, since what plays on the last mix's buses ends. Load-time work: the mixer allocates for each
    /// bus. Each bus starts at its own volume, open, unpaused, under the `Home` profile. A new backend has
    /// [`Mix::plain`]'s. Refused, nothing changes: the last mix and what plays on it go on.
    fn set_mix(&mut self, mix: &Mix) -> Result<(), MixRefused>;

    /// Starts `sound` on `bus` in a free slot, as `start` says.
    fn start_voice(
        &mut self,
        slot: VoiceSlot,
        sound: AssetId,
        bus: BusId,
        start: VoiceStart,
    ) -> Result<(), StartError>;

    /// Moves a live voice to `params`, smoothly enough not to click.
    fn set_voice(&mut self, slot: VoiceSlot, params: VoiceParams);

    /// Stops a live voice where it is, or lets it go on from there: it plays on through a fade of [`STOP_FADE`] to
    /// its stop, which its playhead counts (`AudioSystem`).
    fn freeze_voice(&mut self, slot: VoiceSlot, frozen: bool);

    /// Ends a live voice for good, frozen or not, fading over `fade`: [`STOP_FADE`] to read as at once,
    /// [`VIRTUAL_FADE`] for one going virtual. [`Self::voice_finished`] says when it has.
    fn stop_voice(&mut self, slot: VoiceSlot, fade: Duration);

    /// Whether the voice in `slot` has played out, which frees the slot.
    fn voice_finished(&mut self, slot: VoiceSlot) -> bool;

    /// How long the voice in `slot` has sat out, all told, holding its place for want of a stream's frames (M6 Z3):
    /// the real time its sound didn't play, which its playhead doesn't count. Zero for one held whole.
    fn voice_sat_out(&mut self, slot: VoiceSlot) -> Duration;

    /// Moves a bus's snapshot filter, smoothly enough not to click. A bus no snapshot filters has none, and
    /// ignores it.
    fn set_bus(&mut self, bus: BusId, params: BusParams);

    /// Fades a bus's gain to `gain_db` over `fade`: its own volume with the snapshots' and the ducks' on top.
    fn set_bus_gain(&mut self, bus: BusId, gain_db: f32, fade: Duration);

    /// Pauses a bus and every bus under it, fading out over `fade`, its voices waiting where they are; or lets
    /// it go on from there, fading in. Its voices play on through the fade out, as far as their playheads count.
    fn pause_bus(&mut self, bus: BusId, paused: bool, fade: Duration);

    /// Plays the whole mix through `profile`'s volume and effects, or `Home`'s if the mix has none for it,
    /// smoothly enough not to click.
    fn set_output_profile(&mut self, profile: OutputProfile);

    /// Plays `reverb` as the room's (M6 U5), what voices send to by [`VoiceParams::send_db`]: crossfaded from the
    /// last over `fade` with two reverbs, or retuned over it with one; none fades the last out. Allocates nothing.
    fn set_room(&mut self, reverb: Option<&Reverb>, fade: Duration);

    /// How many reverbs the room's plays on (M6 U5), 1 or 2: two crossfade on a change, one is retuned, and costs
    /// half. The room playing stays.
    fn set_reverb_slots(&mut self, slots: u8);

    /// Readies `stems` to loop together on the [`Music`](Bus::Music) category's bus, on a clock that will count
    /// `tempo_bpm` beats a minute from their first frame, and ends any music playing over `fade`. They
    /// wait for [`Self::play_music`], in a later frame, so that they and the clock reach the mixer
    /// together however its callbacks fall. Made as a fight starts, not in its frames: the mixer
    /// allocates for each stem.
    fn load_music(&mut self, tempo_bpm: f32, stems: &[StemStart], fade: Duration) -> Result<(), StartError>;

    /// Whether the music [`Self::load_music`] readied can start with its sound (M6 U8b): every streamed stem's ring
    /// holds its first frames, so none starts behind the clock. A decoded stem is always ready.
    fn music_ready(&mut self) -> bool {
        true
    }

    /// Starts the music [`Self::load_music`] readied, from the mixer's next buffer.
    fn play_music(&mut self);

    /// Readies `stems` as the segment a transition enters (M6 U9), each to loop from its first frame on the music
    /// track at its gain, unstarted until [`Self::enter_segment`]: a streamed stem's stream opens now, so its ring
    /// holds its first frames by then. Replaces any segment readied and not entered. The mixer allocates for each
    /// stem, as [`Self::load_music`]'s.
    fn ready_segment(&mut self, stems: &[StemStart]) -> Result<(), StartError>;

    /// Whether the segment [`Self::ready_segment`] readied can start with its sound (M6 U9): every streamed stem's
    /// ring holds its first frames, as [`Self::music_ready`] says of a score's. A decoded stem is always ready.
    fn segment_ready(&mut self) -> bool {
        true
    }

    /// Starts the readied segment's stems on the music clock's beat `beat`, from their first frames, and fades the
    /// playing segment's stems to silence from that beat over `fade` (M6 U9): from then on [`Self::fade_stem`] moves
    /// the new segment's. The stems it leaves play on, silent, until [`Self::end_left_segment`].
    fn enter_segment(&mut self, beat: u64, fade: Duration);

    /// Ends the stems the last [`Self::enter_segment`] left, silent by now (M6 U9), freeing their voices and rings.
    fn end_left_segment(&mut self);

    /// Drops the segment [`Self::ready_segment`] readied and not entered, for another score (M6 U9, after its
    /// review): nothing of it has played, and its streamed stems' rings go back.
    fn drop_readied_segment(&mut self);

    /// Calls off the last [`Self::enter_segment`] before its beat, for another score (M6 U9, after its review): the
    /// stems it entered, still waiting on the clock, end unheard, and the stems it left are the segment playing
    /// again, moved to `gains_db`, in their order, at once in place of their fade.
    fn call_off_entry(&mut self, gains_db: &[f32]);

    /// Fades the stem at `stem` of the segment playing (the last [`Self::load_music`]'s, or the last
    /// [`Self::enter_segment`]'s) to `gain_db` over `fade`, beginning on the music clock's beat `beat`, or as soon as
    /// the command lands if that's past: beat 0 is at once once the clock runs. A fade not yet begun is replaced; one
    /// under way goes on until this one begins, which starts from wherever that got to.
    fn fade_stem(&mut self, stem: usize, gain_db: f32, beat: u64, fade: Duration);

    /// Fades the music out over `fade`, and stops its clock.
    fn stop_music(&mut self, fade: Duration);

    /// Beats since the music's first frame, as the mixer last counted them: `None` while no clock
    /// runs, before the first buffer and after [`Self::stop_music`].
    fn music_beats(&mut self) -> Option<f64>;

    /// Stops asking the device for audio, keeping every voice where it is (spec §6.5).
    fn suspend(&mut self);

    /// Takes up where [`Self::suspend`] left off.
    fn resume(&mut self);

    /// What the output has done.
    fn status(&mut self) -> DeviceStatus;

    /// Folds the whole mix to mono, or back to stereo (M4 A2), smoothly enough not to click.
    fn set_mono(&mut self, mono: bool);

    /// Plays the whole mix through `range` (M6 U10), relative to the output profile's loudness, smoothly enough
    /// not to click. A new backend plays [`DynamicRange::Wide`].
    fn set_dynamic_range(&mut self, range: DynamicRange);

    /// The player's overall volume in dB (M4 A2), as the very last gain on the mix (M6 U10): after the dynamic
    /// range and the limiter, so neither undoes it. At or under `SILENCE_DB` the mix is silent.
    fn set_output_volume(&mut self, volume_db: f32);

    /// How late the mix leaves for the output, past what it was asked (M6 U10): the master limiter's look-ahead.
    /// A device's own latency comes after it. None before the mixer has run.
    fn mix_latency(&self) -> Duration;

    /// The bytes of decoded sound the backend holds for [`Self::add_sound`]'s sounds (M6 U1), and its streams' rings
    /// (M6 U8a): what playing them costs in memory, beside their cooked bytes in the asset server's ledger.
    fn decoded_bytes(&self) -> u64;

    /// What the streams have done (M6 U8a): open now, underruns, their rings' bytes (in [`Self::decoded_bytes`] too),
    /// the streamed sounds' Ogg bytes and the worker's time.
    fn streams(&self) -> StreamStats;

    /// What bus `bus`'s meter has measured (M6 U12b), before the bus's own gain: the highest sample since the last
    /// read, which this empties, and its running RMS. None for a backend with no meters (the mock), or a bus the mix
    /// hasn't.
    fn meter(&self, _bus: BusId) -> Option<MeterReading> {
        None
    }
}
