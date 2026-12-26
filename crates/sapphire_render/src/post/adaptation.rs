//! Eye adaptation (M6 V4, m6-plan §3 "Atmosphere and exposure"; spec §5.12 "Eye adaptation"): the eye opens slowly
//! into a cave's dark and closes fast into daylight, inside a narrow band, so the authored grade still holds.
//!
//! - **What it measures** ([`PASS`], `post_adaptation.wgsl`): one compute pass at the head of post, before the bloom
//!   chain, over the frame post reads (temporal AA's resolve, or scene colour), before exposure: a 64 × 64 grid of
//!   its texels, one at each cell's center, reduced in one workgroup by a fixed tree to the log-mean luminance. Not
//!   bloom's smallest level, as the row first had it: the prefilter's soft knee passes nothing below the threshold
//!   less the knee's width, an exposed 0.5 at noon's key (threshold 1, knee 0.5) and 0.4 at midnight's (0.8, 0.5),
//!   where a lit mid-grey wall is about 0.18 and a cave's shade a tenth of that; so that level reads black over a
//!   dark cave and over a lamp-lit street alike, and its Karis weight leans on the darkest taps besides.
//! - **What it wants:** the frame's exposed log-mean (its mean in EV plus the authored exposure) held at [`KEY`],
//!   with a dead band of [`DEAD_BAND`] either side in which the authored exposure stands untouched, so a frame
//!   the look-dev artist keyed reads as keyed. Past it, the offset that brings the frame back to the band's edge,
//!   held within [`BAND`] (±0.75 EV, §3) of the authored exposure.
//! - **How it steps:** at most [`CLOSING_RATE`] (3 EV a second) down as the scene brightens, and [`OPENING_RATE`]
//!   (1 EV a second) up as it darkens: the decision's "rising at 3 EV a second and falling at 1" read as the scene's
//!   light rising and falling, the eye closing fast into daylight and opening slowly into the dark. The step's
//!   seconds are the presentation clock's (`FramePacket::time_seconds`, the world clock): a pause holds the eye and
//!   a fight's slow motion slows it, as they do every other reader of that clock, and a frame the renderer holds
//!   under a menu (M6 F7) draws no post at all, so it never steps. A hitstop doesn't hold it: a hitstop holds the
//!   struck entities' own clocks, never the world's, and it lasts a few ticks, too short for the eye to show it.
//!   At most [`MAX_STEP`] a frame, so a long load doesn't jump the eye.
//! - **Where it lives:** a 32-byte buffer kept across frames ([`AdaptationState`]): no readback on the frame's
//!   path, no stall. The pass writes the exposure multiplier into post's own constants (`PostUniforms::composite`'s
//!   x), after the frame's upload: the bloom prefilter, the fused pass and its variants and bends read the adapted
//!   exposure from where they always read the authored one, so not one of their pipelines changes. The lens flare's
//!   step (M6 V10b, the `flare` module) measures its bodies before exposure, so it needs nothing from here. At no offset it writes exactly what the CPU wrote, so a frame inside the
//!   dead band draws the bytes it drew without adaptation.
//! - **What keeps the authored exposure:** temporal AA's resolve weights by it (a reciprocal weight whose knee a
//!   0.75 EV shift barely moves, and the resolve runs before post measures); effects drawn after the resolve take
//!   1 / authored, so their glow moves with the band as the world does; an inset and a cut-in expose by their own
//!   view's exposure, as they always did.
//! - **Determinism:** a new renderer's first frame starts at the authored exposure and steps by the frame clock's
//!   seconds; the same frames in the same order give the same bits. A camera cut (`ViewData::cut`: a new shot, a
//!   trip's wipe, a zone's arrival) settles the eye at once at what its frame wants, as temporal AA starts its
//!   history again, rather than carrying the last shot's eye into it. A tier change in place is a cut (the renderer
//!   starts its history again), so its first frame settles too, rather than starting at the authored exposure. So
//!   does every frame of a still preview (`Renderer::settle_eye`: the editor's look-dev panes and its viewport with
//!   no run playing, photo mode over its held fight), whose clock never moves.
//! - **What it can't read:** a texel that isn't finite is dropped before the sum, by its bits (WGSL may assume no
//!   NaN), and a frame with none to read holds the eye where it was, neither stepping nor settling, and keeps the
//!   last reading: a cut or settle asked of it is owed, on the GPU, to the next frame that reads, which settles. A
//!   state that isn't finite or has left the band starts over at the authored exposure. The stats count both, and
//!   flag a value read back that isn't finite.
//! - **Captures:** every capture command keeps the authored exposure unless asked (`QualitySettings::adaptation`):
//!   the sandbox's `--capture` and contact sheets, `--game` ones included, unless `--adaptation on`, and game_app's
//!   own `--capture`, so every golden from before draws as it did. A live-link capture (the sandbox's `--offscreen`
//!   serve, or a running game's) draws as the run does, at the tier's.
//! - **Tiers:** `adaptation` in `tiers.ron`: on for Desktop-High, Desktop-Low and Mobile-High, which build its one
//!   compute pipeline with the renderer (a tier change in place builds it with the new renderer, off the frame);
//!   off on Mobile-Low, which builds no pipeline and dispatches nothing and keeps the authored exposure (the
//!   shader's code is in every tier's post module, unused there).
//! - **Counters (R9):** whether the pass ran ([`PostStats::adaptation`](super::PostStats::adaptation)), and the
//!   offset, the exposed mean and what it stepped toward, read back for stats only, a few frames late
//!   ([`AdaptationStats`]).

