//! Running a compiled frame graph: pooled textures, recording and the frame's one submit.

use std::time::Duration;

use sapphire_rhi::{GpuContext, TransientPool, TransientTexture, wgpu};
use sapphire_time::Stopwatch;

use super::plan::{Access, PassNode, Plan, run_length};
use super::report::GraphReport;
use super::timing::{self, FrameQueries, FrameTimer, GpuTimings, PassTimestamps};
use super::{FrameGraph, GraphError, GraphStats, PassContext, RecordFn, Resolved};
use crate::LOG_TARGET;

/// Below this many passes, everything is recorded into one encoder on the calling thread:
/// a job scope costs more than recording a few passes.
const PARALLEL_MIN_PASSES: usize = 4;

/// How many passes it takes to make another encoder worth having when recording in parallel. An
/// encoder itself may hold one, a pass that fills its share of the weight.
const MIN_PASSES_PER_ENCODER: usize = 2;

/// The most encoders a frame records into until a tier says otherwise ([`GraphExecutor::set_max_encoders`]),
/// whatever the workers: split by weight, six recorded a frame in 9-13% less time than eight split by count
/// did, on every tier's graph with this Mac's nine workers, each encoder costing about twenty allocations and
/// a worker's wake-up.
pub const MAX_ENCODERS: u32 = 6;

/// How many encoders a frame of `jobs` running passes records into, with `threads` workers in the compute
/// pool and at most `most`: one below [`PARALLEL_MIN_PASSES`], else one for each [`MIN_PASSES_PER_ENCODER`]
/// passes, no more than the workers and the waiting thread, which records too.
fn encoder_count(jobs: usize, threads: usize, most: u32) -> usize {
    if jobs < PARALLEL_MIN_PASSES {
        return 1;
    }
    (jobs / MIN_PASSES_PER_ENCODER).min(threads + 1).min(most as usize).max(1)
}

/// Compiles, records and submits [`FrameGraph`]s. Keep one per device for as long as it is
/// rendering: it owns the transient texture pool.
#[derive(Debug)]
pub struct GraphExecutor {
    plan: Plan,
    pool: TransientPool,
    /// The pooled texture behind each of the plan's slots.
    slot_textures: Vec<TransientTexture>,
    /// One output list per encoder. Only the empty lists survive submission.
    outputs: Vec<Vec<wgpu::CommandBuffer>>,
    stats: GraphStats,
    /// What the last graph's [`Plan::compile`] took on the CPU (M6 J6): a reading, kept apart from
    /// [`Self::stats`]' counters, which compare exactly.
    compile_time: Duration,
    /// Graphs executed so far.
    frames: u64,
    /// Filled each frame while on ([`Self::set_report`]).
    report: Option<GraphReport>,
    /// Present while GPU timing is on ([`Self::set_gpu_timing`]).
    timer: Option<Box<dyn FrameTimer>>,
    /// Each pass submitted and waited for on its own ([`Self::set_serial`]).
    serial: bool,
    /// A timed held frame's passes waited for before their timestamps resolve ([`Self::set_time_held`]).
    time_held: bool,
    /// The last graph's submit, for a caller that waits for its own work alone ([`Self::submitted`]).
    submitted: Option<wgpu::SubmissionIndex>,
    /// The most encoders a frame records into ([`Self::set_max_encoders`]).
    max_encoders: u32,
}

impl Default for GraphExecutor {
    fn default() -> Self {
        Self {
            plan: Plan::default(),
            pool: TransientPool::default(),
            slot_textures: Vec::new(),
            outputs: Vec::new(),
            stats: GraphStats::default(),
            compile_time: Duration::ZERO,
            frames: 0,
            report: None,
            timer: None,
            serial: false,
            time_held: false,
            submitted: None,
            max_encoders: MAX_ENCODERS,
        }
    }
}

/// A running pass, handed to whichever thread records it.
struct Job<'g, 'f> {
    pass: &'g PassNode,
    record: Option<RecordFn<'f>>,
    /// Its position among the running passes: its timestamp pair.
    order: u32,
    /// First pass of an actual recording run, including one cut at a raw encoder.
    starts_buffer: bool,
    /// Whether its timestamps were written.
    timed: bool,
}

