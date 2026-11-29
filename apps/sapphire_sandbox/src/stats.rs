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

    /// Records one frame, paced as `pacing` says, with the frame's thermal reading; logs and resets
    /// once per [`REPORT_INTERVAL`].
    pub fn record(
        &mut self,
        frame_time: Duration,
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
            "frame stats",
        );
        *self = Self {
            allocations_at_start: sapphire_core::alloc::stats().total_allocations,
            pacing_at_start: pacing.stats,
            work_at_start: pacing.work,
            last_skip: self.last_skip,
            ..Self::default()
        };
    }
}