use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use bytemuck::{Pod, Zeroable};
use sapphire_rhi::wgpu;

use crate::bind_cache::CachedBindGroup;
use crate::graph::{FrameGraph, TextureId};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};

/// The pass's name in the frame graph: its GPU timing scope, which the bench reports as a row of its own.
pub const PASS: &str = "eye adaptation";

/// How far the adapted exposure may stray from the authored one, in EV either side (m6-plan §3).
pub const BAND: f32 = 0.75;
/// How fast the offset falls as the scene brightens, in EV a second: the eye closing into daylight (§3's "rising at
/// 3 EV a second", the scene's light rising).
pub const CLOSING_RATE: f32 = 3.0;
/// How fast it rises as the scene darkens, in EV a second: the eye opening into the dark (§3's "falling at 1").
pub const OPENING_RATE: f32 = 1.0;
/// The exposed log-mean luminance the eye holds a frame at, in EV (log2 of the mean's luminance after the authored
/// exposure): about the middle of what the look-dev town reads on its `wide`, `street`, `hero` and `down` shots at
/// 07:00, 13:00, 19:45 and 23:00 on Desktop-High (from -2.39 EV, `down` at noon, to -4.10, `down` at dusk).
pub const KEY: f32 = -3.0;
/// How far either side of [`KEY`] a frame's exposed log-mean may sit with the authored exposure untouched, in EV:
/// wide enough that every one of those sixteen town frames reads as keyed (offset 0), and the nature zone's open
/// meadow at noon (-1.94 to -2.74 EV along the cave mouth's walk) and at dusk (-3.04) too.
pub const DEAD_BAND: f32 = 1.25;
/// The most seconds one frame steps: a frame after a long load moves the eye no further than a slow frame's.
pub const MAX_STEP: f32 = 0.25;

/// A pass's clock across frames (eye adaptation's, and the lens flare's step, M6 V10b): the presentation clock at
/// the last frame that ran, and at the frame prepared since, taken once that frame ran. A frame lost before it ran
/// steps nothing, so the next steps from the last that ran, as a state on the GPU does.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct StepClock {
    last: Option<f64>,
    prepared: Option<f64>,
}

impl StepClock {
    /// At the start of a prepared frame: whether the frame before ran, so its clock is the one the next steps from.
    pub(super) fn settle(&mut self, ran: bool) {
        let prepared = self.prepared.take();
        if ran && prepared.is_some() {
            self.last = prepared;
        }
    }

