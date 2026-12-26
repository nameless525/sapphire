//! Post's pipelines by variant (the module docs' "Building the variants"): which variants a
//! renderer builds ahead of its frames ([`PostVariants`]), which pipelines a frame draws with, and
//! building them.

use std::ops::{BitOr, BitOrAssign};

use sapphire_look::Dichromacy;
use sapphire_rhi::wgpu;

use super::flare;
use super::focus::{DepthOfFieldSettings, FocusPass};
use super::glare::GlareSettings;
use super::layers::Variant;
use super::shafts::{self, ShaftPass};
use super::upscale::{self, UpscalePass, Upscaler};
use super::{
    CHARACTERS_CONSTANT, COLOR_EFFECTS_CONSTANT, COMPOSITE_PASS, GpuEffects, LAYERS_CONSTANT,
    LENS_EFFECTS_CONSTANT, Layouts, PostEffectSettings, PostEffects, RADIAL_TAPS_CONSTANT, SHARPEN_CONSTANT,
};
use crate::color_vision::{COLOR_VISION_CONSTANTS, COLOR_VISION_PASS};
use crate::inset::{INSET_FORMAT, INSET_RESOLVE_PASS};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Cancel;
use crate::shaders::{self, BuildOn, Precision, Program, ShaderSources};

/// A set of post's switches, the pipeline-overridable constants of `post.wgsl` that pick each
/// frame's variants (the module docs' "Variants"): the variants of a set are every combination of
/// its switches, the lens effects taking sharpening's place. A renderer builds the variants of
/// [`RenderSettings::post_variants`](crate::RenderSettings::post_variants) with itself and those
/// [`Renderer::prewarm_post`](crate::Renderer::prewarm_post) adds, ahead of the frames that draw
/// them; a frame drawing any other variant builds it as it is prepared, which stalls that frame
/// to compile ([`PostStats::first_use_builds`](super::PostStats::first_use_builds) counts them,
/// and the log warns of each).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PostVariants {
    /// `POST_LAYERS` (M1 P2): the diffusion glow, gradient layers, the lens flare or a tinted
    /// vignette.
    pub layers: bool,
    /// `POST_SHARPEN` (M1 P2): the player's sharpening.
    pub sharpening: bool,
    /// `POST_CHARACTERS` (M1 P2): characters bloom by their own threshold and strength (the bloom
    /// prefilter's switch).
    pub character_bloom: bool,
    /// `POST_LENS_EFFECTS` (M1 P3): the radial blur or chromatic aberration.
    pub lens_effects: bool,
    /// `POST_COLOR_EFFECTS` (M1 P3): the inversion, the duotone or speed lines.
    pub color_effects: bool,
}

impl PostVariants {
    /// No switch: the plain variants alone, R3's post.
    pub const NONE: Self = Self {
        layers: false,
        sharpening: false,
        character_bloom: false,
        lens_effects: false,
        color_effects: false,
    };

    /// The compositing layers, sharpening and characters' bloom (M1 P2): what time of day's looks
    /// and the player's settings turn on, at any hour. Renderers build these by default.
    pub const COMPOSITING: Self =
        Self { layers: true, sharpening: true, character_bloom: true, ..Self::NONE };

    /// The screen effects (M1 P3), lens and color: what gameplay's effect stack turns on.
    pub const SCREEN_EFFECTS: Self = Self { lens_effects: true, color_effects: true, ..Self::NONE };

    /// Every switch: all of post's variants.
    pub const ALL: Self = Self::COMPOSITING.union(Self::SCREEN_EFFECTS);

    /// The switches the screen effects of `effects` turn on: what a frame drawing them draws
    /// through. An effect that draws nothing (no strength, no coverage) turns none on.
    pub fn of_effects(effects: &PostEffects) -> Self {
        let (_, drawn) = GpuEffects::new(effects);
        // A tint at the frame's edge is the vignette's to draw (M6 W27), through the compositing layers.
        let layers = effects.vignette.drawn();
        Self { layers, lens_effects: drawn.lens(), color_effects: drawn.color(), ..Self::NONE }
    }

