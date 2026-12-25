//! [`KiraBackend`]: the [`AudioBackend`] on kira's mixer, over whichever [`Output`] pulls its audio.
//!
//! The mix (M6 U2) is a sub-track for each of a [`Mix`]'s buses, each under its parent and the five
//! categories under a master track, each with room for every voice. A bus some snapshot low-passes carries
//! that filter first, out of the signal until the snapshot asks for it, then its own effects. Pausing a bus
//! pauses its track, which holds every voice under it where it is, tails and all. The master carries every
//! output profile's volume and effects, each effect switched in only for its own profile. A voice is the
//! engine's own sound on kira's public `Sound` trait (M6 U1, `voice_sound`), on its bus's track: it keeps each
//! sound in its authored channels and filters on its own.
//!
//! A sound added to be streamed (M6 U8a, `stream`) stays its cooked file: each voice of it opens a stream, a ring of
//! a pool the audio-IO worker keeps filled, both made with the first such sound.
//!
//! The room's reverb (M6 U5, `room_reverb`) is one send track no bus feeds: each voice sends it its own share of
//! what it plays, and it crossfades two Freeverbs on a change of room.
//!
//! Music (M3 A1) is a score's stems, looping voices on the music track, all started by one
//! kira clock that counts the score's beats: a stem's fade waits on the clock for its beat, so it
//! lands on the bar in the mixer's own time, to within one internal buffer, however late the frame
//! that asked. A transition (M6 U9) starts the next segment's stems on the same clock at its line, readied
//! frames before as voices not yet played, so a streamed stem's ring is full by then; the stems it leaves fade on
//! the clock from that line and are ended once they're silent. A stinger is a voice like any other, waiting on
//! the clock for its line.
//!
//! The main track ends in a fold to mono (M4 A2), out of the signal until the player asks for it, and then the
//! master (M6 U10, `master`): the player's dynamic range and the look-ahead limiter, after everything, the room's
//! reverb included, which ends in the main track beside the mix's master.
//!
//! Each bus has a meter (M6 U12b, `meter`), which reads its level before the bus's gain and writes
//! nothing back.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use kira::clock::{ClockHandle, ClockId, ClockSpeed, ClockTime};
use kira::command::{CommandReader, CommandWriter, command_writer_and_reader};
use kira::effect::compressor::CompressorBuilder;
use kira::effect::eq_filter::{EqFilterBuilder, EqFilterKind};
use kira::effect::filter::{FilterBuilder, FilterHandle, FilterMode};
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;
use kira::track::{MainTrackBuilder, SendTrackBuilder, SendTrackHandle, TrackBuilder, TrackHandle};
use kira::{AudioManager, AudioManagerSettings, Capacities, Decibels, Frame, Mix as Share, StartTime, Tween};
use kira::{Parameter, Value};
use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, SILENCE_DB};
use sapphire_assets::mix::{BusEffect, EqKind, Mix, OutputProfile, Reverb};
use sapphire_assets::score::MAX_STEMS;
use sapphire_assets::sound::{DecodedSound, Sound};

use crate::LOG_TARGET;
use crate::backend::{
    AudioBackend, BusId, BusParams, DeviceStatus, MixRefused, STOP_FADE, StartError, StemStart, VoiceParams,
    VoiceSlot, VoiceStart,
};
use crate::floor::Floored;
use crate::master::{DynamicRange, MasterBuilder, MasterControl};
use crate::meter::{BusMeter, MeterBuilder, MeterReading};
use crate::output::Output;
use crate::room_reverb::{RoomHandle, RoomReverbBuilder, RoomTap};
use crate::stream::{Probe, StreamStats, Streams};
use crate::system::MAX_SLOTS;
use crate::voice_sound::{LoopRegion, SoundStorage, Source, Start, Voice, VoiceHandle, VoiceSettings};

/// Frames between the mixer's parameter updates: kira's default, about 3 ms.
pub(crate) const INTERNAL_BUFFER_FRAMES: usize = 128;

/// How long a voice takes to reach new parameters: enough to hide the steps of a frame's updates.
const VOICE_TWEEN: Duration = Duration::from_millis(30);
/// How long a voice takes to freeze or go on. Hitstop is about a tenth of a second, so this stays short of hearing
/// as a fade, and long enough not to click: an end's.
const FREEZE_TWEEN: Duration = STOP_FADE;
/// How long a bus's filter takes to move.
const FILTER_TWEEN: Duration = Duration::from_millis(30);
/// How long the fold to mono takes to come in or go: long enough not to click.
const MONO_EASE_SECONDS: f32 = 0.03;
/// How long a change of output profile takes to cross: long enough not to click.
const PROFILE_EASE_SECONDS: f32 = 0.03;

/// A bus: its track, its meter (M6 U12b) and, where a snapshot can close one, its filter.
struct BusTrack {
    track: TrackHandle,
    filter: Option<FilterHandle>,
    open: bool,
    meter: Arc<BusMeter>,
    music_gain: Option<CommandWriter<(Decibels, Duration)>>,
}

/// A track interpolates from its previous volume even for a zero-duration change, leaking a block
/// of music at startup. Give music its own fader after the meter so a saved level can start exactly
/// there. Live changes keep the same interpolation as the track.
struct MusicGain {
    gain: Parameter<Decibels>,
    change: CommandReader<(Decibels, Duration)>,
}

