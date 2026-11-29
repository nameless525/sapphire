//! Streamed sounds (M6 U8a): a sound played from its cooked file as it plays, never decoded whole.
//!
//! A sound added to be streamed stays the cooked Ogg Vorbis file the asset server read, shared. Each voice of it
//! opens a **stream**: one [`Ring`] of a pool of [`MAX_STREAMS`], made once with the first streamed sound, which
//! **one audio-IO worker** (a thread of this crate's, `sapphire-audio-io`) keeps filled by decoding the file a
//! packet at a time ([`VorbisPackets`], the decoder a whole load uses), and the voice reads in the audio thread.
//! kira's own streaming starts a thread a stream; here every stream shares the one.
//!
//! The worker writes each stream's frames in the order they play: from its start frame to the sound's end, or for
//! a loop to the region's end and then round from the region's start, again and again, with no gap at the seam.
//! At each seam it decodes the file again from its start, dropping what comes before the region's (Vorbis can't
//! be entered part way sample-exactly), as it does for a start part way in. Samples go
//! in as a whole voice holds them, on the 16-bit grid where they fit, so a streamed sound plays what it would
//! whole, sample for sample.
//!
//! **Its ring's size** is [`RING_SAMPLES`] samples a stream, 64 KiB: 8,192 stereo frames (171 ms at 48 kHz) or
//! 16,384 mono, a quarter of the 256 KiB kira's streams take. The worker wakes every [`STREAM_WAKE`] on a timer, and at
//! once when a stream opens; it never spins, and the audio thread never wakes it. Each pass tops every ring up to
//! full, so the worker can be 150 ms late before a stereo ring runs dry. A pass runs in two halves: it tops up
//! every ring first, then decodes at most [`SEEK_FRAMES`] frames a stream to reach a start part way in or a loop's
//! start, and goes round again at once while one is still on its way, so no other stream waits on it.
//!
//! **A worker that dies** (a panic in a decode or in its start hook, where a build unwinds) marks every stream
//! broken as it goes, so each voice ends and gives its ring back, and refuses every stream after, as a full pool
//! does.
//!
//! **Its thread's class:** this crate names no platform, so the app hands it a start hook
//! ([`KiraBackend::set_stream_start`](crate::KiraBackend::set_stream_start)), run first on the worker, which
//! sets its class through `sapphire_platform`, as the job system's pools take theirs.
//!
//! The audio thread allocates nothing for a stream: the rings are made with the pool, a stream's voice is made on
//! the calling thread, and the worker does every decode, and every allocation lewton makes for one: about 1,900
//! allocations and 3.2 MiB a second of a 44.1 kHz stereo stream (each packet's working buffers and samples), and
//! 7,500 and 700 KiB to read a file's headers, at each open and each time round a loop (`tests/allocations.rs`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle, Thread};
use std::time::Duration;

use sapphire_assets::sound::{Sound, SoundError, VorbisPackets};
use sapphire_time::Stopwatch;

use crate::LOG_TARGET;
use crate::ring::{Readable, Ring};
use crate::voice_sound::{LoopRegion, as_heard};

/// The most streams open at once (M6 U8a): the pool's rings, each a voice playing a streamed sound. Two scores'
/// stems (one fading out as the next comes in, [`MAX_STEMS`](sapphire_assets::score::MAX_STEMS) each) and eight
/// voice lines. One more is refused as a full mixer is, and waits virtual if its cue lets it.
pub const MAX_STREAMS: usize = 2 * sapphire_assets::score::MAX_STEMS + 8;

/// Each ring's samples: 64 KiB of `f32`s, 8,192 stereo frames (171 ms at 48 kHz) or 16,384 mono, a quarter of the
/// 256 KiB kira's own streams take. The audio-IO worker tops every ring up each [`STREAM_WAKE`], so it can be 150 ms
/// late before a stereo ring runs dry.
pub const RING_SAMPLES: usize = 16_384;

/// How long the worker sleeps between passes, unless a stream opens.
pub const STREAM_WAKE: Duration = Duration::from_millis(20);

