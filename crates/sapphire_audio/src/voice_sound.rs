//! [`Voice`]: the engine's own voice, on kira's public `Sound` trait (M6 U1).
//!
//! Every sound the mixer plays, a cue's or a score's stem, is one of these on its bus's track. Its
//! samples stay in the channels they were authored in, as 16-bit integers when they fit
//! ([`SoundStorage`]), so a mono second costs 96 KB where kira's own static sound held it as two `f32`s a
//! frame, 384 KB. On the way out a voice resamples for its pitch and the mixer's rate through four frames, on
//! kira's own Catmull-Rom curve ([`kira::interpolate_frame`]), so it sounds the same whatever fraction of a frame its
//! playhead sits at (M6 U12b; a straight line between two, as before, dulls the top by how far between them it reads,
//! so a sound bent off its frames, by a slow motion's pitch say, stayed duller from then on: 1.3 dB on drums at 24
//! kHz); filters through a one-pole low-pass of its own, out of the signal while open; and pans by equal power, as
//! kira does. It can start part way in, wait for a clock's tick, and loop a region. What it
//! plays goes to the room's reverb too, by its own level (M6 U5, [`RoomTap`]).
//!
//! A voice's frames come from its [`Source`]: a sound held whole, or a stream (M6 U8a, `stream`), whose ring the
//! audio-IO worker fills with the frames in the order they play, a loop's seams unrolled, on the same 16-bit grid a
//! whole sound is held on. The playhead moves the same way over either, so a streamed voice plays what a whole one
//! would, sample for sample; when its ring holds too little for a buffer it plays that buffer as silence and counts
//! an underrun. A voice started now (a line) holds its place; one started on a clock (a score's stem) keeps time,
//! its playhead moving on and the frames it passed dropped from its ring as they come.
//!
//! The audio thread allocates nothing for a voice: its parameters arrive through kira's command
//! buffers, made with the voice on the calling thread, and a voice that has played out is handed back
//! to that thread to be dropped. Parameters move once an internal buffer (about 3 ms), and inside it each
//! gain is a straight line, so a frame costs a few multiplies rather than a power and a square root.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use kira::clock::ClockTime;
use kira::command::{CommandReader, CommandWriter, command_writer_and_reader};
use kira::info::{Info, WhenToStart};
use kira::sound::{Sound, SoundData};
use kira::{Decibels, Frame, Parameter, StartTime, Tween, Value};
use sapphire_assets::cue::SILENCE_DB;
use sapphire_assets::sound::DecodedSound;

use crate::backend::VoiceParams;
use crate::kira_backend::INTERNAL_BUFFER_FRAMES;
use crate::ring::Readable;
use crate::room_reverb::RoomTap;
use crate::stream::Stream;

/// One internal block and its interpolation lookahead must fit even when the decoder cannot
/// refill during that block. Use the same ceiling for the mixer's and the game's playheads.
pub(crate) fn stream_pitch(pitch: f32, source: u32, output: u32, capacity: usize) -> f32 {
    let max_step = capacity.saturating_sub(3) / INTERNAL_BUFFER_FRAMES;
    pitch.min(max_step as f32 * output as f32 / source.max(1) as f32)
}

/// What an integer sample's full scale is, either way.
const INTEGER_SCALE: f32 = 32_767.0;

/// The cutoff an open low-pass moves to, before it leaves the signal: the top of hearing.
const OPEN_CUTOFF_HZ: f32 = 20_000.0;
/// The lowest cutoff a voice takes.
const LOWEST_CUTOFF_HZ: f32 = 10.0;

/// A decoded sound as the mixer holds it, shared by every voice that plays it: its authored channels,
/// as 16-bit integers when every sample is within full scale, and as `f32` when one isn't, so a sound
/// decoded a little over full scale keeps its peaks rather than clipping.
pub(crate) struct SoundStorage {
    sample_rate: u32,
    stereo: bool,
    samples: Samples,
}

enum Samples {
    Integer(Box<[i16]>),
    Float(Box<[f32]>),
}

impl SoundStorage {
    pub(crate) fn new(sound: &DecodedSound) -> Self {
        let stereo = sound.channels != 1;
        let channels = if stereo { 2 } else { 1 };
        // A half frame at the end is no frame.
        let whole = sound.samples.len() / channels * channels;
        let samples = &sound.samples[..whole];
        let samples = if samples.iter().all(|sample| sample.abs() <= 1.0) {
            Samples::Integer(samples.iter().map(|&sample| (sample * INTEGER_SCALE).round() as i16).collect())
        } else {
            Samples::Float(samples.iter().copied().map(finite_sample).collect())
        };
        Self { sample_rate: sound.sample_rate, stereo, samples }
    }

    /// The bytes the samples take.
    pub(crate) fn bytes(&self) -> u64 {
        match &self.samples {
            Samples::Integer(samples) => size_of_val::<[i16]>(samples) as u64,
            Samples::Float(samples) => size_of_val::<[f32]>(samples) as u64,
        }
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn frames(&self) -> usize {
        let samples = match &self.samples {
            Samples::Integer(samples) => samples.len(),
            Samples::Float(samples) => samples.len(),
        };
        if self.stereo { samples / 2 } else { samples }
    }
}

/// A single invalid sample must never persist in interpolation or filter history.
fn finite_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// A decoded sample as a voice hears it: on the 16-bit grid a whole sound is held on where it fits, so a streamed
/// sound plays a whole one's samples (M6 U8a); past full scale, as decoded. A sound held whole with a sample past
/// full scale keeps every sample as decoded, so streamed it differs by under half a step of that grid, -96 dB.
pub(crate) fn as_heard(sample: f32) -> f32 {
    if sample.abs() <= 1.0 {
        ((sample * INTEGER_SCALE).round() as i16).amplitude()
    } else {
        finite_sample(sample)
    }
}

/// One sample, in whatever the storage holds.
trait Sample: Copy {
    fn amplitude(self) -> f32;
}

impl Sample for i16 {
    #[inline(always)]
    fn amplitude(self) -> f32 {
        f32::from(self) * (1.0 / INTEGER_SCALE)
    }
}

impl Sample for f32 {
    #[inline(always)]
    fn amplitude(self) -> f32 {
        self
    }
}

/// A storage's frames, as the mixing loop reads them: silence past the end.
trait Frames: Copy {
    fn len(self) -> usize;
    fn at(self, index: usize) -> Frame;
}

#[derive(Clone, Copy)]
struct Mono<'a, T>(&'a [T]);

#[derive(Clone, Copy)]
struct Stereo<'a, T>(&'a [[T; 2]]);

impl<T: Sample> Frames for Mono<'_, T> {
    fn len(self) -> usize {
        self.0.len()
    }

    #[inline(always)]
    fn at(self, index: usize) -> Frame {
        self.0.get(index).map_or(Frame::ZERO, |&sample| Frame::from_mono(sample.amplitude()))
    }
}

impl<T: Sample> Frames for Stereo<'_, T> {
    fn len(self) -> usize {
        self.0.len()
    }

    #[inline(always)]
    fn at(self, index: usize) -> Frame {
        self.0
            .get(index)
            .map_or(Frame::ZERO, |&[left, right]| Frame::new(left.amplitude(), right.amplitude()))
    }
}

/// Where a voice reads its frames, as its playhead moves: from frame `index` to `to`, whether round a loop.
trait Reader {
    /// The sound's length in frames.
    fn len(&self) -> usize;
    /// The frame at `index`, `next`, the one that plays after it, and `after`, the one after that.
    fn ahead(&self, index: usize, next: usize, after: usize) -> [Frame; 3];
    /// The frame that played before frame `to`, frame `before` of the sound, the playhead having moved `distance`
    /// frames on to it (three or more: nearer, the playhead has it already).
    fn before(&self, before: usize, distance: usize) -> Frame;
    /// The playhead moved on from frame `index` to frame `to`, round its loop's end if `wrapped`.
    fn moved(&mut self, index: usize, to: usize, wrapped: bool);
}

/// A sound held whole, read where the playhead is.
struct Held<F>(F);

impl<F: Frames> Reader for Held<F> {
    fn len(&self) -> usize {
        self.0.len()
    }

    #[inline(always)]
    fn ahead(&self, index: usize, next: usize, after: usize) -> [Frame; 3] {
        [self.0.at(index), self.0.at(next), self.0.at(after)]
    }

    fn before(&self, before: usize, _distance: usize) -> Frame {
        self.0.at(before)
    }