    /// The seconds the frame at `time` steps from the last that ran, within 0 and [`MAX_STEP`] (none for a clock
    /// that isn't finite or went back); `None` before any frame ran.
    pub(super) fn step(&mut self, time: f64) -> Option<f32> {
        let seconds = self.last.map(|last| {
            let seconds = (time - last) as f32;
            if seconds.is_finite() { seconds.clamp(0.0, MAX_STEP) } else { 0.0 }
        });
        self.prepared = time.is_finite().then_some(time);
        seconds
    }
}

/// The shader's own numbers, which the shader tests hold it to.
#[cfg(test)]
pub(crate) mod grid {
    /// The grid's points a side (`post_adaptation.wgsl`'s `ADAPTATION_GRID`): 64 × 64, a cell's center each.
    pub(crate) const GRID: u32 = 64;
    /// Luminance below this reads as this (`ADAPTATION_FLOOR`): black has a finite logarithm.
    pub(crate) const FLOOR: f32 = 1.0 / 65_536.0;
}

/// The offset a frame asks for, from its exposed log-mean luminance `exposed` (EV): none inside the dead band about
/// the key, past it what brings the frame back to the band's edge, within [`BAND`]. The CPU model of the pass.
pub fn wanted(exposed: f32) -> f32 {
    let away = KEY - exposed;
    (away.signum() * (away.abs() - DEAD_BAND).max(0.0)).clamp(-BAND, BAND)
}

/// The offset after a frame of `seconds` stepping from `offset` toward `wanted`, at the rates and within the band.
/// The CPU model of the pass's step.
pub fn step(offset: f32, wanted: f32, seconds: f32) -> f32 {
    let moved = (wanted - offset).clamp(-CLOSING_RATE * seconds, OPENING_RATE * seconds);
    (offset + moved).clamp(-BAND, BAND)
}

/// The pass's constants (WGSL `AdaptationUniforms` in `post_adaptation.wgsl`, group 0 binding 5).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct AdaptationUniforms {
    /// x: the authored exposure in EV; y: its multiplier as post's constants hold it; z: the seconds this frame steps;
    /// w: the frame's [`Mode`].
    pub exposure: [f32; 4],
    /// x: the band; y: the closing rate; z: the opening rate.
    pub rates: [f32; 4],
    /// x: the key; y: the dead band.
    pub key: [f32; 4],
    /// x: the word of post's constants holding the exposure multiplier.
    pub words: [u32; 4],
}

/// What lives across frames on the GPU (WGSL `AdaptationState`, group 0 binding 6).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct AdaptationState {
    /// The offset from the authored exposure, in EV.
    pub offset: f32,
    /// The last frame's exposed log-mean luminance, in EV (the last that read, after one with nothing to read).
    pub exposed: f32,
    /// The offset it stepped toward.
    pub wanted: f32,
    /// Frames stepped since the last start.
    pub steps: u32,
    /// The grid's points the last frame dropped as not finite.
    pub dropped: u32,
    /// How often a state that wasn't finite or had left the band started over.
    pub resets: u32,
    /// 1 while a settle is owed: one was asked on a frame with nothing to read, so the next frame that reads settles.
    pub owed: u32,
    pub pad1: u32,
}

/// How a frame moves the eye (`AdaptationUniforms::exposure`'s w).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// From where it was, at the rates, by the frame's seconds.
    Step,
    /// From the authored exposure: a renderer's first frame.
    Start,
    /// At once at what the frame wants, with no rate: the first frame after a camera cut (a new shot, a trip's
    /// wipe, a zone's arrival), as temporal AA starts its history again, and a still preview's every frame.
    Settle,
}

impl Mode {
    fn word(self) -> f32 {
        match self {
            Self::Step => 0.0,
            Self::Start => 1.0,
            Self::Settle => 2.0,
        }
    }
}

const STATE_BYTES: u64 = size_of::<AdaptationState>() as u64;