/// The most frames a pass decodes and drops for one stream on its way to where it plays from: two seconds at
/// 48 kHz, about 7 ms on an Apple M5 core by `tests/costs.rs`' rate (decoding at about 1/300 of real time).
///
/// **The bound it sets:** at a loop's seam the decoder starts again from the file's start and drops the lead-in
/// before the region, while the voice plays what its ring holds, 171 ms of stereo at 48 kHz. A lead-in the worker
/// can't decode in that time underruns at every seam: about 50 s of audio on an unloaded M5 core, and perhaps a
/// fifth of that on a phone's efficiency core. A region shorter than about a second also reads the file's headers
/// again each time round. Such a sound is held whole, not streamed.
pub const SEEK_FRAMES: usize = 96_000;

/// How long [`Streams::settle`] waits for the worker at most.
const SETTLE_LIMIT: Duration = Duration::from_secs(10);

/// What the streams have done (M6 U8a, rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    /// Streams open now: voices playing a streamed sound, each holding a ring until it ends.
    pub open: u32,
    /// The rings there are: [`MAX_STREAMS`] once a streamed sound has been added, and none before.
    pub rings: u32,
    /// Buffers a streamed voice played silence for, its ring holding too little, all told: never one waiting for
    /// its first frames.
    pub underruns: u64,
    /// Frames a voice on a clock passed over in its underruns and dropped from its ring once they came, keeping
    /// time, all told.
    pub skipped: u64,
    /// The streamed sounds' cooked Ogg Vorbis bytes the backend holds, shared with whoever gave them: compressed
    /// audio, so not in [`AudioStats::decoded_bytes`](crate::AudioStats::decoded_bytes).
    pub encoded_bytes: u64,
    /// The bytes the rings take, all of them, open or not: counted in
    /// [`AudioStats::decoded_bytes`](crate::AudioStats::decoded_bytes) too, as the decoded audio the mixer holds.
    pub ring_bytes: u64,
    /// Nanoseconds the worker has spent filling rings, decoding included, all told: its passes' work, not its
    /// waking and parking.
    pub decode_nanos: u64,
    /// Nanoseconds of audio it has written into rings, all told.
    pub audio_nanos: u64,
}

impl StreamStats {
    /// The share of real time the worker takes: its passes' time over the audio it wrote, since it started. Not
    /// kira's idle half a percent a stream, which is mostly a thread's waking and parking; the thread's own CPU
    /// time in a run at a device's pace is what compares.
    #[must_use]
    pub fn decode_load(&self) -> f32 {
        if self.audio_nanos == 0 { 0.0 } else { (self.decode_nanos as f64 / self.audio_nanos as f64) as f32 }
    }
}

/// A ring's place in its life, in [`Slot::lease`]'s low bits: its generation, one an opening, is the rest.
const FREE: u64 = 0;
const OPEN: u64 = 1;
const RELEASED: u64 = 2;
const PHASE: u64 = 3;

/// What a stream is asked to play, handed to the worker with its ring.
struct Request {
    sound: Arc<Sound>,
    from: usize,
    looped: Option<LoopRegion>,
}

/// One ring of the pool, and what its stream says to either side.
pub(crate) struct Slot {
    ring: Ring,
    /// `generation << 2 | phase`. The calling thread opens a free ring; its voice releases it, once, by its own
    /// generation, so a late release from a voice before can't touch the next; the worker frees a released one.
    lease: AtomicU64,
    request: Mutex<Option<Request>>,
    /// The worker has written the stream's last frame: what the ring holds is all there is to come.
    complete: AtomicBool,
    /// The stream can't be decoded on: the voice ends.
    broken: AtomicBool,
    underruns: AtomicU64,
    skipped: AtomicU64,
}

/// What the calling thread, the worker and every voice share.
struct Pool {
    slots: Box<[Arc<Slot>]>,
    held: AtomicBool,
    quit: AtomicBool,
    /// The worker has stopped, by a panic or by quitting: every stream is broken, and none opens.
    dead: AtomicBool,
    decode_nanos: AtomicU64,
    audio_nanos: AtomicU64,
    /// [`Streams::settle`]'s asks, all told, and the last ask a pass begun after it answered by leaving every open
    /// ring full or complete.
    asked: AtomicU64,
    settled: Mutex<u64>,
    settling: Condvar,
}

/// The pool and its worker, made with the first streamed sound and ended with the backend.
pub(crate) struct Streams {
    pool: Arc<Pool>,
    worker: Option<(JoinHandle<()>, Thread)>,
}