impl GraphExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Compiles `graph`, records its running passes and submits them. On an error nothing
    /// is recorded or submitted, and on a lost device ([`GpuContext::is_lost`]) nothing is either,
    /// without an error: the frame is lost with the device, which the app finds out and recovers
    /// from as it does at any other time. A device lost while the passes record (a shader build's
    /// worker can lose it) isn't caught here: the renderer's belt writes write nothing then
    /// (`buffer::staged`), but egui-wgpu's upload, in the dev-only overlay, panics when a lost
    /// device gives it no staging buffer.
    pub fn execute(&mut self, gpu: &GpuContext, graph: FrameGraph<'_>) -> Result<(), GraphError> {
        profiling::scope!("FrameGraph::execute");
        let FrameGraph { shape, imports, mut records, held } = graph;
        // The compile's span (M6 J6): culling, the reads' check and the slots, every frame, read before an error
        // returns so a graph that can't run still says what checking it took.
        let stopwatch = Stopwatch::start();
        let compiled = self.plan.compile(&shape);
        self.compile_time = stopwatch.elapsed();
        compiled?;
        if gpu.is_lost() {
            return Ok(());
        }
        self.frames += 1;

        // A held frame's graph (M6 F7, `FrameGraph::mark_held`) ages nothing: a hold longer than the pool's
        // patience would otherwise expire it and leave the next whole frame to make every texture again. Every
        // other graph ages it, one with no transients too. Either frees every texture again, so a held graph that
        // asks for one (a capture's discarded target) reuses the last frame's rather than making one each frame.
        if held {
            self.pool.begin_unaged_frame();
        } else {
            self.pool.begin_frame();
        }
        self.slot_textures.clear();
        for desc in &self.plan.slot_descs {
            self.slot_textures.push(self.pool.acquire(gpu, desc));
        }
        let pool = &self.pool;
        let textures: Vec<Option<Resolved<'_>>> = imports
            .iter()
            .zip(&self.plan.slots)
            .map(|(import, slot)| match (import, slot) {
                (Some(import), _) => Some((import.view.texture(), import.view, import.attachment)),
                (None, Some(slot)) => {
                    let texture = self.slot_textures[*slot];
                    Some((pool.texture(texture), pool.view(texture), pool.view(texture)))
                }
                (None, None) => None,
            })
            .collect();
        let mut jobs: Vec<Job<'_, '_>> = self
            .plan
            .passes
            .iter()
            .enumerate()
            .map(|(order, &index)| Job {
                pass: &shape.passes[index],
                record: records[index].take(),
                order: order as u32,
                starts_buffer: false,
                timed: false,
            })
            .collect();
        // The first frame's passes, for a crash or a device loss before anything is drawn: the
        // log then shows what was about to run.
        if self.frames == 1 {
            let passes: Vec<&str> = jobs.iter().map(|job| job.pass.name).collect();
            let culled = shape.passes.len() - jobs.len();
            let serial = self.serial || gpu.caps().waits_between_passes;
            tracing::debug!(target: LOG_TARGET, ?passes, culled, serial, "first frame graph");
        }
        // On a driver that doesn't keep a frame's passes in order, waiting is what orders them (M6 line 76).
        if self.serial || gpu.caps().waits_between_passes {
            let submitted = Self::execute_serially(
                gpu,
                &mut self.timer,
                self.frames,
                &textures,
                &shape.accesses,
                &mut jobs,
            );
            self.submitted = submitted.or(self.submitted.take());
            self.stats = self.frame_stats(shape.passes.len(), jobs.len());
            if let Some(report) = &mut self.report {
                report.fill(&shape, &self.plan, |order| order);
            }
            return Ok(());
        }

        let encoders = if jobs.len() < PARALLEL_MIN_PASSES {
            1
        } else {
            encoder_count(jobs.len(), sapphire_jobs::system().compute_pool().thread_num(), self.max_encoders)
        };
        let queries = match &mut self.timer {
            Some(timer) => timer.begin(gpu.device(), self.frames, jobs.len()),
            None => None,
        };
        let recorder = Recorder {
            device: gpu.device(),
            labels: gpu.label("").is_some(),
            textures: &textures,
            accesses: &shape.accesses,
            queries,
        };
        // This frame owns the output lists while recording. A panic must
        // drop any finished buffers with this frame. Most chunks record a single buffer.
        let mut outputs = std::mem::take(&mut self.outputs);
        if outputs.len() < encoders {
            outputs.resize_with(encoders, || Vec::with_capacity(1));
        }
        if encoders <= 1 {
            recorder.record(&mut jobs, &mut outputs[0]);
        } else {
            sapphire_jobs::scope_each(|scope| {
                let mut left: u64 = jobs.iter().map(|job| u64::from(job.pass.weight)).sum();
                let mut rest = jobs.as_mut_slice();
                for (encoder, output) in outputs[..encoders].iter_mut().enumerate() {
                    if rest.is_empty() {
                        break;
                    }
                    let runs = encoders - encoder;
                    let length = run_length(rest.iter().map(|job| job.pass.weight), left, runs);
                    let (chunk, tail) = rest.split_at_mut(length);
                    rest = tail;
                    for job in chunk.iter() {
                        left -= u64::from(job.pass.weight);
                    }
                    let recorder = &recorder;
                    scope.spawn(move || recorder.record(chunk, output));
                }
            })
        }
        let timed = recorder.queries.is_some();
        self.stats = self.frame_stats(shape.passes.len(), outputs.iter().map(Vec::len).sum());
        if let Some(report) = &mut self.report {
            // Chunks submit in order, but a raw pass may have split one into several buffers.
            let mut buffer = 0;
            report.fill(&shape, &self.plan, |order| {
                buffer += u32::from(order != 0 && jobs[order as usize].starts_buffer);
                buffer
            });
        }
        // Drain in pass order, including the raw buffers between ordinary runs.
        let mut command_buffers = outputs.iter_mut().flat_map(|output| output.drain(..));
        let resolve = if timed && let Some(timer) = &mut self.timer {
            let mut passes = jobs.iter().map(|job| (job.pass.name, job.timed));
            let resolve = timer.finish(gpu.device(), &mut passes);
            if held && self.time_held {
                // The frame's passes finish on the GPU before their timestamps resolve (`set_time_held`).
                gpu.queue().submit(command_buffers.by_ref());
                if let Err(error) = gpu.device().poll(wgpu::PollType::wait_indefinitely()) {
                    tracing::warn!(target: LOG_TARGET, frame = self.frames, %error, "held frame: waiting for the GPU failed");
                }
            }
            resolve
        } else {
            None
        };
        self.submitted = Some(gpu.queue().submit(command_buffers.chain(resolve)));
        self.outputs = outputs;
        if let Some(timer) = &mut self.timer {
            timer.submitted();
        }
        Ok(())
    }

    /// This frame's counters, for a graph of `passes` passes recorded into `command_buffers`.
    fn frame_stats(&self, passes: usize, command_buffers: usize) -> GraphStats {
        GraphStats {
            passes: self.plan.passes.len() as u32,
            culled: (passes - self.plan.passes.len()) as u32,
            transients: self.plan.slots.iter().flatten().count() as u32,
            transient_slots: self.plan.slot_descs.len() as u32,
            command_buffers: command_buffers as u32,
            pool: self.pool.stats(),
        }
    }

    /// Records `jobs` one per command buffer, submitting each and waiting for the GPU to finish
    /// it before recording the next, with a debug-level log line before and after each: which
    /// pass a GPU crash, hang or device loss comes from ([`Self::set_serial`]). While `timer` is on
    /// each pass takes its timestamps as in an overlapped frame, and their resolve is submitted after
    /// the last pass: each pass timed alone (M6 B2). Returns the last submit, if any ran.
    fn execute_serially(
        gpu: &GpuContext,
        timer: &mut Option<Box<dyn FrameTimer>>,
        frame: u64,
        textures: &[Option<Resolved<'_>>],
        accesses: &[Access],
        jobs: &mut [Job<'_, '_>],
    ) -> Option<wgpu::SubmissionIndex> {
        let queries = timer.as_mut().and_then(|timer| timer.begin(gpu.device(), frame, jobs.len()));
        let recorder =
            Recorder { device: gpu.device(), labels: gpu.label("").is_some(), textures, accesses, queries };
        let mut submitted = None;
        for job in jobs.iter_mut() {
            let pass = job.pass.name;
            tracing::debug!(target: LOG_TARGET, frame, pass, "pass: recording and submitting");
            let buffer = if job.pass.raw_encoder {
                recorder.record_raw(job)
            } else {
                recorder.record_run(std::slice::from_mut(job))
            };
            submitted = Some(gpu.queue().submit([buffer]));
            if let Err(error) = gpu.device().poll(wgpu::PollType::wait_indefinitely()) {
                tracing::warn!(target: LOG_TARGET, frame, pass, %error, "pass: waiting for the GPU failed");
            }
            tracing::debug!(target: LOG_TARGET, frame, pass, "pass: finished on the GPU");
        }
        let timed = recorder.queries.is_some();
        if let Some(timer) = timer.as_mut() {
            let mut passes = jobs.iter().map(|job| (job.pass.name, job.timed));
            if timed && let Some(resolve) = timer.finish(gpu.device(), &mut passes) {
                submitted = Some(gpu.queue().submit([resolve]));
            }
            timer.submitted();
        }
        submitted
    }

    /// Submits each pass on its own and waits for the GPU to finish it before the next, logging
    /// each at debug level (off by default). It serializes the CPU and the GPU, but a GPU crash,
    /// hang or device loss then names its pass in the log, even on drivers that report nothing (CPU
    /// rasterizers).
    ///
    /// With GPU timing on ([`Self::set_gpu_timing`]) each pass is timed alone, with nothing else on
    /// the GPU (M6 B2): on Metal, which overlaps a frame's passes, that splits the frame by pass where
    /// an overlapped frame's times are tails. Read them as that split, beside the overlapped frame,
    /// never as costs to add up: a pass run alone starts with other caches and clocks than in a
    /// frame. A serial frame's [`GpuTimings::span`] holds the CPU's waits between passes too.
    ///
    /// An adapter whose driver doesn't keep a frame's passes in order (`sapphire_rhi`'s
    /// `GpuCaps::waits_between_passes`: CI's paravirtual Metal device) is run so whatever this says.
    pub fn set_serial(&mut self, serial: bool) {
        self.serial = serial;
    }

    /// Times a held frame's GPU work whole (M6 Z2b; it is off by default): while GPU timing is on, a held frame's
    /// graph ([`FrameGraph::mark_held`]) is submitted and waited for before its timestamps resolve, in a submit of
    /// their own. On Apple GPUs a held frame's one timed pass, the interface's over the held picture, came back with
    /// its end the frame before's, earlier than its start: a pair dropped as invalid, a frame with no span (Z2's
    /// `hold-under-menus` read 1,545 of Mobile-Low's 1,597 held frames so), which waiting before the resolve
    /// removes. That points to the resolve reading the query set before the pass's end sample is written; the cause
    /// isn't isolated, nor why frames that draw the world never showed it. A bench that times held frames sets it;
    /// a game doesn't, since dynamic resolution reads no frame that holds the world and the wait would stall the
    /// frame's thread on the GPU. Frames that draw the world are submitted as before.
    pub fn set_time_held(&mut self, time_held: bool) {
        self.time_held = time_held;
    }

    /// Records each frame into at most `most` encoders (at least one): the tier's `max_encoders` (M6 J3), which
    /// the stage sets as it takes a tier; [`MAX_ENCODERS`] until then. Command buffers submit in the plan's
    /// order however many there are, so no picture moves with it; only how the frame's recording spreads over
    /// the workers does.
    pub fn set_max_encoders(&mut self, most: u32) {
        self.max_encoders = most.max(1);
    }

    /// The most encoders it records a frame into ([`Self::set_max_encoders`]).
    #[must_use]
    pub fn max_encoders(&self) -> u32 {
        self.max_encoders
    }

    /// As [`Self::set_max_encoders`], on a new executor.
    #[must_use]
    pub fn with_max_encoders(mut self, most: u32) -> Self {
        self.set_max_encoders(most);
        self
    }

    /// The last executed graph's submit, its last one's when serial: what to wait for to know when the GPU
    /// finished this graph's work rather than everything submitted since, from any thread (M5 X3's trace of a
    /// boot screen's frame). `None` before the first.
    pub fn submitted(&self) -> Option<&wgpu::SubmissionIndex> {
        self.submitted.as_ref()
    }

    /// Counters from the last [`Self::execute`].
    pub fn stats(&self) -> GraphStats {
        self.stats
    }

    /// What compiling the last [`Self::execute`]'s graph took on the CPU (M6 J6): culling its passes, checking
    /// their reads and packing its transients into slots, two clock reads around it. Zero before the first.
    /// [`Renderer::timings`](crate::Renderer::timings) gathers it with the renderer's own spans.
    #[must_use]
    pub fn compile_time(&self) -> Duration {
        self.compile_time
    }

    /// Turns the [`GraphReport`] of each executed graph on or off (it is off by default).
    pub fn set_report(&mut self, enabled: bool) {
        if enabled != self.report.is_some() {
            self.report = enabled.then(GraphReport::default);
        }
    }

    /// The last executed graph, while [`Self::set_report`] is on.
    pub fn report(&self) -> Option<&GraphReport> {
        self.report.as_ref()
    }

    /// Turns per-pass GPU timing on or off (it is off by default) and returns whether it is on:
    /// it needs timestamp queries ([`GpuCaps::timestamp_query`](sapphire_rhi::GpuCaps)), which
    /// some mobile GPUs and the iOS Simulator lack. Turning it off releases its queries.
    ///
    /// Where the device can write timestamps between passes, every pass is timed. Elsewhere
    /// (Apple GPUs) a pass is timed when it hands [`PassContext::timestamp_writes`] to its
    /// render pass, as the renderer's passes do; see [`GpuTimings::every_pass`].
    pub fn set_gpu_timing(&mut self, gpu: &GpuContext, enabled: bool) -> bool {
        if enabled && self.timer.is_none() {
            self.timer = timing::timer(gpu);
        } else if !enabled {
            self.timer = None;
        }
        self.timer.is_some()
    }

    /// The latest per-pass GPU times, a frame or two behind (they are read back without
    /// waiting on the GPU). `None` while timing is off or before the first frame comes back.
    pub fn gpu_timings(&self) -> Option<&GpuTimings> {
        self.timer.as_deref().and_then(FrameTimer::latest)
    }

    /// Collect completed timestamp readbacks without submitting a frame. After the device has
    /// drained this makes the tail of a benchmark available through [`Self::gpu_timings_read`].
    pub fn collect_gpu_timings(&mut self) {
        if let Some(timer) = self.timer.as_deref_mut() {
            timer.collect();
        }
    }

    /// Every frame's per-pass GPU times read back at the latest frame start or explicit collection, oldest first; the
    /// newest is [`Self::gpu_timings`]'s. Where each frame waits for the GPU that is the frame
    /// before; where frames overlap, as the bench's `--bench-overlap` has them (M6 B7), one wait
    /// can bring back two, and a reader of [`Self::gpu_timings`] alone would miss the older.
    /// Empty while timing is off.
    pub fn gpu_timings_read(&self) -> &[GpuTimings] {
        self.timer.as_deref().map_or(&[], FrameTimer::read)
    }

    /// Graphs executed so far: the frame [`GpuTimings::frame`] counts in.
    pub fn frames(&self) -> u64 {
        self.frames
    }
}

