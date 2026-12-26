//! Frame statistics, logged periodically (rule R9: every system publishes a stat).

use std::time::Duration;

use sapphire_platform::{FramePacing, FrameWork, PacingStats, ThermalReading};
use sapphire_rhi::SkipReason;

use crate::LOG_TARGET;

/// How often a summary line is logged.
const REPORT_INTERVAL: Duration = Duration::from_secs(2);

/// One frame's CPU time per stage, as spec §3.2 budgets them. Acquiring and presenting the
/// swapchain image are left out: they wait for vsync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stages {
    /// The input update (platform events are dispatched before the frame).
    pub input: Duration,
    /// The frame's fixed steps.
    pub simulation: Duration,
    pub fixed_steps: u32,
    /// The audio update, with `--cue`; the mix itself runs on the audio callback.
    pub audio: Duration,
    /// Presentation (the camera) and extraction into the frame packet.
    pub extract: Duration,
    /// Of `extract`, secondary motion: the characters' spring bones and clothes' clearance (§3.2's row).
    pub secondary_motion: Duration,
    /// `Renderer::prepare`, recording the frame graph and its submit.
    pub render: Duration,
}

impl Stages {
    fn add(&mut self, other: &Self) {
        self.input += other.input;
        self.simulation += other.simulation;
        self.fixed_steps += other.fixed_steps;
        self.audio += other.audio;
        self.extract += other.extract;
        self.secondary_motion += other.secondary_motion;
        self.render += other.render;
    }
}

#[derive(Default)]
pub(crate) struct FrameStats {
    window: Duration,
    /// Loop iterations, presented or not.
    frames: u32,
    /// Frames actually presented.
    presented: u32,
    best: Option<Duration>,
    worst: Duration,
    skipped: u32,
    /// The latest skip reason, so a run of identical skips logs once.
    last_skip: Option<SkipReason>,
    dropped: Duration,
    /// Stage times summed over the window.
    stages: Stages,
    /// Process allocation total at the start of the window.
    allocations_at_start: u64,
    /// The platform's pacing counters at the start of the window.
    pacing_at_start: PacingStats,
    /// The frame clock's work and display waits at the start of the window.
    work_at_start: FrameWork,
    /// The fixed step's interpolation fraction over the window.
    fraction: Fraction,
}

/// The fixed step's interpolation fraction (its `alpha`) over a window of frames (M6 X3): where a frame draws
/// between two ticks. Paced to the display, a 60 Hz step on a 60 or 30 Hz display draws at the same fraction
/// every frame; a fraction that walks is a step out of phase with the display, which beats as the walk wraps.
/// Its log, read on a phone, says whether the step needs phasing to the display (the phone session's question).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Fraction {
    frames: u32,
    sum: f64,
    least: f32,
    most: f32,
    /// The last frame's, for the next's step.
    last: Option<f32>,
    /// Each frame's step from the last, the shorter way round the wrap, summed.
    steps: f64,
    movements: u32,
}

impl Fraction {
    fn record(&mut self, alpha: f32) {
        let (least, most) = if self.frames == 0 { (alpha, alpha) } else { (self.least, self.most) };
        self.least = least.min(alpha);
        self.most = most.max(alpha);
        self.sum += f64::from(alpha);
        if let Some(last) = self.last {
            let step = (alpha - last).abs();
            self.steps += f64::from(step.min(1.0 - step));
            self.movements += 1;
        }
        self.last = Some(alpha);
        self.frames += 1;
    }

    fn mean(&self) -> f64 {
        self.sum / f64::from(self.frames.max(1))
    }

    /// The mean step a frame, 0 for a fraction that holds, up to 0.5.
    fn drift(&self) -> f64 {
        self.steps / f64::from(self.movements.max(1))
    }

    /// The next window's: the last frame carries over, so the first step of the next window is counted.
    fn next(&self) -> Self {
        Self { last: self.last, ..Self::default() }
    }
}

impl FrameStats {
    pub fn new() -> Self {
        Self { allocations_at_start: sapphire_core::alloc::stats().total_allocations, ..Self::default() }
    }

    pub fn skipped(&mut self, reason: SkipReason) {
        self.skipped += 1;
        if self.last_skip.replace(reason) != Some(reason) {
            tracing::debug!(target: LOG_TARGET, ?reason, "skipping frames");
        }
    }