/// What eye adaptation did, read back a few frames late for stats alone (R9): all zero on a tier without it, and all
/// but [`Self::prepared`] before the first reading. Milli-EV, so the renderer's stats stay comparable for equality.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdaptationStats {
    /// The frame read, numbered from 1 by the renderer's post; 0 before any reading.
    pub frame: u64,
    /// The frames the renderer's post has prepared, numbered as [`Self::frame`] is: a reading of a frame prepared
    /// after a change, its `frame` past the count at the change, is one of what the change draws.
    pub prepared: u64,
    /// The offset from the authored exposure, in thousandths of an EV.
    pub offset_milli_ev: i32,
    /// The frame's exposed log-mean luminance, in thousandths of an EV: on a frame with nothing finite to read
    /// (`dropped` is the whole grid), the last frame's that read, or 0 EV on a brand-new state's first frame (a
    /// cut, a tier change or the weather pane's first still frame with nothing finite reads the zeroed state).
    pub exposed_milli_ev: i32,
    /// The offset it stepped toward: on a frame with nothing to read, the last reading's; the eye held its offset.
    pub wanted_milli_ev: i32,
    /// Frames stepped since the renderer's first.
    pub steps: u32,
    /// The grid's points that frame dropped as not finite (a NaN or an infinity in the frame post reads).
    pub dropped: u32,
    /// How often a state that wasn't finite or had left the band started over at the authored exposure.
    pub resets: u32,
    /// A value read back wasn't finite: the milli-EV fields read 0 then, and this says they're not a reading.
    pub non_finite: bool,
}

impl AdaptationStats {
    /// The offset in EV.
    pub fn offset(&self) -> f32 {
        self.offset_milli_ev as f32 / 1000.0
    }
}

fn milli(ev: f32) -> i32 {
    if ev.is_finite() { (ev * 1000.0).round() as i32 } else { 0 }
}

/// Readbacks in flight at most; a frame finding none free goes unread.
const READBACKS: usize = 3;
const FREE: u8 = 0;
/// A frame's pass copied the state into it; mapped once that frame is known to have run.
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;

#[derive(Debug)]
struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    frame: u64,
}

/// What the pass's pipeline is built with, but post's module: kept to build it again from new shader sources.
#[derive(Clone, Debug)]
pub(crate) struct AdaptationBuilder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    builds: PipelineBuilds,
}

impl AdaptationBuilder {
    /// The pass's pipeline from post's `module`.
    pub(crate) fn build(&self, module: &wgpu::ShaderModule) -> wgpu::ComputePipeline {
        self.builds.compute(
            &self.device,
            PipelineFamily::Post,
            &wgpu::ComputePipelineDescriptor {
                label: Some(PASS),
                layout: Some(&self.layout),
                module,
                entry_point: Some("cs_eye_adaptation"),
                compilation_options: Default::default(),
                cache: self.builds.cache(),
            },
        )
    }
}

/// Eye adaptation's pass, its buffers and its readbacks: built with post on a tier that has it, and on no other.
#[derive(Debug)]
pub(crate) struct EyeAdaptation {
    builder: AdaptationBuilder,
    pipeline: wgpu::ComputePipeline,
    uniforms: wgpu::Buffer,
    prepared: AdaptationUniforms,
    state: wgpu::Buffer,
    /// Group 0: the constants, the state and post's own constants as words.
    shared: wgpu::BindGroup,
    /// Group 1's layout: the frame post reads.
    scene_layout: wgpu::BindGroupLayout,
    scene_group: CachedBindGroup<1>,
    readbacks: Vec<Readback>,
    /// The readback this frame copies into, if one was free.
    current: Option<usize>,
    /// The presentation clock: before the first frame that ran, the eye starts at the authored exposure.
    clock: StepClock,
    frames: u64,
    latest: AdaptationStats,
}