impl Effect for MusicGain {
    fn process(&mut self, input: &mut [Frame], dt: f64, info: &Info<'_>) {
        if let Some((level, fade)) = self.change.read() {
            if fade.is_zero() {
                self.gain = Parameter::new(Value::Fixed(level), level);
            } else {
                self.gain.set(Value::Fixed(level), tween(fade));
            }
        }
        let frames = input.len() as f64;
        self.gain.update(dt * frames, info);
        if self.gain.previous_value() == self.gain.value() {
            let gain = self.gain.value().as_amplitude();
            if gain != 1.0 {
                for frame in input {
                    *frame *= gain;
                }
            }
        } else {
            for (index, frame) in input.iter_mut().enumerate() {
                *frame *= self.gain.interpolated_value((index + 1) as f64 / frames).as_amplitude();
            }
        }
    }
}

/// What a [`Mix`] made: the master, every bus under it, the room's reverb, and which profile each of the master's
/// effects belongs to. The handles keep their tracks: dropped, kira removes them, and everything under them.
struct MixTracks {
    /// Each profile, with its volume, by [`Mix::profiles`]' order.
    profiles: Vec<(OutputProfile, f32)>,
    /// The profile each of the master's effects is in, by place, and the switch it reads.
    switches: Vec<(usize, Arc<AtomicBool>)>,
    /// The profile playing, by place.
    profile: usize,
    /// The room's reverb (M6 U5), and its track, which takes the profile's volume itself.
    room: RoomHandle,
    room_track: SendTrackHandle,
    /// By [`Mix::buses`]' order.
    buses: Vec<BusTrack>,
    master: TrackHandle,
}

/// The clock handle publishes ticks and fractions separately. Read both together from the
/// renderer on the mix's master (even while the music bus is paused), then publish one value.
#[derive(Clone)]
struct BeatMeter {
    clock: ClockId,
    beats: Arc<AtomicU64>,
}

impl BeatMeter {
    const STOPPED: u64 = (-1.0_f64).to_bits();
    const RESET: u64 = (-2.0_f64).to_bits();

    fn new(clock: ClockId) -> Self {
        Self { clock, beats: Arc::new(AtomicU64::new(Self::STOPPED)) }
    }

    fn read(&self) -> Option<f64> {
        let beats = f64::from_bits(self.beats.load(Ordering::Relaxed));
        (beats >= 0.0).then_some(beats)
    }

    fn reset(&self) {
        self.beats.store(Self::RESET, Ordering::Release);
    }
}

impl Effect for BeatMeter {
    fn on_start_processing(&mut self) {
        // Kira starts the mix's effects before applying the clock commands. After this point,
        // a new reset must silence this entire callback until the next one takes the command.
        let _ = self.beats.compare_exchange(Self::RESET, Self::STOPPED, Ordering::Acquire, Ordering::Relaxed);
    }