    /// Records one frame, paced as `pacing` says, drawn at the fixed step's `alpha`, with the frame's thermal
    /// reading; logs and resets once per [`REPORT_INTERVAL`].
    #[allow(clippy::too_many_arguments, reason = "one frame's times, fraction, stages, pacing and heat")]
    pub fn record(
        &mut self,
        frame_time: Duration,
        alpha: f32,
        dropped: Duration,
        presented: bool,
        stages: &Stages,
        pacing: &FramePacing,
        thermal: ThermalReading,
    ) {
        if presented {
            self.presented += 1;
            self.last_skip = None;
        }
        self.window += frame_time;
        self.frames += 1;
        self.best = Some(self.best.map_or(frame_time, |best| best.min(frame_time)));
        self.worst = self.worst.max(frame_time);
        self.dropped += dropped;
        self.stages.add(stages);
        self.fraction.record(alpha);
        if self.window < REPORT_INTERVAL {
            return;
        }

        let heap = sapphire_core::alloc::stats();
        let allocations = heap.total_allocations;
        let frames = self.frames.max(1);
        let seconds = self.window.as_secs_f64();
        let average_ms = seconds * 1e3 / f64::from(frames);
        let stage_ms = |total: Duration| format!("{:.3}", total.as_secs_f64() * 1e3 / f64::from(frames));
        let (now, start) = (pacing.stats, self.pacing_at_start);
        // What ADPF's hint session heard a frame and what it didn't: the swapchain's waits (M4 T7).
        let (work, work_start) = (pacing.work, self.work_at_start);
        let measured = u32::try_from(work.frames - work_start.frames).unwrap_or(u32::MAX).max(1);
        let per_measured =
            |total: Duration| format!("{:.2}", total.as_secs_f64() * 1e3 / f64::from(measured));
        tracing::info!(
            target: LOG_TARGET,
            fps = format_args!("{:.1}", f64::from(self.presented) / seconds),
            loop_hz = format_args!("{:.1}", f64::from(frames) / seconds),
            avg_ms = format_args!("{average_ms:.2}"),
            best_ms = format_args!("{:.2}", self.best.unwrap_or_default().as_secs_f64() * 1e3),
            worst_ms = format_args!("{:.2}", self.worst.as_secs_f64() * 1e3),
            // The window's frames against the target rate (spec §6.2).
            pacing = format_args!(
                "{:?} at {} fps: {} on time, {} missed, {} doubled, {} ticks held",
                pacing.source,
                pacing.target.map_or(0, |rate| rate.get()),
                now.on_time - start.on_time,
                now.missed - start.missed,
                now.doubled - start.doubled,
                now.held - start.held,
            ),
            input_ms = stage_ms(self.stages.input),
            sim_ms = stage_ms(self.stages.simulation),
            audio_ms = stage_ms(self.stages.audio),
            extract_ms = stage_ms(self.stages.extract),
            springs_ms = stage_ms(self.stages.secondary_motion),
            render_ms = stage_ms(self.stages.render),
            work_ms = per_measured(work.work.saturating_sub(work_start.work)),
            display_wait_ms = per_measured(work.waited.saturating_sub(work_start.waited)),
            skipped = self.skipped,
            sim_dropped_ms = self.dropped.as_millis(),
            allocs_per_frame = (allocations - self.allocations_at_start) / u64::from(frames),
            live_bytes = heap.live_bytes,
            // Whether the OS says it's throttling, and what else it says about heat and power (spec
            // §6.3): what M2's soak read, and what the quality ladder answers.
            thermal = %thermal,
            // The threads the hint session names: the frame thread and the compute workers (M6 J3).
            hint_threads = pacing.hint.map(|hint| hint.threads),
            // The interpolation fraction's spread and walk over the window (M6 X3).
            alpha_mean = format_args!("{:.3}", self.fraction.mean()),
            alpha_least = format_args!("{:.3}", self.fraction.least),
            alpha_most = format_args!("{:.3}", self.fraction.most),
            alpha_drift = format_args!("{:.4}", self.fraction.drift()),
            "frame stats",
        );
        *self = Self {
            fraction: self.fraction.next(),
            allocations_at_start: sapphire_core::alloc::stats().total_allocations,
            pacing_at_start: pacing.stats,
            work_at_start: pacing.work,
            last_skip: self.last_skip,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::Fraction;

    fn over(alphas: &[f32]) -> Fraction {
        let mut fraction = Fraction::default();
        for &alpha in alphas {
            fraction.record(alpha);
        }
        fraction
    }

    /// A step in phase with the display holds its fraction; one out of phase walks it, the wrap counted the
    /// short way round, and a window's first step is from the last window's last frame.
    #[test]
    fn the_fraction_holds_in_phase_and_walks_out_of_it() {
        let held = over(&[0.25; 8]);
        assert_eq!((held.least, held.most, held.drift()), (0.25, 0.25, 0.0));
        assert!((held.mean() - 0.25).abs() < 1e-9);
        let walked = over(&[0.8, 0.9, 0.0, 0.1, 0.2]);
        assert!((walked.drift() - 0.1).abs() < 1e-6, "{}", walked.drift());
        assert_eq!((walked.least, walked.most), (0.0, 0.9));
        let mut next = walked.next();
        assert_eq!((next.frames, next.steps), (0, 0.0));
        next.record(0.3);
        assert!((next.steps - 0.1).abs() < 1e-6 && next.frames == 1);
        next.record(0.4);
        assert!((next.drift() - 0.1).abs() < 1e-6);
        assert_eq!(next.next().drift(), 0.0);
        assert_eq!(Fraction::default().drift(), 0.0);
    }
}