/// What every recording thread shares.
struct Recorder<'a> {
    device: &'a wgpu::Device,
    /// Whether to label encoders and wrap passes in debug groups.
    labels: bool,
    textures: &'a [Option<Resolved<'a>>],
    accesses: &'a [Access],
    /// This frame's timestamp queries, while GPU timing is on.
    queries: Option<FrameQueries<'a>>,
}

impl Recorder<'_> {
    /// Records `jobs` in order into a new encoder, cut around each raw-encoder pass
    /// ([`PassBuilder::raw_encoder`](super::PassBuilder::raw_encoder)), which records alone into an encoder of
    /// its own: the command buffers, in the passes' order. Without such a pass that is one buffer.
    fn record(&self, jobs: &mut [Job<'_, '_>], buffers: &mut Vec<wgpu::CommandBuffer>) {
        debug_assert!(buffers.is_empty());
        let mut start = 0;
        loop {
            let (end, raw) = next_run(start, jobs.len(), |index| jobs[index].pass.raw_encoder);
            let run = &mut jobs[start..end];
            if let Some(first) = run.first_mut() {
                first.starts_buffer = true;
            }
            buffers.push(if raw { self.record_raw(&mut run[0]) } else { self.record_run(run) });
            if end == jobs.len() {
                return;
            }
            start = end;
        }
    }

    /// Records a raw-encoder pass alone into a new encoder, with no debug group and no timestamp (wgpu 30 panics
    /// on either once the pass has encoded through the raw escape): it goes untimed.
    fn record_raw(&self, job: &mut Job<'_, '_>) -> wgpu::CommandBuffer {
        let label = self.labels.then_some(job.pass.name);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
        if let Some(record) = job.record.take() {
            profiling::scope!("graph pass", job.pass.name);
            record(&mut PassContext {
                encoder: &mut encoder,
                textures: self.textures,
                accesses: &self.accesses[job.pass.accesses.clone()],
                timestamps: None,
            });
        }
        job.timed = false;
        encoder.finish()
    }

    /// Records `jobs`, none of them a raw-encoder pass, in order into a new encoder.
    fn record_run(&self, jobs: &mut [Job<'_, '_>]) -> wgpu::CommandBuffer {
        let label = self.labels.then_some("frame graph");
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
        for job in jobs {
            debug_assert!(!job.pass.raw_encoder, "a raw-encoder pass records alone");
            let Some(record) = job.record.take() else { continue };
            profiling::scope!("graph pass", job.pass.name);
            if self.labels {
                encoder.push_debug_group(job.pass.name);
            }
            let encoder_writes = self.queries.filter(|queries| queries.encoder_writes);
            if let Some(queries) = encoder_writes {
                encoder.write_timestamp(queries.query_set, 2 * job.order);
            }
            let timestamps = self.queries.filter(|queries| !queries.encoder_writes).map(|queries| {
                PassTimestamps { query_set: queries.query_set, pair: job.order, taken: Default::default() }
            });
            record(&mut PassContext {
                encoder: &mut encoder,
                textures: self.textures,
                accesses: &self.accesses[job.pass.accesses.clone()],
                timestamps: timestamps.as_ref(),
            });
            if let Some(queries) = encoder_writes {
                encoder.write_timestamp(queries.query_set, 2 * job.order + 1);
                job.timed = true;
            } else {
                job.timed = timestamps.is_some_and(|timestamps| timestamps.taken.get());
            }
            if self.labels {
                encoder.pop_debug_group();
            }
        }
        encoder.finish()
    }
}

