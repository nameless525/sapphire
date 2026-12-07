//! Falling rain and snow, and the shelter they fall past (M6 W6, spec §5.12 and §5.21).
//!
//! # What falls
//!
//! The packet's [`PrecipitationFrame`] holds the weather frame's layers (`WeatherFrame::precipitation`, at most
//! [`MAX_LAYERS`], each a kind, a density, a size and a speed against the kind's look), resolved by the stage
//! (R4). Each layer the renderer can draw is **one instanced draw** of `precipitation.wgsl`, its kind by the
//! draw's own uniform, so a transition from rain to snow is two draws through the one pipeline. A drop is four
//! vertices and a hash: its slot's cycle picks where it starts in a box about the camera (N8a's
//! `procedural_particles.wgsl`: the hash and the wrap), it falls and drifts in the frame's wind (Y1's
//! `wind.wgsl`, sampled once a drop where it falls) for one fall through the box, and is born elsewhere, so the
//! wind bends the rain in closed form without any drop leaping as a gust swells. The box wraps the world's
//! drops through it: moving the camera moves none of them, and a frame is a function of its time and its eye
//! alone, nothing kept between frames. Rain draws as streaks along its fall; snow as soft flakes that flutter.
//! Y5 adds hail and dust to the same draw; until then a layer of either draws nothing.
//!
//! How many drops a tier draws at a layer's full density is `tiers.ron`'s ([`PrecipitationSettings`]): 8,000,
//! 6,000, 3,000 and 1,200, Mobile-Low without splashes. A layer draws its density's share of them.
//!
//! # Where it draws
//!
//! **Under temporal AA, after the resolve,** beside the effects and never in the history: the renderer's one
//! predicate for drawing there (`draws_after_resolve`, M6 F6's `vfx::AfterResolveTargets`) holds on a frame
//! with drops, so a frame with rain and no effects still gets a frame other than the history to draw on. It
//! draws unjittered over that frame after the effects, testing depth by hand against the scene prepass's.
//! **Without it** (the phones, and `--aa msaa`), at the end of the main pass after the effects, against its
//! depth. Each renderer builds the one of the two its antialiasing draws through.
//!
//! # The shelter
//!
//! A zone that may rain or snow cooks a shelter tile for each cell (`sapphire_zone::shelter`): the height of
//! the highest static occluder over each texel, 0.5 m texels on the desktop cook and 1 m on the mobile one.
//! The stage lays the resident cells' tiles into one map about the camera, a [`ShelterMap`], and the renderer
//! keeps it in one `R16Uint` texture, re-uploaded only when the stage hands it a new map. A drop below the
//! occluder's height, one step back up its slant, collapses; rain lands as a splash on the occluder's top for
//! its first moments past it. `frame.wgsl`'s `shelter_height` and `shelter_exposure` are how every reader of
//! the exposure reads it (W7's rain on surfaces, W9's wet characters, G4's and V5's snow): they bind
//! the renderer's shelter texture and its place (`ShelterTexture::{view, place}`) as they like. With no map,
//! everything is open.
//!
//! # Counters (R9)
//!
//! [`PrecipitationStats`] in `RenderStats::precipitation`: the layers and drops drawn, whether the pass drew
//! this frame, the shelter map's bytes resident and the pipelines built. The pass's GPU time is `precipitation`
//! under temporal AA; in the main pass its time is the main pass's.

use std::sync::{Arc, Mutex, PoisonError};

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use sapphire_look::{Precipitation as Layer, PrecipitationKind};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::counts::PassCounts;
use crate::graph::PassContext;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};
use crate::vfx::AfterResolveTargets;

/// The pass in the frame graph, for GPU timings, under temporal AA.
pub const PASS: &str = "precipitation";

/// The pipeline constant that has it draw after temporal AA's resolve.
const AFTER_RESOLVE_CONSTANT: &str = "PRECIPITATION_AFTER_RESOLVE";

/// The most layers a frame draws: the weather frame's (`WeatherFrame::precipitation`).
pub const MAX_LAYERS: usize = 3;

/// The most drops a tier may draw at a layer's full density.
pub const MAX_DROPS: u32 = 65_536;