    #[inline(always)]
    fn moved(&mut self, _index: usize, _to: usize, _wrapped: bool) {}
}

/// A stream's ring, read in the order its frames play (M6 U8a): the playhead's frame is `offset` frames into what
/// the ring holds, and the two after it the next. Round a loop, it takes the nearest way, since each time round is
/// the same frames.
struct Streaming<'a> {
    readable: Readable<'a>,
    offset: usize,
    length: usize,
    looped: Option<LoopRegion>,
}

impl Reader for Streaming<'_> {
    fn len(&self) -> usize {
        self.length
    }

    #[inline(always)]
    fn ahead(&self, _index: usize, _next: usize, _after: usize) -> [Frame; 3] {
        [self.readable.at(self.offset), self.readable.at(self.offset + 1), self.readable.at(self.offset + 2)]
    }

    fn before(&self, _before: usize, distance: usize) -> Frame {
        self.readable.at(self.offset + distance - 1)
    }

    #[inline(always)]
    fn moved(&mut self, index: usize, to: usize, wrapped: bool) {
        self.offset += match self.looped {
            Some(region) if wrapped => (region.end - index) + (to - region.start),
            _ => to - index,
        };
    }
}

/// When a voice starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Start {
    /// From the mixer's next buffer.
    Now,
    /// From the first buffer at or after this time of a clock: a score's stems, all on its first beat.
    OnClock(ClockTime),
}

/// A part of a sound played over and over, in its frames: `start` up to, not including, `end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LoopRegion {
    pub start: usize,
    pub end: usize,
}

impl LoopRegion {
    /// `looped` within a sound of `frames`: nothing if that leaves it empty.
    pub(crate) fn within(looped: Option<Self>, frames: usize) -> Option<Self> {
        looped
            .map(|region| Self { start: region.start, end: region.end.min(frames) })
            .filter(|region| region.start < region.end)
    }

    /// Where a voice looping it starts from `from`: there, or for a frame at or past its end, as far into it as the
    /// loop would have gone round, so a whole voice and a stream agree before either reads a frame. A frame before
    /// it plays on into it.
    pub(crate) fn enter(self, from: usize) -> usize {
        if from >= self.end { self.start + (from - self.start) % (self.end - self.start) } else { from }
    }
}

/// How a voice begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VoiceSettings {
    pub params: VoiceParams,
    pub start: Start,
    /// The frame of the sound it starts from.
    pub from: usize,
    /// What it loops, if anything: then it plays until it's stopped. Clamped to the sound, and nothing
    /// if that leaves it empty.
    pub looped: Option<LoopRegion>,
    /// Whether it waits, silent, for [`VoiceHandle::freeze`] to let it go.
    pub frozen: bool,
    /// How long it takes to come in from silence, as a virtual voice coming back does (M6 U3): none, and it's
    /// heard whole from its first frame.
    pub fade_in: Duration,
}

impl VoiceSettings {
    /// A voice that plays its sound once through, from now.
    #[cfg(test)]
    pub(crate) fn once(params: VoiceParams, frozen: bool) -> Self {
        Self { params, start: Start::Now, from: 0, looped: None, frozen, fade_in: Duration::ZERO }
    }
}

/// What a voice plays.
pub(crate) enum Source {
    /// A sound held whole, shared with every voice that plays it.
    Whole(Arc<SoundStorage>),
    /// A stream of a sound of `frames` frames at `sample_rate` (M6 U8a), opened from the voice's start frame and
    /// with its loop, which its settings must repeat.
    Streamed { stream: Stream, sample_rate: u32, frames: usize },
}

impl Source {
    fn frames(&self) -> usize {
        match self {
            Self::Whole(storage) => storage.frames(),
            Self::Streamed { frames, .. } => *frames,
        }
    }

    fn sample_rate(&self) -> u32 {
        match self {
            Self::Whole(storage) => storage.sample_rate,
            Self::Streamed { sample_rate, .. } => *sample_rate,
        }
    }
}

/// A sound to play, as a kira track takes it: [`kira::track::TrackHandle::play`] returns its
/// [`VoiceHandle`].
pub(crate) struct Voice {
    pub source: Source,
    pub settings: VoiceSettings,
    /// Where it sends the room's reverb what it plays, by [`VoiceParams::send_db`].
    pub room: Option<Arc<RoomTap>>,
}

/// Where a voice is: what its handle reads, and the audio thread writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State {
    /// Heard, or fading in.
    Playing,
    /// Fading to a stop it will go on from.
    Pausing,
    /// Silent, and holding its place.
    Paused,
    /// Fading out for good.
    Stopping,
    /// Played out or stopped: the track drops it.
    Stopped,
}

/// New parameters, and how they get there.
#[derive(Clone, Copy, Debug)]
struct Set {
    params: VoiceParams,
    tween: Tween,
}

/// A freeze or a thaw, over a fade.
#[derive(Clone, Copy, Debug)]
struct Freeze {
    frozen: bool,
    fade: Duration,
}

/// What the calling thread keeps of a playing voice.
pub(crate) struct VoiceHandle {
    set: CommandWriter<Set>,
    freeze: CommandWriter<Freeze>,
    stop: CommandWriter<Duration>,
    shared: Arc<Shared>,
}

/// What the audio thread tells the calling thread of a voice, in the one allocation (a start's count stays as it was).
struct Shared {
    /// Its [`State`], as it last set it.
    state: AtomicU8,
    /// The nanoseconds it has sat out holding its place (M6 Z3), which it adds to, one writer.
    sat_out: AtomicU64,
}

impl VoiceHandle {
    /// Moves the voice to `params` by `tween`, which may wait for a clock's time: until then a change under way goes
    /// on, and this starts from wherever that got to. A change not yet begun, or not yet read by the mixer, is
    /// replaced.
    pub(crate) fn set(&mut self, params: VoiceParams, tween: Tween) {
        self.set.write(Set { params, tween });
    }

    /// Fades the voice to a stop where it is, or back from one, over `fade`.
    pub(crate) fn freeze(&mut self, frozen: bool, fade: Duration) {
        self.freeze.write(Freeze { frozen, fade });
    }

    /// Fades the voice out for good over `fade`: at once if it's silent, frozen or waiting for its clock.
    pub(crate) fn stop(&mut self, fade: Duration) {
        self.stop.write(fade);
    }

    /// Whether the voice has played out or stopped, as the mixer last said.
    pub(crate) fn finished(&self) -> bool {
        self.shared.state.load(Ordering::Acquire) == State::Stopped as u8
    }

    /// How long the voice has sat out, all told, holding its place for want of a stream's frames (M6 Z3): its first
    /// frames' wait and every underrun of a voice started now, the real time its sound didn't play.
    pub(crate) fn sat_out(&self) -> Duration {
        Duration::from_nanos(self.shared.sat_out.load(Ordering::Relaxed))
    }
}

/// What a buffer's frames move between: a straight line from the last buffer's to this one's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    amplitude: f32,
    left: f32,
    right: f32,
    /// Frames of the sound a frame of the mix moves.
    step: f64,
    /// The low-pass's coefficient: 1 passes everything.
    coefficient: f32,
    /// The level to the room's reverb, an amplitude.
    send: f32,
}

/// Where a voice is in its sound, and what it carries from one frame to the next.
struct Playhead {
    /// In the sound's frames.
    position: f64,
    looped: Option<LoopRegion>,
    /// The low-pass's output, or while it's open the last frame that went by it.
    filtered: Frame,
    /// 0 silent to 1 heard, for freezes and stops.
    fade: f32,
    /// The frame that played before the playhead's, round a loop's seam too; none yet at its start, where the
    /// first stands in for it, a stream having nothing before where it opens.
    behind: Option<Frame>,
}

