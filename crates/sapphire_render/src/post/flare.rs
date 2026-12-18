//! The lens flares' eased visibility (M6 V10b; spec §5.12 "Lens flares"): how much of the sun's and the moon's
//! discs the frame shows, measured on the frame and eased over [`EASE_SECONDS`], so a pillar, a branch or a
//! character crossing a body dims its flare without a pop and a flicker of the measure doesn't reach it.
//!
//! - **What it measures** ([`PASS`], `cs_lens_flare` in `post_adaptation.wgsl`): five taps within half of each
//!   body's disc in the frame post reads, before exposure, over what a fully visible disc shows there (half its own
//!   luminance, `layers::FLARE_VISIBLE_SHARE`), as the fused pass's vertex shader measured the sun before. Both are
//!   before exposure, so eye adaptation (M6 V4) moves neither, and the pass reads nothing it writes.
//! - **How it eases:** each frame the eased visibility moves [`share`] of the way to the frame's measure: after
//!   [`EASE_SECONDS`] a change has [`EASE_LEFT`] of its way left, whatever the frame rate, as an exponential on the
//!   seconds the frame steps ([`eased`] is the CPU model). A body the frame has no disc of (below the horizon, behind
//!   the camera, a flare at no intensity) is out at once; one off screen measures 0 and eases out.
//! - **On which clock:** the presentation clock (`FramePacket::time_seconds`), as eye adaptation's
//!   ([`StepClock`], shared): a pause holds the flare where it was, a fight's slow motion
//!   slows its easing, and a frame held under a menu (M6 F7) draws no post at all, so it never steps. A hitstop holds
//!   the struck entities' clocks, never this one. At most [`MAX_STEP`](super::adaptation::MAX_STEP) a frame.
//! - **Where the step lives:** a 16-byte buffer kept across frames ([`FlareState`]), on the GPU: no readback on the
//!   frame's path, so a frame's flare is this frame's measure eased, never a frame or more late, and the same frames
//!   in the same order give the same bits. The pass writes the eased visibilities into post's own constants
//!   (`PostUniforms::flare`'s w, `flare_moon_light`'s w), after the frame's upload and after eye adaptation, as eye
//!   adaptation writes its exposure: the fused pass reads them as uniforms. Eye adaptation's own dispatch can't host
//!   it: that runs only on the tiers with adaptation, and no capture asks for it, while every tier and capture draws
//!   the flare.
//! - **When it starts over:** a renderer's first frame with a flare, the first after frames without one, a camera cut
//!   and every frame of a still preview take the frame's measure at once, as eye adaptation settles.
//! - **What it costs:** one workgroup of one invocation reading ten bilinear taps, on frames with a flare; none
//!   without. Its one compute pipeline builds with the compositing layers' variants (`Slot::Flare`), so a frame
//!   whose flare comes on builds nothing.

use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use sapphire_rhi::wgpu;

use super::adaptation::StepClock;
use crate::bind_cache::CachedBindGroup;
use crate::graph::{FrameGraph, TextureId};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};

/// The pass's name in the frame graph and its GPU timing scope.
pub const PASS: &str = "lens flare";

/// How long a change in a body's visibility takes to ease in, in seconds of the presentation clock: after it,
/// [`EASE_LEFT`] of the way is left.
pub const EASE_SECONDS: f32 = 0.15;
/// The share of a change's way left after [`EASE_SECONDS`].
pub const EASE_LEFT: f32 = 0.05;

/// The share of the way to the frame's measure a frame of `seconds` moves the eased visibility: 0 for none, toward 1
/// for a long one. The CPU model of the pass's step, with [`eased`].
pub fn share(seconds: f32) -> f32 {
    if seconds.is_finite() && seconds > 0.0 { 1.0 - EASE_LEFT.powf(seconds / EASE_SECONDS) } else { 0.0 }
}

/// The eased visibility after a frame that moves `share` of the way from `eased` to `measured`. The CPU model of
/// the pass's step: a share of 1 (a start) takes the measure exactly.
pub fn eased(eased: f32, measured: f32, share: f32) -> f32 {
    let from = if eased.is_finite() && share < 1.0 { eased } else { measured };
    from + (measured - from) * share
}

