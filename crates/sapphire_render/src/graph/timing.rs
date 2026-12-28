//! GPU pass timings from timestamp queries (spec §5.11, §5.12 debug views).
//!
//! Each running pass gets a pair of timestamps. How they are written depends on the device:
//!
//! - **Between passes** where the device has `TIMESTAMP_QUERY_INSIDE_ENCODERS` (Vulkan, DX12):
//!   the executor writes them into the encoder around each pass, so every pass is timed,
//!   copies and uploads included.
//! - **At render-pass boundaries** elsewhere (Apple GPUs, whose Metal counters sample only at
//!   stage boundaries): the pass asks [`PassContext::timestamp_writes`](super::PassContext)
//!   for its render pass's `timestamp_writes` (or `compute_timestamp_writes` for a compute
//!   pass), and passes that never do go untimed.
//!
//! A raw-encoder pass ([`PassBuilder::raw_encoder`](super::PassBuilder::raw_encoder), M6 W17a: MetalFX's
//! scaler) is never timed: wgpu 30 takes no timestamp on an encoder used through its raw escape. Its time
//! shows only inside the frame's [`GpuTimings::span`], between the passes timed around it, as the copy of
//! F6's measurement arm does on Apple GPUs.
//!
//! Timestamps are resolved and copied into one of a few mapped-on-demand readback buffers, read
//! a frame or two later when the GPU is done, without ever waiting on it. If every readback is
//! still in flight, a frame simply isn't timed. Each frame's begin reads every readback whose map
//! has come back: one where each frame waited for the last, up to [`READBACKS`] where frames
//! overlap (M6 B7), each kept for that frame ([`FrameTimer::read`]) and the newest kept on. Steady
//! frames allocate only wgpu's own map callback; nothing here runs unless timing is turned on.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use sapphire_rhi::{GpuContext, wgpu};

/// Readbacks in flight at most: a frame being recorded plus the frame-latency the swapchain
/// allows, with one to spare.
const READBACKS: usize = 3;
/// Pairs the first query set holds; it grows to fit the graph.
const INITIAL_PAIRS: u32 = 32;
/// Each timestamp pair owns one resolve slot at the required alignment.
const RESOLVE_ALIGNMENT: u64 = wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT;

/// Readback states, in an `AtomicU8` the map callback writes.
const FREE: u8 = 0;
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;

/// A pass's GPU time in the latest timed frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PassTime {
    pub name: &'static str,
    /// When it started, after the frame's first timed pass started.
    pub start: Duration,
    /// From its start timestamp to its end one. Tile-based GPUs (Apple's) start a pass's
    /// vertex work while earlier passes still run, so there this includes waiting on them.
    pub duration: Duration,
    /// The part of `duration` after every earlier pass had ended: what the pass added to the
    /// frame. Where passes don't overlap it is `duration`; the passes' exclusive times add up
    /// to the span less any time no pass ran.
    pub exclusive: Duration,
}

/// GPU time per pass for the most recent frame whose timestamps have come back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuTimings {
    /// Which [`GraphExecutor::execute`](super::GraphExecutor::execute) call it was, counting
    /// from 1, so readers can tell how old it is.
    pub frame: u64,
    /// Timed passes in the order they ran. A pass that took no timestamps is absent.
    pub passes: Vec<PassTime>,
    /// Whether every pass has a valid decoded timestamp pair from encoder timestamps.
    /// Otherwise the sample may omit invalid pairs or include only passes that begin a
    /// render pass with [`PassContext::timestamp_writes`](super::PassContext).
    pub every_pass: bool,
    /// Whether every pass that took timestamps has a valid pair, and at least one did: then
    /// [`Self::span`] runs from the first timed pass to the last, with none of them missing. Where
    /// timestamps go between passes this is [`Self::every_pass`] less the passes that recorded
    /// nothing; on Apple GPUs, where only render and compute passes take them, it's what a frame's
    /// span can be (M3 Z1).
    pub every_timed_pass: bool,
    /// The graph passes that took no timestamps, in the order they ran: on Apple GPUs the ones
    /// that begin no render or compute pass, such as copies, and anywhere one that recorded nothing.
    pub untimed: Vec<&'static str>,
    /// When the frame's first timed pass started, on the GPU's own clock (its zero is the device's, not the
    /// process's), or `None` when no pass decoded. With [`Self::span`] it gives [`Self::end`], which lines
    /// frames up against anything periodic on the GPU, such as a display's compositing (M5 Z2).
    pub start: Option<Duration>,
}