    /// The switches either set turns on.
    pub const fn union(self, other: Self) -> Self {
        Self {
            layers: self.layers || other.layers,
            sharpening: self.sharpening || other.sharpening,
            character_bloom: self.character_bloom || other.character_bloom,
            lens_effects: self.lens_effects || other.lens_effects,
            color_effects: self.color_effects || other.color_effects,
        }
    }

    /// Whether every switch `other` turns on is in this set.
    pub const fn contains(self, other: Self) -> bool {
        (self.layers || !other.layers)
            && (self.sharpening || !other.sharpening)
            && (self.character_bloom || !other.character_bloom)
            && (self.lens_effects || !other.lens_effects)
            && (self.color_effects || !other.color_effects)
    }
}

impl BitOr for PostVariants {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

impl BitOrAssign for PostVariants {
    fn bitor_assign(&mut self, other: Self) {
        *self = self.union(other);
    }
}

/// One of post's pipelines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// The bloom prefilter.
    Prefilter {
        /// It tells characters apart (`POST_CHARACTERS`).
        characters: bool,
    },
    Down,
    Up,
    /// The fused pass, by [`Variant::composite_index`].
    Composite(usize),
    /// The lens flares' step (M6 V10b, `flare`), a compute pipeline: built with the compositing layers' variants,
    /// whose frames may draw a flare.
    Flare,
    /// An inset's resolve (M3 U6, `inset`): its scene exposed and graded into its picture. No frame
    /// variant draws it, so it is outside [`Self::all`]: inventories declare it (`PipelineInventory::insets`).
    Inset,
    /// The colour-vision debug view (M4 A5, `color_vision`): the finished frame as a dichromat sees it.
    /// Outside [`Self::all`] too, built only while the view shows.
    ColorVision(Dichromacy),
    /// Depth of field's passes (M5 L8, `focus`): outside [`Self::all`], built where a tier has them and an
    /// inventory declares focus, or a frame first draws it.
    Focus(FocusPass),
    /// The fused pass by [`Variant::composite_index`], reading the frame through effects' bends (M5 L6,
    /// `post_distortion.wgsl`): outside [`Self::all`], built where a tier has bends and an inventory declares
    /// them, or a frame first draws one.
    Distorted(usize),
    /// The upscaler's passes (M5 L14, `upscale`): outside [`Self::all`], built with the renderer where its
    /// [`Upscaler`] draws them (MetalFX's arm, M6 W17b, its sharpen alone), and on no other.
    Upscale(UpscalePass),
    /// Light shafts' passes (M5 L13, `shafts`): outside [`Self::all`], built with the renderer on a tier that has
    /// them, and on no other.
    Shafts(ShaftPass),
    /// Bloom's up pass at the level of 90 to 180 rows (`glare::level`) with the glare's arms (M6 V15, `glare`):
    /// outside [`Self::all`], built with the renderer on a tier that has glare, and on no other.
    Glare,
}

impl Slot {
    /// How many the frame's variants have.
    const COUNT: usize = 5 + Variant::COMPOSITES;
    /// How many there are, the inset's resolve, the colour-vision views, depth of field's, the distorted
    /// composites and the upscaler's with them.
    const SLOTS: usize = Self::COUNT
        + 1
        + Dichromacy::ALL.len()
        + FocusPass::ALL.len()
        + Variant::COMPOSITES
        + UpscalePass::ALL.len()
        + ShaftPass::ALL.len()
        + 1;

    /// The pipelines outside the frame's variants, which something else asks for.
    pub(super) fn others() -> impl Iterator<Item = Self> {
        [Self::Inset]
            .into_iter()
            .chain(Dichromacy::ALL.map(Self::ColorVision))
            .chain(FocusPass::ALL.map(Self::Focus))
            .chain((0..Variant::COMPOSITES).map(Self::Distorted))
            .chain(UpscalePass::ALL.map(Self::Upscale))
            .chain(ShaftPass::ALL.map(Self::Shafts))
            .chain([Self::Glare])
    }