/// The pass's constants (WGSL `FlareUniforms` in `post_adaptation.wgsl`, group 0 binding 8).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct FlareUniforms {
    /// x: the [`share`] this frame moves (1 starts over).
    pub step: [f32; 4],
    /// Words of post's constants it reads: x the frame's aspect, y the sun's disc, z the moon's.
    pub reads: [u32; 4],
    /// Words it writes: x the sun's eased visibility, y the moon's.
    pub writes: [u32; 4],
}

/// What lives across frames on the GPU (WGSL `FlareState`, group 0 binding 9).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct FlareState {
    /// The sun's eased visibility, 0 to 1.
    pub sun: f32,
    /// The moon's.
    pub moon: f32,
    /// What the last frame measured of the sun.
    pub sun_measured: f32,
    /// And of the moon.
    pub moon_measured: f32,
}

const STATE_BYTES: u64 = size_of::<FlareState>() as u64;

/// The pass's group layouts: its buffers and post's sampler, and the frame it reads.
pub(super) fn layouts(device: &wgpu::Device, post_uniforms: u64) -> [wgpu::BindGroupLayout; 2] {
    let compute = wgpu::ShaderStages::COMPUTE;
    let buffer = |binding, ty, size: u64| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: compute,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size),
        },
        count: None,
    };
    let storage = wgpu::BufferBindingType::Storage { read_only: false };
    let shared = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(PASS),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: compute,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            buffer(7, storage, post_uniforms),
            buffer(8, wgpu::BufferBindingType::Uniform, size_of::<FlareUniforms>() as u64),
            buffer(9, storage, STATE_BYTES),
        ],
    });
    let scene = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("lens flare scene"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: compute,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    [shared, scene]
}

/// The pass's pipeline from post's `module`, reading `layouts` ([`layouts`]).
pub(super) fn pipeline(
    device: &wgpu::Device,
    builds: &PipelineBuilds,
    layouts: &[wgpu::BindGroupLayout; 2],
    module: &wgpu::ShaderModule,
) -> wgpu::ComputePipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(PASS),
        bind_group_layouts: &[Some(&layouts[0]), Some(&layouts[1])],
        immediate_size: 0,
    });
    builds.compute(
        device,
        PipelineFamily::Post,
        &wgpu::ComputePipelineDescriptor {
            label: Some(PASS),
            layout: Some(&layout),
            module,
            entry_point: Some("cs_lens_flare"),
            compilation_options: Default::default(),
            cache: builds.cache(),
        },
    )
}

/// The flare's step: its constants, its state and their group, on every post pass (a few bytes); its pipeline is
/// post's, built with the compositing layers.
#[derive(Debug)]
pub(crate) struct FlareStep {
    uniforms: wgpu::Buffer,
    #[cfg_attr(not(test), expect(dead_code, reason = "its group keeps it alive; tests read it back"))]
    state: wgpu::Buffer,
    /// Group 0: post's sampler, post's constants as words, the step's constants and its state.
    shared: wgpu::BindGroup,
    scene_group: CachedBindGroup<1>,
    clock: StepClock,
    /// The last frame that ran stepped the flare: the state holds a live visibility the next frame eases from.
    live: bool,
    /// The frame prepared last steps it, taken as [`Self::live`] once that frame ran.
    stepping: Option<bool>,
}