impl GpuTimings {
    /// When the frame's last timed pass ended, on the GPU's own clock ([`Self::start`]).
    pub fn end(&self) -> Option<Duration> {
        self.start.map(|start| start + self.span())
    }

    /// From the first timed pass's start to the last one's end. On tile-based GPUs passes
    /// overlap, so this is less than the sum of their durations.
    pub fn span(&self) -> Duration {
        self.passes.iter().map(|pass| pass.start + pass.duration).max().unwrap_or_default()
    }

    /// The times of the first pass named `name`.
    pub fn get(&self, name: &str) -> Option<&PassTime> {
        self.passes.iter().find(|pass| pass.name == name)
    }
}

/// What a frame's recording needs: the query set and how to write into it.
#[derive(Clone, Copy, Debug)]
pub(super) struct FrameQueries<'a> {
    pub query_set: &'a wgpu::QuerySet,
    /// Write timestamps into the encoder around each pass, rather than through render passes.
    pub encoder_writes: bool,
}

/// One running pass's timestamps, handed to its recording.
#[derive(Debug)]
pub(super) struct PassTimestamps<'a> {
    pub query_set: &'a wgpu::QuerySet,
    /// The pass's order among the running passes; it owns queries `2 * pair` and `2 * pair + 1`.
    pub pair: u32,
    /// Set once a render pass took them.
    pub taken: std::cell::Cell<bool>,
}

impl<'a> PassTimestamps<'a> {
    pub fn render_pass_writes(&self) -> wgpu::RenderPassTimestampWrites<'a> {
        let (begin, end) = self.take();
        wgpu::RenderPassTimestampWrites {
            query_set: self.query_set,
            beginning_of_pass_write_index: Some(begin),
            end_of_pass_write_index: Some(end),
        }
    }

    pub fn compute_pass_writes(&self) -> wgpu::ComputePassTimestampWrites<'a> {
        let (begin, end) = self.take();
        wgpu::ComputePassTimestampWrites {
            query_set: self.query_set,
            beginning_of_pass_write_index: Some(begin),
            end_of_pass_write_index: Some(end),
        }
    }

    /// The pair's query indices, marking them written.
    fn take(&self) -> (u32, u32) {
        debug_assert!(!self.taken.get(), "a graph pass's timestamps go to one render or compute pass");
        self.taken.set(true);
        (2 * self.pair, 2 * self.pair + 1)
    }
}

#[derive(Debug)]
struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// The execute call it holds.
    frame: u64,
    /// All graph passes expected for this frame, including any without timestamps.
    expected: usize,
    /// Written pairs only, in graph order, with their original slot indices.
    passes: Vec<ResolvedPass>,
    /// The passes that wrote no pair, in graph order.
    untimed: Vec<&'static str>,
}

/// A written pair's location in the readback; unwritten queries are never resolved or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ResolvedPass {
    name: &'static str,
    pair: u32,
}

impl ResolvedPass {
    fn queries(&self) -> Range<u32> {
        let first = 2 * self.pair;
        first..first + 2
    }

    fn offset(&self) -> u64 {
        u64::from(self.pair) * RESOLVE_ALIGNMENT
    }
}