    /// Whether a post pass with depth of field's `settings`, bends or not (`distortion`), its `upscaler`, light
    /// shafts or not (`shafts`) and glare or not (`glare`) can draw with it: not depth of field's passes a tier
    /// lacks, a distorted composite on a tier without bends, nor an upscaler's, the shafts' or the glare's passes on
    /// a tier without them.
    pub(super) fn drawable_with(
        self,
        settings: DepthOfFieldSettings,
        distortion: bool,
        upscaler: Upscaler,
        (shafts, glare): (bool, bool),
    ) -> bool {
        match self {
            Self::Focus(pass) => settings.has(pass),
            Self::Distorted(_) => distortion,
            Self::Upscale(pass) => upscaler.passes().contains(&pass),
            Self::Shafts(_) => shafts,
            Self::Glare => glare,
            _ => true,
        }
    }

    /// A fused pass's distorted form (M5 L6): `None` for any other pipeline.
    pub(super) fn distorted(self) -> Option<Self> {
        match self {
            Self::Composite(index) => Some(Self::Distorted(index)),
            _ => None,
        }
    }

    /// Every pipeline post has, in [`Self::index`]'s order.
    pub(super) fn all() -> impl Iterator<Item = Self> {
        [Self::Prefilter { characters: false }, Self::Prefilter { characters: true }, Self::Down, Self::Up]
            .into_iter()
            .chain((0..Variant::COMPOSITES).map(Self::Composite))
            .chain([Self::Flare])
    }

    fn index(self) -> usize {
        match self {
            Self::Prefilter { characters } => usize::from(characters),
            Self::Down => 2,
            Self::Up => 3,
            Self::Composite(index) => 4 + index,
            Self::Flare => Self::COUNT - 1,
            Self::Inset => Self::COUNT,
            Self::ColorVision(dichromacy) => Self::COUNT + 1 + dichromacy as usize,
            Self::Focus(pass) => Self::COUNT + 1 + Dichromacy::ALL.len() + pass as usize,
            Self::Distorted(index) => Self::COUNT + 1 + Dichromacy::ALL.len() + FocusPass::ALL.len() + index,
            Self::Upscale(pass) => {
                Self::COUNT
                    + 1
                    + Dichromacy::ALL.len()
                    + FocusPass::ALL.len()
                    + Variant::COMPOSITES
                    + pass as usize
            }
            Self::Shafts(pass) => {
                Self::COUNT
                    + 1
                    + Dichromacy::ALL.len()
                    + FocusPass::ALL.len()
                    + Variant::COMPOSITES
                    + UpscalePass::ALL.len()
                    + pass as usize
            }
            Self::Glare => Self::SLOTS - 1,
        }
    }

    /// The switches a frame turns on to draw with this pipeline, and the bloom levels its chain
    /// must have: the prefilter needs one, the down and up passes two.
    fn needs(self) -> (PostVariants, u32) {
        match self {
            Self::Prefilter { characters } => {
                (PostVariants { character_bloom: characters, ..PostVariants::NONE }, 1)
            }
            Self::Down | Self::Up => (PostVariants::NONE, 2),
            Self::Flare => (PostVariants { layers: true, ..PostVariants::NONE }, 0),
            Self::Composite(index) | Self::Distorted(index) => {
                let (layers, sharpening, lens_effects, color_effects) = Variant::composite(index);
                let switches =
                    PostVariants { layers, sharpening, lens_effects, color_effects, ..PostVariants::NONE };
                (switches, 0)
            }
            Self::Inset
            | Self::ColorVision(_)
            | Self::Focus(_)
            | Self::Upscale(_)
            | Self::Shafts(_)
            | Self::Glare => (PostVariants::NONE, 0),
        }
    }

    /// The pipelines of the variants of `variants`, with a bloom chain of `bloom_levels`.
    pub(super) fn within(variants: PostVariants, bloom_levels: u32) -> impl Iterator<Item = Self> {
        Self::all().filter(move |slot| {
            let (switches, levels) = slot.needs();
            variants.contains(switches) && bloom_levels >= levels
        })
    }