    fn process(&mut self, _: &mut [Frame], _: f64, info: &Info<'_>) {
        let old = self.beats.load(Ordering::Relaxed);
        if old == Self::RESET {
            return;
        }
        let now = info
            .clock_info(self.clock)
            .filter(|clock| clock.ticking)
            .map_or(Self::STOPPED, |clock| (clock.time.ticks as f64 + clock.time.fraction).to_bits());
        if old != now {
            let _ = self.beats.compare_exchange(old, now, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}

/// The music: the clock its stems start on and their fades wait on, and the stems.
struct Music {
    clock: ClockHandle,
    meter: BeatMeter,
    /// Indexed by score position, including a hole for each stem the mixer refused.
    stems: Vec<Option<VoiceHandle>>,
    /// The streamed stems' streams, which the clock waits for (M6 U8b).
    probes: Vec<Probe>,
    /// The segment a transition will enter (M6 U9), not yet played, and its streamed stems' streams.
    readied: Vec<Voice>,
    readied_probes: Vec<Probe>,
    /// The segment a transition left, fading out on the clock.
    left: Vec<Option<VoiceHandle>>,
}

impl Music {
    fn start_readied(&mut self, at: ClockTime, mut play: impl FnMut(Voice) -> Option<VoiceHandle>) {
        for mut voice in self.readied.drain(..) {
            voice.settings.start = Start::OnClock(at);
            self.stems.push(play(voice));
        }
    }

    /// Ends the stems over `fade`, and those a transition left or readied. A dropped handle would leave its stem
    /// looping.
    fn end(&mut self, fade: Duration) {
        for stem in self.stems.iter_mut().chain(&mut self.left).flatten() {
            stem.stop(fade);
        }
        self.stems.clear();
        self.left.clear();
        self.probes.clear();
        self.readied.clear();
        self.readied_probes.clear();
        self.clock.stop();
        self.meter.reset();
    }
}

/// The [`AudioBackend`] on kira. See the [crate docs](crate).
pub struct KiraBackend<O: Output> {
    manager: AudioManager<O>,
    mix: MixTracks,
    sounds: HashMap<AssetId, Arc<SoundStorage>>,
    /// What `sounds` hold, in bytes.
    decoded_bytes: u64,
    /// The sounds played by streaming them (M6 U8a), as their cooked files.
    streamed: HashMap<AssetId, Arc<Sound>>,
    /// The rings and the audio-IO worker, made with the first of `streamed`. After the mixer, so they end after
    /// every voice reading them.
    streams: Option<Streams>,
    /// What the worker runs first as it starts.
    stream_start: Option<fn()>,
    /// A stream was refused for want of a ring, and said so: once, until one opens again.
    streams_full: bool,
    voices: Vec<Option<VoiceHandle>>,
    /// What every voice sends the room's reverb.
    room: Arc<RoomTap>,
    /// How many reverbs the room's plays on, kept for the next mix.
    reverb_slots: u8,
    music: Music,
    /// Whether the main track folds to mono, which its effect reads in the mixer's own time.
    mono: Arc<AtomicBool>,
    /// The dynamic range and the profile's loudness the main track's master reads (M6 U10).
    master: Arc<MasterControl>,
}

impl<O: Output> KiraBackend<O> {
    /// Starts the mixer on an output made with `settings`.
    pub fn new(settings: O::Settings) -> Result<Self, O::Error> {
        let mono = Arc::new(AtomicBool::new(false));
        let master = Arc::new(MasterControl::new(DynamicRange::Wide, OutputProfile::Home.loudness_lufs()));
        let mut main_track_builder = MainTrackBuilder::default();
        main_track_builder.add_effect(MonoFoldBuilder(Arc::clone(&mono)));
        main_track_builder.add_effect(MasterBuilder(Arc::clone(&master)));
        let mut manager = AudioManager::<O>::new(AudioManagerSettings {
            capacities: Capacities::default(),
            main_track_builder,
            internal_buffer_size: INTERNAL_BUFFER_FRAMES,
            backend_settings: settings,
        })?;
        let room = Arc::new(RoomTap::new(INTERNAL_BUFFER_FRAMES));
        let Ok(clock) = manager.add_clock(ClockSpeed::TicksPerMinute(120.0)) else {
            unreachable!("a new mixer has room for a clock")
        };
        let meter = BeatMeter::new(clock.id());
        let Some(mix) = build_mix(&mut manager, &Mix::plain(), &room, 2, &meter) else {
            unreachable!("a new mixer has room for the plain mix")
        };
        Ok(Self {
            manager,
            mix,
            sounds: HashMap::new(),
            decoded_bytes: 0,
            streamed: HashMap::new(),
            streams: None,
            stream_start: None,
            streams_full: false,
            voices: std::iter::repeat_with(|| None).take(MAX_SLOTS).collect(),
            room,
            reverb_slots: 2,
            music: Music {
                clock,
                meter,
                stems: Vec::with_capacity(MAX_STEMS),
                probes: Vec::with_capacity(MAX_STEMS),
                readied: Vec::with_capacity(MAX_STEMS),
                readied_probes: Vec::with_capacity(MAX_STEMS),
                left: Vec::with_capacity(MAX_STEMS),
            },
            mono,
            master,
        })
    }

    /// The output, for what only it can do: rendering, for an offline one.
    pub fn output_mut(&mut self) -> &mut O {
        self.manager.backend_mut()
    }

    /// Has the audio-IO worker run `start` first as it starts (M6 U8a): how an app sets its scheduling class
    /// (`sapphire_platform::start_worker` with `WorkerKind::Stream`, M6 J3: the default class, since it fills rings
    /// a sixth of a second deep, and at utility a loaded machine starves a worker), which this crate can't name.
    /// Called before the first streamed sound; a worker already running keeps its class.
    pub fn set_stream_start(&mut self, start: fn()) {
        self.stream_start = Some(start);
    }

    /// Holds the audio-IO worker where it is, filling no ring, or lets it go on (M6 U8a): what a test does to
    /// starve a stream. Nothing without a streamed sound.
    pub fn hold_streams(&mut self, held: bool) {
        if let Some(streams) = &self.streams {
            streams.hold(held);
        }
    }

    /// Wakes the audio-IO worker and waits, up to ten seconds, until it has filled every open ring or written its
    /// stream's end (M6 U8a): whether it did. An offline render, which runs faster than real time, calls it between
    /// blocks shorter than a ring for the time a device's pace gives the worker. False with no streamed sound, or
    /// the worker held.
    pub fn settle_streams(&mut self) -> bool {
        self.streams.as_ref().is_some_and(Streams::settle)
    }

    /// What a voice of `sound` plays, from `from_seconds` into it, round and round if `looped`: the source, the
    /// frame it starts from and the region it loops. A streamed sound opens its stream here.
    fn source(
        &mut self,
        sound: AssetId,
        from_seconds: f64,
        looped: bool,
    ) -> Result<(Source, usize, Option<LoopRegion>), StartError> {
        // Rounded to the frame: a revived voice lands within one of where it would be.
        let start = |sample_rate: u32, frames: usize| {
            let mut from = (from_seconds.max(0.0) * f64::from(sample_rate)).round() as usize;
            if looped && frames > 0 {
                from %= frames;
            }
            (from, looped.then_some(LoopRegion { start: 0, end: frames }))
        };
        if let Some(storage) = self.sounds.get(&sound) {
            let (from, region) = start(storage.sample_rate(), storage.frames());
            return Ok((Source::Whole(Arc::clone(storage)), from, region));
        }
        let encoded = self.streamed.get(&sound).ok_or(StartError::UnknownSound(sound))?;
        let frames = encoded.frames as usize;
        let (from, region) = start(encoded.sample_rate, frames);
        let region = LoopRegion::within(region, frames);
        let Some(stream) = self.streams.as_ref().and_then(|streams| streams.open(encoded, from, region))
        else {
            // A waiting voice asks again every frame: said once, until a ring opens again.
            if !self.streams_full {
                tracing::warn!(target: LOG_TARGET, "every stream is open: a streamed sound waits or is dropped");
                self.streams_full = true;
            }
            return Err(StartError::MixerFull);
        };
        self.streams_full = false;
        Ok((Source::Streamed { stream, sample_rate: encoded.sample_rate, frames }, from, region))
    }

    fn voice(&mut self, slot: VoiceSlot) -> Option<&mut VoiceHandle> {
        self.voices.get_mut(slot.0 as usize)?.as_mut()
    }

    fn bus(&mut self, bus: BusId) -> Option<&mut BusTrack> {
        self.mix.buses.get_mut(bus.index())
    }
}

/// Makes a checked `mix`'s tracks on `manager`, the room's reverb taking `tap` in on `slots` reverbs: none if the
/// mixer has no room for them, which kira's default capacities leave for many mixes.
fn build_mix<O: Output>(
    manager: &mut AudioManager<O>,
    mix: &Mix,
    tap: &Arc<RoomTap>,
    slots: u8,
    meter: &BeatMeter,
) -> Option<MixTracks> {
    let home = mix.profile(OutputProfile::Home);
    let home_db = mix.profiles[home].volume_db;
    // A send track ends in the main track, not the master: it takes the profile's volume itself.
    let mut room_track = SendTrackBuilder::new().volume(Decibels(home_db));
    let mut room = room_track.add_effect(RoomReverbBuilder { tap: Arc::clone(tap) });
    room.set_slots(slots);
    let room_track = manager.add_send_track(room_track).ok()?;

    let mut master =
        TrackBuilder::new().volume(Decibels(home_db)).sound_capacity(0).sub_track_capacity(Bus::ALL.len());
    master.add_built_effect(Box::new(meter.clone()));
    let mut switches = Vec::new();
    for (place, profile) in mix.profiles.iter().enumerate() {
        for effect in &profile.effects {
            let on = Arc::new(AtomicBool::new(place == home));
            master.add_built_effect(Box::new(Switched::new(effect, Arc::clone(&on))));
            switches.push((place, on));
        }
    }
    let mut master = manager.add_sub_track(master).ok()?;

    let mut buses: Vec<BusTrack> = Vec::with_capacity(mix.buses.len());
    for (place, bus) in mix.buses.iter().enumerate() {
        let children = (place + 1..mix.buses.len()).filter(|&other| mix.parent(other) == Some(place)).count();
        // A score's stems, the last one's fading out, and a transition's while the stems it left end (M6 U9).
        let music = place == BusId::category(Bus::Music).index();
        let stems = if music { 3 * MAX_STEMS } else { 0 };
        let mut builder = TrackBuilder::new()
            .volume(if music { Decibels::IDENTITY } else { Decibels(bus.volume_db) })
            .sound_capacity(MAX_SLOTS + stems)
            .sub_track_capacity(children);
        let filtered = mix
            .snapshots
            .iter()
            .flat_map(|snapshot| &snapshot.buses)
            .any(|change| change.bus == bus.name && change.low_pass_hz.is_some());
        let filter = filtered.then(|| {
            let (effect, handle) =
                FilterBuilder::new().mode(FilterMode::LowPass).cutoff(20_000.0).mix(Share::DRY).build();
            builder.add_built_effect(Box::new(Floored(effect)));
            handle
        });
        for effect in &bus.effects {
            builder.add_built_effect(build_effect(effect));
        }
        // Read after the bus effects, before the fader.
        let meter = Arc::new(BusMeter::default());
        builder.add_effect(MeterBuilder(Arc::clone(&meter)));
        let music_gain = music.then(|| {
            let (writer, change) = command_writer_and_reader();
            let gain = Parameter::new(Value::Fixed(Decibels(bus.volume_db)), Decibels::IDENTITY);
            builder.add_built_effect(Box::new(MusicGain { gain, change }));
            writer
        });
        let parent = match mix.parent(place) {
            Some(parent) => &mut buses[parent].track,
            None => &mut master,
        };
        let track = parent.add_sub_track(builder).ok()?;
        buses.push(BusTrack { track, filter, open: true, meter, music_gain });
    }
    Some(MixTracks {
        profiles: mix.profiles.iter().map(|profile| (profile.profile, profile.volume_db)).collect(),
        switches,
        profile: home,
        room,
        room_track,
        buses,
        master,
    })
}

/// kira's effect for one of the mix's.
fn build_effect(effect: &BusEffect) -> Box<dyn Effect> {
    match *effect {
        BusEffect::LowPass { cutoff_hz } => {
            let filter = FilterBuilder::new().mode(FilterMode::LowPass).cutoff(f64::from(cutoff_hz));
            Box::new(Floored(filter.build().0))
        }
        BusEffect::HighPass { cutoff_hz } => {
            let filter = FilterBuilder::new().mode(FilterMode::HighPass).cutoff(f64::from(cutoff_hz));
            Box::new(Floored(filter.build().0))
        }
        BusEffect::Eq { kind, frequency_hz, gain_db, q } => {
            let kind = match kind {
                EqKind::Bell => EqFilterKind::Bell,
                EqKind::LowShelf => EqFilterKind::LowShelf,
                EqKind::HighShelf => EqFilterKind::HighShelf,
            };
            let filter = EqFilterBuilder::new(kind, f64::from(frequency_hz), Decibels(gain_db), f64::from(q));
            Box::new(Floored(filter.build().0))
        }
        BusEffect::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
            CompressorBuilder::new()
                .threshold(f64::from(threshold_db))
                .ratio(f64::from(ratio))
                .attack_duration(Duration::from_secs_f32(attack_ms / 1000.0))
                .release_duration(Duration::from_secs_f32(release_ms / 1000.0))
                .makeup_gain(Decibels(makeup_db))
                .build()
                .0
        }
    }
}

/// One of an output profile's effects on the master (M6 U2): in the signal while its profile plays, crossing
/// over [`PROFILE_EASE_SECONDS`] each way. A bypassed effect drains into the dry buffer on silence,
/// then sleeps. The buffer is made before the mixer runs.
struct Switched {
    inner: Box<dyn Effect>,
    on: Arc<AtomicBool>,
    /// How far in, 0 to 1.
    share: f32,
    /// How far a frame moves `share`.
    step: f32,
    dry: Vec<Frame>,
    drain_seconds: f64,
    remaining: f64,
}

impl Switched {
    fn new(effect: &BusEffect, on: Arc<AtomicBool>) -> Self {
        let share = if on.load(Ordering::Relaxed) { 1.0 } else { 0.0 };
        // Sixteen release constants leave less than a millionth of a compressor's history.
        // Allow long low-frequency resonances to die away in the filters too.
        let drain_seconds = match *effect {
            BusEffect::Compressor { release_ms, .. } => 16. * f64::from(release_ms) / 1000.,
            _ => 10.,
        };
        Self {
            inner: build_effect(effect),
            on,
            share,
            step: 1.0,
            dry: Vec::new(),
            drain_seconds,
            remaining: 0.,
        }
    }

    fn ease_at(&mut self, sample_rate: u32) {
        self.step = 1.0 / (PROFILE_EASE_SECONDS * sample_rate as f32).max(1.0);
    }
}

impl Effect for Switched {
    fn init(&mut self, sample_rate: u32, internal_buffer_size: usize) {
        self.ease_at(sample_rate);
        self.dry = vec![Frame::ZERO; internal_buffer_size];
        self.inner.init(sample_rate, internal_buffer_size);
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.ease_at(sample_rate);
        self.inner.on_change_sample_rate(sample_rate);
    }

    fn on_start_processing(&mut self) {
        self.inner.on_start_processing();
    }

    fn process(&mut self, input: &mut [Frame], dt: f64, info: &Info<'_>) {
        let target = if self.on.load(Ordering::Relaxed) { 1.0 } else { 0.0 };
        if target == 0.0 && self.share == 0.0 {
            if self.remaining > 0.
                && let Some(drain) = self.dry.get_mut(..input.len())
            {
                drain.fill(Frame::ZERO);
                self.inner.process(drain, dt, info);
                self.remaining -= dt * input.len() as f64;
            }
            return;
        }
        self.remaining = self.drain_seconds;
        // Wholly in, or a buffer longer than the one it was made for, which kira never gives.
        if (target == 1.0 && self.share == 1.0) || input.len() > self.dry.len() {
            self.share = target;
            self.inner.process(input, dt, info);
            return;
        }
        let dry = &mut self.dry[..input.len()];
        dry.copy_from_slice(input);
        self.inner.process(input, dt, info);
        for (frame, dry) in input.iter_mut().zip(dry.iter()) {
            self.share = if target > self.share {
                (self.share + self.step).min(target)
            } else {
                (self.share - self.step).max(target)
            };
            *frame = *dry + (*frame - *dry) * self.share;
        }
    }
}

/// Folds the mix to mono for a player who hears with one ear, or through one speaker (M4 A2): each
/// frame's two sides ease toward their average over [`MONO_EASE_SECONDS`], and back. Off, it leaves the
/// mix untouched, sample for sample.
struct MonoFold {
    on: Arc<AtomicBool>,
    /// How far folded, 0 to 1.
    share: f32,
    /// How far a frame moves `share`.
    step: f32,
}

impl MonoFold {
    fn ease_at(&mut self, sample_rate: u32) {
        self.step = 1.0 / (MONO_EASE_SECONDS * sample_rate as f32).max(1.0);
    }
}

impl Effect for MonoFold {
    fn init(&mut self, sample_rate: u32, _internal_buffer_size: usize) {
        self.ease_at(sample_rate);
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.ease_at(sample_rate);
    }

    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info<'_>) {
        let target = if self.on.load(Ordering::Relaxed) { 1.0 } else { 0.0 };
        if target == 0.0 && self.share == 0.0 {
            return;
        }
        for frame in input {
            self.share = if target > self.share {
                (self.share + self.step).min(target)
            } else {
                (self.share - self.step).max(target)
            };
            let middle = (frame.left + frame.right) * 0.5;
            frame.left += (middle - frame.left) * self.share;
            frame.right += (middle - frame.right) * self.share;
        }
    }
}

/// Builds a [`MonoFold`] that follows `0`.
struct MonoFoldBuilder(Arc<AtomicBool>);

impl EffectBuilder for MonoFoldBuilder {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(MonoFold { on: self.0, share: 0.0, step: 1.0 }), ())
    }
}