fn written_passes(input: impl Iterator<Item = (&'static str, bool)>) -> impl Iterator<Item = ResolvedPass> {
    // begin has already checked the pass count against the query-set limit.
    input
        .enumerate()
        .filter_map(|(pair, (name, written))| written.then_some(ResolvedPass { name, pair: pair as u32 }))
}

/// Copy and map through the last written slot. Holes are never decoded.
fn readback_size(passes: &[ResolvedPass]) -> u64 {
    passes.last().map_or(0, |pass| pass.offset() + RESOLVE_ALIGNMENT)
}

/// What the executor asks of a GPU timer, once per frame. The executor holds its timer as a
/// trait object that only [`timer`] creates, so an app that never turns timing on doesn't link
/// the timer, or wgpu's query-set code, at all.
pub(super) trait FrameTimer: std::fmt::Debug + Send + Sync {
    /// The latest timings read back, if any frame has come back yet.
    fn latest(&self) -> Option<&GpuTimings>;

    /// Collect completed readbacks without beginning another frame.
    fn collect(&mut self);

    /// Every frame's timings read back at the latest [`Self::begin`] or [`Self::collect`], oldest first.
    fn read(&self) -> &[GpuTimings];

    /// Reads back finished frames, then picks a readback for frame `frame` of `passes` running
    /// passes. `None` if every readback is still in flight: this frame goes untimed.
    fn begin(&mut self, device: &wgpu::Device, frame: u64, passes: usize) -> Option<FrameQueries<'_>>;

    /// Resolves the written timestamps of this frame's `passes` (in running order, with
    /// whether each was timed) into the frame's readback. Submit the returned command buffer
    /// after the frame's others, then call [`Self::submitted`].
    fn finish(
        &mut self,
        device: &wgpu::Device,
        passes: &mut dyn Iterator<Item = (&'static str, bool)>,
    ) -> Option<wgpu::CommandBuffer>;

    /// Starts reading back the frame [`Self::finish`] resolved, once it has been submitted.
    fn submitted(&mut self);
}

/// A timer for `gpu`, or `None` if the device can't take timestamps.
pub(super) fn timer(gpu: &GpuContext) -> Option<Box<dyn FrameTimer>> {
    PassTimer::new(gpu).map(|timer| Box::new(timer) as Box<dyn FrameTimer>)
}

/// Timestamp queries and their readbacks; see the module docs.
#[derive(Debug)]
struct PassTimer {
    query_set: wgpu::QuerySet,
    /// Pairs `query_set`, `resolve` and the readbacks hold.
    capacity: u32,
    resolve: wgpu::Buffer,
    readbacks: Vec<Readback>,
    encoder_writes: bool,
    /// Nanoseconds per timestamp tick.
    period: f32,
    /// The readback this frame writes, between `begin` and `submitted`.
    current: Option<usize>,
    latest: GpuTimings,
    /// The frames read back at the latest `begin`, oldest first: the first `read_count` of `read`,
    /// whose others are kept for their buffers.
    read: Vec<GpuTimings>,
    read_count: usize,
}

impl PassTimer {
    fn new(gpu: &GpuContext) -> Option<Self> {
        if !gpu.caps().timestamp_query {
            return None;
        }
        let encoder_writes = gpu.caps().features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        let (query_set, resolve, readbacks) = create(gpu.device(), INITIAL_PAIRS);
        Some(Self {
            query_set,
            capacity: INITIAL_PAIRS,
            resolve,
            readbacks,
            encoder_writes,
            period: gpu.queue().get_timestamp_period(),
            current: None,
            latest: GpuTimings { every_pass: encoder_writes, ..GpuTimings::default() },
            read: Vec::with_capacity(READBACKS),
            read_count: 0,
        })
    }

    /// Turns every mapped readback into timings, oldest frame first, each kept in `read` and the
    /// newest in `latest`.
    fn collect(&mut self) {
        self.read_count = 0;
        let mut mapped = [(0, 0); READBACKS];
        let mut count = 0;
        for (index, readback) in self.readbacks.iter().enumerate() {
            if readback.state.load(Ordering::Acquire) == MAPPED {
                mapped[count] = (readback.frame, index);
                count += 1;
            }
        }
        mapped[..count].sort_unstable();
        for &(frame, index) in &mapped[..count] {
            let readback = &self.readbacks[index];
            let used = readback_size(&readback.passes);
            // The buffer mapped successfully, so the range is available.
            if let Ok(bytes) = readback.buffer.get_mapped_range(..used) {
                if self.read.len() == self.read_count {
                    self.read.push(GpuTimings::default());
                }
                let timings = &mut self.read[self.read_count];
                self.read_count += 1;
                timings.frame = frame;
                let complete =
                    decode(&bytes, &readback.passes, readback.expected, self.period, &mut timings.passes);
                timings.every_pass = self.encoder_writes && complete;
                timings.every_timed_pass = every_timed_pass(&readback.passes, &timings.passes);
                timings.untimed.clone_from(&readback.untimed);
                timings.start = first_start(&bytes, &readback.passes, self.period);
                if frame > self.latest.frame {
                    copy_timings(timings, &mut self.latest);
                }
            }
            readback.buffer.unmap();
            readback.state.store(FREE, Ordering::Release);
        }
    }
}

/// `from` into `into`, keeping `into`'s buffers.
fn copy_timings(from: &GpuTimings, into: &mut GpuTimings) {
    into.frame = from.frame;
    into.passes.clone_from(&from.passes);
    into.every_pass = from.every_pass;
    into.every_timed_pass = from.every_timed_pass;
    into.untimed.clone_from(&from.untimed);
    into.start = from.start;
}

impl FrameTimer for PassTimer {
    fn collect(&mut self) {
        PassTimer::collect(self);
    }

    fn latest(&self) -> Option<&GpuTimings> {
        (self.latest.frame > 0).then_some(&self.latest)
    }

    fn read(&self) -> &[GpuTimings] {
        &self.read[..self.read_count]
    }

    fn begin(&mut self, device: &wgpu::Device, frame: u64, passes: usize) -> Option<FrameQueries<'_>> {
        self.collect();
        self.current = None;
        let passes = u32::try_from(passes).ok()?;
        if passes > wgpu::QUERY_SET_MAX_QUERIES / 2 {
            return None;
        }
        if passes > self.capacity {
            // Frames still in flight lose their timings; their buffers are dropped with them.
            self.capacity = passes.next_power_of_two().min(wgpu::QUERY_SET_MAX_QUERIES / 2);
            (self.query_set, self.resolve, self.readbacks) = create(device, self.capacity);
        }
        if passes > self.capacity {
            return None;
        }
        let index =
            self.readbacks.iter().position(|readback| readback.state.load(Ordering::Acquire) == FREE)?;
        self.readbacks[index].frame = frame;
        self.readbacks[index].expected = passes as usize;
        self.readbacks[index].passes.clear();
        self.current = Some(index);
        Some(FrameQueries { query_set: &self.query_set, encoder_writes: self.encoder_writes })
    }

    fn finish(
        &mut self,
        device: &wgpu::Device,
        passes: &mut dyn Iterator<Item = (&'static str, bool)>,
    ) -> Option<wgpu::CommandBuffer> {
        let readback = &mut self.readbacks[self.current?];
        let untimed = &mut readback.untimed;
        untimed.clear();
        let noted = passes.inspect(|&(name, written)| {
            if !written {
                untimed.push(name);
            }
        });
        readback.passes.extend(written_passes(noted));
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("pass timings") });
        for pass in &readback.passes {
            encoder.resolve_query_set(&self.query_set, pass.queries(), &self.resolve, pass.offset());
        }
        let used = readback_size(&readback.passes);
        if used > 0 {
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &readback.buffer, 0, used);
        }
        Some(encoder.finish())
    }

    fn submitted(&mut self) {
        let Some(index) = self.current.take() else { return };
        let readback = &self.readbacks[index];
        if readback.passes.is_empty() {
            self.latest.frame = readback.frame;
            self.latest.passes.clear();
            self.latest.every_pass = self.encoder_writes && readback.expected == 0;
            self.latest.every_timed_pass = false;
            self.latest.untimed.clone_from(&readback.untimed);
            self.latest.start = None;
            return;
        }
        readback.state.store(MAPPING, Ordering::Release);
        let state = Arc::clone(&readback.state);
        let used = readback_size(&readback.passes);
        readback.buffer.map_async(wgpu::MapMode::Read, ..used, move |result| {
            // A failed map (device lost, buffer dropped) frees the readback with nothing read.
            state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release);
        });
    }
}