/// A layer's uniform's stride: what a dynamic offset steps by.
const LAYER_STRIDE: u64 = 256;

/// What a shelter texel holds for a height of 0 m (frame.wgsl's `SHELTER_ZERO`): heights from -1,024 m.
pub const SHELTER_ZERO: u16 = 32_768;
/// Shelter units a meter (frame.wgsl's `SHELTER_UNITS_PER_METER`): heights to 3.1 cm, to 1,024 m.
pub const SHELTER_UNITS_PER_METER: f32 = 32.0;
/// What a shelter texel holds where nothing stands.
pub const SHELTER_OPEN: u16 = 0;

/// How much falls on a tier (M6 W6, `tiers.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct PrecipitationSettings {
    /// Drops a layer draws at its full density, at most [`MAX_DROPS`].
    pub drops: u32,
    /// Whether rain splashes on what it lands on.
    pub splashes: bool,
}

impl Default for PrecipitationSettings {
    /// Desktop-High's.
    fn default() -> Self {
        Self { drops: 8_000, splashes: true }
    }
}

impl PrecipitationSettings {
    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if self.drops > MAX_DROPS {
            return Err(("precipitation.drops", "must be within 0..=65536"));
        }
        Ok(())
    }

    /// The drops `layer` draws: its density's share of the tier's, none for a kind this pass doesn't draw yet.
    #[must_use]
    pub fn drops(&self, layer: &Layer) -> u32 {
        let density = if layer.density.is_finite() { layer.density.clamp(0.0, 1.0) } else { 0.0 };
        match KindLook::of(layer.kind) {
            Some(_) => (self.drops as f32 * density).round() as u32,
            None => 0,
        }
    }
}

/// The shelter about the camera (see the [module docs](self#the-shelter)): a square of `size` texels a side
/// from the world's `origin` (x, z) at its first texel's corner, `texels_per_meter` to a meter, each the
/// occluder's height encoded as frame.wgsl reads it ([`encode_height`]), row by row along x, rows along z.
#[derive(Clone, Debug, PartialEq)]
pub struct ShelterMap {
    pub origin: [f32; 2],
    pub texels_per_meter: f32,
    pub size: u32,
    pub heights: Vec<u16>,
}

impl ShelterMap {
    /// An open map: nothing stands anywhere on it.
    #[must_use]
    pub fn open(origin: [f32; 2], texels_per_meter: f32, size: u32) -> Self {
        Self { origin, texels_per_meter, size, heights: vec![SHELTER_OPEN; (size as usize).pow(2)] }
    }

    /// Whether it holds a texel for each of its square's, with a finite place and a positive scale.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let texels = (self.size as usize).checked_mul(self.size as usize);
        self.size > 0
            && texels == Some(self.heights.len())
            && self.origin.iter().all(|value| value.is_finite())
            && self.texels_per_meter.is_finite()
            && self.texels_per_meter > 0.0
    }

    /// The occluder's top over the world's `x`, `z` as frame.wgsl's `shelter_height` reads it: `None` where
    /// nothing stands or off the map.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let at = |value: f32, origin: f32| ((value - origin) * self.texels_per_meter).floor();
        let (column, row) = (at(x, self.origin[0]), at(z, self.origin[1]));
        let size = self.size as f32;
        if !(0.0..size).contains(&column) || !(0.0..size).contains(&row) {
            return None;
        }
        decode_height(self.heights[row as usize * self.size as usize + column as usize])
    }

    /// Its bytes resident on the GPU.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.heights.len() as u64 * 2
    }
}

/// A height in meters as a shelter texel holds it: rounded up to the next unit, so an occluder never reads
/// lower than it stands, and held to the units' range. A height that isn't finite is open.
#[must_use]
pub fn encode_height(height: f32) -> u16 {
    if !height.is_finite() {
        return SHELTER_OPEN;
    }
    let units = (f64::from(height) * f64::from(SHELTER_UNITS_PER_METER)).ceil() + f64::from(SHELTER_ZERO);
    units.clamp(1.0, f64::from(u16::MAX)) as u16
}