fn tween(duration: Duration) -> Tween {
    Tween { duration, ..Tween::default() }
}

impl<O: Output> AudioBackend for KiraBackend<O> {
    fn set_mix(&mut self, mix: &Mix) -> Result<(), MixRefused> {
        // Built first, so a mix there's no room for leaves the last one playing as it was. What plays on the last
        // mix's buses goes with them.
        let Some(tracks) =
            build_mix(&mut self.manager, mix, &self.room, self.reverb_slots, &self.music.meter)
        else {
            tracing::error!(target: LOG_TARGET, "the mixer has no room for the mix, and keeps the last");
            return Err(MixRefused);
        };
        self.music.end(Duration::ZERO);
        for mut voice in self.voices.iter_mut().filter_map(Option::take) {
            voice.stop(Duration::ZERO);
        }
        self.mix = tracks;
        self.master.set_target(OutputProfile::Home.loudness_lufs());
        Ok(())
    }

    fn add_sound(&mut self, id: AssetId, sound: &DecodedSound) {
        self.streamed.remove(&id);
        let storage = SoundStorage::new(sound);
        self.decoded_bytes += storage.bytes();
        if let Some(old) = self.sounds.insert(id, Arc::new(storage)) {
            self.decoded_bytes -= old.bytes();
        }
    }

