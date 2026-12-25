//! [`Floored`]: keeps kira's recursive effects out of subnormal numbers on silence.
//!
//! Fed silence, a filter's or a reverb's feedback decays below the least normal `f32` within seconds, and rounding can
//! hold it there for as long as the silence lasts, where each operation is many times slower on some processors: a
//! filter on a bus with nothing playing, or a room's reverb while the game's paused. The master's own filters clear
//! such a value as they go. kira's keep theirs to themselves and have no reset, so silence goes in to them as a tone
//! too quiet to move a sample anyone hears, and is silence again on the way out.

use kira::Frame;
use kira::effect::Effect;
use kira::info::Info;

/// The tone's level, -360 dB: added to a 16-bit sound's sample at -60 dB it rounds away, and the least any effect
/// makes of it is still far over the subnormals. Its sign turns every frame, since a steady level lets a low-pass
/// settle on it exactly and what's left of the filter decay all the same.
const FLOOR: f32 = 1e-18;
/// Under this, -300 dB, what comes out is silence: over anything an effect's gain makes of [`FLOOR`].
const SILENT: f32 = 1e-15;

/// An effect whose state never decays into subnormals.
pub(crate) struct Floored(pub Box<dyn Effect>);

impl Effect for Floored {
    fn init(&mut self, sample_rate: u32, internal_buffer_size: usize) {
        self.0.init(sample_rate, internal_buffer_size);
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.0.on_change_sample_rate(sample_rate);
    }

    fn on_start_processing(&mut self) {
        self.0.on_start_processing();
    }

    fn process(&mut self, input: &mut [Frame], dt: f64, info: &Info<'_>) {
        for (n, frame) in input.iter_mut().enumerate() {
            let floor = if n % 2 == 0 { FLOOR } else { -FLOOR };
            frame.left += floor;
            frame.right += floor;
        }
        self.0.process(input, dt, info);
        for frame in input {
            let clear = |sample: f32| if sample.abs() < SILENT { 0.0 } else { sample };
            *frame = Frame::new(clear(frame.left), clear(frame.right));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use kira::Mix as Share;
    use kira::effect::EffectBuilder;
    use kira::effect::eq_filter::{EqFilterBuilder, EqFilterKind};
    use kira::effect::filter::{FilterBuilder, FilterMode};
    use kira::effect::reverb::ReverbBuilder;
    use kira::info::MockInfoBuilder;

    use super::*;

    const RATE: usize = 48_000;
    const BUFFER: usize = 128;

    /// Counts the subnormal samples an effect gives, which its state is read from.
    struct Probe(Box<dyn Effect>, Arc<AtomicU64>);

    impl Effect for Probe {
        fn init(&mut self, sample_rate: u32, internal_buffer_size: usize) {
            self.0.init(sample_rate, internal_buffer_size);
        }

        fn process(&mut self, input: &mut [Frame], dt: f64, info: &Info<'_>) {
            self.0.process(input, dt, info);
            let subnormal =
                input.iter().filter(|frame| frame.left.is_subnormal() || frame.right.is_subnormal());
            self.1.fetch_add(subnormal.count() as u64, Ordering::Relaxed);
        }
    }

    /// Half a second of a tone, then ten of silence, through `effect`.
    fn heard(mut effect: Box<dyn Effect>) -> Vec<Frame> {
        effect.init(RATE as u32, BUFFER);
        let info = MockInfoBuilder::new().build();
        let tone = RATE / 2;
        let mut out: Vec<Frame> = (0..tone + 10 * RATE)
            .map(|n| if n < tone { Frame::from_mono((n as f32 * 0.05).sin() * 0.3) } else { Frame::ZERO })
            .collect();
        for buffer in out.chunks_mut(BUFFER) {
            effect.process(buffer, 1.0 / RATE as f64, &info);
        }
        out
    }

    /// Each kind of effect with feedback the mixer runs decays into subnormals on silence by itself, and floored
    /// doesn't, which plays every sample it did over -200 dB as it did and then silence.
    #[test]
    fn a_floored_effect_plays_the_same_and_never_goes_subnormal() {
        let filter = |mode| FilterBuilder::new().mode(mode).cutoff(900.0).build().0;
        let effects: [(&str, &dyn Fn() -> Box<dyn Effect>); 4] = [
            ("low-pass", &|| filter(FilterMode::LowPass)),
            ("high-pass", &|| filter(FilterMode::HighPass)),
            ("eq", &|| EqFilterBuilder::new(EqFilterKind::Bell, 900.0, 6.0, 1.0).build().0),
            ("reverb", &|| ReverbBuilder::new().feedback(0.72).damping(0.45).mix(Share::WET).build().0),
        ];
        for (name, effect) in effects {
            let count = || Arc::new(AtomicU64::new(0));
            let (bare, floored) = (count(), count());
            let was = heard(Box::new(Probe(effect(), Arc::clone(&bare))));
            let now = heard(Box::new(Floored(Box::new(Probe(effect(), Arc::clone(&floored))))));
            assert!(bare.load(Ordering::Relaxed) > 0, "{name}: the bare effect no longer needs a floor");
            assert_eq!(floored.load(Ordering::Relaxed), 0, "{name}: subnormal");
            for (n, (was, now)) in was.iter().zip(&now).enumerate() {
                let same = (was.left - now.left).abs() < 1e-10 && (was.right - now.right).abs() < 1e-10;
                assert!(same, "{name}, frame {n}: {was:?} and {now:?}");
            }
            assert!(
                now[now.len() - BUFFER..].iter().all(|frame| *frame == Frame::ZERO),
                "{name}: not silent"
            );
        }
    }
}