/// Whether every written pair of `written` decoded into `decoded`, and there was one.
fn every_timed_pass(written: &[ResolvedPass], decoded: &[PassTime]) -> bool {
    !written.is_empty() && decoded.len() == written.len()
}

/// Fills `out` with the timed passes' times from resolved `bytes` at `period` nanoseconds
/// per tick. Pairs a backend left invalid (an end
/// before the start, or an error value) are dropped. Returns whether all expected graph
/// passes produced a valid pair.
fn decode(
    bytes: &[u8],
    passes: &[ResolvedPass],
    expected: usize,
    period: f32,
    out: &mut Vec<PassTime>,
) -> bool {
    out.clear();
    let timed =
        || passes.iter().filter_map(|pass| pair(bytes, pass).map(|(start, end)| (pass.name, start, end)));
    let Some(origin) = timed().map(|(_, start, _)| start).min() else { return expected == 0 };
    let nanos = |ticks: u64| nanos(ticks, period);
    let mut latest_end = origin;
    out.extend(timed().map(|(name, start, end)| {
        let exclusive = end.saturating_sub(start.max(latest_end));
        latest_end = latest_end.max(end);
        PassTime {
            name,
            start: nanos(start - origin),
            duration: nanos(end - start),
            exclusive: nanos(exclusive),
        }
    }));
    out.len() == expected
}