impl Streams {
    /// Makes the pool's rings and starts the worker, running `start` on it first.
    pub(crate) fn start(start: Option<fn()>) -> Self {
        let slots = (0..MAX_STREAMS)
            .map(|_| {
                Arc::new(Slot {
                    ring: Ring::new(RING_SAMPLES),
                    lease: AtomicU64::new(FREE),
                    request: Mutex::new(None),
                    complete: AtomicBool::new(false),
                    broken: AtomicBool::new(false),
                    underruns: AtomicU64::new(0),
                    skipped: AtomicU64::new(0),
                })
            })
            .collect();
        let pool = Arc::new(Pool {
            slots,
            held: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            dead: AtomicBool::new(false),
            decode_nanos: AtomicU64::new(0),
            audio_nanos: AtomicU64::new(0),
            asked: AtomicU64::new(0),
            settled: Mutex::new(0),
            settling: Condvar::new(),
        });
        let worker = {
            let pool = Arc::clone(&pool);
            thread::Builder::new().name("sapphire-audio-io".to_owned()).spawn(move || {
                // First, so a panic in the hook ends the streams too.
                let _ending = Ending(Arc::clone(&pool));
                if let Some(start) = start {
                    start();
                }
                Worker::new(pool).run();
            })
        };
        let worker = match worker {
            Ok(handle) => {
                let thread = handle.thread().clone();
                Some((handle, thread))
            }
            Err(error) => {
                // Every stream is refused, as a full mixer is; the app plays on without them.
                tracing::error!(target: LOG_TARGET, %error, "can't start the audio-IO worker: no sound streams");
                None
            }
        };
        Self { pool, worker }
    }

    /// Opens a stream of `sound` from frame `from`, looping `looped`, on a free ring: none if every ring is open
    /// (or there's no worker, or it died). The worker starts filling it at once. Allocates nothing.
    pub(crate) fn open(&self, sound: &Arc<Sound>, from: usize, looped: Option<LoopRegion>) -> Option<Stream> {
        let (_, worker) = self.worker.as_ref()?;
        if self.pool.dead.load(Ordering::Acquire) {
            return None;
        }
        let Some(slot) =
            self.pool.slots.iter().find(|slot| slot.lease.load(Ordering::Acquire) & PHASE == FREE)
        else {
            // A ring given back but not yet freed is the worker's to free: now, not at its next wake.
            worker.unpark();
            return None;
        };
        let generation = (slot.lease.load(Ordering::Relaxed) >> 2) + 1;
        slot.ring.reset(sound.channels as usize);
        slot.complete.store(false, Ordering::Relaxed);
        slot.broken.store(false, Ordering::Relaxed);
        *slot.request.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(Request { sound: Arc::clone(sound), from, looped });
        slot.lease.store(generation << 2 | OPEN, Ordering::Release);
        worker.unpark();
        Some(Stream { slot: Arc::clone(slot), generation })
    }

    pub(crate) fn stats(&self) -> StreamStats {
        let slots = &self.pool.slots;
        StreamStats {
            open: slots.iter().filter(|slot| slot.lease.load(Ordering::Relaxed) & PHASE == OPEN).count()
                as u32,
            rings: slots.len() as u32,
            underruns: slots.iter().map(|slot| slot.underruns.load(Ordering::Relaxed)).sum(),
            skipped: slots.iter().map(|slot| slot.skipped.load(Ordering::Relaxed)).sum(),
            encoded_bytes: 0,
            ring_bytes: slots.iter().map(|slot| slot.ring.bytes()).sum(),
            decode_nanos: self.pool.decode_nanos.load(Ordering::Relaxed),
            audio_nanos: self.pool.audio_nanos.load(Ordering::Relaxed),
        }
    }

    /// Holds the worker where it is, filling nothing, or lets it go on: a test's way to starve a stream.
    pub(crate) fn hold(&self, held: bool) {
        self.pool.held.store(held, Ordering::Release);
        if let Some((_, worker)) = &self.worker {
            worker.unpark();
        }
    }

    /// Wakes the worker and waits until a pass begun after this call has left every open ring full or complete:
    /// whether one has, in [`SETTLE_LIMIT`], with the worker not held. An offline render calls it between blocks
    /// shorter than a ring, for the worker's time a real device gives it. False at once if the worker died.
    pub(crate) fn settle(&self) -> bool {
        let Some((_, worker)) = &self.worker else { return false };
        let pool = &self.pool;
        if pool.held.load(Ordering::Acquire) {
            return false;
        }
        // A pass that reads this ask began after it.
        let ask = pool.asked.fetch_add(1, Ordering::AcqRel) + 1;
        worker.unpark();
        let settled = pool.settled.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // `dead` is set before the dying worker takes this lock to wake every waiter, so it's seen here.
        let dead = || pool.dead.load(Ordering::Acquire);
        let (settled, _) = pool
            .settling
            .wait_timeout_while(settled, SETTLE_LIMIT, |settled| *settled < ask && !dead())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *settled >= ask && !dead()
    }
}