impl EyeAdaptation {
    /// The pass, its pipeline built from post's `module`, writing post's constants in `post_uniforms` (which needs
    /// storage use).
    pub(crate) fn new(
        device: &wgpu::Device,
        builds: &PipelineBuilds,
        module: &wgpu::ShaderModule,
        post_uniforms: &wgpu::Buffer,
    ) -> Self {
        let buffer = |binding, ty, size: u64| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size),
            },
            count: None,
        };
        let storage = wgpu::BufferBindingType::Storage { read_only: false };
        let shared_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(PASS),
            entries: &[
                buffer(5, wgpu::BufferBindingType::Uniform, size_of::<AdaptationUniforms>() as u64),
                buffer(6, storage, STATE_BYTES),
                buffer(7, storage, post_uniforms.size()),
            ],
        });
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("eye adaptation scene"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(PASS),
            bind_group_layouts: &[Some(&shared_layout), Some(&scene_layout)],
            immediate_size: 0,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("eye adaptation uniforms"),
            size: size_of::<AdaptationUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Zeroed by wgpu: no offset until the first frame starts over anyway.
        let state = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("eye adaptation state"),
            size: STATE_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let shared = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(PASS),
            layout: &shared_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 5, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: state.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: post_uniforms.as_entire_binding() },
            ],
        });
        let readbacks = (0..READBACKS)
            .map(|_| Readback {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("eye adaptation readback"),
                    size: STATE_BYTES,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                state: Arc::new(AtomicU8::new(FREE)),
                frame: 0,
            })
            .collect();
        let builder = AdaptationBuilder { device: device.clone(), layout, builds: builds.clone() };
        Self {
            pipeline: builder.build(module),
            builder,
            uniforms,
            prepared: AdaptationUniforms::default(),
            state,
            shared,
            scene_layout,
            scene_group: CachedBindGroup::default(),
            readbacks,
            current: None,
            clock: StepClock::default(),
            frames: 0,
            latest: AdaptationStats::default(),
        }
    }

    /// What builds the pipeline again from new shader sources (shader hot reload).
    pub(crate) fn builder(&self) -> AdaptationBuilder {
        self.builder.clone()
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: wgpu::ComputePipeline) {
        self.pipeline = pipeline;
    }

    /// At the start of a prepared frame: whether the frame before ran (`ran`), so a readback it copied into is
    /// mapped, now that it was submitted, and its clock is the one the next frame steps from.
    pub(crate) fn settle(&mut self, ran: bool) {
        self.clock.settle(ran);
        for readback in &self.readbacks {
            if readback.state.load(Ordering::Acquire) != COPIED {
                continue;
            }
            if !ran {
                readback.state.store(FREE, Ordering::Release);
                continue;
            }
            readback.state.store(MAPPING, Ordering::Release);
            let state = Arc::clone(&readback.state);
            readback.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                // A failed map (device lost, buffer dropped) frees the readback with nothing read.
                state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release);
            });
        }
    }

    /// Takes the frame: reads every mapped readback, keeping the newest, takes a free one for this frame, and prepares
    /// the pass's constants: the authored exposure `exposure` (EV) and its `multiplier` as post's constants hold
    /// it, at `word` of them, stepping by the presentation clock `time` (seconds), or settling at once at what the
    /// frame wants if `settle` (a cut, a still preview).
    pub(crate) fn prepare(
        &mut self,
        (exposure, multiplier): (f32, f32),
        (time, settle): (f64, bool),
        word: u32,
    ) {
        for readback in &mut self.readbacks {
            if readback.state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            if readback.frame > self.latest.frame {
                // The buffer mapped successfully, so the range is available.
                if let Ok(bytes) = readback.buffer.get_mapped_range(..) {
                    let read: AdaptationState = bytemuck::pod_read_unaligned(&bytes[..STATE_BYTES as usize]);
                    self.latest = AdaptationStats {
                        frame: readback.frame,
                        prepared: self.frames,
                        offset_milli_ev: milli(read.offset),
                        exposed_milli_ev: milli(read.exposed),
                        wanted_milli_ev: milli(read.wanted),
                        steps: read.steps,
                        dropped: read.dropped,
                        resets: read.resets,
                        non_finite: ![read.offset, read.exposed, read.wanted].iter().all(|ev| ev.is_finite()),
                    };
                }
            }
            readback.buffer.unmap();
            readback.state.store(FREE, Ordering::Release);
        }
        self.frames += 1;
        self.current =
            self.readbacks.iter().position(|readback| readback.state.load(Ordering::Acquire) == FREE);
        if let Some(index) = self.current {
            self.readbacks[index].frame = self.frames;
        }
        let seconds = self.clock.step(time);
        let mode = match (settle, seconds) {
            (true, _) => Mode::Settle,
            (false, None) => Mode::Start,
            (false, Some(_)) => Mode::Step,
        };
        self.prepared = AdaptationUniforms {
            exposure: [exposure, multiplier, seconds.unwrap_or(0.0), mode.word()],
            rates: [BAND, CLOSING_RATE, OPENING_RATE, 0.0],
            key: [KEY, DEAD_BAND, 0.0, 0.0],
            words: [word, 0, 0, 0],
        };
    }

    /// The graph uploads these with post's other constants only when it runs.
    pub(super) fn uniforms(&self) -> (AdaptationUniforms, wgpu::Buffer) {
        (self.prepared, self.uniforms.clone())
    }

    /// The newest frame read back, with the frames prepared so far.
    pub(crate) fn latest(&self) -> AdaptationStats {
        AdaptationStats { prepared: self.frames, ..self.latest }
    }

    /// Adds the pass to `graph`, reading `input`, the frame post reads, before the passes that read post's constants.
    pub(crate) fn add_pass<'f>(&'f mut self, graph: &mut FrameGraph<'f>, input: TextureId, labels: bool) {
        let Self {
            ref builder,
            ref pipeline,
            ref state,
            ref shared,
            ref scene_layout,
            ref mut scene_group,
            ..
        } = *self;
        let readback = self.current.map(|index| &self.readbacks[index]);
        graph.add_pass(PASS).read(input).side_effect().record(move |ctx| {
            let label = labels.then_some(PASS);
            let scene = scene_group.get(&builder.device, label, scene_layout, &[ctx.view(input)]);
            {
                let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label,
                    timestamp_writes: ctx.compute_timestamp_writes(),
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, shared, &[]);
                pass.set_bind_group(1, scene, &[]);
                pass.dispatch_workgroups(1, 1, 1);
            }
            if let Some(readback) = readback {
                ctx.encoder.copy_buffer_to_buffer(state, 0, &readback.buffer, 0, STATE_BYTES);
                readback.state.store(COPIED, Ordering::Release);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dead_band_keeps_the_authored_exposure_and_the_band_holds_the_rest() {
        for exposed in [KEY, KEY - DEAD_BAND, KEY + DEAD_BAND, KEY + 0.3, KEY - 1.2] {
            assert_eq!(wanted(exposed), 0.0, "{exposed}");
        }
        // A cave: darker than the band's floor opens up, at most the band.
        assert!((wanted(KEY - DEAD_BAND - 0.5) - 0.5).abs() < 1e-6);
        assert_eq!(wanted(KEY - DEAD_BAND - 4.0), BAND);
        // Daylight past the band's ceiling closes down.
        assert!((wanted(KEY + DEAD_BAND + 0.25) + 0.25).abs() < 1e-6);
        assert_eq!(wanted(KEY + DEAD_BAND + 9.0), -BAND);
    }

    #[test]
    fn the_eye_opens_at_one_ev_a_second_and_closes_at_three() {
        // Opening: a second of frames reaches 0.75 only after 0.75 s.
        let mut offset = 0.0;
        for _ in 0..30 {
            offset = step(offset, BAND, 1.0 / 60.0);
        }
        assert!((offset - 0.5).abs() < 1e-5, "{offset}");
        // Closing from the top of the band to the bottom takes half a second.
        let mut offset = BAND;
        for _ in 0..15 {
            offset = step(offset, -BAND, 1.0 / 60.0);
        }
        assert!((offset - (BAND - 0.75)).abs() < 1e-5, "{offset}");
        for _ in 0..15 {
            offset = step(offset, -BAND, 1.0 / 60.0);
        }
        assert!((offset + BAND).abs() < 1e-5, "{offset}");
        // No time, no step; the band holds whatever is wanted.
        assert_eq!(step(0.3, -BAND, 0.0), 0.3);
        assert_eq!(step(0.7, 5.0, 1.0), BAND);
    }

    #[test]
    fn stats_round_to_milli_ev_and_read_nothing_odd() {
        assert_eq!(milli(0.12345), 123);
        assert_eq!(milli(-0.75), -750);
        assert_eq!(milli(f32::NAN), 0);
        assert_eq!(AdaptationStats { offset_milli_ev: -250, ..Default::default() }.offset(), -0.25);
    }
}