/// `pass`'s start and end ticks from resolved `bytes`, unless a backend left the pair invalid (an end before
/// the start, or an error value).
fn pair(bytes: &[u8], pass: &ResolvedPass) -> Option<(u64, u64)> {
    let ticks = |offset: usize| {
        let word: [u8; 8] = bytes[offset..offset + 8].try_into().expect("8 bytes");
        u64::from_le_bytes(word)
    };
    let offset = pass.offset() as usize;
    let (start, end) = (ticks(offset), ticks(offset + 8));
    (end >= start && end != u64::MAX).then_some((start, end))
}

/// `ticks` at `period` nanoseconds a tick.
fn nanos(ticks: u64, period: f32) -> Duration {
    Duration::from_nanos((ticks as f64 * f64::from(period)) as u64)
}

/// When the first of `passes`' valid pairs started, on the GPU's clock ([`GpuTimings::start`]).
fn first_start(bytes: &[u8], passes: &[ResolvedPass], period: f32) -> Option<Duration> {
    passes
        .iter()
        .filter_map(|pass| pair(bytes, pass))
        .map(|(start, _)| start)
        .min()
        .map(|start| nanos(start, period))
}

fn create(device: &wgpu::Device, pairs: u32) -> (wgpu::QuerySet, wgpu::Buffer, Vec<Readback>) {
    let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("pass timestamps"),
        ty: wgpu::QueryType::Timestamp,
        count: 2 * pairs,
    });
    let size = u64::from(pairs) * RESOLVE_ALIGNMENT;
    let resolve = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pass timestamp resolve"),
        size,
        usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readbacks = (0..READBACKS)
        .map(|_| Readback {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pass timestamp readback"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            state: Arc::new(AtomicU8::new(FREE)),
            frame: 0,
            expected: 0,
            passes: Vec::with_capacity(pairs as usize),
            untimed: Vec::with_capacity(pairs as usize),
        })
        .collect();
    (query_set, resolve, readbacks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_pairs_keep_their_aligned_slots() {
        let mut passes = Vec::new();
        for mask in 0u32..256 {
            passes.clear();
            let input = (0..8).map(|pair| ("pass", mask & (1 << pair) != 0));
            passes.extend(written_passes(input));
            let queries: Vec<_> = passes.iter().map(ResolvedPass::queries).collect();
            let written: Vec<_> = (0..8).filter(|pair| mask & (1 << pair) != 0).collect();
            let expected: Vec<_> = written.iter().map(|pair| 2 * pair..2 * pair + 2).collect();
            assert_eq!(queries, expected, "mask {mask:#x}");
            assert_eq!(passes.len(), mask.count_ones() as usize);
            let offsets: Vec<_> = passes.iter().map(ResolvedPass::offset).collect();
            let expected: Vec<_> = written.iter().map(|&pair| u64::from(pair) * RESOLVE_ALIGNMENT).collect();
            assert_eq!(offsets, expected, "mask {mask:#x}");
            assert_eq!(
                readback_size(&passes),
                u64::from(u32::BITS - mask.leading_zeros()) * RESOLVE_ALIGNMENT
            );
        }
        let empty: Vec<_> = written_passes(std::iter::empty()).collect();
        assert!(empty.is_empty());
        assert_eq!(readback_size(&empty), 0);
    }

    #[test]
    fn decode_reads_sparse_aligned_offsets_and_drops_invalid_pairs() {
        let passes: Vec<_> = written_passes(
            [
                ("first", true),
                ("unused", false),
                ("next", true),
                ("invalid", true),
                ("unused", false),
                ("last", true),
            ]
            .into_iter(),
        )
        .collect();
        assert_eq!(passes.iter().map(ResolvedPass::offset).collect::<Vec<_>>(), [0, 512, 768, 1280]);
        // Valid-looking data in unwritten slots must not appear in the sample.
        let bytes = resolved(&[(100, 200), (0, 0), (150, 400), (300, u64::MAX), (0, 0), (500, 600)]);
        let mut out = Vec::new();
        assert!(!decode(&bytes, &passes, 6, 1.0, &mut out));
        assert_eq!(out.iter().map(|pass| pass.name).collect::<Vec<_>>(), ["first", "next", "last"]);
        assert_eq!(out[1].exclusive, Duration::from_nanos(200));
        assert_eq!(out[2].start, Duration::from_nanos(400));
    }

    fn resolved(pairs: &[(u64, u64)]) -> Vec<u8> {
        let mut bytes = vec![0xaa; pairs.len() * RESOLVE_ALIGNMENT as usize];
        for (pair, &(start, end)) in pairs.iter().enumerate() {
            let offset = pair * RESOLVE_ALIGNMENT as usize;
            bytes[offset..offset + 8].copy_from_slice(&start.to_le_bytes());
            bytes[offset + 8..offset + 16].copy_from_slice(&end.to_le_bytes());
        }
        bytes
    }

    /// A frame's start is its earliest valid pair's, on the GPU's own clock, and its end that plus the span.
    #[test]
    fn a_frame_starts_at_its_earliest_valid_pair_on_the_gpus_clock() {
        let passes = [
            ResolvedPass { name: "first", pair: 0 },
            ResolvedPass { name: "second", pair: 1 },
            ResolvedPass { name: "invalid", pair: 2 },
        ];
        let bytes = resolved(&[(1_000, 1_400), (900, 2_000), (10, 5)]);
        let start = first_start(&bytes, &passes, 2.0);
        assert_eq!(start, Some(Duration::from_nanos(1_800)), "the earliest valid pair, in nanoseconds");
        let mut out = Vec::new();
        decode(&bytes, &passes, 3, 2.0, &mut out);
        let timings = GpuTimings { passes: out, start, ..GpuTimings::default() };
        assert_eq!(timings.end(), Some(Duration::from_nanos(4_000)));
        assert_eq!(first_start(&[], &[], 1.0), None);
        assert_eq!(GpuTimings::default().end(), None);
    }

    #[test]
    fn completeness_requires_every_expected_pair_to_decode() {
        let passes = [ResolvedPass { name: "first", pair: 0 }, ResolvedPass { name: "second", pair: 1 }];
        let valid = resolved(&[(10, 20), (30, 40)]);
        let mut out = Vec::new();
        assert!(decode(&valid, &passes, 2, 1.0, &mut out));
        assert_eq!(out.len(), 2);
        assert!(decode(&resolved(&[(0, 0), (30, 30)]), &passes, 2, 1.0, &mut out));
        assert_eq!(out.len(), 2, "zero timestamps and zero durations are valid");
        assert!(!decode(&valid, &passes, 3, 1.0, &mut out), "one graph pass was unwritten");
        for invalid in [(40, 30), (30, u64::MAX)] {
            assert!(!decode(&resolved(&[(10, 20), invalid]), &passes, 2, 1.0, &mut out));
            assert_eq!(out.len(), 1, "a partial sample remains available");
        }
        let mut both = Vec::new();
        assert!(decode(&valid, &passes, 2, 1.0, &mut both));
        assert!(every_timed_pass(&passes, &both), "every written pair decoded");
        assert!(!every_timed_pass(&passes, &both[..1]), "one written pair didn't");
        assert!(!every_timed_pass(&[], &[]), "no pass took timestamps, so there's no span");
        assert!(!decode(&[], &[], 1, 1.0, &mut out), "all expected pairs were unwritten");
        assert!(out.is_empty());
        assert!(decode(&[], &[], 0, 1.0, &mut out), "an empty graph is complete");
    }

    #[test]
    fn decodes_written_pairs_relative_to_the_first_start() {
        // Post starts before main ends, as on a tile-based GPU; bloom ends while post runs.
        let bytes = resolved(&[(1000, 1500), (1200, 4200), (5000, 4000), (1300, 2000)]);
        let passes: Vec<_> = ["main", "post", "broken", "bloom"]
            .into_iter()
            .enumerate()
            .map(|(pair, name)| ResolvedPass { name, pair: pair as u32 })
            .collect();
        let mut out = Vec::new();
        // 2 ns per tick.
        assert!(!decode(&bytes, &passes, 4, 2.0, &mut out));
        let ns = Duration::from_nanos;
        assert_eq!(
            out,
            [
                PassTime { name: "main", start: ns(0), duration: ns(1000), exclusive: ns(1000) },
                PassTime { name: "post", start: ns(400), duration: ns(6000), exclusive: ns(5400) },
                PassTime { name: "bloom", start: ns(600), duration: ns(1400), exclusive: ns(0) },
            ],
            "untimed and invalid pairs are dropped"
        );
        let timings = GpuTimings { frame: 3, passes: out, ..GpuTimings::default() };
        assert_eq!(timings.span(), ns(6400));
        assert_eq!(timings.get("post").map(|post| post.exclusive), Some(ns(5400)));
        assert_eq!(timings.get("uploads"), None);

        decode(
            &resolved(&[(10, 5)]),
            &[ResolvedPass { name: "only broken", pair: 0 }],
            1,
            1.0,
            &mut Vec::new(),
        );
        let mut empty = vec![PassTime { name: "stale", start: ns(0), duration: ns(1), exclusive: ns(1) }];
        assert!(decode(&[], &[], 0, 1.0, &mut empty));
        assert!(empty.is_empty(), "an empty frame clears the old timings");
    }
}