/// The run of an encoder's jobs that starts at `start`, of `len`, where `raw` says which are raw-encoder passes:
/// where it ends, and whether it is one such pass alone. Every other run reaches the next such pass or the end,
/// so a chunk without one records into one encoder, an empty chunk too, as it did before they existed.
fn next_run(start: usize, len: usize, raw: impl Fn(usize) -> bool) -> (usize, bool) {
    if start < len && raw(start) {
        return (start + 1, true);
    }
    let end = (start + 1..len).find(|&index| raw(index)).unwrap_or(len);
    (end.max(start), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A raw-encoder pass records alone (M6 W17a), the passes around it in order, each side in one encoder.
    #[test]
    fn a_raw_encoder_pass_is_cut_out_alone_and_the_order_kept() {
        let runs = |raw: &[bool]| {
            let mut runs = Vec::new();
            let mut start = 0;
            loop {
                let (end, alone) = next_run(start, raw.len(), |index| raw[index]);
                runs.push((start..end, alone));
                if end == raw.len() {
                    return runs;
                }
                start = end;
            }
        };
        assert_eq!(runs(&[false, false, false]), [(0..3, false)], "one encoder without one");
        assert_eq!(runs(&[]), [(0..0, false)], "an empty chunk still has its encoder");
        assert_eq!(
            runs(&[false, false, true, false]),
            [(0..2, false), (2..3, true), (3..4, false)],
            "the passes before, the raw pass alone, the passes after"
        );
        assert_eq!(runs(&[true]), [(0..1, true)]);
        assert_eq!(runs(&[true, true, false]), [(0..1, true), (1..2, true), (2..3, false)]);
        assert_eq!(runs(&[false, true]), [(0..1, false), (1..2, true)]);
    }

    /// A frame records into one encoder for each two passes, no more than the workers and the waiting thread
    /// and no more than its tier's most (M6 J3): six on a desktop's nine workers until a tier lowers it.
    #[test]
    fn a_frames_encoders_are_its_passes_workers_and_tiers_least() {
        assert_eq!(encoder_count(3, 9, MAX_ENCODERS), 1, "below the parallel minimum");
        assert_eq!(encoder_count(40, 9, MAX_ENCODERS), 6, "the desktop's nine workers, capped");
        assert_eq!(encoder_count(40, 9, 4), 4, "a tier's lower cap");
        assert_eq!(encoder_count(40, 1, 4), 2, "a phone's one worker and the waiting thread");
        assert_eq!(encoder_count(40, 3, 3), 3);
        assert_eq!(encoder_count(9, 9, MAX_ENCODERS), 4, "one for each two passes");
        assert_eq!(encoder_count(40, 9, 0), 1, "never none");
        let mut executor = GraphExecutor::new();
        assert_eq!(executor.max_encoders, MAX_ENCODERS);
        executor.set_max_encoders(0);
        assert_eq!(executor.max_encoders, 1);
        assert_eq!(GraphExecutor::new().with_max_encoders(3).max_encoders, 3);
    }
}
