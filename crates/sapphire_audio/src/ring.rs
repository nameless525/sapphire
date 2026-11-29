//! [`Ring`]: one stream's samples on their way from the audio-IO worker to the voice that plays them (M6 U8a), a
//! single-producer, single-consumer ring.
//!
//! It is written here rather than taking kira's own `rtrb` as a direct dependency (M6's plan builds audio on kira,
//! lewton and vorbis_rs alone), and it has no `unsafe`: each sample is an [`AtomicU32`] holding an `f32`'s bits,
//! read and written with relaxed loads and stores, which compile to plain ones, so the ring can't race however it
//! is used. Its order comes from two counters, each written by one side only: the producer publishes what it
//! wrote with a release store of `written`, which the consumer reads with an acquire load before it reads those
//! samples; and the consumer gives room back with a release store of `read`, which the producer reads with an
//! acquire load before it writes over them. Both count frames from the ring's start and never wrap in practice (a
//! `usize` of frames is millions of years of audio), so full and empty are never confused.
//!
//! The producer is whoever was handed the stream's decoding (the worker), and the consumer its voice: the ring
//! itself doesn't enforce one of each, and two producers would get each other's samples wrong, never unsafe ones.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use kira::Frame;

/// A single-producer, single-consumer ring of frames of one or two channels. See the [module docs](self).
pub(crate) struct Ring {
    samples: Box<[AtomicU32]>,
    /// Channels of the stream it carries now: 1 or 2.
    channels: AtomicUsize,
    /// Frames the producer has written, all told. Only the producer stores it.
    written: AtomicUsize,
    /// Frames the consumer has finished with, all told. Only the consumer stores it.
    read: AtomicUsize,
}

impl Ring {
    /// A ring of `samples` samples, a power of two: that many mono frames, or half as many stereo.
    pub(crate) fn new(samples: usize) -> Self {
        assert!(samples.is_power_of_two(), "a ring's samples are a power of two");
        Self {
            samples: std::iter::repeat_with(|| AtomicU32::new(0)).take(samples).collect(),
            channels: AtomicUsize::new(1),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
        }
    }

    /// The bytes its samples take.
    pub(crate) fn bytes(&self) -> u64 {
        size_of_val::<[AtomicU32]>(&self.samples) as u64
    }

    /// Empties it for a stream of `channels`, which must have no producer or consumer while it's done: before
    /// either is handed it.
    pub(crate) fn reset(&self, channels: usize) {
        self.channels.store(channels.clamp(1, 2), Ordering::Relaxed);
        self.written.store(0, Ordering::Relaxed);
        self.read.store(0, Ordering::Relaxed);
    }

    /// Whether anything has been written since its reset: its stream's first frames are in.
    pub(crate) fn started(&self) -> bool {
        self.written.load(Ordering::Acquire) > 0
    }

    /// Its stream's channels.
    pub(crate) fn channels(&self) -> usize {
        self.channels.load(Ordering::Relaxed)
    }

    /// How many frames it holds at most.
    pub(crate) fn capacity(&self) -> usize {
        self.samples.len() / self.channels()
    }

    /// The producer's: frames it may write now.
    pub(crate) fn free(&self) -> usize {
        let written = self.written.load(Ordering::Relaxed);
        self.capacity() - (written - self.read.load(Ordering::Acquire))
    }

    /// The producer's: writes `samples`, interleaved in the ring's channels, after what it wrote last; at most
    /// [`Self::free`]'s frames of them, and how many frames that was.
    pub(crate) fn push(&self, samples: &[f32]) -> usize {
        let channels = self.channels();
        let frames = (samples.len() / channels).min(self.free());
        let written = self.written.load(Ordering::Relaxed);
        let mask = self.samples.len() - 1;
        let start = written * channels;
        for (n, sample) in samples[..frames * channels].iter().enumerate() {
            self.samples[(start + n) & mask].store(sample.to_bits(), Ordering::Relaxed);
        }
        self.written.store(written + frames, Ordering::Release);
        frames
    }

    /// The consumer's: what it may read now, from the first frame it hasn't finished with.
    pub(crate) fn readable(&self) -> Readable<'_> {
        let read = self.read.load(Ordering::Relaxed);
        let available = self.written.load(Ordering::Acquire) - read;
        Readable { ring: self, read, available, channels: self.channels() }
    }

    /// The consumer's: finishes with `frames` more frames, which the producer may then write over.
    pub(crate) fn consume(&self, frames: usize) {
        let read = self.read.load(Ordering::Relaxed);
        let frames = frames.min(self.written.load(Ordering::Acquire) - read);
        self.read.store(read + frames, Ordering::Release);
    }
}