/// What a shelter texel's height is, `None` where nothing stands.
#[must_use]
pub fn decode_height(units: u16) -> Option<f32> {
    (units != SHELTER_OPEN).then(|| (f32::from(units) - f32::from(SHELTER_ZERO)) / SHELTER_UNITS_PER_METER)
}

/// What falls this frame and the shelter it falls past ([`FramePacket::precipitation`](crate::FramePacket)).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrecipitationFrame {
    /// The weather frame's layers, at most [`MAX_LAYERS`].
    pub layers: [Option<Layer>; MAX_LAYERS],
    /// The shelter about the camera, shared with the stage that laid it: the renderer uploads a map only when
    /// it is a new one (by its pointer).
    pub shelter: Option<Arc<ShelterMap>>,
    /// How much the rain rings puddles, 0 to 1: the weather's `rings` share (`WeatherEnvironment::rings`), which
    /// the rain's density scales (M6 W7, the [`rain_surfaces`](crate::rain_surfaces) module).
    pub rings: f32,
}

impl PrecipitationFrame {
    /// Nothing falling and no shelter.
    pub(crate) fn clear(&mut self) {
        self.layers = [None; MAX_LAYERS];
        self.shelter = None;
        self.rings = 0.0;
    }
}

/// The frame's precipitation (rule R9), in [`RenderStats::precipitation`](crate::RenderStats).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrecipitationStats {
    /// Layers drawn: each one draw.
    pub layers: u32,
    /// Drops drawn, every layer's.
    pub drops: u32,
    /// 1 on a frame its pass after temporal AA's resolve drew, 0 where the drops draw at the end of the main pass
    /// (no pass of their own) or none fall.
    pub passes: u32,
    /// Bytes of the shelter map resident on the GPU: none until a stage hands it one.
    pub shelter_bytes: u64,
    /// Pipelines built for it: 0 until a load declares it or a frame first has drops, then 1.
    pub pipelines: u32,
}

/// What a kind looks like at its authored size and speed: the look a layer's size and speed scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KindLook {
    kind: u32,
    /// Meters a second it falls.
    fall: f32,
    /// Meters a second it drifts in a unit of wind (`WindField::sample`'s units).
    drift: f32,
    /// A drop's half width, meters.
    half_width: f32,
    /// A streak's length in seconds of its fall: none for a flake.
    streak: f32,
    /// The box's half width and half height, and how far above the eye its centre is, meters.
    half_box: [f32; 2],
    lift: f32,
    /// A drop's opacity at full density.
    opacity: f32,
    /// How much light it gives back.
    albedo: [f32; 3],
}

impl KindLook {
    const RAIN: Self = Self {
        kind: 0,
        fall: 9.0,
        drift: 3.0,
        half_width: 0.006,
        streak: 0.045,
        half_box: [14.0, 9.0],
        lift: 3.0,
        opacity: 0.32,
        albedo: [0.7, 0.76, 0.86],
    };
    const SNOW: Self = Self {
        kind: 1,
        fall: 1.2,
        drift: 2.5,
        half_width: 0.022,
        streak: 0.0,
        half_box: [12.0, 7.0],
        lift: 2.0,
        opacity: 0.85,
        albedo: [0.95, 0.96, 1.0],
    };

    /// The look of `kind`, if this pass draws it: hail and dust are Y5's.
    fn of(kind: PrecipitationKind) -> Option<Self> {
        match kind {
            PrecipitationKind::Rain => Some(Self::RAIN),
            PrecipitationKind::Snow => Some(Self::SNOW),
            PrecipitationKind::Hail | PrecipitationKind::Dust => None,
        }
    }
}

/// How long a splash lasts, seconds past the occluder's top.
const SPLASH_SECONDS: f32 = 0.08;

/// One layer as its draw reads it (WGSL `PrecipitationLayer`, 80 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuLayer {
    counts: [u32; 4],
    motion: [f32; 4],
    shape: [f32; 4],
    color: [f32; 4],
    shelter: [f32; 4],
}

const _: () = assert!(size_of::<GpuLayer>() as u64 <= LAYER_STRIDE);