    fn add_streamed_sound(&mut self, id: AssetId, sound: Arc<Sound>) {
        self.remove_sound(id);
        self.streamed.insert(id, sound);
        if self.streams.is_none() {
            self.streams = Some(Streams::start(self.stream_start));
        }
    }

    fn remove_sound(&mut self, id: AssetId) {
        if let Some(old) = self.sounds.remove(&id) {
            self.decoded_bytes -= old.bytes();
        }
        self.streamed.remove(&id);
    }

    fn start_voice(
        &mut self,
        slot: VoiceSlot,
        sound: AssetId,
        bus: BusId,
        start: VoiceStart,
    ) -> Result<(), StartError> {
        let (source, from, looped) = self.source(sound, start.from_seconds, start.looped)?;
        let clock = &self.music.clock;
        let settings = VoiceSettings {
            params: start.params,
            start: start
                .on_beat
                .map_or(Start::Now, |beat| Start::OnClock(ClockTime::from_ticks_u64(clock, beat))),
            from,
            looped,
            frozen: start.frozen,
            fade_in: start.fade_in,
        };
        let voice = Voice { source, settings, room: Some(Arc::clone(&self.room)) };
        let Some(BusTrack { track, .. }) = self.mix.buses.get_mut(bus.index()) else {
            tracing::warn!(target: LOG_TARGET, bus = bus.0, "a sound asked for a bus the mix hasn't");
            return Err(StartError::MixerFull);
        };
        let handle = track.play(voice).map_err(|error| {
            tracing::warn!(target: LOG_TARGET, %error, "the mixer refused a sound");
            StartError::MixerFull
        })?;
        self.voices[slot.0 as usize] = Some(handle);
        Ok(())
    }