    /// The pipelines a frame drawing `variant` draws with: the bloom chain's, of `bloom_levels`,
    /// if it runs (`bloom`), and the fused pass's, with the flares' step where it has the layers.
    pub(super) fn drawn(variant: Variant, bloom: bool, bloom_levels: u32) -> impl Iterator<Item = Self> {
        let composite = variant.composite_index();
        Self::all().filter(move |&slot| match slot {
            Self::Prefilter { characters } => bloom && characters == variant.characters,
            Self::Down | Self::Up => bloom && bloom_levels >= 2,
            Self::Composite(index) => index == composite,
            Self::Flare => variant.layers,
            Self::Inset
            | Self::ColorVision(_)
            | Self::Focus(_)
            | Self::Distorted(_)
            | Self::Upscale(_)
            | Self::Shafts(_)
            | Self::Glare => false,
        })
    }
}

/// Post's program as its pipelines are built from it: `post.wgsl`'s module, and, where the edge upscale is built in
/// half precision (M6 P7, [`crate::HalfPrecision::upscaler`]), the same program built in half, which that pass
/// alone is built from. Every other pass, the sharpen after it among them, is built from the first.
#[derive(Clone, Debug)]
pub(crate) struct Modules {
    full: wgpu::ShaderModule,
    half: Option<wgpu::ShaderModule>,
}

impl Modules {
    /// Post's program from `sources`, and in half too where `half_upscale` says so (a device with `shader_f16`).
    pub(super) fn new(device: &wgpu::Device, sources: &ShaderSources, half_upscale: bool) -> Self {
        let half = half_upscale.then(|| shaders::module_at(device, Program::Post, sources, Precision::Half));
        Self { full: shaders::module(device, Program::Post, sources), half }
    }

    /// The program in full precision, which every pass but a half edge upscale is built from.
    pub(super) fn full(&self) -> &wgpu::ShaderModule {
        &self.full
    }

    /// Whether the edge upscale is built in half.
    pub(crate) fn half_upscale(&self) -> bool {
        self.half.is_some()
    }

    /// The module `slot` is built from.
    fn of(&self, slot: Slot) -> &wgpu::ShaderModule {
        match (slot, &self.half) {
            (Slot::Upscale(UpscalePass::Edge), Some(half)) => half,
            _ => &self.full,
        }
    }
}

/// What post's pipelines are built with, but `post.wgsl`'s module: their layouts (which the
/// passes' bind groups use too), the formats they write and the tier's effect and glare settings.
#[derive(Clone, Debug)]
pub(super) struct Builder {
    pub device: wgpu::Device,
    pub shared_layout: wgpu::BindGroupLayout,
    pub layouts: Layouts,
    pub bloom_format: wgpu::TextureFormat,
    pub output_format: wgpu::TextureFormat,
    pub effects: PostEffectSettings,
    /// The tier's glare (M6 V15): its pipeline's constants.
    pub glare: GlareSettings,
    /// The lens flares' step's group layouts (M6 V10b, `flare::layouts`).
    pub flare: [wgpu::BindGroupLayout; 2],
    /// Light shafts' mask reads the storm deck's gaps (M6 V16): its `CLOUD_SHADOWS`, the tier's cloud shadows.
    pub clouds: bool,
    pub builds: PipelineBuilds,
}

impl Builder {
    /// Pipeline `slot` from `module` (`post.wgsl`): the render pipelines, or the lens flares' step's compute one.
    fn build(&self, modules: &Modules, slot: Slot) -> Built {
        match slot {
            Slot::Flare => {
                Built::Compute(flare::pipeline(&self.device, &self.builds, &self.flare, modules.full()))
            }
            _ => Built::Render(self.render(modules, slot)),
        }
    }

