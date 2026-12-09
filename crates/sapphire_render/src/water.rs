//! The water surface (M6 W3b; spec §5.21): each lake's and river's cooked surface (`sapphire_zone::water::drawn`,
//! a `.swater`: its mesh and its info texture) drawn with the water family's painted look
//! ([`sapphire_assets::material::WaterMaterial`], `shaders/water.wgsl`, whose header has the shading).
//!
//! - **A family of its own** ([`PipelineFamily::Water`]): two pipelines, the surface (a tier's variant) and the
//!   underside. **Nothing of it exists until a body is uploaded** ([`Renderer::upload_water`]) or a load declares
//!   water ([`PipelineInventory::water`]), so a zone without water builds none of it.
//! - **A body is one draw** (a zone has at most [`MAX_BODIES`]): its vertices and indices in buffers of its own,
//!   its info texture (`Rgba8Unorm`, data, never sRGB) and its uniforms, all made at its upload and let go of at
//!   its free; its material's block is read on the CPU each frame, as the sky reads its family's, so a hot
//!   reload of the material shows on the next frame. A body naming no material draws with the renderer's own
//!   ([`WaterMaterial::default`]), uploaded with the first body.
//! - **Where it draws: in the main pass, after the transparent surfaces and before the fog cards,** blended over
//!   what the pass drew, depth-tested against it and writing none, so mist in front of a lake draws over it and
//!   everything standing in it covers it where it stands out. Where the frame has the scene prepass's depth to
//!   read (the desktops, whose temporal AA runs it), its group binds that depth, which gives its alpha the
//!   water's own thickness; where the main pass writes that depth's stencil (M6 F5, `MainDepth::FromPrepass`),
//!   it can't be sampled there, so the water draws with the fog cards in their pass after it. No copy of the
//!   frame's colour (W4's refraction copy comes later).
//! - **From above or below:** the surface pipeline culls the faces that look down, the underside's those that
//!   look up; a body whose bounds lie wholly below the camera draws the surface alone, wholly above the underside
//!   alone, and one the camera's height crosses both.
//! - **Tiers** ([`WaterSettings`], `tiers.ron`): the desktops read the scene's depth, two ripple layers,
//!   sparkles, the bed's band and the probe through its box; Mobile-High the probe along the reflected ray, no
//!   sparkles, no bed band; Mobile-Low one ripple layer and the sky alone. The row's kill line drops the
//!   sparkles and the second layer by the same settings.
//! - **Waves** (M6 H1a; `sapphire_look::water`): a body's material holds its waves at a storm's sea share
//!   ([`WaterParams::waves`]); each frame the renderer scales them by the frame's share
//!   ([`FramePacket::sea`](crate::FramePacket::sea), [`SeaState`]) and the tier's count ([`WaterSettings::waves`])
//!   before the uniforms go up, and grows each drawn body's bounds by the most they move it. The vertex stage
//!   moves the cooked mesh's vertices as they are: a wave shorter than twice the mesh's squares (4 m on the
//!   desktops' 2 m cook, 8 m on the phones' 4 m) aliases there, and one under four squares draws faceted, its
//!   slope per pixel carrying the look; H1b's grid is the dense mesh. A calm body sums no wave.
//! - **Counters** ([`WaterStats`], rule R9): bodies, draws, triangles, the screen pixels the drawn bodies'
//!   bounds cover (an upper bound of what the water shades), the bytes of the info textures and meshes, the
//!   info textures' also a row of the memory ledger, and the waves the drawn bodies sum.
//!
//! [`Renderer::upload_water`]: crate::Renderer::upload_water
//! [`PipelineInventory::water`]: crate::PipelineInventory::water

use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use sapphire_assets::material::{Material, MaterialFamily, WaterMaterial, WaterParams};
use sapphire_assets::texture::Swizzle;
use sapphire_look::water::{MAX_WAVES, SeaState};
use sapphire_rhi::wgpu;
use sapphire_rhi::wgpu::util::DeviceExt;
use serde::{Deserialize, Serialize};

use crate::counts::PassCounts;
use crate::materials::{MaterialHandle, MaterialRecord, Materials};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};
use crate::{RenderError, buffer};

/// The most bodies the renderer holds at once: a zone's most (`sapphire_zone::water::MAX_BODIES`).
pub const MAX_BODIES: usize = 16;

/// A body's probe when it has none shown (`water.wgsl`'s `NO_WATER_PROBE`).
pub(crate) const NO_PROBE: u32 = u32::MAX;

/// Bytes a vertex of a body's mesh takes: position and UV (`sapphire_zone::water::drawn::WaterVertex`).
const VERTEX_BYTES: u64 = 20;

/// The shader's constants.
mod override_constant {
    pub const SCENE_DEPTH: &str = "WATER_SCENE_DEPTH";
    pub const REFLECTION: &str = "WATER_REFLECTION";
    pub const RIPPLE_LAYERS: &str = "WATER_RIPPLE_LAYERS";
    pub const SPARKLES: &str = "WATER_SPARKLES";
    pub const BED_BAND: &str = "WATER_BED_BAND";
    pub const WAVES: &str = "WATER_WAVES";
}