    fn set_voice(&mut self, slot: VoiceSlot, params: VoiceParams) {
        let Some(voice) = self.voice(slot) else { return };
        voice.set(params, tween(VOICE_TWEEN));
    }

    fn freeze_voice(&mut self, slot: VoiceSlot, frozen: bool) {
        let Some(voice) = self.voice(slot) else { return };
        voice.freeze(frozen, FREEZE_TWEEN);
    }

    fn stop_voice(&mut self, slot: VoiceSlot, fade: Duration) {
        if let Some(voice) = self.voice(slot) {
            voice.stop(fade);
        }
    }

    fn voice_finished(&mut self, slot: VoiceSlot) -> bool {
        let finished = self.voice(slot).is_none_or(|voice| voice.finished());
        if finished {
            self.voices[slot.0 as usize] = None;
        }
        finished
    }

    fn voice_sat_out(&mut self, slot: VoiceSlot) -> Duration {
        self.voice(slot).map_or(Duration::ZERO, |voice| voice.sat_out())
    }

    fn set_bus(&mut self, bus: BusId, params: BusParams) {
        let Some(bus) = self.bus(bus) else { return };
        let Some(filter) = &mut bus.filter else { return };
        let moving = tween(FILTER_TWEEN);
        // Open, the filter is out of the signal: it colors even at the top of the range.
        let open = !params.low_pass_hz.is_finite();
        if open != bus.open {
            bus.open = open;
            filter.set_mix(if open { Share::DRY } else { Share::WET }, moving);
        }
        if !open {
            filter.set_cutoff(f64::from(params.low_pass_hz), moving);
        }
    }

    fn set_bus_gain(&mut self, bus: BusId, gain_db: f32, fade: Duration) {
        if let Some(bus) = self.bus(bus) {
            if let Some(music) = &mut bus.music_gain {
                music.write((Decibels(gain_db), fade));
            } else {
                bus.track.set_volume(Decibels(gain_db), tween(fade));
            }
        }
    }

    fn pause_bus(&mut self, bus: BusId, paused: bool, fade: Duration) {
        let Some(bus) = self.bus(bus) else { return };
        if paused {
            bus.track.pause(tween(fade));
        } else {
            bus.track.resume(tween(fade));
        }
    }

    fn set_output_profile(&mut self, profile: OutputProfile) {
        let mix = &mut self.mix;
        let find = |wanted: OutputProfile| mix.profiles.iter().position(|(each, _)| *each == wanted);
        let Some(place) = find(profile).or_else(|| find(OutputProfile::Home)) else { return };
        if place == mix.profile {
            return;
        }
        mix.profile = place;
        let (heard, volume_db) = mix.profiles[place];
        self.master.set_target(heard.loudness_lufs());
        let moving = tween(Duration::from_secs_f32(PROFILE_EASE_SECONDS));
        mix.master.set_volume(Decibels(volume_db), moving);
        mix.room_track.set_volume(Decibels(volume_db), moving);
        for (of, on) in &mix.switches {
            on.store(*of == place, Ordering::Relaxed);
        }
    }

    fn set_room(&mut self, reverb: Option<&Reverb>, fade: Duration) {
        self.mix.room.set_room(reverb, fade);
    }

    fn set_reverb_slots(&mut self, slots: u8) {
        self.reverb_slots = slots.clamp(1, 2);
        self.mix.room.set_slots(self.reverb_slots);
    }