    /// Render pipeline `slot` from `module` (`post.wgsl`): bloom passes write the bloom format, the fused
    /// pass the output's, its effect variants with the tier's effect settings.
    fn render(&self, modules: &Modules, slot: Slot) -> wgpu::RenderPipeline {
        let module = modules.of(slot);
        let switch = |on: bool| if on { 1.0 } else { 0.0 };
        let (fullscreen, two) = ("vs_fullscreen", &self.layouts.two);
        match slot {
            Slot::Prefilter { characters } => {
                let constants = [(CHARACTERS_CONSTANT, switch(characters))];
                let (layout, format) = (two, self.bloom_format);
                let names = ("bloom prefilter", fullscreen, "fs_bloom_prefilter");
                self.pipeline(module, PipelineFamily::Post, names, layout, format, &constants)
            }
            Slot::Down => {
                let (layout, format) = (&self.layouts.one, self.bloom_format);
                let names = ("bloom down", fullscreen, "fs_bloom_down");
                self.pipeline(module, PipelineFamily::Post, names, layout, format, &[])
            }
            Slot::Up => {
                let names = ("bloom up", fullscreen, "fs_bloom_up");
                self.pipeline(module, PipelineFamily::Post, names, two, self.bloom_format, &[])
            }
            // The glare's (M6 V15): the up pass's twin, with the tier's star as its constants.
            Slot::Glare => {
                let names = ("bloom up with glare", fullscreen, "fs_bloom_up_glare");
                let constants = self.glare.constants();
                self.pipeline(module, PipelineFamily::Post, names, two, self.bloom_format, &constants)
            }
            Slot::Flare => unreachable!("the lens flares' step is a compute pipeline"),
            // The plain variant is R3's fused pass; the others composite.
            Slot::Composite(index) | Slot::Distorted(index) => {
                let distorted = matches!(slot, Slot::Distorted(_));
                let (layers, sharpen, lens, color) = Variant::composite(index);
                let constants = [
                    (LAYERS_CONSTANT, switch(layers)),
                    (SHARPEN_CONSTANT, switch(sharpen)),
                    (LENS_EFFECTS_CONSTANT, switch(lens)),
                    (COLOR_EFFECTS_CONSTANT, switch(color)),
                    (RADIAL_TAPS_CONSTANT, f64::from(self.effects.radial_blur_taps)),
                ];
                let (fragment, constants) = match (index, distorted) {
                    (0, false) => ("fs_post", &[][..]),
                    (_, false) => ("fs_composite", &constants[..]),
                    // Bends (M5 L6): each variant's own form, its layout reading the offsets too.
                    (0, true) => ("fs_post_distorted", &[][..]),
                    (_, true) => ("fs_composite_distorted", &constants[..]),
                };
                let (layout, family) = if distorted {
                    (&self.layouts.distorted, PipelineFamily::Distortion)
                } else {
                    (&self.layouts.composite, PipelineFamily::Post)
                };
                let names = (COMPOSITE_PASS, fullscreen, fragment);
                self.pipeline(module, family, names, layout, self.output_format, constants)
            }
            // The composite's layout, as an inset's group binds the frame's grading LUTs.
            Slot::Inset => {
                let names = (INSET_RESOLVE_PASS, fullscreen, "fs_inset");
                let layout = &self.layouts.composite;
                self.pipeline(module, PipelineFamily::Inset, names, layout, INSET_FORMAT, &[])
            }
            // The finished frame in, by `texture0`, and the dichromacy's matrix as constants.
            Slot::ColorVision(dichromacy) => {
                let matrix = dichromacy.matrix();
                let constants: [(&str, f64); 9] = std::array::from_fn(|index| {
                    (COLOR_VISION_CONSTANTS[index], f64::from(matrix[index / 3][index % 3]))
                });
                let names = (COLOR_VISION_PASS, fullscreen, "fs_color_vision");
                let (layout, format) = (&self.layouts.one, self.output_format);
                self.pipeline(module, PipelineFamily::Debug, names, layout, format, &constants)
            }
            // Every pass writes HDR light at the scene colour's format: the half sizes hold their blur in
            // alpha, the composite and the backdrop the mask they read.
            Slot::Focus(pass) => {
                let (name, fragment) = pass.names();
                let layout = match pass {
                    FocusPass::Prepare => &self.layouts.focus_depth,
                    FocusPass::Composite => &self.layouts.focus_composite,
                    FocusPass::Gather | FocusPass::Backdrop => &self.layouts.one,
                };
                let names = (name, fullscreen, fragment);
                // The backdrop is an inset's, declared with them: a miss names the entry that declares it.
                let family =
                    if pass == FocusPass::Backdrop { PipelineFamily::Inset } else { PipelineFamily::Focus };
                self.pipeline(module, family, names, layout, SCENE_COLOR_FORMAT, &[])
            }
            // The upscaler's (M5 L14): its own group 0, its constants alone, and one texture in. The upscale writes
            // its perceptual values at 10 bits, either sharpen the target.
            Slot::Upscale(pass) => {
                let (name, fragment) = pass.names();
                let format = match pass {
                    UpscalePass::Edge => upscale::FORMAT,
                    UpscalePass::Sharpen | UpscalePass::SharpenDisplay => self.output_format,
                };
                let groups = [&self.layouts.upscale, &self.layouts.one];
                self.pipeline_in(
                    groups,
                    module,
                    PipelineFamily::Post,
                    (name, fullscreen, fragment),
                    format,
                    &[],
                )
            }
            // Light shafts' (M5 L13): their own group 0 (post's constants and sampler, and theirs), and the depth,
            // the mask or bloom's two levels and the march in. The mask and the march write their shares, the up
            // pass bloom's top level at half floats. The mask reads the storm deck's gaps on a tier whose world takes
            // its shadow (M6 V16); without, it compiles as it was.
            Slot::Shafts(pass) => {
                let (name, fragment) = pass.names();
                let (layout, format) = match pass {
                    ShaftPass::Mask => (&self.layouts.shaft_mask, shafts::MASK_FORMAT),
                    ShaftPass::March => (&self.layouts.one, shafts::MARCH_FORMAT),
                    ShaftPass::Up => (&self.layouts.shaft_up, shafts::UP_FORMAT),
                };
                let clouds = [(crate::shadows::override_constant::CLOUDS, 1.0)];
                let constants = if pass == ShaftPass::Mask && self.clouds { &clouds[..] } else { &[] };
                let groups = [&self.layouts.shaft, layout];
                self.pipeline_in(
                    groups,
                    module,
                    PipelineFamily::Post,
                    (name, fullscreen, fragment),
                    format,
                    constants,
                )
            }
        }
    }