/// What the water reflects ([`WaterSettings::reflection`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, bevy_reflect::Reflect)]
#[type_path = "sapphire::render"]
pub enum WaterReflection {
    /// The sky alone (Mobile-Low).
    Sky,
    /// The body's reflection probe along the reflected ray as it is (Mobile-High), the sky where it has none.
    Probe,
    /// The body's probe through its box (the desktops).
    #[default]
    ProbeBox,
}

impl WaterReflection {
    const fn code(self) -> u32 {
        match self {
            Self::Sky => 0,
            Self::Probe => 1,
            Self::ProbeBox => 2,
        }
    }
}

/// The water's settings for a renderer, from its quality tier (`tiers.ron`; see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, bevy_reflect::Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct WaterSettings {
    /// Its alpha reads the scene prepass's depth as well as the bed's, where the frame runs the prepass (temporal
    /// AA's frames); elsewhere the bed's alone.
    pub scene_depth: bool,
    pub reflection: WaterReflection,
    /// How many ripple layers it reads, 1 or 2.
    pub ripple_layers: u8,
    pub sparkles: bool,
    /// The bed's colour through the shallows.
    pub bed_band: bool,
    /// How many of a body's Gerstner waves it sums, 0 to 4 (M6 H1a): the first, as authored. Four on every
    /// tier; the row's kill line takes Mobile-High to two and Desktop-Low to three.
    pub waves: u8,
}

impl Default for WaterSettings {
    /// The desktops' look.
    fn default() -> Self {
        Self {
            scene_depth: true,
            reflection: WaterReflection::ProbeBox,
            ripple_layers: 2,
            sparkles: true,
            bed_band: true,
            waves: MAX_WAVES as u8,
        }
    }
}

impl WaterSettings {
    /// The most ripple layers.
    pub const MAX_RIPPLE_LAYERS: u8 = 2;

    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(1..=Self::MAX_RIPPLE_LAYERS).contains(&self.ripple_layers) {
            return Err(("water.ripple_layers", "must be 1 or 2"));
        }
        if usize::from(self.waves) > MAX_WAVES {
            return Err(("water.waves", "must be 0 to 4"));
        }
        Ok(())
    }

    /// How many Gerstner waves a body sums on this tier.
    pub fn wave_count(&self) -> usize {
        usize::from(self.waves).min(MAX_WAVES)
    }

    /// The surface pipeline's constants, for a renderer that runs the scene prepass if `prepass`.
    fn constants(self, prepass: bool) -> [(&'static str, f64); 6] {
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        [
            (override_constant::SCENE_DEPTH, flag(self.scene_depth && prepass)),
            (override_constant::REFLECTION, f64::from(self.reflection.code())),
            (
                override_constant::RIPPLE_LAYERS,
                f64::from(self.ripple_layers.clamp(1, Self::MAX_RIPPLE_LAYERS)),
            ),
            (override_constant::SPARKLES, flag(self.sparkles)),
            (override_constant::BED_BAND, flag(self.bed_band)),
            (override_constant::WAVES, self.wave_count() as f64),
        ]
    }
}

/// What the water drew in the last prepared frame, and what it holds (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaterStats {
    /// Bodies uploaded.
    pub bodies: u32,
    /// Bodies shown ([`WaterLook::shown`]), whether or not the view sees them.
    pub shown: u32,
    /// Surface draws: a body seen from above.
    pub draws: u32,
    /// Underside draws: a body seen from below.
    pub underside_draws: u32,
    /// Triangles those draws drew.
    pub triangles: u64,
    /// The main view's pixels the drawn bodies' bounds cover, held to the view: an upper bound of the pixels
    /// the water shades.
    pub bound_pixels: u64,
    /// Bytes of the bodies' info textures (W3a's budget: 4 MiB a zone on the desktops, 1 MiB on the phones).
    pub info_bytes: u64,
    /// Bytes of the bodies' vertices and indices.
    pub mesh_bytes: u64,
    /// Pipelines built: 0, or the surface's and the underside's.
    pub pipelines: u32,
    /// The Gerstner waves the drawn bodies sum this frame, at the frame's sea state and the tier's count (M6 H1a):
    /// none on a calm frame.
    pub waves: u32,
}

/// One body's uniforms (`water.wgsl`'s `WaterBody`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuWaterBody {
    params: WaterParams,
    /// xy: the info texture's origin (x, z); zw: one over its width and height in metres.
    info: [f32; 4],
    /// x: how far the drawn surface runs onto land, metres.
    shape: [f32; 4],
    /// x: its probe among those shown, or [`NO_PROBE`].
    probe: [u32; 4],
}