/// What the consumer may read of a [`Ring`], as it stood when asked: more may arrive, none goes.
#[derive(Clone, Copy)]
pub(crate) struct Readable<'a> {
    ring: &'a Ring,
    read: usize,
    available: usize,
    channels: usize,
}

impl Readable<'_> {
    /// Frames there are to read.
    pub(crate) fn len(self) -> usize {
        self.available
    }

    /// The same place with nothing to read: silence at every offset.
    pub(crate) fn nothing(self) -> Self {
        Self { available: 0, ..self }
    }

    /// The frame `offset` frames on from the first unread one: silence past what there is.
    #[inline(always)]
    pub(crate) fn at(self, offset: usize) -> Frame {
        if offset >= self.available {
            return Frame::ZERO;
        }
        let mask = self.ring.samples.len() - 1;
        let sample = |n: usize| f32::from_bits(self.ring.samples[n & mask].load(Ordering::Relaxed));
        let first = (self.read + offset) * self.channels;
        if self.channels == 2 {
            Frame::new(sample(first), sample(first + 1))
        } else {
            Frame::from_mono(sample(first))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::*;

    #[test]
    fn it_holds_what_fits_and_gives_back_room_as_it_is_read() {
        let ring = Ring::new(8);
        ring.reset(2);
        assert_eq!((ring.capacity(), ring.free(), ring.readable().len()), (4, 4, 0));
        let wrote = ring.push(&[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5]);
        assert_eq!((wrote, ring.free(), ring.readable().len()), (4, 0, 4), "four stereo frames, no more");
        let readable = ring.readable();
        assert_eq!(readable.at(1), Frame::new(1.0, 1.5));
        assert_eq!(readable.at(4), Frame::ZERO, "past what's there, silence");
        ring.consume(3);
        assert_eq!((ring.free(), ring.readable().len()), (3, 1));
        // Round the end of its samples and on.
        assert_eq!(ring.push(&[5.0, 5.5, 6.0, 6.5]), 2);
        let readable = ring.readable();
        assert_eq!((readable.at(0), readable.at(2)), (Frame::new(3.0, 3.5), Frame::new(6.0, 6.5)));
        ring.consume(10);
        assert_eq!(ring.readable().len(), 0, "a consumer can't finish with more than was written");

        ring.reset(1);
        assert_eq!(
            (ring.capacity(), ring.free(), ring.readable().len()),
            (8, 8, 0),
            "mono holds twice the frames"
        );
        ring.push(&[0.25]);
        assert_eq!(ring.readable().at(0), Frame::from_mono(0.25));
    }

    /// A producer thread and a consumer thread over millions of frames, every one checked: the consumer sees each
    /// frame the producer wrote, in order, whole (both channels from the same frame), never one written over, and
    /// never one twice. Their sizes differ and vary, so the counters meet at every place round the ring.
    #[test]
    fn a_producer_and_a_consumer_on_two_threads_agree_on_every_frame() {
        const FRAMES: usize = 4_000_000;
        let ring = Arc::new(Ring::new(1 << 10));
        ring.reset(2);
        let done = Arc::new(AtomicBool::new(false));
        // A frame's two samples are its number and its negative, exact in an f32 up to 2^24.
        let producer = {
            let ring = Arc::clone(&ring);
            std::thread::spawn(move || {
                let mut next = 0_usize;
                let mut batch = Vec::with_capacity(2 * 300);
                let mut size = 1_usize;
                while next < FRAMES {
                    size = size % 300 + 7;
                    batch.clear();
                    for frame in next..(next + size).min(FRAMES) {
                        batch.extend([frame as f32, -(frame as f32)]);
                    }
                    let wrote = ring.push(&batch);
                    next += wrote;
                    if wrote == 0 {
                        std::thread::yield_now();
                    }
                }
            })
        };
        let consumer = {
            let ring = Arc::clone(&ring);
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let mut expected = 0_usize;
                let mut take = 1_usize;
                while expected < FRAMES {
                    let readable = ring.readable();
                    take = take % 257 + 3;
                    let frames = readable.len().min(take);
                    for offset in 0..frames {
                        let frame = readable.at(offset);
                        assert_eq!(
                            frame,
                            Frame::new(expected as f32, -(expected as f32)),
                            "frame {expected} came back wrong"
                        );
                        expected += 1;
                    }
                    ring.consume(frames);
                    if frames == 0 {
                        std::thread::yield_now();
                    }
                }
                done.store(true, Ordering::Release);
            })
        };
        producer.join().expect("the producer");
        consumer.join().expect("the consumer, every frame right");
        assert!(done.load(Ordering::Acquire));
        assert_eq!(ring.readable().len(), 0, "nothing left, nothing extra");
    }
}