impl GpuLayer {
    /// Layer `index` of a frame, drawing `drops`, under the shelter at `place`.
    fn new(layer: &Layer, index: usize, drops: u32, splashes: bool, place: [f32; 4]) -> Option<Self> {
        let look = KindLook::of(layer.kind)?;
        let positive = |value: f32| if value.is_finite() { value.clamp(0.05, 8.0) } else { 1.0 };
        let (size, speed) = (positive(layer.size), positive(layer.speed));
        let density = layer.density.clamp(0.0, 1.0);
        Some(Self {
            // A seed of its own a layer, so two layers of one kind don't fall as one.
            counts: [look.kind, drops, u32::from(splashes), 0x9E37_79B9_u32.wrapping_mul(index as u32 + 1)],
            motion: [look.fall * speed, look.drift, look.half_width * size, look.streak],
            shape: [look.half_box[0], look.half_box[1], look.lift, look.opacity * (0.5 + 0.5 * density)],
            color: [look.albedo[0], look.albedo[1], look.albedo[2], SPLASH_SECONDS],
            shelter: place,
        })
    }
}

/// The shelter map's texture, which every reader of the exposure binds: a 1 × 1 open map until a stage hands
/// it one. Always held (it is 2 bytes until then), so a reader binds it whether anything falls or not.
#[derive(Debug)]
pub(crate) struct ShelterTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    map: Option<Arc<ShelterMap>>,
    place: [f32; 4],
}

impl ShelterTexture {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (texture, view) = shelter_texture(device, 1);
        upload(queue, &texture, 1, &[SHELTER_OPEN]);
        Self { texture, view, map: None, place: [0.0; 4] }
    }

    /// Takes the frame's map, uploading it if it is a new one; none leaves everything open. True when it made
    /// a texture of a new size, whose view the groups that bind it must take again.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map: Option<&Arc<ShelterMap>>,
    ) -> bool {
        let map = map.filter(|map| map.is_valid());
        let same = match (&self.map, map) {
            (Some(held), Some(map)) => Arc::ptr_eq(held, map),
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        let mut replaced = false;
        match map {
            Some(map) => {
                if self.texture.width() != map.size {
                    (self.texture, self.view) = shelter_texture(device, map.size);
                    replaced = true;
                }
                upload(queue, &self.texture, map.size, &map.heights);
                self.place = [map.origin[0], map.origin[1], map.texels_per_meter, map.size as f32];
            }
            None => self.place = [0.0; 4],
        }
        self.map = map.cloned();
        replaced
    }

    /// What the readers bind.
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Where the map lies (frame.wgsl's `shelter`): its w is 0 with no map, which reads everywhere open.
    pub(crate) fn place(&self) -> [f32; 4] {
        self.place
    }

    /// Its bytes resident: none while it holds no map.
    pub(crate) fn bytes(&self) -> u64 {
        self.map.as_ref().map_or(0, |map| map.bytes())
    }
}

fn shelter_texture(device: &wgpu::Device, size: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shelter"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R16Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture, size: u32, heights: &[u16]) {
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(heights),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 2), rows_per_image: Some(size) },
        wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
    );
}

/// The pass's pipeline and the layers' uniforms, made when a load declares it or the first frame with drops.
#[derive(Debug)]
pub(crate) struct PrecipitationDraw {
    device: wgpu::Device,
    builds: PipelineBuilds,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::RenderPipeline,
    /// The main pass's sample count and depth format, which it draws against without temporal AA.
    target: (u32, wgpu::TextureFormat),
    after_resolve: bool,
    uniforms: wgpu::Buffer,
    /// The frame's draws: each layer's offset into the uniforms and its drops.
    draws: Vec<(u32, u32)>,
    /// The group its draws last read and what it was made of, made again only when one of those changes.
    bound: Mutex<Option<(BindKey, wgpu::BindGroup)>>,
}

/// What [`PrecipitationDraw::bind`]'s group is made of beside its own uniforms.
#[derive(Debug, PartialEq)]
struct BindKey {
    wind: wgpu::Buffer,
    shelter: wgpu::TextureView,
    depth: Option<wgpu::TextureView>,
}