impl Playhead {
    /// Mixes `out` from `frames`, ramping from `from` to `to` and fading toward `fade_to` by `fade_step` a
    /// frame; whether the sound played out.
    #[inline(always)]
    fn render<R: Reader, const FILTER: bool>(
        &mut self,
        frames: &mut R,
        out: &mut [Frame],
        from: Ramp,
        to: Ramp,
        fade_to: f32,
        fade_step: f32,
    ) -> bool {
        let count = out.len() as f32;
        let along = |from: f32, to: f32| (to - from) / count;
        let (amplitude_step, left_step, right_step, coefficient_step) = (
            along(from.amplitude, to.amplitude),
            along(from.left, to.left),
            along(from.right, to.right),
            along(from.coefficient, to.coefficient),
        );
        let step_step = (to.step - from.step) / f64::from(count);
        let (mut amplitude, mut left, mut right, mut coefficient, mut step) =
            (from.amplitude, from.left, from.right, from.coefficient, from.step);
        let length = frames.len() as f64;
        let mut filtered = self.filtered;
        let mut fade = self.fade;
        let mut behind = self.behind;
        let looped = self.looped;
        let mut ended = false;
        for (n, frame) in out.iter_mut().enumerate() {
            amplitude += amplitude_step;
            left += left_step;
            right += right_step;
            coefficient += coefficient_step;
            step += step_step;
            fade = if fade_to > fade {
                (fade + fade_step).min(fade_to)
            } else {
                (fade - fade_step).max(fade_to)
            };

            let index = self.position as usize;
            let fraction = (self.position - index as f64) as f32;
            let on = |frame: usize| match looped {
                Some(region) if frame + 1 == region.end => region.start,
                _ => frame + 1,
            };
            let next = on(index);
            let [now, then, beyond] = frames.ahead(index, next, on(next));
            // `now` itself at a whole frame, so a voice on its frames plays them as they are.
            let sample = kira::interpolate_frame(behind.unwrap_or(now), now, then, beyond, fraction);
            if FILTER {
                filtered += (sample - filtered) * coefficient;
                // Even finite inputs may overflow the interpolator or this difference.
                let clean = |x: f32| if x.abs() < 1e-30 { 0. } else { finite_sample(x) };
                filtered.left = clean(filtered.left);
                filtered.right = clean(filtered.right);
            } else {
                filtered = sample;
            }
            let gain = amplitude * fade;
            *frame = Frame::new(filtered.left * left * gain, filtered.right * right * gain);

            self.position += step;
            let mut wrapped = false;
            match self.looped {
                Some(region) => {
                    let (start, end) = (region.start as f64, region.end as f64);
                    if self.position >= end {
                        self.position = start + (self.position - start) % (end - start);
                        wrapped = true;
                    }
                }
                None if self.position >= length => {
                    out[n + 1..].fill(Frame::ZERO);
                    ended = true;
                    break;
                }
                None => {}
            }
            let to = self.position as usize;
            if to != index {
                let distance = match self.looped {
                    Some(region) if wrapped => (region.end - index) + (to - region.start),
                    _ => to - index,
                };
                behind = Some(match distance {
                    1 => now,
                    2 => then,
                    _ => {
                        let before = match self.looped {
                            Some(region) if wrapped && to == region.start => region.end - 1,
                            _ => to - 1,
                        };
                        frames.before(before, distance)
                    }
                });
            }
            frames.moved(index, to, wrapped);
        }
        self.filtered = filtered;
        self.fade = fade;
        self.behind = behind;
        ended
    }
}

/// How a streamed voice sits a buffer out (M6 U8a).
#[derive(Clone, Copy, PartialEq, Eq)]
enum SitOut {
    /// Its stream can't go on: it ends.
    Broken,
    /// Short of frames, it holds its place.
    Hold,
    /// Short of frames, it keeps time: its playhead moves on, and the frames it passed are dropped as they come.
    KeepTime,
}

/// The audio thread's half of a voice.
struct VoiceSound {
    source: Source,
    sample_rate: u32,
    start: Start,
    /// A streamed voice started now that hasn't yet had its first frames, which its ring's first fill brings: a
    /// wait, not an underrun.
    first_fill: bool,
    /// A streamed voice started on a clock (a score's stem) keeps time through an underrun, its playhead moving on
    /// over silence; one started now (a line) holds its place.
    keeps_time: bool,
    /// Frames a voice keeping time passed over in an underrun and drops from its ring as they come.
    owed: usize,
    playhead: Playhead,
    gain_db: Parameter<f32>,
    /// The latest unclocked gain. A held track still reads commands, but skips processing.
    gain_target: Option<f32>,
    processed: bool,
    pan: Parameter<f32>,
    pitch: Parameter<f32>,
    cutoff_hz: Parameter<f32>,
    send_db: Parameter<f32>,
    room: Option<Arc<RoomTap>>,
    /// Whether the low-pass is asked to open, and leaves the signal once its cutoff gets there.
    opening: bool,
    /// What the last buffer ended on, which the next one ramps from: none before the first.
    last: Option<Ramp>,
    /// How far the fade moves in a second, toward where `state` takes it.
    fade_rate: f32,
    state: State,
    /// Its state and the time it has sat out, for the calling thread (M6 Z3: its playhead holds back by that time).
    shared: Arc<Shared>,
    set: CommandReader<Set>,
    /// New parameters waiting for a clock's time, until which a change under way goes on (kira's own parameter would
    /// hold where it is instead).
    waiting: Option<(ClockTime, Set)>,
    freeze: CommandReader<Freeze>,
    stop: CommandReader<Duration>,
}

impl SoundData for Voice {
    type Error = Infallible;
    type Handle = VoiceHandle;

    fn into_sound(self) -> Result<(Box<dyn Sound>, VoiceHandle), Infallible> {
        let Self { source, settings, room } = self;
        let (set_writer, set) = command_writer_and_reader();
        let (freeze_writer, freeze) = command_writer_and_reader();
        let (stop_writer, stop) = command_writer_and_reader();
        let state = if settings.frozen { State::Paused } else { State::Playing };
        let shared = Arc::new(Shared { state: AtomicU8::new(state as u8), sat_out: AtomicU64::new(0) });
        let looped = LoopRegion::within(settings.looped, source.frames());
        let params = settings.params;
        let fixed = |value: f32| Parameter::new(Value::Fixed(value), value);
        let sound = VoiceSound {
            sample_rate: source.sample_rate(),
            first_fill: settings.start == Start::Now,
            keeps_time: matches!(settings.start, Start::OnClock(_)),
            owed: 0,
            source,
            start: settings.start,
            playhead: Playhead {
                position: looped.map_or(settings.from, |region| region.enter(settings.from)) as f64,
                looped,
                filtered: Frame::ZERO,
                fade: if settings.frozen || !settings.fade_in.is_zero() { 0.0 } else { 1.0 },
                behind: None,
            },
            gain_db: fixed(params.gain_db),
            gain_target: None,
            processed: true,
            pan: fixed(params.pan),
            pitch: fixed(params.pitch),
            cutoff_hz: fixed(cutoff_of(params.low_pass_hz)),
            send_db: fixed(params.send_db),
            room,
            opening: !params.low_pass_hz.is_finite(),
            last: None,
            fade_rate: fade_rate(settings.fade_in),
            state,
            shared: Arc::clone(&shared),
            set,
            waiting: None,
            freeze,
            stop,
        };
        let handle = VoiceHandle { set: set_writer, freeze: freeze_writer, stop: stop_writer, shared };
        Ok((Box::new(sound), handle))
    }
}

/// The cutoff a voice's low-pass moves to for `hz`: open (any value that isn't finite) moves it to the top
/// of hearing.
fn cutoff_of(hz: f32) -> f32 {
    if hz.is_finite() { hz.clamp(LOWEST_CUTOFF_HZ, OPEN_CUTOFF_HZ) } else { OPEN_CUTOFF_HZ }
}

/// How far a fade over `fade` moves in a second: at once, for none.
fn fade_rate(fade: Duration) -> f32 {
    let seconds = fade.as_secs_f32();
    if seconds > 0.0 { 1.0 / seconds } else { f32::INFINITY }
}

impl VoiceSound {
    /// Moves the parameters from wherever they are.
    fn apply(&mut self, Set { params, tween }: Set) {
        self.gain_target = matches!(tween.start_time, StartTime::Immediate).then_some(params.gain_db);
        self.gain_db.set(Value::Fixed(params.gain_db), tween);
        self.pan.set(Value::Fixed(params.pan), tween);
        self.pitch.set(Value::Fixed(params.pitch), tween);
        self.cutoff_hz.set(Value::Fixed(cutoff_of(params.low_pass_hz)), tween);
        self.send_db.set(Value::Fixed(params.send_db), tween);
        self.opening = !params.low_pass_hz.is_finite();
    }

    fn set_state(&mut self, state: State) {
        self.state = state;
        self.shared.state.store(state as u8, Ordering::Release);
        // Ended, it reads its ring no more.
        if state == State::Stopped
            && let Source::Streamed { stream, .. } = &self.source
        {
            stream.release();
        }
    }