/// A body's surface as the renderer takes it: a cooked `.swater`'s mesh and info texture
/// (`sapphire_zone::water::drawn`), read out of its archive by the caller.
#[derive(Clone, Copy, Debug)]
pub struct WaterSurface<'a> {
    /// Each vertex's position (x, y, z) and its UV across the info texture.
    pub vertices: &'a [[f32; 5]],
    /// Counter-clockwise from above.
    pub indices: &'a [u32],
    pub bounds: (Vec3, Vec3),
    pub info: WaterInfo<'a>,
}

/// A body's info texture (`sapphire_zone::water::drawn::InfoTexture`): R the water's depth, G the signed
/// distance to its shore, B and A its flow, `width` × `height` texels of `texel` metres from `origin` (x, z).
#[derive(Clone, Copy, Debug)]
pub struct WaterInfo<'a> {
    pub origin: [f32; 2],
    pub texel: f32,
    pub width: u32,
    pub height: u32,
    pub texels: &'a [[u8; 4]],
}

/// A body uploaded ([`Renderer::upload_water`](crate::Renderer::upload_water)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaterHandle {
    slot: u32,
    generation: u32,
}

/// How a body draws, besides its surface: its material, its probe and its margin onto land.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterLook {
    /// A water material's handle, or none for the renderer's own look. A material of another family draws as
    /// none would.
    pub material: Option<MaterialHandle>,
    /// Its reflection probe: its place among the zone's reflection probes, which are those shown while it
    /// draws.
    pub probe: Option<u32>,
    /// How far its drawn surface runs onto land, metres (`WaterBody::shore_margin`).
    pub shore_margin: f32,
    /// Whether it draws: a body of the zone on stage. A body of the zone a trip is bringing is uploaded
    /// unshown, and shown when the zone arrives.
    pub shown: bool,
}

#[derive(Debug)]
struct Body {
    generation: u32,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    /// The info texture's view: kept to make its group again when the depth it reads changes.
    info: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    bounds: (Vec3, Vec3),
    look: WaterLook,
    /// The info texture's origin and size in metres.
    placement: [f32; 4],
    info_bytes: u64,
    mesh_bytes: u64,
    /// Its group with the depth it reads, the two used last (the scene prepass's depth alternates frame by
    /// frame under temporal AA), made again only when that depth changes.
    groups: [Option<(wgpu::TextureView, wgpu::BindGroup)>; 2],
    last_group: usize,
}

/// What the water's pipelines are built with: fixed for a renderer's life but for the fog volumes' constants
/// (M6 V2), which it takes once the renderer draws volumes.
#[derive(Clone, Debug)]
pub(crate) struct WaterBuilder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    samples: u32,
    depth_format: wgpu::TextureFormat,
    builds: PipelineBuilds,
    constants: Vec<(&'static str, f64)>,
}

/// The surface's and the underside's pipelines, built together.
#[derive(Clone, Debug)]
pub(crate) struct WaterPipelines {
    surface: wgpu::RenderPipeline,
    underside: wgpu::RenderPipeline,
}

impl WaterPipelines {
    pub(crate) const COUNT: u32 = 2;

    fn build(builder: &WaterBuilder, sources: &ShaderSources, on: BuildOn) -> Self {
        let module = shaders::module(&builder.device, Program::Water, sources);
        let module = &module;
        let builds = [false, true].map(|underside| move || builder.pipeline(module, underside));
        let mut built = on.run(builds.into());
        let underside = built.pop().expect("two built");
        let surface = built.pop().expect("two built");
        Self { surface, underside }
    }
}

/// Premultiplied over what's there, keeping scene colour's alpha (the character mask).
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE,
};