impl Drop for Streams {
    fn drop(&mut self) {
        self.pool.quit.store(true, Ordering::Release);
        if let Some((handle, thread)) = self.worker.take() {
            thread.unpark();
            let _ = handle.join();
        }
    }
}

/// The voice's half of a stream: it reads the ring, and gives it back when it ends or is dropped.
pub(crate) struct Stream {
    slot: Arc<Slot>,
    generation: u64,
}

impl Stream {
    /// What the ring holds for the voice now.
    pub(crate) fn readable(&self) -> Readable<'_> {
        self.slot.ring.readable()
    }

    /// The voice is done with `frames` more frames.
    pub(crate) fn consume(&self, frames: usize) {
        self.slot.ring.consume(frames);
    }

    /// The most frames the ring holds.
    pub(crate) fn capacity(&self) -> usize {
        self.slot.ring.capacity()
    }

    /// Whether the ring holds the stream's last frame: asked before [`Self::readable`], what that then gives is
    /// all there is.
    pub(crate) fn complete(&self) -> bool {
        self.slot.complete.load(Ordering::Acquire)
    }

    /// Whether the stream can't go on.
    pub(crate) fn broken(&self) -> bool {
        self.slot.broken.load(Ordering::Relaxed)
    }

    /// Counts a buffer played as silence for want of frames.
    pub(crate) fn underrun(&self) {
        self.slot.underruns.fetch_add(1, Ordering::Relaxed);
    }

    /// Drops `frames` the voice passed over in an underrun, which have come since: they're done with.
    pub(crate) fn skip(&self, frames: usize) {
        self.slot.ring.consume(frames);
        self.slot.skipped.fetch_add(frames as u64, Ordering::Relaxed);
    }

    /// Which opening of its ring this is, from 1: a ring taken again counts on.
    #[cfg(test)]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Gives the ring back, once: the voice reads it no more.
    pub(crate) fn release(&self) {
        let open = self.generation << 2 | OPEN;
        let _ = self.slot.lease.compare_exchange(
            open,
            self.generation << 2 | RELEASED,
            Ordering::AcqRel,
            Ordering::Relaxed,
        );
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.release();
    }
}

/// The cooked file's bytes, shared with the sound rather than copied.
#[derive(Clone)]
struct Encoded(Arc<Sound>);

impl AsRef<[u8]> for Encoded {
    fn as_ref(&self) -> &[u8] {
        &self.0.vorbis
    }
}

/// A sound's frames in order, a packet at a time, from its start.
struct Decoder {
    packets: VorbisPackets<Encoded>,
    sound: Arc<Sound>,
    channels: usize,
    /// The packet being read, and how many of its samples have been.
    packet: Vec<f32>,
    used: usize,
    /// The frame of the sound its next frame is.
    position: usize,
}

impl Decoder {
    fn new(sound: &Arc<Sound>) -> Self {
        Self {
            packets: VorbisPackets::new(Encoded(Arc::clone(sound))),
            sound: Arc::clone(sound),
            channels: sound.channels.clamp(1, 2) as usize,
            packet: Vec::new(),
            used: 0,
            position: 0,
        }
    }

    /// Whether there's a sample to read, decoding the next packet if the last is used up: none at the end.
    fn more(&mut self) -> Result<bool, SoundError> {
        while self.used == self.packet.len() {
            let Some(packet) = self.packets.next_packet()? else { return Ok(false) };
            if let Some((sample_rate, channels)) = self.packets.format()
                && (sample_rate, channels) != (self.sound.sample_rate, self.sound.channels)
            {
                return Err(SoundError::Decode(format!(
                    "the stream is {channels} channels at {sample_rate} Hz, and the cooked sound says {} at {} Hz",
                    self.sound.channels, self.sound.sample_rate
                )));
            }
            self.packet = packet;
            self.used = 0;
        }
        Ok(true)
    }

