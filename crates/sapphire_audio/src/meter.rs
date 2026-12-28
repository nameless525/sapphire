//! A bus's level meter (M6 U12b): an effect at the end of each bus's track that reads what the bus plays and writes
//! nothing back, so the mix's samples are what they were without it.
//!
//! It runs on the audio thread, block by block, allocating nothing: each block's highest sample, either channel, goes
//! into an atomic the reader empties ([`BusMeter::read`], the loudest sample since the last read; a read with no
//! block since keeps the last read's, so a reader quicker than the output's blocks doesn't see the peak drop to
//! nothing between them), and the block's
//! mean square, both channels together, into a running mean over [`METER_SECONDS`], stored after each block. Both are
//! `f32` bits in an `AtomicU32`: a non-negative float's bits order as the float does, so the highest is `fetch_max`.
//!
//! kira applies a track's volume after its effects, so the meter reads the bus before its fader: the system adds the
//! gain it last sent the bus to say what the bus plays out ([`BusLevel`](crate::BusLevel)). A paused track runs no
//! effects, and the system reads a paused bus as silent at once, though kira plays the bus out over its pause's fade;
//! the gain added is where the bus's tween is going, not where it is.
//!
//! It changes no sample: [`Effect::process`] hands the block to `measure`, which takes it shared (`&[Frame]`), and
//! the mixer's pinned levels (`slow_motion_is_v0_2_0s` and the rest) hold with the meters in.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use kira::Frame;
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;

/// How long the running mean square takes to go about two thirds of the way to a new level: a level meter's quick
/// ballistics, slow enough to read and quick enough to follow a snapshot's move.
pub const METER_SECONDS: f32 = 0.1;

/// What one bus's meter shares between the audio thread, which writes it, and the system, which reads it.
#[derive(Debug, Default)]
pub struct BusMeter {
    /// Peak bits plus one. Zero means no new block, one means a silent block.
    peak: AtomicU32,
    /// The running mean square, as `f32` bits.
    mean_square: AtomicU32,
    /// The last read's peak, as `f32` bits: what a read with no block since gives again.
    last_peak: AtomicU32,
}

/// What a [`BusMeter`] read: linear levels, before the bus's fader.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeterReading {
    /// The highest sample since the last read, either channel.
    pub peak: f32,
    /// The root of the running mean square of both channels: a full-scale sine reads 0.707.
    pub rms: f32,
}

impl BusMeter {
    /// What it has measured: the peak since the last read, which this empties (or, with no block since, the last
    /// read's again), and the running RMS. One reader takes the peak: the desk each time it draws, or a device's
    /// report each time it's asked.
    pub fn read(&self) -> MeterReading {
        let pending = self.peak.swap(0, Ordering::Relaxed);
        let peak = if pending == 0 {
            f32::from_bits(self.last_peak.load(Ordering::Relaxed))
        } else {
            let peak = pending - 1;
            self.last_peak.store(peak, Ordering::Relaxed);
            f32::from_bits(peak)
        };
        let mean_square = f32::from_bits(self.mean_square.load(Ordering::Relaxed));
        MeterReading { peak, rms: mean_square.max(0.0).sqrt() }
    }
}

/// The meter's effect. See the [module docs](self).
pub(crate) struct MeterEffect {
    meter: Arc<BusMeter>,
    /// The running mean square, as the audio thread keeps it.
    mean_square: f32,
    sample_rate: u32,
}

impl MeterEffect {
    pub(crate) fn new(meter: Arc<BusMeter>) -> Self {
        Self { meter, mean_square: 0.0, sample_rate: 48_000 }
    }