    /// A fullscreen pipeline for `family` drawing one triangle into `format`, reading the shared
    /// group and `layout`, named and with entry points by `(name, vertex, fragment)`.
    fn pipeline(
        &self,
        module: &wgpu::ShaderModule,
        family: PipelineFamily,
        names: (&str, &str, &str),
        layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        constants: &[(&str, f64)],
    ) -> wgpu::RenderPipeline {
        self.pipeline_in([&self.shared_layout, layout], module, family, names, format, constants)
    }

    /// [`Self::pipeline`] reading `groups` as groups 0 and 1.
    fn pipeline_in(
        &self,
        groups: [&wgpu::BindGroupLayout; 2],
        module: &wgpu::ShaderModule,
        family: PipelineFamily,
        (name, vertex, fragment): (&str, &str, &str),
        format: wgpu::TextureFormat,
        constants: &[(&str, f64)],
    ) -> wgpu::RenderPipeline {
        let pipeline_layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(name),
            bind_group_layouts: &groups.map(Some),
            immediate_size: 0,
        });
        let compilation_options = wgpu::PipelineCompilationOptions { constants, ..Default::default() };
        self.builds.render(
            &self.device,
            family,
            &wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vertex),
                    compilation_options: compilation_options.clone(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fragment),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }
}

/// A pipeline [`Builder::build`] built: every slot's is a render pipeline but the flares' step's.
#[derive(Debug)]
enum Built {
    Render(wgpu::RenderPipeline),
    Compute(wgpu::ComputePipeline),
}

/// Post's pipelines built so far, by [`Slot`]: the render pipelines by index, and the flares' step's apart.
#[derive(Clone, Debug)]
pub(crate) struct Pipelines {
    slots: [Option<wgpu::RenderPipeline>; Slot::SLOTS],
    flare: Option<wgpu::ComputePipeline>,
}

// By hand: an array past 32 has no derived `Default`.
impl Default for Pipelines {
    fn default() -> Self {
        Self { slots: std::array::from_fn(|_| None), flare: None }
    }
}

impl Pipelines {
    /// Render pipeline `slot`, if it is built: `None` for the flares' step ([`Self::flare`]).
    pub(super) fn get(&self, slot: Slot) -> Option<&wgpu::RenderPipeline> {
        self.slots[slot.index()].as_ref()
    }