    /// Whether a streamed voice sits a buffer of `frames` out, moving at most `step` of its sound's frames a frame,
    /// and how. First it drops what it owes from an underrun before, as far as its ring holds it. It sits out if its
    /// ring still owes, or holds too little of what the buffer needs and isn't all there is to come: counted as an
    /// underrun unless the voice is still waiting for its first frames. A voice held whole never does.
    ///
    /// What a buffer needs: the playhead starts less than a frame past the ring's first, so its last frame reads
    /// from less than `1 + (frames - 1) × step` frames on, at most `ceil(frames × step)`; and the reader reads the two
    /// after that one too (M6 U12b: four frames, the one before kept by the playhead). So the farthest read is
    /// `ceil(frames × step) + 2`, inside `+ 3` with a step to spare, where the sum's rounding is under a millionth.
    fn sits_out(&mut self, frames: usize, step: f64) -> Option<SitOut> {
        let Source::Streamed { stream, .. } = &self.source else { return None };
        if stream.broken() {
            return Some(SitOut::Broken);
        }
        // Asked first: complete, the ring then holds every frame there is to come.
        let complete = stream.complete();
        if self.owed > 0 {
            let dropped = self.owed.min(stream.readable().len());
            // The frame before the playhead's is the last it passed, not the silence it kept time over.
            if dropped > 0 {
                self.playhead.behind = Some(stream.readable().at(dropped - 1));
            }
            stream.skip(dropped);
            // At the stream's end there's no more to owe.
            self.owed = if complete { 0 } else { self.owed - dropped };
        }
        // The frames it moves over and the two after the last it reads from: see above.
        let need = (frames as f64 * step).ceil() as usize + 3;
        if self.owed > 0 || (!complete && stream.readable().len() < need) {
            if !self.first_fill {
                stream.underrun();
            }
            return Some(if self.keeps_time { SitOut::KeepTime } else { SitOut::Hold });
        }
        self.first_fill = false;
        None
    }

    /// What the parameters ask of this buffer, at `rate` frames a second.
    fn ramp(&self, rate: f32) -> Ramp {
        let mut pitch = self.pitch.value().max(0.0);
        if let Source::Streamed { stream, .. } = &self.source {
            pitch = stream_pitch(pitch, self.sample_rate, rate as u32, stream.capacity());
        }
        let pan = self.pan.value().clamp(-1.0, 1.0);
        let cutoff = self.cutoff_hz.value().min(rate * 0.45);
        Ramp {
            amplitude: Decibels(self.gain_db.value()).as_amplitude(),
            // Equal power, as kira's own panning: both sides whole at the centre, and √2 on one side at an end.
            left: (1.0 - pan).sqrt(),
            right: (1.0 + pan).sqrt(),
            step: f64::from(self.sample_rate) * f64::from(pitch) / f64::from(rate),
            coefficient: if self.opening && self.cutoff_hz.value() >= OPEN_CUTOFF_HZ {
                1.
            } else {
                1.0 - (-std::f32::consts::TAU * cutoff / rate).exp()
            },
            send: if self.send_db.value() > SILENCE_DB {
                Decibels(self.send_db.value()).as_amplitude()
            } else {
                0.0
            },
        }
    }
}

impl Sound for VoiceSound {
    fn on_start_processing(&mut self) {
        if let Some(set) = self.set.read() {
            // Either way it takes the place of one still waiting.
            self.waiting = None;
            match set.tween.start_time {
                StartTime::ClockTime(time) => self.waiting = Some((time, set)),
                _ => self.apply(set),
            }
        }
        // A whole callback passed without processing the voice. Set both ends of the next
        // ramp while the track is held, including the gain that feeds the room.
        if !self.processed
            && let Some(gain) = self.gain_target.take()
        {
            self.gain_db = Parameter::new(Value::Fixed(gain), gain);
            if let Some(last) = &mut self.last {
                last.amplitude = Decibels(gain).as_amplitude();
            }
        }
        self.processed = false;
        if let Some(Freeze { frozen, fade }) = self.freeze.read() {
            match (frozen, self.state) {
                (true, State::Playing | State::Pausing) => {
                    self.fade_rate = fade_rate(fade);
                    self.set_state(if self.playhead.fade > 0.0 { State::Pausing } else { State::Paused });
                }
                (false, State::Pausing | State::Paused) => {
                    self.fade_rate = fade_rate(fade);
                    self.set_state(State::Playing);
                }
                _ => {}
            }
        }
        if let Some(fade) = self.stop.read()
            && self.state != State::Stopped
        {
            // A change still waiting is no part of its end: the clock may start over under the next score.
            self.waiting = None;
            self.fade_rate = fade_rate(fade);
            let silent = self.playhead.fade == 0.0 || matches!(self.start, Start::OnClock(_));
            self.set_state(if silent { State::Stopped } else { State::Stopping });
        }
    }

    fn process(&mut self, out: &mut [Frame], dt: f64, info: &Info<'_>) {
        self.processed = true;
        let length = dt * out.len() as f64;
        if let Some((time, set)) = self.waiting
            && info.when_to_start(time) == WhenToStart::Now
        {
            self.waiting = None;
            self.apply(set);
        }
        self.gain_db.update(length, info);
        self.pan.update(length, info);
        self.pitch.update(length, info);
        self.cutoff_hz.update(length, info);
        self.send_db.update(length, info);
        if let Start::OnClock(time) = self.start {
            match info.when_to_start(time) {
                WhenToStart::Now => self.start = Start::Now,
                WhenToStart::Later => {
                    out.fill(Frame::ZERO);
                    return;
                }
                WhenToStart::Never => {
                    self.set_state(State::Stopped);
                    out.fill(Frame::ZERO);
                    return;
                }
            }
        }
        if matches!(self.state, State::Paused | State::Stopped) {
            out.fill(Frame::ZERO);
            return;
        }

        let rate = (1.0 / dt) as f32;
        let to = self.ramp(rate);
        let from = self.last.replace(to).unwrap_or(to);
        let fade_to = if self.state == State::Playing { 1.0 } else { 0.0 };
        let fade_step = self.fade_rate * dt as f32;
        // Run the last ramp all the way to dry before taking the bypass.
        let filter = from.coefficient != 1. || to.coefficient != 1.;
        let sitting_out = self.sits_out(out.len(), from.step.max(to.step));
        if let Some(how @ (SitOut::Broken | SitOut::Hold)) = sitting_out {
            out.fill(Frame::ZERO);
            if how == SitOut::Hold {
                // The calling thread holds its playhead back by as much (M6 Z3): one writer, a plain atomic add.
                let nanos = (out.len() as f64 * dt * 1e9) as u64;
                self.shared.sat_out.fetch_add(nanos, Ordering::Relaxed);
            }
            // Holding its place, a fade to a pause or a stop is there at once; a stream that can't go on ends.
            match self.state {
                _ if how == SitOut::Broken => self.set_state(State::Stopped),
                State::Pausing => {
                    self.playhead.fade = 0.0;
                    self.set_state(State::Paused);
                }
                State::Stopping => self.set_state(State::Stopped),
                _ => {}
            }
            return;
        }
        // Keeping time, it moves on over nothing, owing the frames it passed.
        let keeping_time = sitting_out == Some(SitOut::KeepTime);
        let playhead = &mut self.playhead;
        let ended = match &self.source {
            Source::Whole(storage) => match (&storage.samples, storage.stereo, filter) {
                (Samples::Integer(samples), false, true) => {
                    playhead.render::<_, true>(&mut Held(Mono(samples)), out, from, to, fade_to, fade_step)
                }
                (Samples::Integer(samples), false, false) => {
                    playhead.render::<_, false>(&mut Held(Mono(samples)), out, from, to, fade_to, fade_step)
                }
                (Samples::Integer(samples), true, true) => {
                    let frames = &mut Held(Stereo(samples.as_chunks().0));
                    playhead.render::<_, true>(frames, out, from, to, fade_to, fade_step)
                }
                (Samples::Integer(samples), true, false) => {
                    let frames = &mut Held(Stereo(samples.as_chunks().0));
                    playhead.render::<_, false>(frames, out, from, to, fade_to, fade_step)
                }
                (Samples::Float(samples), false, true) => {
                    playhead.render::<_, true>(&mut Held(Mono(samples)), out, from, to, fade_to, fade_step)
                }
                (Samples::Float(samples), false, false) => {
                    playhead.render::<_, false>(&mut Held(Mono(samples)), out, from, to, fade_to, fade_step)
                }
                (Samples::Float(samples), true, true) => {
                    let frames = &mut Held(Stereo(samples.as_chunks().0));
                    playhead.render::<_, true>(frames, out, from, to, fade_to, fade_step)
                }
                (Samples::Float(samples), true, false) => {
                    let frames = &mut Held(Stereo(samples.as_chunks().0));
                    playhead.render::<_, false>(frames, out, from, to, fade_to, fade_step)
                }
            },
            Source::Streamed { stream, frames, .. } => {
                let readable = if keeping_time { stream.readable().nothing() } else { stream.readable() };
                let mut reader = Streaming { readable, offset: 0, length: *frames, looped: playhead.looped };
                let ended = if filter {
                    playhead.render::<_, true>(&mut reader, out, from, to, fade_to, fade_step)
                } else {
                    playhead.render::<_, false>(&mut reader, out, from, to, fade_to, fade_step)
                };
                if keeping_time {
                    self.owed += reader.offset;
                } else {
                    stream.consume(reader.offset);
                }
                ended
            }
        };
        if keeping_time {
            out.fill(Frame::ZERO);
        }
        if let Some(room) = &self.room
            && (from.send > 0.0 || to.send > 0.0)
        {
            room.add(out, from.send, to.send);
        }
        let silent = self.playhead.fade == 0.0;
        if ended || (self.state == State::Stopping && silent) {
            self.set_state(State::Stopped);
        } else if self.state == State::Pausing && silent {
            self.set_state(State::Paused);
        }
    }