    fn load_music(&mut self, tempo_bpm: f32, stems: &[StemStart], fade: Duration) -> Result<(), StartError> {
        // Stopped before the stems go in, so none can start on the last score's clock.
        self.music.end(fade);
        self.music.clock.set_speed(ClockSpeed::TicksPerMinute(f64::from(tempo_bpm)), tween(Duration::ZERO));
        let first_beat = Start::OnClock(ClockTime::from_ticks_u64(&self.music.clock, 0));
        for stem in stems {
            let (source, from, looped) = match self.source(stem.sound, 0.0, true) {
                Ok(source) => source,
                Err(error) => {
                    self.music.end(Duration::ZERO);
                    return Err(error);
                }
            };
            if let Source::Streamed { stream, .. } = &source {
                self.music.probes.push(stream.probe());
            }
            let voice = Voice {
                source,
                settings: VoiceSettings {
                    params: stem_params(stem.gain_db),
                    start: first_beat,
                    from,
                    looped,
                    frozen: false,
                    fade_in: Duration::ZERO,
                },
                // The score is never in a room.
                room: None,
            };
            match self.mix.buses[BusId::category(Bus::Music).index()].track.play(voice) {
                Ok(handle) => self.music.stems.push(Some(handle)),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "the mixer refused a stem");
                    self.music.end(Duration::ZERO);
                    return Err(StartError::MixerFull);
                }
            }
        }
        Ok(())
    }

    fn music_ready(&mut self) -> bool {
        self.music.probes.iter().all(Probe::ready)
    }

    fn ready_segment(&mut self, stems: &[StemStart]) -> Result<(), StartError> {
        self.music.readied.clear();
        self.music.readied_probes.clear();
        for stem in stems {
            let (source, from, looped) = match self.source(stem.sound, 0.0, true) {
                Ok(source) => source,
                Err(error) => {
                    self.music.readied.clear();
                    self.music.readied_probes.clear();
                    return Err(error);
                }
            };
            if let Source::Streamed { stream, .. } = &source {
                self.music.readied_probes.push(stream.probe());
            }
            self.music.readied.push(Voice {
                source,
                settings: VoiceSettings {
                    params: stem_params(stem.gain_db),
                    // Set as it enters.
                    start: Start::Now,
                    from,
                    looped,
                    frozen: false,
                    fade_in: Duration::ZERO,
                },
                room: None,
            });
        }
        Ok(())
    }

    fn segment_ready(&mut self) -> bool {
        self.music.readied_probes.iter().all(Probe::ready)
    }

    fn enter_segment(&mut self, beat: u64, fade: Duration) {
        let music = &mut self.music;
        let at = ClockTime::from_ticks_u64(&music.clock, beat);
        let fading = Tween { start_time: StartTime::ClockTime(at), duration: fade, ..Tween::default() };
        // Any still left from the transition before are silent by now.
        for mut stem in music.left.drain(..).flatten() {
            stem.stop(STOP_FADE);
        }
        for stem in music.stems.iter_mut().flatten() {
            stem.set(stem_params(SILENCE_DB), fading);
        }
        std::mem::swap(&mut music.stems, &mut music.left);
        music.probes.clear();
        music.readied_probes.clear();
        let track = &mut self.mix.buses[BusId::category(Bus::Music).index()].track;
        music.start_readied(at, |voice| match track.play(voice) {
            Ok(handle) => Some(handle),
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "the mixer refused a segment's stem");
                None
            }
        });
    }

    fn end_left_segment(&mut self) {
        for mut stem in self.music.left.drain(..).flatten() {
            stem.stop(STOP_FADE);
        }
    }

    fn drop_readied_segment(&mut self) {
        // Dropped here, unplayed: a streamed stem's stream gives its ring back.
        self.music.readied.clear();
        self.music.readied_probes.clear();
    }

    fn call_off_entry(&mut self, gains_db: &[f32]) {
        let music = &mut self.music;
        // Waiting on the clock, so they stop at once, unheard.
        for mut stem in music.stems.drain(..).flatten() {
            stem.stop(STOP_FADE);
        }
        std::mem::swap(&mut music.stems, &mut music.left);
        // A tween now replaces the fade waiting for the clock.
        for (stem, &gain_db) in music.stems.iter_mut().zip(gains_db) {
            if let Some(stem) = stem {
                stem.set(stem_params(gain_db), tween(VOICE_TWEEN));
            }
        }
    }

    fn play_music(&mut self) {
        self.music.clock.start();
    }

    fn fade_stem(&mut self, stem: usize, gain_db: f32, beat: u64, fade: Duration) {
        let at = StartTime::ClockTime(ClockTime::from_ticks_u64(&self.music.clock, beat));
        if let Some(Some(stem)) = self.music.stems.get_mut(stem) {
            stem.set(stem_params(gain_db), Tween { start_time: at, duration: fade, ..Tween::default() });
        }
    }

    fn stop_music(&mut self, fade: Duration) {
        self.music.end(fade);
    }

    fn music_beats(&mut self) -> Option<f64> {
        self.music.meter.read()
    }

    fn suspend(&mut self) {
        self.manager.backend_mut().suspend();
    }

    fn resume(&mut self) {
        self.manager.backend_mut().resume();
    }

    fn status(&mut self) -> DeviceStatus {
        self.manager.backend_mut().status()
    }

    fn set_mono(&mut self, mono: bool) {
        self.mono.store(mono, Ordering::Relaxed);
    }

    fn set_dynamic_range(&mut self, range: DynamicRange) {
        self.master.set_range(range);
    }

    fn set_output_volume(&mut self, volume_db: f32) {
        self.master.set_volume_db(volume_db);
    }

    fn mix_latency(&self) -> Duration {
        self.master.latency()
    }

    fn decoded_bytes(&self) -> u64 {
        self.decoded_bytes + self.streams.as_ref().map_or(0, Streams::ring_bytes)
    }

    fn streams(&self) -> StreamStats {
        StreamStats {
            encoded_bytes: self.streamed.values().map(|sound| sound.vorbis.len() as u64).sum(),
            ..self.streams.as_ref().map(Streams::stats).unwrap_or_default()
        }
    }

    fn meter(&self, bus: BusId) -> Option<MeterReading> {
        self.mix.buses.get(bus.index()).map(|bus| bus.meter.read())
    }
}