impl PrecipitationDraw {
    /// Builds its pipeline from `sources` on this thread: after temporal AA's resolve if `after_resolve`, at the
    /// end of the main pass of `target`'s samples and depth otherwise. `frame_layout` and `view_layout` are the
    /// world's frame group's and the view's.
    pub(crate) fn new(
        device: &wgpu::Device,
        (frame_layout, view_layout): (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
        target: (u32, wgpu::TextureFormat),
        after_resolve: bool,
        sources: &ShaderSources,
        builds: &PipelineBuilds,
    ) -> Self {
        let uniform = |binding, min: u64, dynamic| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(min),
            },
            count: None,
        };
        let mut entries = vec![
            uniform(8, size_of::<GpuLayer>() as u64, true),
            uniform(9, size_of::<crate::wind::WindBuffer>() as u64, false),
            wgpu::BindGroupLayoutEntry {
                binding: 10,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ];
        if after_resolve {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: 11,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(PASS),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(PASS),
            bind_group_layouts: &[Some(frame_layout), Some(view_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = build_pipeline(device, &pipeline_layout, target, after_resolve, sources, builds);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(PASS),
            size: LAYER_STRIDE * MAX_LAYERS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            device: device.clone(),
            builds: builds.clone(),
            layout,
            pipeline_layout,
            pipeline,
            target,
            after_resolve,
            uniforms,
            draws: Vec::with_capacity(MAX_LAYERS),
            bound: Mutex::new(None),
        }
    }

    /// Takes the frame's layers: each one this pass draws, with drops, writes its uniform.
    pub(crate) fn prepare(&mut self, queue: &wgpu::Queue, frame: &FrameLayers<'_>) {
        profiling::scope!("PrecipitationDraw::prepare");
        self.draws.clear();
        for (index, layer) in frame.layers.iter().enumerate() {
            let Some(layer) = layer else { continue };
            let drops = frame.settings.drops(layer);
            let splashes = frame.settings.splashes;
            let gpu = GpuLayer::new(layer, index, drops, splashes, frame.place);
            if let Some(gpu) = gpu.filter(|_| drops > 0) {
                let offset = self.draws.len() as u64 * LAYER_STRIDE;
                queue.write_buffer(&self.uniforms, offset, bytemuck::bytes_of(&gpu));
                self.draws.push((offset as u32, drops));
            }
        }
    }

    /// Has the frame draw nothing.
    pub(crate) fn skip(&mut self) {
        self.draws.clear();
    }

    /// Whether the frame has drops to draw.
    pub(crate) fn has_drops(&self) -> bool {
        !self.draws.is_empty()
    }

    /// Whether it draws after temporal AA's resolve.
    pub(crate) fn after_resolve(&self) -> bool {
        self.after_resolve
    }

    /// The frame's counters, with `shelter_bytes` resident.
    pub(crate) fn stats(&self, shelter_bytes: u64) -> PrecipitationStats {
        PrecipitationStats {
            layers: self.draws.len() as u32,
            drops: self.draws.iter().map(|&(_, drops)| drops).sum(),
            passes: u32::from(self.after_resolve && self.has_drops()),
            shelter_bytes,
            pipelines: 1,
        }
    }

    /// Its pipeline, to build from new sources (shader hot reload, off the frame thread: `shader_builds`), for
    /// [`Self::set_pipeline`] once every changed program built.
    pub(crate) fn rebuild(&self) -> Step<wgpu::RenderPipeline> {
        let (device, layout, builds) =
            (self.device.clone(), self.pipeline_layout.clone(), self.builds.clone());
        let (target, after_resolve) = (self.target, self.after_resolve);
        Box::new(move |sources, _| build_pipeline(&device, &layout, target, after_resolve, sources, &builds))
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: wgpu::RenderPipeline) {
        self.pipeline = pipeline;
    }

    /// The group its draws read: the layers, the wind, the shelter and, after the resolve, the scene prepass's
    /// `depth`. Kept from the frame before while those are the same resources, and made again when one changes
    /// (a new shelter texture, the depth's view as the transient pool hands it out).
    fn bind(&self, inputs: &DrawInputs<'_>, depth: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        let mut bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |key: &BindKey| {
            key.wind == *inputs.wind && key.shelter == *inputs.shelter && key.depth.as_ref() == depth
        };
        if let Some((_, group)) = bound.as_ref().filter(|(key, _)| same(key)) {
            return group.clone();
        }
        let layer = wgpu::BufferBinding {
            buffer: &self.uniforms,
            offset: 0,
            size: wgpu::BufferSize::new(size_of::<GpuLayer>() as u64),
        };
        let entries = [
            wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::Buffer(layer) },
            wgpu::BindGroupEntry { binding: 9, resource: inputs.wind.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(inputs.shelter),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(depth.unwrap_or(inputs.shelter)),
            },
        ];
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(PASS),
            layout: &self.layout,
            entries: &entries[..if depth.is_some() { 4 } else { 3 }],
        });
        let key =
            BindKey { wind: inputs.wind.clone(), shelter: inputs.shelter.clone(), depth: depth.cloned() };
        *bound = Some((key, group.clone()));
        group
    }

    /// Draws each layer into `pass`, groups 0 and 1 bound: four vertices a drop, two triangles.
    fn draw_layers(&self, pass: &mut wgpu::RenderPass<'_>, group: &wgpu::BindGroup) -> PassCounts {
        pass.set_pipeline(&self.pipeline);
        let mut counts = PassCounts::default();
        for &(offset, drops) in &self.draws {
            pass.set_bind_group(2, group, &[offset]);
            pass.draw(0..4, 0..drops);
            counts = counts.plus(&PassCounts::call(drops, 2));
        }
        counts
    }

    /// Draws at the end of the main pass, its view group bound as group 1: without temporal AA.
    pub(crate) fn draw_main(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &wgpu::BindGroup,
        inputs: &DrawInputs<'_>,
    ) -> PassCounts {
        if self.after_resolve || self.draws.is_empty() {
            return PassCounts::default();
        }
        let group = self.bind(inputs, None);
        pass.set_bind_group(0, frame, &[]);
        self.draw_layers(pass, &group)
    }

    /// Draws over temporal AA's frame in a pass of its own, after the effects (`vfx::AfterResolveTargets`).
    /// `frame` and `view` are groups 0 and 1.
    pub(crate) fn record_after(
        &self,
        ctx: &mut PassContext<'_>,
        targets: AfterResolveTargets,
        (frame, view): (&wgpu::BindGroup, &wgpu::BindGroup),
        inputs: &DrawInputs<'_>,
        labels: bool,
    ) -> PassCounts {
        let group = self.bind(inputs, Some(ctx.view(targets.depth)));
        let timestamp_writes = ctx.timestamp_writes();
        let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: labels.then_some(PASS),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: ctx.view(targets.frame),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            timestamp_writes,
            ..Default::default()
        });
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, view, &[0]);
        self.draw_layers(&mut pass, &group)
    }
}