    /// The lens flares' step's pipeline (M6 V10b), if it is built.
    pub(super) fn flare(&self) -> Option<&wgpu::ComputePipeline> {
        self.flare.as_ref()
    }

    /// Whether `slot` is built.
    pub(super) fn built(&self, slot: Slot) -> bool {
        match slot {
            Slot::Flare => self.flare.is_some(),
            _ => self.get(slot).is_some(),
        }
    }

    /// Takes in `built` as `slot`'s.
    fn set(&mut self, slot: Slot, built: Built) {
        match built {
            Built::Render(pipeline) => self.slots[slot.index()] = Some(pipeline),
            Built::Compute(pipeline) => self.flare = Some(pipeline),
        }
    }

    /// How many are built.
    pub(crate) fn count(&self) -> u32 {
        (self.slots.iter().flatten().count() + usize::from(self.flare.is_some())) as u32
    }

    /// Builds those of `slots` that aren't built yet from `module`, and says how many it built.
    pub(super) fn build(
        &mut self,
        builder: &Builder,
        modules: &Modules,
        slots: impl IntoIterator<Item = Slot>,
    ) -> u32 {
        let mut built = 0;
        for slot in slots {
            if !self.built(slot) {
                self.set(slot, builder.build(modules, slot));
                built += 1;
            }
        }
        built
    }

    /// A tier change combines the new defaults and already used variants from the old tier.
    fn missing(&self, slots: impl IntoIterator<Item = Slot>) -> Vec<Slot> {
        let mut seen = [false; Slot::SLOTS];
        slots
            .into_iter()
            .filter(|&slot| !std::mem::replace(&mut seen[slot.index()], true) && !self.built(slot))
            .collect()
    }

    /// [`Self::build`] of a batch, where `on` says.
    pub(super) fn build_all(
        &mut self,
        builder: &Builder,
        modules: &Modules,
        slots: impl IntoIterator<Item = Slot>,
        on: BuildOn,
    ) -> u32 {
        let missing = self.missing(slots);
        let builds = missing.iter().map(|&slot| move || builder.build(modules, slot)).collect();
        for (&slot, pipeline) in missing.iter().zip(on.run(builds)) {
            self.set(slot, pipeline);
        }
        missing.len() as u32
    }

    /// Takes in what `warmed` (a warm-up's clone of these) built that these lack.
    pub(crate) fn adopt(&mut self, warmed: Self) {
        for (slot, pipeline) in self.slots.iter_mut().zip(warmed.slots) {
            if slot.is_none() {
                *slot = pipeline;
            }
        }
        if self.flare.is_none() {
            self.flare = warmed.flare;
        }
    }