/// A stem at `gain_db`, as authored otherwise.
fn stem_params(gain_db: f32) -> VoiceParams {
    VoiceParams { gain_db, ..VoiceParams::NEUTRAL }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OfflineOutput;

    #[test]
    fn a_reset_blocks_old_beat_publication_until_the_next_callback() {
        let mut builder = kira::info::MockInfoBuilder::new();
        let mut meter = BeatMeter::new(builder.add_clock(true, 3, 0.99));
        let reader = meter.clone();
        meter.on_start_processing();
        meter.process(&mut [], 0., &builder.build());
        assert_eq!(reader.read(), Some(3.99));
        let mut next = kira::info::MockInfoBuilder::new();
        assert_eq!(next.add_clock(true, 4, 0.01), meter.clock);
        let info = next.build();
        meter.process(&mut [], 0., &info);
        assert_eq!(reader.read(), Some(4.01));
        reader.reset();
        meter.process(&mut [], 0., &info);
        assert_eq!(reader.read(), None);
        meter.on_start_processing();
        let mut restart = kira::info::MockInfoBuilder::new();
        assert_eq!(restart.add_clock(true, 0, 0.02), meter.clock);
        meter.process(&mut [], 0., &restart.build());
        assert_eq!(reader.read(), Some(0.02));
    }

    #[test]
    fn only_an_accepted_mix_retires_the_music_and_returns_voice_slots() {
        let sound = AssetId::from_bytes([7; 16]);
        let mut backend = KiraBackend::<OfflineOutput>::new(48_000).unwrap();
        backend
            .add_sound(sound, &DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.1; 8192] });
        let slot = VoiceSlot(0);
        let bus = BusId::category(Bus::Sfx);
        let start = VoiceStart::once(VoiceParams::NEUTRAL, false);
        backend.start_voice(slot, sound, bus, start).unwrap();
        let stems = [StemStart { sound, gain_db: -6.0 }];
        backend.load_music(120.0, &stems, Duration::ZERO).unwrap();
        backend.play_music();
        backend.ready_segment(&stems).unwrap();
        backend.output_mut().render(256);
        let mut occupied = Vec::new();
        while let Ok(track) = backend.manager.add_send_track(SendTrackBuilder::new()) {
            occupied.push(track);
        }
        assert!(backend.set_mix(&Mix::plain()).is_err());
        backend.output_mut().render(256);
        assert!(!backend.voice_finished(slot));
        assert_eq!(backend.music.stems.len(), 1);
        assert_eq!(backend.music.readied.len(), 1);
        assert!(backend.music_beats().is_some());

        drop(occupied);
        backend.output_mut().render(256);
        backend.set_mix(&Mix::plain()).unwrap();
        backend.output_mut().render(256);
        assert!(backend.voice_finished(slot));
        assert!(backend.music.stems.is_empty() && backend.music.readied.is_empty());
        assert!(backend.music_beats().is_none());
        backend.start_voice(slot, sound, bus, start).unwrap();
        assert!(!backend.voice_finished(slot));
    }

    #[test]
    fn a_refused_middle_stem_does_not_shift_later_fades() {
        let sound = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a0");
        let mut backend = KiraBackend::<OfflineOutput>::new(48_000).expect("a mixer");
        let samples = (0..4800).map(|n| (n as f32 * 0.1).sin() * 0.25).collect();
        backend.add_sound(sound, &DecodedSound { sample_rate: 48_000, channels: 1, samples });
        backend.ready_segment(&[StemStart { sound, gain_db: SILENCE_DB }; 3]).expect("three stems");
        let track = &mut backend.mix.buses[BusId::category(Bus::Music).index()].track;
        let at = ClockTime::from_ticks_u64(&backend.music.clock, 0);
        let mut index = 0;
        backend.music.start_readied(at, |voice| {
            index += 1;
            (index != 2).then(|| track.play(voice).expect("a stem"))
        });
        backend.play_music();
        backend.fade_stem(1, 0.0, 0, Duration::ZERO);
        assert!(backend.output_mut().render(2048).iter().all(|&sample| sample == 0.0));
        backend.fade_stem(2, 0.0, 0, Duration::ZERO);
        assert!(backend.output_mut().render(2048).iter().any(|sample| sample.abs() > 0.01));
    }

    #[test]
    fn a_bypassed_profile_releases_its_compressor() {
        use kira::info::MockInfoBuilder;
        let info = MockInfoBuilder::new().build();
        let effect = BusEffect::Compressor {
            threshold_db: -30.,
            ratio: 8.,
            attack_ms: 1.,
            release_ms: 100.,
            makeup_db: 0.,
        };
        let on = Arc::new(AtomicBool::new(true));
        let mut switched = Switched::new(&effect, Arc::clone(&on));
        switched.init(48_000, 128);
        let block = |effect: &mut Switched, amplitude| {
            let mut input = [Frame::new(amplitude, amplitude); 128];
            effect.process(&mut input, 1. / 48_000., &info);
            input[127].left
        };
        for _ in 0..40 {
            block(&mut switched, 1.);
        }
        assert!(block(&mut switched, 1.) < 0.1);
        on.store(false, Ordering::Relaxed);
        for _ in 0..800 {
            block(&mut switched, 0.);
        }
        assert!(switched.remaining <= 0.);
        on.store(true, Ordering::Relaxed);
        for _ in 0..40 {
            assert!((block(&mut switched, 0.01) - 0.01).abs() < 1e-5);
        }
    }
}