/// What a frame's layers are drawn with ([`PrecipitationDraw::prepare`]).
pub(crate) struct FrameLayers<'a> {
    pub layers: &'a [Option<Layer>; MAX_LAYERS],
    pub settings: PrecipitationSettings,
    /// The shelter's place ([`ShelterTexture::place`]).
    pub place: [f32; 4],
}

/// What the draws bind beside their own: the frame's wind and the shelter.
#[derive(Clone, Copy)]
pub(crate) struct DrawInputs<'a> {
    pub wind: &'a wgpu::Buffer,
    pub shelter: &'a wgpu::TextureView,
}

/// What blends premultiplied light over what's behind, and keeps scene color's alpha (post's character mask).
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Builds the pass's one pipeline (see the [module docs](self#where-it-draws)).
fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    (samples, depth_format): (u32, wgpu::TextureFormat),
    after_resolve: bool,
    sources: &ShaderSources,
    builds: &PipelineBuilds,
) -> wgpu::RenderPipeline {
    let module = shaders::module(device, Program::Precipitation, sources);
    let constants = [(AFTER_RESOLVE_CONSTANT, if after_resolve { 1.0 } else { 0.0 })];
    let compilation_options =
        wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
    let depth_stencil = (!after_resolve).then(|| wgpu::DepthStencilState {
        format: depth_format,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        stencil: Default::default(),
        bias: Default::default(),
    });
    let samples = if after_resolve { 1 } else { samples };
    builds.render(
        device,
        PipelineFamily::Precipitation,
        &wgpu::RenderPipelineDescriptor {
            label: Some(PASS),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_precipitation"),
                compilation_options: compilation_options.clone(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil,
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if after_resolve {
                    "fs_precipitation_resolved"
                } else {
                    "fs_precipitation"
                }),
                compilation_options,
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_COLOR_FORMAT,
                    blend: Some(BLEND),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: builds.cache(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(kind: PrecipitationKind, density: f32) -> Layer {
        Layer { kind, density, size: 1.0, speed: 1.0 }
    }

    #[test]
    fn a_layer_draws_its_densitys_share_of_the_tiers_drops_and_hail_none_yet() {
        let settings = PrecipitationSettings { drops: 8_000, splashes: true };
        assert_eq!(settings.drops(&layer(PrecipitationKind::Rain, 1.0)), 8_000);
        assert_eq!(settings.drops(&layer(PrecipitationKind::Snow, 0.25)), 2_000);
        assert_eq!(settings.drops(&layer(PrecipitationKind::Rain, 4.0)), 8_000, "held to the full density");
        assert_eq!(settings.drops(&layer(PrecipitationKind::Rain, f32::NAN)), 0);
        assert_eq!(settings.drops(&layer(PrecipitationKind::Hail, 1.0)), 0, "Y5's");
        assert_eq!(settings.drops(&layer(PrecipitationKind::Dust, 1.0)), 0, "Y5's");
        assert!(PrecipitationSettings { drops: MAX_DROPS + 1, splashes: false }.validate().is_err());
    }

    #[test]
    fn a_height_reads_back_at_or_above_itself_within_a_unit() {
        for height in [-12.0_f32, -0.01, 0.0, 0.015, 3.5, 3.51, 700.25] {
            let read = decode_height(encode_height(height)).expect("a height stands");
            assert!(read >= height && read - height < 1.0 / SHELTER_UNITS_PER_METER, "{height} read {read}");
        }
        assert_eq!(encode_height(f32::NAN), SHELTER_OPEN);
        assert_eq!(decode_height(SHELTER_OPEN), None);
        assert_eq!(encode_height(-5_000.0), 1, "held to the lowest height, never open");
        assert_eq!(encode_height(5_000.0), u16::MAX);
    }

    #[test]
    fn a_map_reads_its_texels_by_place_and_nothing_off_it() {
        let mut map = ShelterMap::open([-4.0, 10.0], 2.0, 4);
        assert!(map.is_valid());
        map.heights[2 * 4 + 1] = encode_height(3.0);
        // Texel (1, 2) is x in [-3.5, -3), z in [11, 11.5).
        assert_eq!(map.height_at(-3.25, 11.25), Some(3.0));
        assert_eq!(map.height_at(-3.75, 11.25), None, "open");
        assert_eq!(map.height_at(-4.01, 11.25), None, "off the map");
        assert_eq!(map.height_at(-2.0, 12.0), None, "past its far edge");
        assert_eq!(map.bytes(), 32);
        assert!(!ShelterMap { size: 3, ..map.clone() }.is_valid(), "a texel short");
        assert!(!ShelterMap { texels_per_meter: 0.0, ..map }.is_valid());
    }

    #[test]
    fn a_layer_packs_as_the_shader_reads_it() {
        assert_eq!(size_of::<GpuLayer>(), 80);
        let rain = layer(PrecipitationKind::Rain, 0.5);
        let gpu = GpuLayer::new(&rain, 1, 4_000, true, [1.0, 2.0, 2.0, 64.0]).expect("rain draws");
        assert_eq!(gpu.counts[..3], [0, 4_000, 1]);
        assert_eq!(gpu.motion[0], KindLook::RAIN.fall);
        assert_eq!(gpu.shelter, [1.0, 2.0, 2.0, 64.0]);
        let other = GpuLayer::new(&rain, 2, 4_000, true, [0.0; 4]).expect("rain draws");
        assert_ne!(gpu.counts[3], other.counts[3], "each layer its own seed");
        assert!(GpuLayer::new(&layer(PrecipitationKind::Hail, 1.0), 0, 1, true, [0.0; 4]).is_none());
    }
}