    fn finished(&self) -> bool {
        self.state == State::Stopped
    }
}

#[cfg(test)]
mod tests {
    use kira::info::MockInfoBuilder;

    use super::*;

    const RATE: u32 = 48_000;
    /// kira's internal buffer, as the mixer calls a sound.
    const BUFFER: usize = 128;

    fn storage(samples: Vec<f32>, channels: u32) -> Arc<SoundStorage> {
        Arc::new(SoundStorage::new(&DecodedSound { sample_rate: RATE, channels, samples }))
    }

    fn play(storage: &Arc<SoundStorage>, settings: VoiceSettings) -> (Box<dyn Sound>, VoiceHandle) {
        let Ok(played) =
            Voice { source: Source::Whole(Arc::clone(storage)), settings, room: None }.into_sound();
        played
    }

    /// `frames` frames as the mixer asks for them: commands read, then a buffer at a time.
    fn render(sound: &mut dyn Sound, frames: usize, info: &Info<'_>) -> Vec<Frame> {
        let mut out = vec![Frame::ZERO; frames];
        sound.on_start_processing();
        for buffer in out.chunks_mut(BUFFER) {
            sound.process(buffer, 1.0 / f64::from(RATE), info);
        }
        out
    }

    /// A ramp with every gain at 1, the low-pass open and nothing sent: a frame of the playhead's reading is the
    /// interpolated frame itself.
    fn steady(step: f64) -> Ramp {
        Ramp { amplitude: 1.0, left: 1.0, right: 1.0, step, coefficient: 1.0, send: 0.0 }
    }

    /// M6 U12b: the four frames the playhead reads are the right ones at every step, buffer after buffer. A
    /// parabola, which the Catmull-Rom curve draws exactly, is read at its value wherever the playhead sits, at steps
    /// under a frame, between one and two, of exactly two and of three and more (where the frame before comes from
    /// the reader, `Reader::before`), a quarter frame off the frames so every fraction is read through all four. Only
    /// the first frame read is left out: there the first stands in for the one before it.
    #[test]
    fn each_step_reads_the_four_frames_round_the_playhead() {
        let parabola = |at: f64| (0.5 - (at / 1_000.0 - 1.0).powi(2) * 0.4) as f32;
        let samples: Vec<f32> = (0..2_000).map(|n| parabola(f64::from(n))).collect();
        for step in [0.7, 1.3, 2.0, 3.5] {
            let mut playhead =
                Playhead { position: 0.25, looped: None, filtered: Frame::ZERO, fade: 1.0, behind: None };
            let mut out = vec![Frame::ZERO; 1_536.min((1_990.0 / step) as usize)];
            for buffer in out.chunks_mut(BUFFER) {
                playhead.render::<_, false>(
                    &mut Held(Mono(&samples[..])),
                    buffer,
                    steady(step),
                    steady(step),
                    1.0,
                    0.0,
                );
            }
            for (n, frame) in out.iter().enumerate().filter(|(n, _)| 0.25 + *n as f64 * step >= 1.0) {
                let wanted = parabola(0.25 + n as f64 * step);
                assert!((frame.left - wanted).abs() < 1e-6, "step {step}, frame {n}: {frame:?} for {wanted}");
            }
        }
    }

    /// M6 U12b: round a loop's seam the frames read are those that play, in their order: from a lead-in into the
    /// region, the last of the lead-in before its first frame, and once round, its last frame before its first, at
    /// each step as above. The sound is a sine, so a frame taken from the wrong side of the seam shows.
    #[test]
    fn a_loop_reads_its_frames_in_the_order_they_play() {
        let samples: Vec<f32> = (0..400).map(|n| (n as f32 * 0.37).sin() * 0.5).collect();
        let region = LoopRegion { start: 100, end: 300 };
        let at = |frame: usize| Frame::from_mono(samples[frame]);
        let on = |frame: usize| if frame + 1 == region.end { region.start } else { frame + 1 };
        for step in [0.7, 1.3, 2.0, 3.5] {
            let start = 90.25;
            let mut playhead = Playhead {
                position: start,
                looped: Some(region),
                filtered: Frame::ZERO,
                fade: 1.0,
                behind: None,
            };
            let mut out = vec![Frame::ZERO; 1_024];
            for buffer in out.chunks_mut(BUFFER) {
                playhead.render::<_, false>(
                    &mut Held(Mono(&samples[..])),
                    buffer,
                    steady(step),
                    steady(step),
                    1.0,
                    0.0,
                );
            }
            // Where the playhead is at each frame, and whether it has been round the loop.
            let (mut position, mut round) = (start, false);
            for (n, frame) in out.iter().enumerate() {
                let index = position as usize;
                if index > start as usize || round {
                    let before = if round && index == region.start { region.end - 1 } else { index - 1 };
                    let fraction = (position - index as f64) as f32;
                    let wanted = kira::interpolate_frame(
                        at(before),
                        at(index),
                        at(on(index)),
                        at(on(on(index))),
                        fraction,
                    );
                    assert!(
                        (frame.left - wanted.left).abs() < 1e-6,
                        "step {step}, frame {n} at {position}: {frame:?} for {wanted:?}"
                    );
                }
                position += step;
                if position >= region.end as f64 {
                    position = region.start as f64
                        + (position - region.start as f64) % (region.end - region.start) as f64;
                    round = true;
                }
            }
            assert!(round, "step {step} went round");
        }
    }

    fn sine(hz: f32, seconds: f32) -> Vec<f32> {
        let frames = (seconds * RATE as f32) as usize;
        (0..frames).map(|n| 0.5 * (std::f32::consts::TAU * hz * n as f32 / RATE as f32).sin()).collect()
    }

    fn rms(frames: &[Frame]) -> f32 {
        (frames.iter().map(|frame| frame.left * frame.left).sum::<f32>() / frames.len() as f32).sqrt()
    }

    #[test]
    fn a_sound_is_held_in_its_channels_as_integers_where_it_fits() {
        let mono = storage(vec![0.5; 1_000], 1);
        assert!(matches!(mono.samples, Samples::Integer(_)));
        assert_eq!((mono.frames(), mono.bytes()), (1_000, 2_000), "two bytes a frame, not eight");
        let stereo = storage(vec![-1.0; 2_001], 2);
        assert_eq!((stereo.frames(), stereo.bytes()), (1_000, 4_000), "and the half frame at the end goes");
        let loud = storage(vec![0.5, 1.2, -0.3], 1);
        assert!(matches!(loud.samples, Samples::Float(_)), "past full scale stays exact");
        assert_eq!(loud.bytes(), 12);
    }