    /// Passes over up to `frames` frames unread: how many it passed, fewer only at the end.
    fn skip(&mut self, frames: usize) -> Result<usize, SoundError> {
        let mut left = frames;
        while left > 0 && self.more()? {
            let take = ((self.packet.len() - self.used) / self.channels).min(left);
            self.used += take * self.channels;
            self.position += take;
            left -= take;
        }
        Ok(frames - left)
    }

    /// Reads frames into `out`, as a whole voice holds their samples: how many, fewer only at the end.
    fn read(&mut self, out: &mut [f32]) -> Result<usize, SoundError> {
        let mut filled = 0;
        while filled < out.len() && self.more()? {
            let take = (self.packet.len() - self.used).min(out.len() - filled);
            for (out, &sample) in out[filled..filled + take].iter_mut().zip(&self.packet[self.used..]) {
                *out = as_heard(sample);
            }
            self.used += take;
            filled += take;
        }
        let frames = filled / self.channels;
        self.position += frames;
        Ok(frames)
    }
}

/// A stream the worker fills.
struct Filling {
    generation: u64,
    decoder: Decoder,
    /// The sound's frame it writes next, in the order they play.
    next: usize,
    looped: Option<LoopRegion>,
    /// Where it ends, or where its loop goes round.
    end: usize,
}

impl Filling {
    fn new(generation: u64, request: Request) -> Self {
        let frames = request.sound.frames as usize;
        let end = request.looped.map_or(frames, |region| region.end);
        Self {
            generation,
            decoder: Decoder::new(&request.sound),
            // Where its voice's playhead starts: inside the region, from at or past its end.
            next: request.looped.map_or(request.from, |region| region.enter(request.from)),
            looped: request.looped,
            end,
        }
    }

    /// Tops `slot`'s ring up through `scratch`, decoding at most `seek` frames to reach where it plays from:
    /// whether it's still on its way there, and the frames it wrote.
    fn fill(
        &mut self,
        slot: &Slot,
        scratch: &mut [f32],
        mut seek: usize,
    ) -> Result<(bool, usize), SoundError> {
        let channels = self.decoder.channels;
        let mut wrote = 0;
        loop {
            if self.next >= self.end {
                let Some(region) = self.looped else {
                    slot.complete.store(true, Ordering::Release);
                    return Ok((false, wrote));
                };
                // The seam: round again from the region's start, decoded from the file's start.
                if self.decoder.position != region.start {
                    self.decoder = Decoder::new(&self.decoder.sound);
                }
                self.next = region.start;
            }
            if self.decoder.position < self.next {
                let skipped = self.decoder.skip((self.next - self.decoder.position).min(seek))?;
                seek -= skipped;
                if self.decoder.position < self.next {
                    if skipped == 0 && seek > 0 {
                        return Err(SoundError::Decode("the stream ends before where it plays from".into()));
                    }
                    return Ok((true, wrote));
                }
            }
            let free = slot.ring.free();
            if free == 0 {
                return Ok((false, wrote));
            }
            let frames = free.min(self.end - self.next).min(scratch.len() / channels);
            let read = self.decoder.read(&mut scratch[..frames * channels])?;
            if read == 0 {
                return Err(SoundError::Decode("the stream is shorter than its cooked length".into()));
            }
            slot.ring.push(&scratch[..read * channels]);
            self.next += read;
            wrote += read;
        }
    }
}

/// The audio-IO worker: every open ring's decoding, round and round.
struct Worker {
    pool: Arc<Pool>,
    filling: Vec<Option<Filling>>,
    scratch: Vec<f32>,
}

impl Worker {
    fn new(pool: Arc<Pool>) -> Self {
        let filling = std::iter::repeat_with(|| None).take(pool.slots.len()).collect();
        Self { pool, filling, scratch: vec![0.0; RING_SAMPLES] }
    }

    fn run(mut self) {
        while !self.pool.quit.load(Ordering::Acquire) {
            if self.pool.held.load(Ordering::Acquire) {
                thread::park_timeout(STREAM_WAKE);
                continue;
            }
            let asked = self.pool.asked.load(Ordering::Acquire);
            let stopwatch = Stopwatch::start();
            let on_the_way = self.pass();
            let took = stopwatch.elapsed().as_nanos() as u64;
            self.pool.decode_nanos.fetch_add(took, Ordering::Relaxed);
            if !on_the_way {
                let mut settled = self.pool.settled.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                *settled = asked.max(*settled);
                drop(settled);
                self.pool.settling.notify_all();
                thread::park_timeout(STREAM_WAKE);
            }
        }
    }