    /// Takes one block in: reads it, and changes none of it.
    fn measure(&mut self, input: &[Frame]) {
        if input.is_empty() {
            return;
        }
        let (mut peak, mut sum) = (0.0_f32, 0.0_f32);
        for frame in input {
            // One invalid channel must neither hide its neighbour nor leave a stale peak.
            let left = if frame.left.is_finite() { frame.left } else { 0. };
            let right = if frame.right.is_finite() { frame.right } else { 0. };
            peak = peak.max(left.abs()).max(right.abs());
            sum += left * left + right * right;
        }
        // A block of `n` frames moves the mean as `n` steps of a one-pole would.
        let steps = input.len() as f32 / (METER_SECONDS * self.sample_rate as f32).max(1.0);
        let share = 1.0 - (-steps).exp();
        let block = sum / (2 * input.len()) as f32;
        self.mean_square += (block - self.mean_square) * share;
        // Silence decays it toward subnormals; that far down it means nothing.
        if !self.mean_square.is_finite() || self.mean_square < 1e-20 {
            self.mean_square = 0.0;
        }
        self.meter.peak.fetch_max(peak.to_bits() + 1, Ordering::Relaxed);
        self.meter.mean_square.store(self.mean_square.to_bits(), Ordering::Relaxed);
    }
}

impl Effect for MeterEffect {
    fn init(&mut self, sample_rate: u32, _internal_buffer_size: usize) {
        self.sample_rate = sample_rate;
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.sample_rate = sample_rate;
    }

    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info<'_>) {
        self.measure(input);
    }
}

/// Builds a [`MeterEffect`] writing to `0`.
pub(crate) struct MeterBuilder(pub(crate) Arc<BusMeter>);

impl EffectBuilder for MeterBuilder {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(MeterEffect::new(self.0)), ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amplitude: f32, frames: usize) -> Vec<Frame> {
        (0..frames)
            .map(|at| {
                let value = amplitude * (at as f32 * 2.0 * std::f32::consts::PI * 997.0 / 48_000.0).sin();
                Frame { left: value, right: value }
            })
            .collect()
    }

    /// A steady sine reads its amplitude as its peak and its amplitude over √2 as its RMS, once the mean has settled;
    /// a read empties the peak, and silence lets the mean fall.
    #[test]
    fn a_sine_reads_its_peak_and_its_rms() {
        let meter = Arc::new(BusMeter::default());
        let mut effect = MeterEffect::new(Arc::clone(&meter));
        effect.init(48_000, 128);
        // A second at 48 kHz, ten of the mean's time constants.
        for block in sine(0.5, 48_000).chunks(128) {
            effect.measure(block);
        }
        let reading = meter.read();
        assert!((reading.peak - 0.5).abs() < 1e-3, "{reading:?}");
        assert!((reading.rms - 0.5 / 2_f32.sqrt()).abs() < 2e-3, "{reading:?}");
        assert_eq!(meter.read(), reading, "a read with no block since gives the last again");
        effect.measure(&[Frame::ZERO; 128]);
        assert_eq!(meter.read().peak, 0.0, "a read empties the peak");
        for block in vec![Frame::ZERO; 48_000].chunks(128) {
            effect.measure(block);
        }
        // Ten time constants of the mean square are five of its root: more than 40 dB down.
        assert!(meter.read().rms < 0.01 * 0.5 / 2_f32.sqrt(), "{:?}", meter.read());
    }

    #[test]
    fn invalid_channels_count_as_silence_inside_a_new_block() {
        let meter = Arc::new(BusMeter::default());
        let mut writer = MeterEffect::new(Arc::clone(&meter));
        writer.measure(&[Frame::new(0.5, f32::INFINITY)]);
        let first = meter.read();
        assert_eq!(first.peak, 0.5);
        assert!(first.rms > 0.);
        writer.measure(&[Frame::new(f32::NAN, f32::NEG_INFINITY)]);
        assert_eq!(meter.read().peak, 0.);
    }

    #[test]
    fn polling_during_a_constant_signal_never_observes_silence() {
        let meter = Arc::new(BusMeter::default());
        let mut writer = MeterEffect::new(Arc::clone(&meter));
        let block = [Frame::new(0.5, 0.25)];
        writer.measure(&block);
        std::thread::scope(|scope| {
            let task = scope.spawn(|| {
                for _ in 0..10_000 {
                    writer.measure(&block);
                }
            });
            while !task.is_finished() {
                assert_eq!(meter.read().peak, 0.5);
            }
        });
        assert_eq!(meter.read().peak, 0.5);
        writer.measure(&[Frame::ZERO]);
        assert_eq!(meter.read().peak, 0.);
    }
}