    #[test]
    fn a_filtered_voice_recovers_after_a_bad_frame() {
        let mut samples = sine(200.0, 0.2);
        samples[300..305].copy_from_slice(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX]);
        let params = VoiceParams { low_pass_hz: 1_000.0, ..VoiceParams::NEUTRAL };
        let (mut sound, _handle) = play(&storage(samples, 1), VoiceSettings::once(params, false));
        let out = render(&mut *sound, 8_192, &MockInfoBuilder::new().build());
        assert!(out.iter().all(|frame| frame.left.is_finite() && frame.right.is_finite()));
        assert!(rms(&out[6_144..]) > 0.2);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(as_heard(bad), 0.0);
        }
        assert_eq!(as_heard(1.5), 1.5);
    }

    #[test]
    fn integers_play_back_what_was_decoded() {
        let samples: Vec<f32> = (0..1_000).map(|n| (n as f32 * 0.01).sin() * 0.9).collect();
        let (mut sound, handle) =
            play(&storage(samples.clone(), 1), VoiceSettings::once(VoiceParams::NEUTRAL, false));
        let out = render(&mut *sound, 1_100, &MockInfoBuilder::new().build());
        for (frame, sample) in out.iter().zip(&samples) {
            assert!((frame.left - sample).abs() < 1.0 / INTEGER_SCALE, "{} against {sample}", frame.left);
            assert_eq!(frame.left, frame.right);
        }
        assert!(out[1_000..].iter().all(|frame| *frame == Frame::ZERO));
        assert!(sound.finished() && handle.finished());
    }

    #[test]
    fn a_voice_starts_where_it_is_told() {
        let ramp = (0..1_000).map(|n| n as f32 / 1_000.0).collect();
        let settings = VoiceSettings { from: 500, ..VoiceSettings::once(VoiceParams::NEUTRAL, false) };
        let (mut sound, _) = play(&storage(ramp, 1), settings);
        let out = render(&mut *sound, 600, &MockInfoBuilder::new().build());
        assert!((out[0].left - 0.5).abs() < 1e-3, "{}", out[0].left);
        assert!(sound.finished(), "and plays what's left");
    }

    /// M6 U3: a voice coming back fades in over its fade, from where it's told, with no step bigger than the
    /// sound's own and the fade's.
    #[test]
    fn a_fade_in_comes_up_from_silence_over_its_length() {
        let samples = vec![0.5; 4_800];
        let fade = Duration::from_millis(20);
        let settings =
            VoiceSettings { from: 1_000, fade_in: fade, ..VoiceSettings::once(VoiceParams::NEUTRAL, false) };
        let (mut sound, _) = play(&storage(samples, 1), settings);
        let out = render(&mut *sound, 1_920, &MockInfoBuilder::new().build());
        let fade_frames = (fade.as_secs_f64() * f64::from(RATE)) as usize;
        assert!(out[0].left < 0.5 / fade_frames as f32 * 2.0, "from silence: {}", out[0].left);
        let steps = out.windows(2).map(|pair| (pair[1].left - pair[0].left).abs());
        let largest = steps.fold(0.0, f32::max);
        assert!(largest <= 0.5 / fade_frames as f32 * 1.01, "no step past the fade's own: {largest}");
        assert!((out[fade_frames].left - 0.5).abs() < 1e-3, "whole once it's in: {}", out[fade_frames].left);
        assert!(!sound.finished(), "3,800 frames were left from frame 1,000");
    }

    #[test]
    fn a_loop_plays_its_region_until_stopped() {
        let ramp = (0..100).map(|n| n as f32 / 100.0).collect();
        let settings = VoiceSettings {
            looped: Some(LoopRegion { start: 20, end: 60 }),
            ..VoiceSettings::once(VoiceParams::NEUTRAL, false)
        };
        let (mut sound, mut handle) = play(&storage(ramp, 1), settings);
        let info = MockInfoBuilder::new().build();
        let out = render(&mut *sound, 1_000, &info);
        assert!(!sound.finished());
        // Up to the region's end once, and from there only the region, round and round.
        let looped = &out[60..];
        assert!(looped.iter().all(|frame| (0.2 - 1e-3..0.6).contains(&frame.left)), "only the region");
        assert!((looped[0].left - 0.2).abs() < 1e-3 && (looped[40].left - 0.2).abs() < 1e-3, "round again");
        handle.stop(Duration::from_millis(5));
        let _fading = render(&mut *sound, 480, &info);
        assert!(sound.finished() && handle.finished());
    }

    #[test]
    fn a_voice_on_a_clock_waits_for_its_time() {
        let mut waiting = MockInfoBuilder::new();
        let clock = waiting.add_clock(false, 0, 0.0);
        let waiting = waiting.build();
        let start = Start::OnClock(ClockTime { clock, ticks: 0, fraction: 0.0 });
        let settings = VoiceSettings { start, ..VoiceSettings::once(VoiceParams::NEUTRAL, false) };
        let tone = storage(vec![0.25; 4_800], 1);
        let (mut sound, _) = play(&tone, settings);
        assert!(render(&mut *sound, 1_000, &waiting).iter().all(|frame| *frame == Frame::ZERO));
        assert!(!sound.finished());
        let mut ticking = MockInfoBuilder::new();
        ticking.add_clock(true, 0, 0.0);
        let out = render(&mut *sound, 256, &ticking.build());
        assert!((out[0].left - 0.25).abs() < 1e-4, "from its first frame: {}", out[0].left);

        // Stopped before its time, it ends at once.
        let (mut sound, mut handle) = play(&tone, settings);
        handle.stop(Duration::from_secs(1));
        let _ = render(&mut *sound, BUFFER, &waiting);
        assert!(sound.finished());
    }

    /// A change waiting for its clock's time leaves the one under way to go on, and begins from where that got to; one
    /// asked at once in its place forgets it.
    #[test]
    fn a_change_waiting_for_its_time_lets_the_last_go_on() {
        let info_at = |ticks| {
            let mut info = MockInfoBuilder::new();
            let clock = info.add_clock(true, ticks, 0.0);
            (info.build(), clock)
        };
        let ((before, clock), (after, _)) = (info_at(0), info_at(1));
        let on_tick = StartTime::ClockTime(ClockTime { clock, ticks: 1, fraction: 0.0 });
        let level = |gain_db| VoiceParams { gain_db, ..VoiceParams::NEUTRAL };
        let over = |duration| Tween { duration, ..Tween::default() };
        let (quick, slow) = (Duration::from_millis(100), Duration::from_millis(200));
        let decibels = |frame: &Frame| 20.0 * (frame.left / 0.25).log10();
        let tone = storage(vec![0.25; RATE as usize], 1);
        let start = || play(&tone, VoiceSettings::once(level(-40.0), false));

        // Asked half way up, it's all the way up while it waits: 100 ms of it are 4800 frames.
        let (mut sound, mut handle) = start();
        handle.set(level(0.0), over(quick));
        let half = render(&mut *sound, 2_400, &before);
        assert!((decibels(&half[2_399]) + 20.0).abs() < 0.5, "{}", decibels(&half[2_399]));
        handle.set(level(-40.0), Tween { start_time: on_tick, ..over(quick) });
        let up = render(&mut *sound, 4_800, &before);
        assert!(decibels(&up[4_799]).abs() < 0.01, "it held at {}", decibels(&up[4_799]));
        let down = render(&mut *sound, 4_992, &after);
        assert!((decibels(&down[2_399]) + 20.0).abs() < 0.5, "{}", decibels(&down[2_399]));
        assert!((decibels(&down[4_991]) + 40.0).abs() < 0.01, "{}", decibels(&down[4_991]));

        // Its time come half way up, it goes down from there, with no step.
        let (mut sound, mut handle) = start();
        handle.set(level(0.0), over(slow));
        let _ = render(&mut *sound, 2_400, &before);
        handle.set(level(-40.0), Tween { start_time: on_tick, ..over(quick) });
        let up = render(&mut *sound, 2_400, &before);
        let down = render(&mut *sound, 4_992, &after);
        let (top, next) = (decibels(&up[2_399]), decibels(&down[0]));
        assert!((top + 20.0).abs() < 0.5 && (next - top).abs() < 0.02, "{top} to {next}");
        assert!((decibels(&down[2_399]) + 30.0).abs() < 0.5, "{}", decibels(&down[2_399]));

        // Another asked at once takes its place, and its time passes with nothing done.
        let (mut sound, mut handle) = start();
        handle.set(level(-20.0), Tween { start_time: on_tick, ..over(quick) });
        let _ = render(&mut *sound, 480, &before);
        handle.set(level(0.0), over(quick));
        let _ = render(&mut *sound, 4_992, &before);
        let kept = render(&mut *sound, 4_992, &after);
        assert!(decibels(&kept[4_991]).abs() < 0.01, "{}", decibels(&kept[4_991]));
    }

    /// A voice stopped with a change still waiting for its clock's time only fades: a score's stem doesn't rise as the
    /// next score's beats come to the line it was waiting for.
    #[test]
    fn a_stopped_voice_forgets_the_change_it_waited_for() {
        let mut before = MockInfoBuilder::new();
        let clock = before.add_clock(true, 0, 0.0);
        let before = before.build();
        let mut after = MockInfoBuilder::new();
        after.add_clock(true, 1, 0.0);
        let after = after.build();
        let quiet = VoiceParams { gain_db: -20.0, ..VoiceParams::NEUTRAL };
        let tone = storage(vec![0.25; RATE as usize], 1);
        let (mut sound, mut handle) = play(&tone, VoiceSettings::once(quiet, false));
        let on_tick = StartTime::ClockTime(ClockTime { clock, ticks: 1, fraction: 0.0 });
        let up = Tween { start_time: on_tick, duration: Duration::from_millis(100), ..Tween::default() };
        handle.set(VoiceParams::NEUTRAL, up);
        let _ = render(&mut *sound, 480, &before);
        handle.stop(Duration::from_millis(500));
        let fading = render(&mut *sound, 2_400, &before);
        let last = fading[2_399].left;
        assert!(last > 0.0 && last < 0.025, "it fades from -20 dB: {last}");
        let beat = render(&mut *sound, 4_800, &after);
        let loudest = beat.iter().map(|frame| frame.left).fold(0.0, f32::max);
        assert!(loudest <= last, "and rises no more: {loudest} after {last}");
    }

    /// One pole's gain at `hz` for a `cutoff`: `a / |1 - (1 - a)e^-jw|`.
    fn one_pole_gain(cutoff: f32, hz: f32) -> f32 {
        let a = 1.0 - (-std::f32::consts::TAU * cutoff / RATE as f32).exp();
        let w = std::f32::consts::TAU * hz / RATE as f32;
        let (re, im) = (1.0 - (1.0 - a) * w.cos(), (1.0 - a) * w.sin());
        a / (re * re + im * im).sqrt()
    }

    #[test]
    fn the_low_pass_falls_by_one_pole_and_opens_to_nothing() {
        let info = MockInfoBuilder::new().build();
        let heard = |hz: f32, low_pass_hz: f32| {
            let params = VoiceParams { low_pass_hz, ..VoiceParams::NEUTRAL };
            let (mut sound, _) = play(&storage(sine(hz, 0.5), 1), VoiceSettings::once(params, false));
            let out = render(&mut *sound, RATE as usize / 2, &info);
            // Past the filter's first moments.
            rms(&out[2_400..])
        };
        for hz in [100.0, 1_000.0, 8_000.0] {
            let open = heard(hz, f32::INFINITY);
            assert!((open - 0.5 / 2.0_f32.sqrt()).abs() < 1e-3, "{hz} Hz open: {open}");
            let gain = heard(hz, 1_000.0) / open;
            let expected = one_pole_gain(1_000.0, hz);
            assert!((gain / expected).log10().abs() * 20.0 < 0.2, "{hz} Hz: {gain} against {expected}");
        }
        assert!(20.0 * one_pole_gain(1_000.0, 8_000.0).log10() < -15.0, "8 kHz is well down");

        // Opened at once, the filter leaves the signal: the sound comes back sample for sample.
        let samples = sine(8_000.0, 0.1);
        let closed = VoiceParams { low_pass_hz: 1_000.0, ..VoiceParams::NEUTRAL };
        let (mut sound, mut handle) = play(&storage(samples.clone(), 1), VoiceSettings::once(closed, false));
        let _ = render(&mut *sound, 1_024, &info);
        handle.set(VoiceParams::NEUTRAL, Tween { duration: Duration::ZERO, ..Tween::default() });
        let out = render(&mut *sound, 1_024, &info);
        for (frame, sample) in out[BUFFER..].iter().zip(&samples[1_024 + BUFFER..]) {
            assert!((frame.left - sample).abs() < 1.0 / INTEGER_SCALE, "{} against {sample}", frame.left);
        }
    }

    #[test]
    fn panning_keeps_the_power() {
        let info = MockInfoBuilder::new().build();
        for pan in [-1.0, -0.5, 0.0, 0.3, 1.0] {
            let params = VoiceParams { pan, ..VoiceParams::NEUTRAL };
            let (mut sound, _) = play(&storage(vec![0.5; 512], 1), VoiceSettings::once(params, false));
            let frame = render(&mut *sound, 256, &info)[200];
            let power = frame.left * frame.left + frame.right * frame.right;
            assert!((power - 0.5).abs() < 1e-4, "pan {pan}: {power}");
        }
    }

    #[test]
    fn a_frozen_voice_holds_its_place() {
        let ramp = (0..4_800).map(|n| n as f32 / 4_800.0).collect();
        let (mut sound, mut handle) =
            play(&storage(ramp, 1), VoiceSettings::once(VoiceParams::NEUTRAL, true));
        let info = MockInfoBuilder::new().build();
        assert!(render(&mut *sound, 1_000, &info).iter().all(|frame| *frame == Frame::ZERO));
        handle.freeze(false, Duration::ZERO);
        let out = render(&mut *sound, 256, &info);
        assert!(out[0].left.abs() < 1e-3, "from the start: {}", out[0].left);
        handle.freeze(true, Duration::from_millis(1));
        let _fading = render(&mut *sound, 256, &info);
        let held = render(&mut *sound, 1_000, &info);
        assert!(held.iter().all(|frame| *frame == Frame::ZERO) && !sound.finished());
        handle.freeze(false, Duration::ZERO);
        // On from where the fade ended, within the buffer it ended in.
        let out = render(&mut *sound, 128, &info);
        let at = out[0].left * 4_800.0;
        assert!((256.0..=256.0 + BUFFER as f32).contains(&at), "{at}");
    }

    /// M6 U5: a voice sends the room what it plays, by its own level, and nothing at silence.
    #[test]
    fn a_voice_sends_the_room_what_it_plays_by_its_level() {
        let info = MockInfoBuilder::new().build();
        let tap = Arc::new(RoomTap::new(BUFFER));
        let params = VoiceParams { gain_db: -6.0, pan: 0.5, send_db: -12.0, ..VoiceParams::NEUTRAL };
        let settings = VoiceSettings::once(params, false);
        let Ok((mut sound, _)) = Voice {
            source: Source::Whole(storage(vec![0.5; 4_800], 1)),
            settings,
            room: Some(Arc::clone(&tap)),
        }
        .into_sound();
        let heard = render(&mut *sound, BUFFER, &info);
        let mut sent = vec![Frame::ZERO; BUFFER];
        tap.take_into(&mut sent);
        let share = Decibels(-12.0).as_amplitude();
        for (sent, heard) in sent.iter().zip(&heard) {
            assert!(
                (sent.left - heard.left * share).abs() < 1e-6
                    && (sent.right - heard.right * share).abs() < 1e-6
            );
        }
        let mut again = vec![Frame::ZERO; BUFFER];
        tap.take_into(&mut again);
        assert!(again.iter().all(|frame| *frame == Frame::ZERO), "taken, it's clear");

        let quiet = VoiceSettings::once(VoiceParams { send_db: SILENCE_DB, ..params }, false);
        let Ok((mut sound, _)) = Voice {
            source: Source::Whole(storage(vec![0.5; 4_800], 1)),
            settings: quiet,
            room: Some(Arc::clone(&tap)),
        }
        .into_sound();
        let _ = render(&mut *sound, BUFFER, &info);
        tap.take_into(&mut again);
        assert!(again.iter().all(|frame| *frame == Frame::ZERO), "silence sends nothing");
    }

    fn cooked(path: &str) -> Arc<sapphire_assets::sound::Sound> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content").join(path);
        Arc::new(sapphire_assets::sound::Sound::from_vorbis(std::fs::read(path).unwrap()).unwrap())
    }

    /// Plays `sound` whole and streamed from each `(from, pitch)`, looping `region`, for `blocks` blocks of 2,048
    /// frames, the worker filling every ring before each: the two the same, sample for sample. Each stream takes
    /// the one ring again, given back by the stream before.
    fn streams_as_whole(
        sound: &Arc<sapphire_assets::sound::Sound>,
        region: LoopRegion,
        cases: &[(usize, f32)],
        blocks: usize,
    ) {
        use crate::stream::Streams;

        let storage = Arc::new(SoundStorage::new(&sound.decode().unwrap()));
        let frames = storage.frames();
        let streams = Streams::start(None);
        let info = MockInfoBuilder::new().build();
        for (case, &(from, pitch)) in cases.iter().enumerate() {
            let params = VoiceParams { pitch, ..VoiceParams::NEUTRAL };
            let settings = VoiceSettings { from, looped: Some(region), ..VoiceSettings::once(params, false) };
            let (mut whole, _) = play(&storage, settings);
            // The stream before has given its ring back, and the worker has freed it.
            assert!(streams.settle());
            let stream = streams.open(sound, from, Some(region)).expect("a free ring");
            assert_eq!(stream.generation(), case as u64 + 1, "the one ring, taken again");
            let source = Source::Streamed { stream, sample_rate: sound.sample_rate, frames };
            let Ok((mut streamed, _)) = Voice { source, settings, room: None }.into_sound();
            for block in 0..blocks {
                assert!(streams.settle());
                let (expected, heard) =
                    (render(&mut *whole, 2_048, &info), render(&mut *streamed, 2_048, &info));
                assert!(heard == expected, "from {from} at pitch {pitch}: block {block} differs");
                assert!(heard.iter().any(|frame| *frame != Frame::ZERO));
            }
            assert_eq!(streams.stats().underruns, 0);
        }
    }

    #[test]
    fn a_stacked_pitch_never_reads_beyond_the_ring_and_counts_a_late_refill() {
        let sound = cooked("third_party/kenney_impact_sounds/Audio/impactBell_heavy_001.ogg");
        let storage = Arc::new(SoundStorage::new(&sound.decode().unwrap()));
        let frames = storage.frames();
        let region = LoopRegion { start: 0, end: frames };
        let streams = crate::stream::Streams::start(None);
        let stream = streams.open(&sound, 0, Some(region)).expect("a free ring");
        let limit = stream_pitch(256.0, sound.sample_rate, RATE, stream.capacity());
        let settings = |pitch| VoiceSettings {
            looped: Some(region),
            ..VoiceSettings::once(VoiceParams { pitch, ..VoiceParams::NEUTRAL }, false)
        };
        let (mut whole, _) = play(&storage, settings(limit));
        let source = Source::Streamed { stream, sample_rate: sound.sample_rate, frames };
        let Ok((mut streamed, _)) = Voice { source, settings: settings(256.0), room: None }.into_sound();
        let info = MockInfoBuilder::new().build();
        assert!(streams.settle());
        streams.hold(true);
        assert_eq!(render(&mut *streamed, BUFFER, &info), render(&mut *whole, BUFFER, &info));
        assert!(render(&mut *streamed, BUFFER, &info).iter().all(|&frame| frame == Frame::ZERO));
        assert_eq!(streams.stats().underruns, 1);
        streams.hold(false);
        assert!(streams.settle());
        assert_eq!(render(&mut *streamed, BUFFER, &info), render(&mut *whole, BUFFER, &info));
    }

    /// M6 U8a: a streamed voice plays a whole one's samples round a loop region that starts part way into its
    /// sound, the worker decoding the file from its start again at each seam, from a start before the region,
    /// inside it and past its end (which goes round into it), at a pitch that steps over frames, and at one that
    /// steps three and more (M6 U12b), where the frame before the playhead's comes from the ring itself.
    #[test]
    fn a_stream_loops_a_region_part_way_in_as_a_whole_voice_does() {
        let sound = cooked("third_party/kenney_impact_sounds/Audio/impactBell_heavy_001.ogg");
        let frames = sound.frames as usize;
        let region = LoopRegion { start: frames / 3, end: frames * 2 / 3 };
        let cases =
            [(0, 1.0), (frames / 2, 1.3), (frames / 3 + 7, 0.7), (region.end + 5, 1.0), (frames / 2, 3.5)];
        assert_eq!(region.enter(region.end + 5), region.start + 5);
        streams_as_whole(&sound, region, &cases, frames * 3 / 2_048);
    }

    /// M6 U8a: a region whose lead-in is more than a pass decodes ([`crate::SEEK_FRAMES`]) takes passes back to back
    /// at each seam, and plays the whole sound's samples with no underrun when the worker has the time.
    #[test]
    fn a_seam_that_takes_more_than_one_pass_plays_the_whole_sounds_samples() {
        let sound = cooked("audio/generated/music/lantern_pulse.ogg");
        let frames = sound.frames as usize;
        let region = LoopRegion { start: frames * 5 / 8, end: frames * 3 / 4 };
        assert!(region.start > crate::SEEK_FRAMES, "a lead-in of {} frames", region.start);
        // A second of the region at 24 kHz, two of the mix's: about three and a half times round.
        let blocks = (region.end - region.start) * 2 * 7 / 2 / 2_048;
        streams_as_whole(&sound, region, &[(region.start + 7, 1.0), (region.end + 5, 1.3)], blocks);
    }

    /// M6 U8a: a streamed voice on a clock (a score's stem) keeps time through an underrun: silence while its ring
    /// is empty, counted, and then the whole voice's very samples where the whole voice is, the frames it passed
    /// dropped from its ring as they came.
    #[test]
    fn a_stream_on_a_clock_keeps_time_through_an_underrun() {
        use crate::stream::Streams;

        let sound = cooked("third_party/kenney_impact_sounds/Audio/impactBell_heavy_001.ogg");
        let storage = Arc::new(SoundStorage::new(&sound.decode().unwrap()));
        let frames = storage.frames();
        let region = LoopRegion { start: 0, end: frames };
        let mut ticking = MockInfoBuilder::new();
        let clock = ticking.add_clock(true, 0, 0.0);
        let info = ticking.build();
        let start = Start::OnClock(ClockTime { clock, ticks: 0, fraction: 0.0 });
        let settings =
            VoiceSettings { start, looped: Some(region), ..VoiceSettings::once(VoiceParams::NEUTRAL, false) };
        let (mut whole, _) = play(&storage, settings);
        let streams = Streams::start(None);
        let stream = streams.open(&sound, 0, Some(region)).expect("a free ring");
        let source = Source::Streamed { stream, sample_rate: sound.sample_rate, frames };
        let Ok((mut streamed, _)) = Voice { source, settings, room: None }.into_sound();
        let mut both = |settle: bool| {
            assert!(!settle || streams.settle());
            (render(&mut *whole, 2_048, &info), render(&mut *streamed, 2_048, &info))
        };
        for _ in 0..2 {
            let (expected, heard) = both(true);
            assert!(heard == expected);
        }
        // A little more than its ring holds, so what it owes fits in one refill.
        streams.hold(true);
        let mut silent = 0;
        for _ in 0..5 {
            let (_, heard) = both(false);
            silent += heard.iter().filter(|frame| **frame == Frame::ZERO).count();
        }
        assert!(silent >= 4 * BUFFER, "{silent} frames of silence");
        streams.hold(false);
        for block in 0..8 {
            let (expected, heard) = both(true);
            assert!(heard == expected, "on time again: block {block} differs");
        }
        let stats = streams.stats();
        assert!(stats.underruns > 0 && stats.skipped > 0, "{stats:?}");
    }

    #[test]
    fn the_opening_ramp_reaches_dry_before_bypass_at_high_rates() {
        let rate = 192_000;
        let samples = (0..2048).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect();
        let storage = Arc::new(SoundStorage::new(&DecodedSound { sample_rate: rate, channels: 1, samples }));
        let closed = VoiceParams { low_pass_hz: 1_000., ..VoiceParams::NEUTRAL };
        let (mut sound, mut handle) = play(&storage, VoiceSettings::once(closed, false));
        let info = MockInfoBuilder::new().build();
        let dt = 1. / f64::from(rate);
        let mut process = || {
            let mut block = [Frame::ZERO; BUFFER];
            sound.on_start_processing();
            sound.process(&mut block, dt, &info);
            block
        };
        process();
        handle.set(VoiceParams::NEUTRAL, Tween { duration: Duration::ZERO, ..Tween::default() });
        let ramp = process();
        assert!(ramp[0].left.abs() < 0.05);
        assert!(ramp[BUFFER / 2].left.abs() < 0.3);
        assert!((ramp[BUFFER - 1].left.abs() - 0.5).abs() < 1e-4);
        assert!(process().iter().all(|frame| frame.left.abs() == as_heard(0.5)));
    }
}