impl WaterBuilder {
    /// Whether its constants hold `fog_volumes` (M6 V2): every one, as the fogged pipelines take them.
    fn takes(&self, fog_volumes: &[(&'static str, f64)]) -> bool {
        fog_volumes.iter().all(|constant| self.constants.contains(constant))
    }

    /// Itself with `fog_volumes` in its constants in place of any it held.
    fn with_fog_volumes(&self, fog_volumes: &[(&'static str, f64)]) -> Self {
        let mut builder = self.clone();
        let names = [crate::fog::override_constant::VOLUMES, crate::fog::override_constant::VOLUME_FALLOFF];
        builder.constants.retain(|(name, _)| !names.contains(name));
        builder.constants.extend_from_slice(fog_volumes);
        builder
    }

    /// A water pipeline of the main pass: its samples and depth, testing and never writing it; the surface
    /// culling faces that look down (the mesh's triangles face up, counter-clockwise from above), the underside
    /// those that look up; the colour alone written.
    fn pipeline(&self, module: &wgpu::ShaderModule, underside: bool) -> wgpu::RenderPipeline {
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: &self.constants, ..Default::default() };
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        self.builds.render(
            &self.device,
            PipelineFamily::Water,
            &wgpu::RenderPipelineDescriptor {
                label: Some(if underside { "water underside" } else { "water surface" }),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_water"),
                    compilation_options: compilation_options.clone(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(if underside { wgpu::Face::Front } else { wgpu::Face::Back }),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: self.depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(if underside { "fs_water_underside" } else { "fs_water" }),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_COLOR_FORMAT,
                        blend: Some(BLEND),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }
}

/// What the water's owner is made with, from the renderer's settings.
pub(crate) struct WaterMaker<'a> {
    pub device: &'a wgpu::Device,
    pub frame_layout: &'a wgpu::BindGroupLayout,
    pub view_layout: &'a wgpu::BindGroupLayout,
    pub material_layout: &'a wgpu::BindGroupLayout,
    pub samples: u32,
    pub depth_format: wgpu::TextureFormat,
    pub builds: &'a PipelineBuilds,
    pub settings: WaterSettings,
    /// The renderer runs the scene prepass every frame (temporal AA's), whose depth the water may read.
    pub prepass: bool,
    /// The receivers' shadow constants, as every world surface takes them.
    pub shadows: Option<[(&'static str, f64); 3]>,
}

/// The water: its bodies, its pipelines once built, and the frame's draws.
#[derive(Debug)]
pub(crate) struct Water {
    builder: WaterBuilder,
    group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// A 1×1 depth the bodies' groups bind where they read no scene depth.
    stand_in: wgpu::TextureView,
    reads_depth: bool,
    pipelines: Option<WaterPipelines>,
    bodies: Vec<Option<Body>>,
    generations: Vec<u32>,
    /// The renderer's own look, uploaded with the first body.
    default_material: Option<MaterialHandle>,
    /// This frame's draws: a body's slot, and whether its surface and its underside draw.
    drawn: Vec<Drawn>,
    /// The sea's share this frame (M6 H1a), 0 calm to 1 a storm's, which scales every body's waves.
    sea: f32,
    /// The Gerstner waves a body sums on this tier ([`WaterSettings::waves`]).
    wave_limit: usize,
    stats: WaterStats,
}

impl Water {
    pub(crate) fn new(maker: WaterMaker<'_>) -> Self {
        let device = maker.device;
        let entry =
            |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
        use wgpu::ShaderStages as S;
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water body"),
            entries: &[
                entry(
                    0,
                    S::VERTEX_FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(size_of::<GpuWaterBody>() as u64),
                    },
                ),
                entry(
                    1,
                    S::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    S::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(3, S::FRAGMENT, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water"),
            bind_group_layouts: &[
                Some(maker.frame_layout),
                Some(maker.view_layout),
                Some(&group_layout),
                Some(maker.material_layout),
            ],
            immediate_size: 0,
        });
        let reads_depth = maker.settings.scene_depth && maker.prepass;
        let mut constants = maker.settings.constants(maker.prepass).to_vec();
        constants.extend(maker.shadows.into_iter().flatten());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water info"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let stand_in = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("water depth stand-in"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        Self {
            builder: WaterBuilder {
                device: device.clone(),
                layout,
                samples: maker.samples,
                depth_format: maker.depth_format,
                builds: maker.builds.clone(),
                constants,
            },
            group_layout,
            sampler,
            stand_in,
            reads_depth,
            pipelines: None,
            bodies: Vec::new(),
            generations: Vec::new(),
            default_material: None,
            drawn: Vec::new(),
            sea: 0.0,
            wave_limit: maker.settings.wave_count(),
            stats: WaterStats::default(),
        }
    }

    /// Sets the sea's share the next prepared frame scales every body's waves by ([`FramePacket::sea`]).
    ///
    /// [`FramePacket::sea`]: crate::FramePacket::sea
    pub(crate) fn set_sea(&mut self, share: f32) {
        self.sea = share;
    }

    /// Whether its groups bind the scene prepass's depth.
    pub(crate) fn reads_depth(&self) -> bool {
        self.reads_depth
    }

    /// Builds both pipelines, unless they're built.
    pub(crate) fn build(&mut self, sources: &ShaderSources, on: BuildOn) {
        if self.pipelines.is_none() {
            self.pipelines = Some(WaterPipelines::build(&self.builder, sources, on));
            self.stats.pipelines = WaterPipelines::COUNT;
        }
    }

    /// Whether they're built.
    pub(crate) fn held(&self) -> bool {
        self.pipelines.is_some()
    }

    /// A warm-up's step: what [`Self::build`] would build, off the frame, if `wanted` (a load with water); and
    /// with `fog_volumes`, a load's fog volumes' constants (M6 V2), built with them, whether or not they're built
    /// without. `None` when they're built as asked, or not asked for.
    pub(crate) fn warm(
        &self,
        wanted: bool,
        fog_volumes: Option<Vec<(&'static str, f64)>>,
        on: BuildOn,
    ) -> Option<Step<WaterPipelines>> {
        let fog_volumes = fog_volumes.filter(|constants| !self.builder.takes(constants));
        let builder = match (&self.pipelines, fog_volumes) {
            (Some(_), None) => return None,
            (None, _) if !wanted => return None,
            (_, Some(constants)) => self.builder.with_fog_volumes(&constants),
            (None, None) => self.builder.clone(),
        };
        Some(Box::new(move |sources, _| WaterPipelines::build(&builder, sources, on)))
    }

    /// Takes what a warm-up built, unless a body built its own meanwhile; or, with `fog_volumes` its load's
    /// ([`Self::warm`]) and the builder without them, in place of its own, taking the constants.
    pub(crate) fn adopt(&mut self, built: WaterPipelines, fog_volumes: Option<Vec<(&'static str, f64)>>) {
        if let Some(constants) = fog_volumes.filter(|constants| !self.builder.takes(constants)) {
            self.builder = self.builder.with_fog_volumes(&constants);
            self.pipelines = Some(built);
        } else if self.pipelines.is_none() {
            self.pipelines = Some(built);
        }
        self.stats.pipelines = WaterPipelines::COUNT;
    }

    /// Takes the fog volumes' constants (M6 V2: the first frame with volumes, or a load that declared them), and
    /// builds both pipelines again with them where `on` says, if they're built.
    pub(crate) fn set_fog_volumes(
        &mut self,
        fog_volumes: &[(&'static str, f64)],
        sources: &ShaderSources,
        on: BuildOn,
    ) {
        if self.builder.takes(fog_volumes) {
            return;
        }
        self.builder = self.builder.with_fog_volumes(fog_volumes);
        if self.pipelines.is_some() {
            self.pipelines = Some(WaterPipelines::build(&self.builder, sources, on));
        }
    }

    /// Both pipelines anew from new sources, if they're built.
    pub(crate) fn rebuild(&self) -> Option<Step<WaterPipelines>> {
        self.pipelines.as_ref()?;
        let builder = self.builder.clone();
        Some(Box::new(move |sources, _cancel| WaterPipelines::build(&builder, sources, BuildOn::ThisThread)))
    }

    pub(crate) fn set_pipelines(&mut self, pipelines: WaterPipelines) {
        if self.pipelines.is_some() {
            self.pipelines = Some(pipelines);
        }
    }

    /// Pipelines built.
    pub(crate) fn pipelines_built(&self) -> u32 {
        if self.pipelines.is_some() { WaterPipelines::COUNT } else { 0 }
    }

    /// Takes another renderer's bodies and default material, which this one's material store shares (M4 T3, a
    /// tier change): their buffers and textures move, and their groups are made again for this one's depth.
    pub(crate) fn take_bodies(&mut self, other: &mut Self) {
        self.bodies = std::mem::take(&mut other.bodies);
        self.generations = std::mem::take(&mut other.generations);
        self.default_material = other.default_material.take();
        for body in self.bodies.iter_mut().flatten() {
            body.groups = [None, None];
        }
        self.count_bodies();
    }

    /// Uploads `surface` as a body drawn with `look`, building the pipelines if they aren't (a load-time cost a
    /// prewarm saves), and the renderer's own material with the first body.
    pub(crate) fn upload(
        &mut self,
        surface: WaterSurface<'_>,
        look: WaterLook,
        (queue, materials, material_layouts): (&wgpu::Queue, &mut Materials, &[wgpu::BindGroupLayout]),
        sources: &ShaderSources,
    ) -> Result<WaterHandle, RenderError> {
        let slot = match self.bodies.iter().position(Option::is_none) {
            Some(slot) => slot,
            None if self.bodies.len() < MAX_BODIES => {
                self.bodies.push(None);
                self.generations.push(0);
                self.bodies.len() - 1
            }
            None => return Err(RenderError::WaterBodies(MAX_BODIES)),
        };
        if self.default_material.is_none() {
            let cooked = Material::from_document(
                &WaterMaterial::default(),
                &[Swizzle::IDENTITY; WaterMaterial::TEXTURE_SLOTS.len()],
            )?
            .to_cooked()
            .map_err(|error| RenderError::InvalidMaterial(error.into()))?;
            let device = &self.builder.device;
            let (handle, _) =
                materials.upload(device, queue, material_layouts, Material::read(&cooked)?, |_| None)?;
            self.default_material = Some(handle);
        }
        self.build(sources, BuildOn::ThisThread);
        let device = &self.builder.device;
        let info = surface.info;
        let texels = u64::from(info.width) * u64::from(info.height);
        if info.width == 0
            || info.height == 0
            || info.texels.len() as u64 != texels
            || !surface.indices.len().is_multiple_of(3)
        {
            return Err(RenderError::InvalidWater("its info texture's texels or its indices don't add up"));
        }
        let vertex_buffer = buffer::filled(
            device,
            Some("water vertices"),
            bytemuck::cast_slice(surface.vertices),
            wgpu::BufferUsages::VERTEX,
        );
        let index_buffer = buffer::filled(
            device,
            Some("water indices"),
            bytemuck::cast_slice(surface.indices),
            wgpu::BufferUsages::INDEX,
        );
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("water info"),
                size: wgpu::Extent3d { width: info.width, height: info.height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(info.texels),
        );
        let placement = [
            info.origin[0],
            info.origin[1],
            1.0 / (info.width as f32 * info.texel),
            1.0 / (info.height as f32 * info.texel),
        ];
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water body"),
            size: size_of::<GpuWaterBody>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.generations[slot] = self.generations[slot].wrapping_add(1);
        let generation = self.generations[slot];
        self.bodies[slot] = Some(Body {
            generation,
            vertices: vertex_buffer,
            indices: index_buffer,
            index_count: surface.indices.len() as u32,
            info: texture.create_view(&Default::default()),
            uniforms,
            bounds: surface.bounds,
            look,
            placement,
            info_bytes: texels * 4,
            mesh_bytes: (size_of_val(surface.vertices) + size_of_val(surface.indices)) as u64,
            groups: [None, None],
            last_group: 0,
        });
        self.count_bodies();
        Ok(WaterHandle { slot: slot as u32, generation })
    }

    /// Lets go of a body: nothing draws it from the next frame. A stale handle frees nothing.
    pub(crate) fn free(&mut self, handle: WaterHandle) -> bool {
        let slot = handle.slot as usize;
        let current = self
            .bodies
            .get(slot)
            .and_then(Option::as_ref)
            .is_some_and(|body| body.generation == handle.generation);
        if current {
            self.bodies[slot] = None;
            self.count_bodies();
        }
        current
    }

    /// Sets how a body draws from the next frame.
    pub(crate) fn set_look(&mut self, handle: WaterHandle, look: WaterLook) {
        if let Some(body) = self.body_mut(handle) {
            body.look = look;
        }
    }

    fn body_mut(&mut self, handle: WaterHandle) -> Option<&mut Body> {
        self.bodies
            .get_mut(handle.slot as usize)
            .and_then(Option::as_mut)
            .filter(|body| body.generation == handle.generation)
    }

    fn count_bodies(&mut self) {
        let bodies = self.bodies.iter().flatten();
        self.stats.bodies = bodies.clone().count() as u32;
        self.stats.info_bytes = bodies.clone().map(|body| body.info_bytes).sum();
        self.stats.mesh_bytes = bodies.map(|body| body.mesh_bytes).sum();
    }

    pub(crate) fn stats(&self) -> WaterStats {
        self.stats
    }

    /// The CPU half of a frame: which bodies draw from `camera` (where the main view stands, with its
    /// `clip_from_world` and its size in pixels) and their uniforms, from their materials' blocks. Without a view,
    /// nothing. A body's probe past those shown reflects the sky (`water.wgsl` checks it against the probes' count).
    pub(crate) fn prepare(
        &mut self,
        camera: Option<(Vec3, Mat4, (u32, u32))>,
        materials: &Materials,
        queue: &wgpu::Queue,
    ) {
        self.drawn.clear();
        self.stats.draws = 0;
        self.stats.underside_draws = 0;
        self.stats.triangles = 0;
        self.stats.bound_pixels = 0;
        self.stats.waves = 0;
        self.stats.shown = self.bodies.iter().flatten().filter(|body| body.look.shown).count() as u32;
        let Some((eye, clip_from_world, size)) = camera else { return };
        if self.pipelines.is_none() {
            return;
        }
        for (slot, body) in self.bodies.iter().enumerate() {
            let Some(body) = body.as_ref().filter(|body| body.look.shown) else { continue };
            let water = |handle: &MaterialHandle| {
                materials.record(*handle).is_some_and(|record| record.family == MaterialFamily::Water)
            };
            let Some(material) = body.look.material.filter(water).or(self.default_material).filter(water)
            else {
                continue;
            };
            let mut params = materials
                .params(material)
                .and_then(WaterParams::from_block)
                .unwrap_or_else(|| WaterMaterial::default().gpu_params(&[Swizzle::IDENTITY; 2]));
            // The waves at this frame's sea state and the tier's count, and the bounds grown by the most they move
            // the surface: up and down by their amplitudes, across by their reaches.
            params.waves = SeaState { storm: params.waves, share: self.sea }.waves(self.wave_limit);
            let (rise, reach) = (params.waves.max_amplitude(), params.waves.max_reach());
            let grow = Vec3::new(reach, rise, reach);
            let (min, max) = (body.bounds.0 - grow, body.bounds.1 + grow);
            let pixels = bound_pixels(clip_from_world, min, max, size);
            if pixels == 0 {
                continue;
            }
            // From above, the surface; from below, the underside; within the body's height, both.
            let surface = eye.y >= min.y;
            let underside = eye.y <= max.y;
            self.drawn.push(Drawn { slot: slot as u32, surface, underside, material });
            self.stats.draws += u32::from(surface);
            self.stats.underside_draws += u32::from(underside);
            let triangles = u64::from(body.index_count / 3);
            self.stats.triangles += triangles * (u64::from(surface) + u64::from(underside));
            self.stats.bound_pixels += pixels;
            self.stats.waves += params.waves.wave_count() as u32;
            let uniforms = GpuWaterBody {
                params,
                info: body.placement,
                shape: [body.look.shore_margin.max(0.0), 0.0, 0.0, 0.0],
                probe: [body.look.probe.unwrap_or(NO_PROBE), 0, 0, 0],
            };
            queue.write_buffer(&body.uniforms, 0, bytemuck::bytes_of(&uniforms));
        }
    }

    /// Whether any body draws this frame.
    pub(crate) fn draws(&self) -> bool {
        !self.drawn.is_empty()
    }

    /// This frame's draw, with each drawn body's group made for `depth` (the scene prepass's, where it's read)
    /// and its material's from `records`: `None` when nothing draws.
    pub(crate) fn split_for_record<'a>(
        &'a mut self,
        depth: Option<&wgpu::TextureView>,
        records: &'a [MaterialRecord],
    ) -> Option<WaterDraw<'a>> {
        if self.drawn.is_empty() {
            return None;
        }
        let depth = depth.filter(|_| self.reads_depth).unwrap_or(&self.stand_in);
        for drawn in &self.drawn {
            let Some(body) = self.bodies[drawn.slot as usize].as_mut() else { continue };
            let hit = [body.last_group, 1 - body.last_group]
                .into_iter()
                .find(|&index| body.groups[index].as_ref().is_some_and(|(view, _)| view == depth));
            let index = hit.unwrap_or(1 - body.last_group);
            if hit.is_none() {
                let group = self.builder.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("water body"),
                    layout: &self.group_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: body.uniforms.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&body.info),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(depth),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                body.groups[index] = Some((depth.clone(), group));
            }
            body.last_group = index;
        }
        let pipelines = self.pipelines.as_ref()?;
        // A body a slot at most, so a frame's draws fit an array: nothing allocated a frame.
        let mut draws = [None; MAX_BODIES];
        for (draw, drawn) in draws.iter_mut().zip(&self.drawn) {
            let Some(body) = self.bodies[drawn.slot as usize].as_ref() else { continue };
            let Some(material) = records.get(drawn.material.index()) else { continue };
            let Some((_, group)) = body.groups[body.last_group].as_ref() else { continue };
            *draw = Some(BodyDraw {
                vertices: &body.vertices,
                indices: &body.indices,
                index_count: body.index_count,
                group,
                material: material.bind_group(),
                surface: drawn.surface,
                underside: drawn.underside,
            });
        }
        Some(WaterDraw { surface: &pipelines.surface, underside: &pipelines.underside, bodies: draws })
    }
}

/// A body that draws this frame: its slot, its sides and its material, current when it was prepared.
#[derive(Clone, Copy, Debug)]
struct Drawn {
    slot: u32,
    surface: bool,
    underside: bool,
    material: MaterialHandle,
}

/// The pixels of a `size` view that the box from `min` to `max` covers through `clip_from_world`, held to the
/// view: the whole view where any corner is behind the eye, none where the box lies wholly outside a side.
fn bound_pixels(clip_from_world: Mat4, min: Vec3, max: Vec3, (width, height): (u32, u32)) -> u64 {
    let corners: [Vec4; 8] = std::array::from_fn(|i| {
        let pick = |bit, low: f32, high: f32| if i & bit == 0 { low } else { high };
        clip_from_world * Vec4::new(pick(1, min.x, max.x), pick(2, min.y, max.y), pick(4, min.z, max.z), 1.0)
    });
    // Wholly past one side of the view: nothing.
    let outside = |test: fn(Vec4) -> bool| corners.iter().all(|&corner| test(corner));
    if outside(|c| c.x > c.w) || outside(|c| c.x < -c.w) || outside(|c| c.y > c.w) || outside(|c| c.y < -c.w)
    {
        return 0;
    }
    if corners.iter().any(|corner| corner.w <= 1e-6) {
        return u64::from(width) * u64::from(height);
    }
    let (mut low, mut high) = (glam::Vec2::splat(1.0), glam::Vec2::splat(-1.0));
    for corner in &corners {
        let ndc = corner.truncate().truncate() / corner.w;
        low = low.min(ndc);
        high = high.max(ndc);
    }
    let (low, high) = (
        low.clamp(glam::Vec2::splat(-1.0), glam::Vec2::ONE),
        high.clamp(glam::Vec2::splat(-1.0), glam::Vec2::ONE),
    );
    // At least a pixel each way: a box in view that's thinner than a pixel (a flat body seen edge on) still draws.
    let span = (high - low) * 0.5;
    let across = |share: f32, pixels: u32| (share * pixels as f32).ceil().max(1.0) as u64;
    across(span.x, width) * across(span.y, height)
}

/// One body's draw.
#[derive(Clone, Copy, Debug)]
struct BodyDraw<'a> {
    vertices: &'a wgpu::Buffer,
    indices: &'a wgpu::Buffer,
    index_count: u32,
    group: &'a wgpu::BindGroup,
    material: &'a wgpu::BindGroup,
    surface: bool,
    underside: bool,
}

/// The frame's water draws in the main pass, or in the fog cards' pass after it (see the module docs for where).
#[derive(Debug)]
pub(crate) struct WaterDraw<'a> {
    surface: &'a wgpu::RenderPipeline,
    underside: &'a wgpu::RenderPipeline,
    bodies: [Option<BodyDraw<'a>>; MAX_BODIES],
}

impl WaterDraw<'_> {
    /// Binds `frame`, the world's frame group, as group 0, and each body's groups 2 and 3; group 1 stays as the
    /// pass bound it. What it drew: a call a body and side.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) -> PassCounts {
        let mut counts = PassCounts::default();
        pass.set_bind_group(0, frame, &[]);
        for (pipeline, underside) in [(self.surface, false), (self.underside, true)] {
            let mut set = false;
            for body in self.bodies.iter().flatten() {
                let draws = if underside { body.underside } else { body.surface };
                if draws {
                    if !set {
                        pass.set_pipeline(pipeline);
                        set = true;
                    }
                    pass.set_bind_group(2, body.group, &[]);
                    pass.set_bind_group(3, body.material, &[]);
                    pass.set_vertex_buffer(0, body.vertices.slice(..));
                    pass.set_index_buffer(body.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..body.index_count, 0, 0..1);
                    counts = counts.plus(&PassCounts::call(1, u64::from(body.index_count / 3)));
                }
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use glam::camera::rh::proj::directx;
    use glam::camera::rh::view::look_at_mat4;

    use super::*;

    fn view() -> Mat4 {
        projection() * look_at_mat4(Vec3::new(0.0, 6.0, 0.0), Vec3::ZERO, Vec3::NEG_Z)
    }

    fn projection() -> Mat4 {
        directx::perspective(0.9, 1.0, 0.05, 100.0)
    }

    #[test]
    fn a_body_in_view_covers_its_box_and_one_outside_none() {
        let pixels = bound_pixels(view(), Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 1.0), (100, 100));
        // Two metres across at six, through 0.9 rad: about 0.35 of the view each way.
        assert!((1000..=1500).contains(&pixels), "{pixels}");
        assert_eq!(bound_pixels(view(), Vec3::new(40.0, 0.0, 0.0), Vec3::new(42.0, 0.0, 2.0), (100, 100)), 0);
    }

    #[test]
    fn a_flat_body_seen_edge_on_still_counts_and_one_round_the_eye_covers_the_view() {
        let level = projection() * look_at_mat4(Vec3::new(0.0, 0.0, 6.0), Vec3::ZERO, Vec3::Y);
        let pixels = bound_pixels(level, Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 0.0, 2.0), (100, 100));
        // A row of the view, at most.
        assert!((1..=100).contains(&pixels), "{pixels}");
        let around =
            bound_pixels(view(), Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 8.0, 50.0), (64, 32));
        assert_eq!(around, 64 * 32);
    }

    #[test]
    fn the_tiers_settings_hold_one_or_two_ripple_layers() {
        assert!(WaterSettings::default().validate().is_ok());
        for layers in [0, 3] {
            let settings = WaterSettings { ripple_layers: layers, ..WaterSettings::default() };
            assert_eq!(settings.validate().unwrap_err().0, "water.ripple_layers");
        }
    }

    /// Every shipped tier sums four waves (M6 H1a), the shaders' limit; more is refused, and the count is the
    /// pipeline's `WATER_WAVES`.
    #[test]
    fn the_tiers_sum_up_to_four_waves() {
        assert_eq!(WaterSettings::default().wave_count(), MAX_WAVES);
        let five = WaterSettings { waves: 5, ..WaterSettings::default() };
        assert_eq!(five.validate().unwrap_err().0, "water.waves");
        let two = WaterSettings { waves: 2, ..WaterSettings::default() };
        assert_eq!(two.constants(true)[5], ("WATER_WAVES", 2.0));
        for tier in crate::quality::TierTable::shipped().tiers() {
            assert_eq!(tier.render_settings().water.wave_count(), MAX_WAVES, "{:?}", tier.id);
        }
        // The waves run whole cycles in the shaders' clock's period.
        assert_eq!(
            f64::from(sapphire_look::water::WAVE_PERIOD),
            sapphire_assets::material::SHADER_TIME_PERIOD
        );
    }

    #[test]
    fn scene_depth_is_read_only_where_the_prepass_runs() {
        let read = |settings: WaterSettings, prepass| settings.constants(prepass)[0].1;
        assert_eq!(read(WaterSettings::default(), true), 1.0);
        assert_eq!(read(WaterSettings::default(), false), 0.0);
        assert_eq!(read(WaterSettings { scene_depth: false, ..WaterSettings::default() }, true), 0.0);
    }
}