impl FlareStep {
    /// The step's buffers, writing post's constants in `post_uniforms` (which needs storage use), reading with post's
    /// `sampler`, grouped by `layout` (the first of [`layouts`]).
    pub(crate) fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        post_uniforms: &wgpu::Buffer,
    ) -> Self {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens flare uniforms"),
            size: size_of::<FlareUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let state = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens flare state"),
            size: STATE_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let shared = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(PASS),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 7, resource: post_uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 8, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 9, resource: state.as_entire_binding() },
            ],
        });
        Self {
            uniforms,
            state,
            shared,
            scene_group: CachedBindGroup::default(),
            clock: StepClock::default(),
            live: false,
            stepping: None,
        }
    }

    /// At the start of a prepared frame: whether the frame before ran, so what it stepped is the state's.
    pub(crate) fn settle(&mut self, ran: bool) {
        self.clock.settle(ran);
        if let Some(stepping) = self.stepping.take()
            && ran
        {
            self.live = stepping;
        }
    }

    /// Takes the frame: whether it steps the flare (`stepping`: a body with a flare stands in front of the camera),
    /// by the presentation clock `time` (seconds), or starting over at the frame's measure if `settle` (a cut, a
    /// still preview); `words` are post's constants' it reads and writes ([`FlareUniforms`]).
    pub(crate) fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        stepping: bool,
        (time, settle): (f64, bool),
        (reads, writes): ([u32; 3], [u32; 2]),
    ) {
        let seconds = self.clock.step(time);
        self.stepping = Some(stepping);
        if !stepping {
            self.scene_group = CachedBindGroup::default();
            return;
        }
        let share = match seconds {
            Some(seconds) if self.live && !settle => share(seconds),
            _ => 1.0,
        };
        let uniforms = FlareUniforms {
            step: [share, 0.0, 0.0, 0.0],
            reads: [reads[0], reads[1], reads[2], 0],
            writes: [writes[0], writes[1], 0, 0],
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
    }

    /// Whether the frame prepared last steps the flare.
    pub(crate) fn stepping(&self) -> bool {
        self.stepping == Some(true)
    }

    /// Adds the pass to `graph`, reading `input`, the frame post reads, with `pipeline`, after eye adaptation's and
    /// before the passes that read post's constants.
    pub(crate) fn add_pass<'f>(
        &'f mut self,
        graph: &mut FrameGraph<'f>,
        input: TextureId,
        (pipeline, scene_layout): (&'f wgpu::ComputePipeline, &'f wgpu::BindGroupLayout),
        device: &'f wgpu::Device,
        labels: bool,
    ) {
        let Self { ref shared, ref mut scene_group, .. } = *self;
        graph.add_pass(PASS).read(input).side_effect().record(move |ctx| {
            let label = labels.then_some(PASS);
            let scene = scene_group.get(device, label, scene_layout, &[ctx.view(input)]);
            let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label,
                timestamp_writes: ctx.compute_timestamp_writes(),
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, shared, &[]);
            pass.set_bind_group(1, scene, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        });
    }

    /// The state on the GPU now, read back with a wait: tests only.
    #[cfg(test)]
    pub(crate) fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> FlareState {
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens flare readback"),
            size: STATE_BYTES,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&self.state, 0, &readback, 0, STATE_BYTES);
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("the readback maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
        let bytes = readback.get_mapped_range(..).expect("the readback is mapped");
        bytemuck::pod_read_unaligned(&bytes[..STATE_BYTES as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_eases_in_over_its_seconds_whatever_the_frame_rate() {
        // After EASE_SECONDS, EASE_LEFT of the way is left, at 60, 40 and 120 frames a second alike.
        for rate in [60.0_f32, 40.0, 120.0] {
            let frames = (EASE_SECONDS * rate).round() as usize;
            let mut visibility = 1.0;
            for _ in 0..frames {
                visibility = eased(visibility, 0.0, share(1.0 / rate));
            }
            assert!((visibility - EASE_LEFT).abs() < 1e-4, "{rate} fps: {visibility}");
        }
        // No time holds it; a start takes the measure exactly, as does a kept value that isn't finite.
        assert_eq!(share(0.0), 0.0);
        assert_eq!(share(f32::NAN), 0.0);
        assert_eq!(eased(0.3, 0.9, 0.0), 0.3);
        assert_eq!(eased(0.3, 0.712_345, 1.0), 0.712_345);
        assert_eq!(eased(f32::NAN, 0.25, 0.4), 0.25);
        // A frame moves part of the way, never past it.
        let half = eased(0.0, 1.0, share(1.0 / 60.0));
        assert!(half > 0.2 && half < 0.35, "{half}");
    }
}