    /// One pass over the rings: frees the released, takes up the opened and tops up every ring, and only then
    /// decodes on toward where each stream on its way plays from. Whether one is still on its way.
    fn pass(&mut self) -> bool {
        let Self { pool, filling, scratch } = self;
        let mut seeking = [false; MAX_STREAMS];
        for ((slot, filling), seeking) in pool.slots.iter().zip(filling.iter_mut()).zip(&mut seeking) {
            let lease = slot.lease.load(Ordering::Acquire);
            let generation = lease >> 2;
            match lease & PHASE {
                OPEN => {}
                RELEASED => {
                    *filling = None;
                    slot.lease.store(generation << 2 | FREE, Ordering::Release);
                    continue;
                }
                _ => {
                    *filling = None;
                    continue;
                }
            }
            if filling.as_ref().is_none_or(|filling| filling.generation != generation) {
                let request = slot.request.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                *filling = request.map(|request| Filling::new(generation, request));
            }
            if let Some(stream) = filling {
                // Every ring topped up first, decoding nothing to reach a start.
                *seeking = top_up(pool, slot, stream, scratch, 0);
            }
        }
        let mut on_the_way = false;
        for ((slot, filling), seeking) in pool.slots.iter().zip(filling.iter_mut()).zip(seeking) {
            if let (true, Some(stream)) = (seeking, filling) {
                on_the_way |= top_up(pool, slot, stream, scratch, SEEK_FRAMES);
            }
        }
        on_the_way
    }
}

/// Fills `stream`'s ring through `scratch`, decoding at most `seek` frames to reach where it plays from: whether
/// it's still on its way there. A stream that can't be decoded on is broken, and its voice ends.
fn top_up(pool: &Pool, slot: &Slot, stream: &mut Filling, scratch: &mut [f32], seek: usize) -> bool {
    if slot.broken.load(Ordering::Relaxed) {
        return false;
    }
    match stream.fill(slot, scratch, seek) {
        Ok((still, wrote)) => {
            let rate = u64::from(stream.decoder.sound.sample_rate.max(1));
            pool.audio_nanos.fetch_add(wrote as u64 * 1_000_000_000 / rate, Ordering::Relaxed);
            still
        }
        Err(error) => {
            tracing::error!(target: LOG_TARGET, %error, "a streamed sound can't be decoded on: it ends");
            slot.broken.store(true, Ordering::Relaxed);
            false
        }
    }
}

/// Ends every stream as the worker's thread ends, by a panic as much as by quitting: each voice sees its stream
/// broken and ends, no stream opens after, and a wait to settle returns.
struct Ending(Arc<Pool>);

impl Drop for Ending {
    fn drop(&mut self) {
        let pool = &self.0;
        if thread::panicking() {
            tracing::error!(target: LOG_TARGET, "the audio-IO worker panicked: every stream ends, and none opens");
        }
        pool.dead.store(true, Ordering::Release);
        for slot in &pool.slots {
            slot.broken.store(true, Ordering::Relaxed);
        }
        // Taken so a settle between its check and its wait can't miss the wake.
        drop(pool.settled.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        pool.settling.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static FAIL: AtomicBool = AtomicBool::new(false);

    /// A start hook that panics once told to, as a worker might in a decode.
    fn failing_start() {
        while !FAIL.load(Ordering::Acquire) {
            thread::yield_now();
        }
        panic!("a start hook that fails, on purpose");
    }

    fn bell() -> Arc<Sound> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../content/third_party/kenney_impact_sounds/Audio/impactBell_heavy_001.ogg");
        Arc::new(Sound::from_vorbis(std::fs::read(path).unwrap()).unwrap())
    }

    /// A worker that dies breaks every open stream, so its voice ends; opens no more; and a wait to settle
    /// returns at once.
    #[test]
    fn a_dead_worker_ends_every_stream_and_opens_none() {
        let streams = Streams::start(Some(failing_start));
        let sound = bell();
        let stream = streams.open(&sound, 0, None).expect("a ring, the worker not yet dead");
        assert!(!stream.broken());
        FAIL.store(true, Ordering::Release);
        let waited = Stopwatch::start();
        assert!(!streams.settle(), "a dead worker settles nothing");
        assert!(waited.elapsed() < SETTLE_LIMIT, "and says so before the limit");
        assert!(stream.broken(), "its stream ends");
        assert!(streams.open(&sound, 0, None).is_none(), "and none opens after");
    }
}