    /// Every pipeline built here, built again from `modules`, unless `cancel` is set first: then
    /// what it returns is to be thrown away.
    pub(super) fn rebuilt(&self, builder: &Builder, modules: &Modules, cancel: &Cancel) -> Self {
        let mut rebuilt = Self::default();
        let built = Slot::all().chain(Slot::others()).filter(|&slot| self.built(slot));
        rebuilt.build(builder, modules, built.take_while(|_| !cancel.is_set()));
        rebuilt
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;
    use sapphire_look::post::{
        ChromaticAberration, Duotone, EffectCoverage, Inversion, RadialBlur, SpeedLines,
    };

    #[test]
    fn overlapping_post_requests_build_each_missing_slot_once_in_order() {
        let slots = [Slot::Down, Slot::Flare, Slot::Down, Slot::Up, Slot::Flare];
        assert_eq!(Pipelines::default().missing(slots), [Slot::Down, Slot::Flare, Slot::Up]);
    }

    fn count(variants: PostVariants, bloom_levels: u32) -> usize {
        Slot::within(variants, bloom_levels).count()
    }

    #[test]
    fn a_set_builds_every_combination_of_its_switches() {
        // The bloom chain's three and the plain fused pass.
        assert_eq!(count(PostVariants::NONE, 5), 4);
        // P2's: the prefilter with the character mask, and the fused pass with the layers,
        // sharpened, or both, and the flares' step with the layers (M6 V10b).
        assert_eq!(count(PostVariants::COMPOSITING, 5), 9);
        // With the screen effects, every pipeline.
        assert_eq!(count(PostVariants::ALL, 5), Slot::COUNT);
        let all: Vec<Slot> = Slot::all().collect();
        assert!(all.iter().enumerate().all(|(index, slot)| slot.index() == index));
        let others: Vec<Slot> = Slot::others().collect();
        assert!(others.iter().zip(Slot::COUNT..).all(|(slot, index)| slot.index() == index));
        assert_eq!(Slot::COUNT + others.len(), Slot::SLOTS);
        // The effects alone: the color effects over the plain or the lens effects' scene.
        assert_eq!(count(PostVariants::SCREEN_EFFECTS, 5), 3 + 4);
        let lens = PostVariants { lens_effects: true, ..PostVariants::NONE };
        assert_eq!(count(lens, 5), 3 + 2);
        // The lens effects never combine with sharpening, so P2 and the lens effects add the
        // lens variant with and without the layers.
        assert_eq!(count(PostVariants::COMPOSITING | lens, 5), 9 + 2);
        // A shorter chain: one level has no down or up pass, none no chain at all.
        assert_eq!(count(PostVariants::NONE, 1), 2);
        assert_eq!(count(PostVariants::COMPOSITING, 0), 5);
    }

    #[test]
    fn a_frame_draws_with_pipelines_of_its_own_variant() {
        let variant = Variant { layers: true, characters: true, color_effects: true, ..Variant::default() };
        let drawn: Vec<Slot> = Slot::drawn(variant, true, 5).collect();
        let composite = Slot::Composite(variant.composite_index());
        assert_eq!(
            drawn,
            [Slot::Prefilter { characters: true }, Slot::Down, Slot::Up, composite, Slot::Flare]
        );
        assert_eq!(Slot::drawn(variant, false, 5).collect::<Vec<_>>(), [composite, Slot::Flare]);
        // Whatever a frame draws is within the set of its switches.
        let switches =
            PostVariants { layers: true, character_bloom: true, color_effects: true, ..PostVariants::NONE };
        let within: Vec<Slot> = Slot::within(switches, 5).collect();
        assert!(drawn.iter().all(|slot| within.contains(slot)));
    }

    #[test]
    fn effects_turn_on_the_switches_of_what_they_draw() {
        assert_eq!(PostVariants::of_effects(&PostEffects::NONE), PostVariants::NONE);
        let blur = PostEffects {
            radial_blur: RadialBlur { center: Vec2::splat(0.5), strength: 0.1 },
            ..PostEffects::NONE
        };
        let lens = PostVariants { lens_effects: true, ..PostVariants::NONE };
        assert_eq!(PostVariants::of_effects(&blur), lens);
        let aberration = ChromaticAberration { center: Vec2::splat(0.5), strength: 0.05 };
        let split = PostEffects { chromatic_aberration: aberration, ..PostEffects::NONE };
        assert_eq!(PostVariants::of_effects(&split), lens);
        let color = PostVariants { color_effects: true, ..PostVariants::NONE };
        for effects in [
            PostEffects {
                inversion: Inversion { amount: 1.0, coverage: EffectCoverage::EVERYWHERE },
                ..PostEffects::NONE
            },
            PostEffects { duotone: Duotone { amount: 1.0, ..Duotone::NONE }, ..PostEffects::NONE },
            PostEffects {
                speed_lines: SpeedLines { opacity: 1.0, width: 0.2, ..SpeedLines::NONE },
                ..PostEffects::NONE
            },
        ] {
            assert_eq!(PostVariants::of_effects(&effects), color, "{effects:?}");
        }
        // Covering nothing draws nothing.
        let hidden = Inversion { amount: 1.0, coverage: EffectCoverage { world: 0.0, characters: 0.0 } };
        assert_eq!(
            PostVariants::of_effects(&PostEffects { inversion: hidden, ..PostEffects::NONE }),
            PostVariants::NONE
        );
        let mut both = lens;
        both |= color;
        assert_eq!(both, PostVariants::SCREEN_EFFECTS);
        assert!(PostVariants::ALL.contains(both) && !both.contains(PostVariants::COMPOSITING));
        assert_eq!(PostVariants::default(), PostVariants::NONE);
    }
}
