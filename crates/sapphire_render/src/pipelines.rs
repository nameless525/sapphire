//! Bind group layouts, vertex layouts and render pipelines for the scene passes and the
//! prepasses: the surface variants of the material families meshes draw with (the anime character
//! shader's static permutations, the environment shader's, fog cards' and foliage's), the anime
//! characters' outline hulls, and foliage's own scene prepass and shadow casters, which displace
//! by the wind and cut alpha-tested cards out.

use std::mem::offset_of;
use std::num::NonZeroU64;

use sapphire_assets::PipelineKey;
use sapphire_assets::material::{MaterialFamily, MaterialFlags};
use sapphire_assets::mesh::{PositionFormat, VertexFoliage, VertexShading, VertexSurface};
use sapphire_rhi::wgpu;

use crate::LOG_TARGET;
use crate::MainDepth;
use crate::ambient;
use crate::character_prepass;
use crate::characters::GpuCharacter;
use crate::cover_surfaces::CoverSurfaceSettings;
use crate::draw::DrawSet;
use crate::environment::{self, EnvironmentSettings};
use crate::fog;
use crate::foliage::{self, FoliageSettings, FoliageWeather};
use crate::gpu_types::{Dequantize, DrawData, FrameUniforms, InstanceData, ViewUniforms};
use crate::grass_trail::TrailRead;
use crate::lights::{GpuLight, capsule_bins};
use crate::measure::CharacterSwitches;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::shader_builds::{Cancel, Step};
use crate::shaders::{self, BuildOn, Precision, ProbeRead, Program, ShaderSources};
use crate::shadows::{self as shadow, ShadowUniforms};
use crate::snow_press::SnowPressSettings;
use crate::wind::{WindBuffer, WindSettings};

/// Reverse-Z depth: cleared to 0, tested with `Greater`. 32-bit float keeps precision all
/// the way out with an infinite far plane.
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The scene's depth where the main pass may test `Equal` against the scene prepass's (M6 F5,
/// [`scene_depth_format`]): the same 32-bit float depth, with a stencil whose [`TIE_BIT`] keeps exact
/// ties. Taken only where the device has it (`DEPTH32FLOAT_STENCIL8`, which `sapphire_rhi` enables
/// wherever the adapter has it); elsewhere the main pass keeps its own depth.
pub(crate) const TIE_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32FloatStencil8;

/// The stencil's bit that keeps a pixel for the first fragment that passes `Equal` there (M6 F5): the
/// main pass clears it to 0, and each `Equal` twin passes only where it is 0 and sets it. Bit 0 alone,
/// and the twins neither read nor write the others, but they are free only so far: the stencil exists
/// only on a renderer whose main pass may test `Equal` (else the depth is [`DEPTH_FORMAT`]); the scene
/// prepass and the main pass each clear all eight bits, so nothing the prepass writes reaches the main
/// pass; and the twins compare against the pass's reference under this bit's mask, so a stencil
/// reference set later in the main pass must keep bit 0 clear.
pub(crate) const TIE_BIT: u32 = 1;

/// The depth format of the scene prepass, the main pass and the insets' main passes, and so of every
/// pipeline that draws in them (M6 F5): [`TIE_DEPTH_FORMAT`] on a renderer whose main pass may test
/// `Equal` against the scene prepass's depth (`equal_depth`), else [`DEPTH_FORMAT`], as before. The
/// shadow maps and the character prepass keep [`DEPTH_FORMAT`] either way.
pub(crate) fn scene_depth_format(equal_depth: bool) -> wgpu::TextureFormat {
    if equal_depth { TIE_DEPTH_FORMAT } else { DEPTH_FORMAT }
}

/// What a pass that draws into the scene's depth (`depth`, [`scene_depth_format`]'s) does with its
/// stencil: nothing where it has none; else the tie bit cleared and kept as `store` keeps the depth,
/// since a pass whose two aspects store differently costs wgpu a pass of its own to zero the other.
pub(crate) fn tie_stencil_ops(
    depth: wgpu::TextureFormat,
    store: wgpu::StoreOp,
) -> Option<wgpu::Operations<u32>> {
    depth.has_stencil_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store })
}

/// The stencil state of an `Equal` twin (M6 F5): it passes only where [`TIE_BIT`] is clear (the pass's
/// stencil reference is 0) and sets the bit where it passes, so of the fragments tied exactly at a
/// pixel's depth the first drawn keeps it, as under `Greater` with the pass's own depth. A fragment
/// that discards writes nothing, as it wrote no depth.
fn tie_stencil() -> wgpu::StencilState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Invert,
    };
    wgpu::StencilState { front: face, back: face, read_mask: TIE_BIT, write_mask: TIE_BIT }
}

/// The main pass's color: linear HDR light, unclamped, which post tone maps into the target.
/// Alpha is kept for the character bloom mask (M1 C7).
pub(crate) const SCENE_COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The scene prepass's world normals, octahedral: 4 bytes a pixel with f16's 11 significant
/// bits, finer than 8-bit unorm and renderable everywhere.
pub(crate) const NORMALS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The scene prepass's velocity, in texture coordinates. f16 resolves motion to a small
/// fraction of a pixel at 4K up to about half the screen per frame.
pub(crate) const VELOCITY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The scene prepass's outline mask (M1 C4): 1 where an outline hull is the nearest surface; a
/// fading character's surfaces and hulls write their own codes ([`outline_mask`], M1 C7).
pub(crate) const OUTLINES_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// The color target of a debug view's replay of the main pass ([`Replay`]), which its copies
/// write nothing to: the smallest the copies' fragment stages can have.
pub(crate) const REPLAY_COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// The color target of the material debug views' replay ([`Replay::Values`]): the values the
/// anime character pipelines' debug entry points write (`character_debug_values` in
/// `anime_character.wgsl`): bounded integer codes exact in half floats, and half-float widths.
pub(crate) const VALUES_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The depth and stencil of a debug view's replay of the main pass ([`Replay`]) on `device`:
/// 32-bit float depth, as the main pass's, where the device has it with a stencil
/// (`DEPTH32FLOAT_STENCIL8`, which `sapphire_rhi` enables wherever the adapter has it), else
/// WebGPU's always-available `Depth24PlusStencil8`.
pub(crate) fn replay_depth_format(device: &wgpu::Device) -> wgpu::TextureFormat {
    if device.features().contains(wgpu::Features::DEPTH32FLOAT_STENCIL8) {
        wgpu::TextureFormat::Depth32FloatStencil8
    } else {
        wgpu::TextureFormat::Depth24PlusStencil8
    }
}

/// The outline mask's values (`OUTLINE_MASK_*` in `frame.wgsl`). Temporal AA's responsive mask
/// gives a fading character's pixels the world's reactivity, so the proximity fade's dither
/// resolves into a blend; GTAO leaves out every hull, whatever it outlines (above 0.5).
#[cfg_attr(not(test), expect(dead_code, reason = "the shaders write and read them; tests check they agree"))]
pub(crate) mod outline_mask {
    /// An outline hull.
    pub const LINE: f32 = 1.0;
    /// A fading character's surface (M1 C7), which the masked scene prepass writes.
    pub const FADING: f32 = 0.25;
    /// A fading character's outline hull (M1 C7).
    pub const FADING_LINE: f32 = 0.75;
}

/// The scene prepass's color targets: normals, velocity where something reads it (`velocity`,
/// temporal AA; the slot stays, empty, so the mask keeps its location) and the outline mask, which
/// every nearest surface replaces: ordinary surfaces write 0, hulls and fading characters
/// their respective codes. Draw ordering across variants cannot leave a farther surface's mask.
///
/// Where the scene prepass draws the characters' depth and IDs too (`shared`, M6 F4), the character
/// prepass's IDs and depth packed in one colour follow (`character_prepass::SHARED_FORMAT`), which only
/// the character section's pipelines write (`characters`, with hair's IDs writing R alone); every
/// other pipeline of the pass writes nothing there, through an empty mask and no output.
///
/// On a renderer that traces reflections (`reflections`, M6 W10) the outline mask's target has a G for
/// the reflection ask (`screen_reflections::MASK_FORMAT`): every pipeline writes it, 0 but the plain
/// scene prepass's.
fn scene_prepass_targets(
    velocity: bool,
    shared: bool,
    characters: Option<wgpu::ColorWrites>,
    reflections: bool,
) -> Vec<Option<wgpu::ColorTargetState>> {
    let target = |format, write_mask| Some(wgpu::ColorTargetState { format, blend: None, write_mask });
    let mut targets = vec![
        target(NORMALS_FORMAT, wgpu::ColorWrites::ALL),
        velocity.then(|| target(VELOCITY_FORMAT, wgpu::ColorWrites::ALL)).flatten(),
        target(crate::screen_reflections::mask_format(reflections), wgpu::ColorWrites::ALL),
    ];
    if shared {
        let writes = characters.unwrap_or(wgpu::ColorWrites::empty());
        targets.push(target(character_prepass::SHARED_FORMAT, writes));
    }
    targets
}

/// Vertex buffer slots. Every mesh pass binds the draw record and positions; a position-only
/// pass (shadows, the character prepass) needs nothing more, so the streams it skips come last,
/// foliage's own stream after them all.
pub(crate) mod slot {
    /// The draw record, stepped per instance.
    pub const DRAW: u32 = 0;
    /// The mesh's position stream, or a skinned or morphed instance's skinning output.
    pub const POSITIONS: u32 = 1;
    /// Normal and outline normal (likewise).
    pub const SHADING: u32 = 2;
    /// UV and vertex color: always the mesh's.
    pub const SURFACE: u32 = 3;
    /// Positions when the instance was last drawn, for velocity (the scene prepass): the other
    /// half of a skinned instance's outputs, or slot 1's buffer again. Bound without temporal AA
    /// too, since one vertex stage serves both, which reads it only with a velocity target.
    pub const PREVIOUS_POSITIONS: u32 = 4;
    /// The foliage stream (M1 W6): wind weights, phase and gradient, of foliage passes alone.
    pub const FOLIAGE: u32 = 5;
}

/// Slot 0: the draw record (WGSL `DrawRecord`).
pub(crate) const DRAW_ATTRIBUTES: [wgpu::VertexAttribute; 5] = {
    let dequantize = offset_of!(DrawData, dequantize);
    [
        attribute(5, wgpu::VertexFormat::Uint32, offset_of!(DrawData, instance)),
        attribute(6, wgpu::VertexFormat::Uint32, offset_of!(DrawData, material)),
        attribute(7, wgpu::VertexFormat::Float32x3, dequantize + offset_of!(Dequantize, position_offset)),
        attribute(8, wgpu::VertexFormat::Float32x3, dequantize + offset_of!(Dequantize, position_scale)),
        attribute(9, wgpu::VertexFormat::Float32x4, dequantize + offset_of!(Dequantize, uv_transform)),
    ]
};

/// Slot 1 for quantized positions ([`PositionFormat::Unorm16`]).
pub(crate) const POSITION_UNORM16_ATTRIBUTES: [wgpu::VertexAttribute; 1] =
    [attribute(0, wgpu::VertexFormat::Unorm16x4, 0)];

/// Slot 1 for f32 positions ([`PositionFormat::Float32`]). The shader reads a `vec4`, whose w
/// the vertex fetch fills with 1.
pub(crate) const POSITION_FLOAT32_ATTRIBUTES: [wgpu::VertexAttribute; 1] =
    [attribute(0, wgpu::VertexFormat::Float32x3, 0)];

/// Slot 2: [`VertexShading`].
pub(crate) const SHADING_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    [attribute(1, wgpu::VertexFormat::Snorm16x2, 0), attribute(2, wgpu::VertexFormat::Snorm16x2, 4)];

/// Slot 3: [`VertexSurface`].
pub(crate) const SURFACE_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    [attribute(3, wgpu::VertexFormat::Unorm16x2, 0), attribute(4, wgpu::VertexFormat::Unorm8x4, 4)];

/// Slot 5: [`VertexFoliage`], its weights and phase, then its gradient and reserved bytes.
pub(crate) const FOLIAGE_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    [attribute(11, wgpu::VertexFormat::Unorm8x4, 0), attribute(12, wgpu::VertexFormat::Unorm8x4, 4)];

/// The slot 1 attributes for meshes in `format`.
pub(crate) fn position_attributes(format: PositionFormat) -> &'static [wgpu::VertexAttribute] {
    match format {
        PositionFormat::Unorm16 => &POSITION_UNORM16_ATTRIBUTES,
        PositionFormat::Float32 => &POSITION_FLOAT32_ATTRIBUTES,
    }
}

/// Slot 4 for quantized and f32 positions: slot 1's format at location 10.
pub(crate) const PREVIOUS_UNORM16_ATTRIBUTES: [wgpu::VertexAttribute; 1] =
    [attribute(10, wgpu::VertexFormat::Unorm16x4, 0)];
pub(crate) const PREVIOUS_FLOAT32_ATTRIBUTES: [wgpu::VertexAttribute; 1] =
    [attribute(10, wgpu::VertexFormat::Float32x3, 0)];

/// The slot 4 attributes for meshes in `format`.
pub(crate) fn previous_position_attributes(format: PositionFormat) -> &'static [wgpu::VertexAttribute] {
    match format {
        PositionFormat::Unorm16 => &PREVIOUS_UNORM16_ATTRIBUTES,
        PositionFormat::Float32 => &PREVIOUS_FLOAT32_ATTRIBUTES,
    }
}

const fn attribute(location: u32, format: wgpu::VertexFormat, offset: usize) -> wgpu::VertexAttribute {
    wgpu::VertexAttribute { format, offset: offset as u64, shader_location: location }
}

/// The mesh passes, by the vertex streams they read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeshPass {
    /// The main pass's surface and outline draws: every stream but the previous positions.
    Main,
    /// Positions only.
    CharacterPrepass,
    /// The character prepass of alpha-tested anime character surfaces (M1 C7): positions, and
    /// the surface stream for the alpha test's UVs.
    MaskedCharacterPrepass,
    /// Positions, shading and previous positions.
    ScenePrepass,
    /// The scene prepass of alpha-tested anime character surfaces (M1 C7): every stream.
    MaskedScenePrepass,
    /// The outline hulls in the scene prepass (M1 C4): every stream, the surface stream for the
    /// width's vertex color and the previous positions for velocity.
    OutlinePrepass,
    /// The alpha-tested ones' (M1 C7), which bind their material for the alpha test.
    MaskedOutlinePrepass,
    /// Positions only: the shadow casters (M1 R4).
    Shadow,
    /// The alpha-tested anime character variants' shadow casters (M5 L12): positions, and the
    /// surface stream for the alpha test's UVs and the vertex's material ID.
    MaskedShadow,
    /// Foliage's main pass draws (M1 W6): the main pass's streams and the foliage stream.
    Foliage,
    /// Foliage in the scene prepass: the same streams as the main pass. Its static meshes
    /// move by their instance transform, wind and trail alone.
    FoliagePrepass,
    /// Foliage's shadow casters: positions, the surface stream's UVs and the foliage stream.
    FoliageShadow,
    /// The foliage field's main pass draws (M6 G2a, the `foliage_field` module): foliage's streams
    /// without the draw record, whose block the field binds at a dynamic offset instead.
    Field,
    /// The field in the scene prepass: foliage's prepass streams without the draw record.
    FieldPrepass,
    /// The field's shadow casters: foliage's caster streams without the draw record.
    FieldShadow,
}

impl MeshPass {
    /// The streams the pass binds besides the draw record and positions.
    pub(crate) fn reads_shading(self) -> bool {
        !matches!(
            self,
            Self::CharacterPrepass
                | Self::MaskedCharacterPrepass
                | Self::Shadow
                | Self::MaskedShadow
                | Self::FoliageShadow
                | Self::FieldShadow
        )
    }

    pub(crate) fn reads_surface(self) -> bool {
        !matches!(self, Self::CharacterPrepass | Self::ScenePrepass | Self::Shadow)
    }

    pub(crate) fn reads_previous(self) -> bool {
        matches!(
            self,
            Self::ScenePrepass | Self::MaskedScenePrepass | Self::OutlinePrepass | Self::MaskedOutlinePrepass
        )
    }

    pub(crate) fn reads_foliage(self) -> bool {
        matches!(
            self,
            Self::Foliage
                | Self::FoliagePrepass
                | Self::FoliageShadow
                | Self::Field
                | Self::FieldPrepass
                | Self::FieldShadow
        )
    }

    /// Whether the pass reads the draw record, stepped per instance from slot 0: all but the
    /// field's, whose instances are its plants (M6 G2a).
    pub(crate) fn reads_draw_record(self) -> bool {
        !matches!(self, Self::Field | Self::FieldPrepass | Self::FieldShadow)
    }

    /// Whether the pass shades with materials, binding each draw's group 3: the main pass, and
    /// foliage's every pass, the masked prepasses (M1 C7) and the masked casters (M5 L12), whose
    /// alpha test reads the base color map; the other prepasses' and casters' layouts leave group
    /// 3 out.
    pub(crate) fn binds_materials(self) -> bool {
        matches!(
            self,
            Self::Main
                | Self::Foliage
                | Self::FoliagePrepass
                | Self::FoliageShadow
                | Self::Field
                | Self::FieldPrepass
                | Self::FieldShadow
                | Self::MaskedCharacterPrepass
                | Self::MaskedScenePrepass
                | Self::MaskedOutlinePrepass
                | Self::MaskedShadow
        )
    }

    /// The pass's vertex buffers for a mesh in `format`, in slot order.
    pub(crate) fn buffers(self, format: PositionFormat) -> [Option<wgpu::VertexBufferLayout<'static>>; 6] {
        let vertex = |stride: usize, attributes| {
            Some(wgpu::VertexBufferLayout {
                array_stride: stride as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes,
            })
        };
        [
            self.reads_draw_record().then_some(wgpu::VertexBufferLayout {
                array_stride: size_of::<DrawData>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &DRAW_ATTRIBUTES,
            }),
            vertex(format.stride(), position_attributes(format)),
            if self.reads_shading() { vertex(size_of::<VertexShading>(), &SHADING_ATTRIBUTES) } else { None },
            if self.reads_surface() { vertex(size_of::<VertexSurface>(), &SURFACE_ATTRIBUTES) } else { None },
            if self.reads_previous() {
                vertex(format.stride(), previous_position_attributes(format))
            } else {
                None
            },
            if self.reads_foliage() { vertex(size_of::<VertexFoliage>(), &FOLIAGE_ATTRIBUTES) } else { None },
        ]
    }
}

/// Group 3's bindings: texture slot `i` of a family at binding `i` (families have at most
/// [`material_binding::SAMPLER`] slots), then the samplers.
pub(crate) mod material_binding {
    /// Trilinear, repeating: every UV-mapped slot.
    pub const SAMPLER: u32 = 8;
    /// Linear and clamped, without mips: ramps, read at a row's texel centers so rows never
    /// blend.
    pub const RAMP_SAMPLER: u32 = 9;
    /// Nearest, repeating, level 0 only: material IDs, which must never blend
    /// (`sapphire_assets::character_maps`).
    pub const ID_SAMPLER: u32 = 10;
}

/// The anime character shader's static permutation bits (spec §5.12, M1 plan C1): at most
/// eight, all eight taken. Everything else a material varies (band or ramp diffuse, a deep band,
/// which maps are bound, which layers it has, matcap channels) is a branch on its block that
/// every pixel of a draw takes alike.
///
/// The plan's skinned and morph bits are gone (M1 C7): since M1 R2 skinning and morphs run in a
/// compute pass, and a deformed mesh draws its outputs through the f32-position pipelines
/// ([`PositionFormat`]), a dimension of their own, so neither selected a shader variant. The
/// layers took the skinned bit and two-sided surfaces (M1 C8) the morph bit.
///
/// | Bit | From | What it selects today |
/// |---|---|---|
/// | layers | the material ([`MaterialFlags::LAYERS`]) | [`SurfaceVariant::layers`] (M1 C7): the layers' code (stockings, matcap, highlight, reflection add, emission) is compiled in, branches on the block choosing among them; without it the shader has none of their cost. Eyes always have it |
/// | alpha test | the material ([`MaterialFlags::ALPHA_TEST`]) | [`Coverage::AlphaTest`]: the surface and outline shaders discard below the cutoff |
/// | outline | the material ([`MaterialFlags::OUTLINE`]) | whether the draw is in the outline pass |
/// | two-sided | the material ([`MaterialFlags::DOUBLE_SIDED`]) | [`SurfaceVariant::two_sided`] (M1 C8): no back-face culling in the main pass and both prepasses, back faces shading with the flipped normal (`PERMUTATION_TWO_SIDED`); its outline hull and eyes through hair are the one-sided variant's. Never on transparent surfaces |
/// | face | the material ([`MaterialFlags::FACE`]) | [`Part::Face`] (M1 C3): the face's light split from its SDF map and the key light in head space, its masks and expression, from the character's entry; the bangs' shadow on it (C5); outlines are the body's |
/// | hair | the material ([`MaterialFlags::HAIR`]) | [`Part::Hair`] (M1 C5): the hair mask's occlusion and the highlight band, painted, angel ring or Kajiya-Kay by a branch on the block |
/// | eye | the material ([`MaterialFlags::EYE`]) | [`Part::Eye`] (M1 C5): always lit but going into an environment shadow with the head (the face pass's value), no rim. Its layers (M1 C6) are a branch on the block: the eye itself writes depth and the eye depth mask; its shadow, iris and highlights are transparent eyes ([`SurfaceVariant::EYE_LAYERS`]), blended within that mask in their layers' order, with the iris's parallax and the highlights' motion |
/// | transparent | the material ([`MaterialFlags::TRANSPARENT`]) | [`Coverage::Transparent`]: blended over the frame after the sky, depth-tested without writing, with no outline and in no prepass |
///
/// Eyes through hair ([`MaterialFlags::THROUGH_HAIR`], M1 C5) is no permutation bit: like the
/// outline, it adds the draw to a pass, the eyes-through-hair draws after the outlines, through
/// a pipeline of the face or eye variant's own.
///
/// A variant's pipelines are built for a position format when a mesh in that format is uploaded
/// with a material that needs them, or a material edit moves to the variant (for every format
/// drawn so far), so apps never compile variants they don't use. Building happens there, on
/// the calling thread: an edit into a new variant can hitch once, until pipelines compile on
/// workers at pack load (spec §5.12, "Warm-up"). Transparent draws keep the draw list's order
/// rather than going back to front: sorting comes with draw sorting (spec §5.12, "Sorting").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Permutation(u8);

impl Permutation {
    pub const LAYERS: Self = Self(1 << 0);
    pub const ALPHA_TEST: Self = Self(1 << 1);
    pub const OUTLINE: Self = Self(1 << 2);
    pub const TWO_SIDED: Self = Self(1 << 3);
    pub const FACE: Self = Self(1 << 4);
    pub const HAIR: Self = Self(1 << 5);
    pub const EYE: Self = Self(1 << 6);
    pub const TRANSPARENT: Self = Self(1 << 7);
    /// Every bit: the layers took the plan's skinned bit (0), two-sided surfaces its morph bit
    /// (3).
    #[cfg(test)]
    pub const ALL: [Self; 8] = [
        Self::LAYERS,
        Self::ALPHA_TEST,
        Self::OUTLINE,
        Self::TWO_SIDED,
        Self::FACE,
        Self::HAIR,
        Self::EYE,
        Self::TRANSPARENT,
    ];

    /// The permutation of a material with `flags`.
    pub(crate) fn new(flags: MaterialFlags) -> Self {
        let bits = [
            (Self::LAYERS, flags.contains(MaterialFlags::LAYERS)),
            (Self::ALPHA_TEST, flags.contains(MaterialFlags::ALPHA_TEST)),
            (Self::OUTLINE, flags.contains(MaterialFlags::OUTLINE)),
            (Self::TWO_SIDED, flags.contains(MaterialFlags::DOUBLE_SIDED)),
            (Self::FACE, flags.contains(MaterialFlags::FACE)),
            (Self::HAIR, flags.contains(MaterialFlags::HAIR)),
            (Self::EYE, flags.contains(MaterialFlags::EYE)),
            (Self::TRANSPARENT, flags.contains(MaterialFlags::TRANSPARENT)),
        ];
        Self(bits.iter().filter(|(_, set)| *set).fold(0, |all, (bit, _)| all | bit.0))
    }

    pub(crate) const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The surface pipelines it draws with. A material is one part, so at most one of the face,
    /// hair and eye bits is set. Transparent surfaces are never two-sided: they draw unsorted,
    /// so both faces of one would blend in whatever order the mesh lists them.
    pub(crate) fn surface(self) -> SurfaceVariant {
        let layers = self.contains(Self::LAYERS);
        let coverage = Coverage::of(self.contains(Self::ALPHA_TEST), self.contains(Self::TRANSPARENT));
        let part = if self.contains(Self::FACE) {
            Part::Face
        } else if self.contains(Self::HAIR) {
            Part::Hair
        } else if self.contains(Self::EYE) {
            Part::Eye
        } else {
            Part::Body
        };
        let variant = if layers {
            SurfaceVariant::layered(coverage, part)
        } else {
            SurfaceVariant::character(coverage, part)
        };
        if self.contains(Self::TWO_SIDED) && coverage != Coverage::Transparent {
            variant.with_two_sided()
        } else {
            variant
        }
    }

    /// Whether it draws an outline hull: transparent surfaces never do.
    pub(crate) fn outlined(self) -> bool {
        self.contains(Self::OUTLINE) && !self.contains(Self::TRANSPARENT)
    }
}

/// How a surface covers what lies behind it: its render state, and the alpha test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Coverage {
    Opaque,
    AlphaTest,
    Transparent,
}

impl Coverage {
    /// The coverages that write depth and can draw an outline.
    pub(crate) const DEPTH_WRITING: [Self; 2] = [Self::Opaque, Self::AlphaTest];

    /// A material's coverage: transparent wins over alpha-tested, which wins over opaque.
    pub(crate) const fn of(alpha_test: bool, transparent: bool) -> Self {
        if transparent {
            Self::Transparent
        } else if alpha_test {
            Self::AlphaTest
        } else {
            Self::Opaque
        }
    }

    /// The coverage of a material with `flags`.
    pub(crate) fn of_flags(flags: MaterialFlags) -> Self {
        Self::of(flags.contains(MaterialFlags::ALPHA_TEST), flags.contains(MaterialFlags::TRANSPARENT))
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// The pipeline-overridable constants the coverage sets, in `anime_character.wgsl`,
    /// `environment.wgsl` and `outline.wgsl` (which has the alpha test's alone, since it draws no
    /// transparent hulls).
    pub(crate) fn constants(self) -> &'static [(&'static str, f64)] {
        match self {
            Self::Opaque => &[],
            Self::AlphaTest => &[(override_constant::ALPHA_TEST, 1.0)],
            Self::Transparent => &[(override_constant::TRANSPARENT, 1.0)],
        }
    }
}

/// Which part of a character a surface shades, each a shader variant of its own: the body, faces
/// (M1 C3), hair and eyes (M1 C5; layered by M1 C6). In the order of the material's
/// `AnimeCharacterParams::SURFACE_*`, which the character prepass writes as the pixel's part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Body,
    Face,
    Hair,
    Eye,
}

impl Part {
    pub(crate) const ALL: [Self; 4] = [Self::Body, Self::Face, Self::Hair, Self::Eye];

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// Its permutation constant, if it has one.
    fn constant(self) -> Option<&'static str> {
        match self {
            Self::Body => None,
            Self::Face => Some(override_constant::FACE),
            Self::Hair => Some(override_constant::HAIR),
            Self::Eye => Some(override_constant::EYE),
        }
    }
}

/// The material families meshes draw with, each through pipelines of its own that bind its
/// parameter buffer in the scene group (group 2, beside the instances) and its textures in
/// group 3: the anime character family, the environment family (M1 W4), fog cards (M1 W3), whose
/// scene group also holds the depth they fade against, and foliage (M1 W6), whose scene group also
/// holds the frame's wind.
pub(crate) const MESH_FAMILIES: [MaterialFamily; 4] = [
    MaterialFamily::AnimeCharacter,
    MaterialFamily::Environment,
    MaterialFamily::FogCard,
    MaterialFamily::Foliage,
];

/// The fog card family's scene group binding of the depth cards fade against (`fog_card.wgsl`).
pub(crate) const FOG_CARD_DEPTH_BINDING: u32 = 2;

/// The foliage family's scene group binding of the frame's wind ([`WindBuffer`], `wind.wgsl`).
pub(crate) const FOLIAGE_WIND_BINDING: u32 = 2;

/// What a surface's pipeline shades with: its material family's shader, and for anime characters
/// the part that has a variant of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Shading {
    /// The anime character shader (`anime_character.wgsl`).
    Character(Part),
    /// The environment shader (`environment.wgsl`, M1 W4).
    Environment,
    /// The environment shader again, for the opaque surfaces near the eye ([`SurfaceVariant::NEAR`], the `near`
    /// module): opaque alone.
    EnvironmentNear,
    /// The foliage shader (`foliage.wgsl`, M1 W6).
    Foliage,
    /// Fog cards (`fog_card.wgsl`, M1 W3): transparent alone.
    FogCard,
}

impl Shading {
    /// Fog cards receive volume fog but never sample the receivers' shadow maps.
    fn receives_shadows(self) -> bool {
        self != Self::FogCard
    }

    /// The material family it draws.
    pub(crate) fn family(self) -> MaterialFamily {
        match self {
            Self::Character(_) => MaterialFamily::AnimeCharacter,
            Self::Environment | Self::EnvironmentNear => MaterialFamily::Environment,
            Self::Foliage => MaterialFamily::Foliage,
            Self::FogCard => MaterialFamily::FogCard,
        }
    }

    /// The streams its main pass draws read: foliage's add the foliage stream.
    pub(crate) fn main_pass(self) -> MeshPass {
        if self == Self::Foliage { MeshPass::Foliage } else { MeshPass::Main }
    }

    /// Its family's position in [`MESH_FAMILIES`]: the scene group its pipelines bind.
    pub(crate) fn scene_group(self) -> usize {
        let family = self.family();
        MESH_FAMILIES
            .iter()
            .position(|&mesh_family| mesh_family == family)
            .expect("meshes draw every shading")
    }
}

/// The surface pipelines one [`PositionFormat`] can draw with: a coverage, and a shading (the
/// family's shader and, for anime characters, the part and the layers), and for anime characters
/// whether both faces draw. For anime characters these are the permutation bits that change the
/// shader or its render state today (see [`Permutation`]);
/// environment and foliage materials vary by their coverage alone, foliage is never transparent
/// (its variant of that coverage has no draws and no pipeline), the environment's near surfaces are
/// opaque alone (likewise), and fog cards are always transparent. Outline hulls depend on the
/// coverage alone, and only anime characters draw them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SurfaceVariant {
    pub coverage: Coverage,
    pub shading: Shading,
    /// An anime character variant with the layers' code compiled in (M1 C7,
    /// [`Permutation::LAYERS`]): bodies, faces and hair whose material has a layer, and every
    /// eye, whose layers (M1 C6) blend in one variant in their order, so its shader keeps the
    /// layers' code rather than split them. False for the other families.
    pub layers: bool,
    /// An anime character variant drawn on both sides (M1 C8, [`Permutation::TWO_SIDED`]): no
    /// back-face culling in the main pass and the prepasses, back faces shading with the
    /// flipped normal. Transparent ones have no draws and no pipeline (blended surfaces keep
    /// culling until transparent draws sort), as foliage's transparent variant has none. False
    /// for the other families.
    pub two_sided: bool,
}

impl SurfaceVariant {
    /// Whether it is an anime character's, of any part.
    pub(crate) fn is_character(self) -> bool {
        matches!(self.shading, Shading::Character(_))
    }

    /// The surfaces of one coverage, in drawing order: the anime characters' parts, then those
    /// with the layers (but eyes, which always have them), then the same on both sides (M1 C8),
    /// then the world (the environment, its surfaces near the eye, then foliage), whose pixels
    /// behind them depth then rejects. Foliage is never transparent, and the near surfaces are
    /// opaque alone: their variants of the other coverages have no draws and no pipeline. Fog cards
    /// are transparent alone. Each entry is the shading, the layers and the sides.
    const PER_COVERAGE: [(Shading, bool, bool); 17] = [
        (Shading::Character(Part::Body), false, false),
        (Shading::Character(Part::Face), false, false),
        (Shading::Character(Part::Hair), false, false),
        (Shading::Character(Part::Eye), true, false),
        (Shading::Character(Part::Body), true, false),
        (Shading::Character(Part::Face), true, false),
        (Shading::Character(Part::Hair), true, false),
        (Shading::Character(Part::Body), false, true),
        (Shading::Character(Part::Face), false, true),
        (Shading::Character(Part::Hair), false, true),
        (Shading::Character(Part::Eye), true, true),
        (Shading::Character(Part::Body), true, true),
        (Shading::Character(Part::Face), true, true),
        (Shading::Character(Part::Hair), true, true),
        (Shading::Environment, false, false),
        (Shading::EnvironmentNear, false, false),
        (Shading::Foliage, false, false),
    ];
    /// The anime character variants of one coverage and one side: [`Self::PER_COVERAGE`]'s first
    /// seven are one-sided, the next seven two-sided.
    const CHARACTER_PARTS: usize = 7;
    /// The anime character variants of a coverage, both sides: [`Self::PER_COVERAGE`]'s first.
    const CHARACTER_KINDS: usize = 2 * Self::CHARACTER_PARTS;
    /// Every variant, in drawing order: by coverage, then shading, and fog cards last.
    pub(crate) const ALL: [Self; 52] = {
        let mut all = [Self::FOG_CARD; 52];
        let coverages = [Coverage::Opaque, Coverage::AlphaTest, Coverage::Transparent];
        let per = Self::PER_COVERAGE.len();
        let mut index = 0;
        while index < coverages.len() * per {
            let (shading, layers, two_sided) = Self::PER_COVERAGE[index % per];
            all[index] = Self { coverage: coverages[index / per], shading, layers, two_sided };
            index += 1;
        }
        all
    };
    /// The variants that write depth: drawn first, and into the prepasses and shadow maps.
    pub(crate) const DEPTH_WRITING: [Self; 34] = {
        let mut variants = [Self::OPAQUE; 34];
        let mut index = 0;
        while index < variants.len() {
            variants[index] = Self::ALL[index];
            index += 1;
        }
        variants
    };
    /// The depth-writing variants the shared scene prepass and shadow caster pipelines draw:
    /// every family's but foliage's, whose own pipelines displace by the wind and cut alpha-tested
    /// cards out ([`Self::FOLIAGE`]). The shared casters cull nothing, so they draw two-sided
    /// surfaces as they are.
    pub(crate) const SHARED_DEPTH: [Self; 32] = {
        let mut variants = [Self::OPAQUE; 32];
        let (mut from, mut to) = (0, 0);
        while from < Self::DEPTH_WRITING.len() {
            if !matches!(Self::DEPTH_WRITING[from].shading, Shading::Foliage) {
                variants[to] = Self::DEPTH_WRITING[from];
                to += 1;
            }
            from += 1;
        }
        assert!(to == variants.len(), "every depth-writing variant but foliage's");
        variants
    };
    /// Foliage's variants, opaque and alpha-tested (M1 W6).
    pub(crate) const FOLIAGE: [Self; 2] =
        [Self::foliage(Coverage::Opaque), Self::foliage(Coverage::AlphaTest)];
    /// The anime character variants that write depth: what the character prepass draws, and
    /// the variants that can draw an outline hull.
    pub(crate) const CHARACTER_DEPTH_WRITING: [Self; 28] = {
        let mut variants = [Self::OPAQUE; 28];
        let [opaque, alpha_test] =
            [Self::character_kinds(Coverage::Opaque), Self::character_kinds(Coverage::AlphaTest)];
        let mut index = 0;
        while index < Self::CHARACTER_KINDS {
            variants[index] = opaque[index];
            variants[Self::CHARACTER_KINDS + index] = alpha_test[index];
            index += 1;
        }
        variants
    };
    /// The variants that can draw an outline hull: the anime character's that write depth. A
    /// two-sided variant's hull is its coverage's, as every part's is.
    pub(crate) const OUTLINED: [Self; 28] = Self::CHARACTER_DEPTH_WRITING;
    /// The opaque anime character variants, both sides, whose hulls the outline prepass draws
    /// through its plain pipeline.
    pub(crate) const CHARACTER_OPAQUE: [Self; Self::CHARACTER_KINDS] =
        Self::character_kinds(Coverage::Opaque);
    /// The alpha-tested anime character variants, both sides, whose hulls the outline prepass
    /// draws through its masked pipeline (M1 C7), cut out as the main pass cuts them; fading
    /// characters' opaque draws join them.
    pub(crate) const CHARACTER_ALPHA_TEST: [Self; Self::CHARACTER_KINDS] =
        Self::character_kinds(Coverage::AlphaTest);
    /// The one-sided alpha-tested anime character variants, which the scene prepass draws through
    /// its masked pipeline (M1 C7).
    pub(crate) const ONE_SIDED_ALPHA_TEST: [Self; Self::CHARACTER_PARTS] =
        Self::character_parts(Coverage::AlphaTest, false);
    /// The two-sided anime character variants (M1 C8), opaque and alpha-tested, which the scene
    /// prepass draws through its two-sided pipelines, plain and masked.
    pub(crate) const TWO_SIDED_OPAQUE: [Self; Self::CHARACTER_PARTS] =
        Self::character_parts(Coverage::Opaque, true);
    pub(crate) const TWO_SIDED_ALPHA_TEST: [Self; Self::CHARACTER_PARTS] =
        Self::character_parts(Coverage::AlphaTest, true);
    /// The character prepass's draws but hair's, which follow them (M1 C6): the opaque
    /// variants', then the alpha-tested ones' (M1 C7), each one-sided and then two-sided (M1 C8).
    pub(crate) const CHARACTER_OPAQUE_BUT_HAIR: [Self; 5] =
        Self::character_parts_but_hair(Coverage::Opaque, false, false);
    pub(crate) const CHARACTER_ALPHA_TEST_BUT_HAIR: [Self; 5] =
        Self::character_parts_but_hair(Coverage::AlphaTest, false, false);
    pub(crate) const TWO_SIDED_OPAQUE_BUT_HAIR: [Self; 5] =
        Self::character_parts_but_hair(Coverage::Opaque, true, false);
    pub(crate) const TWO_SIDED_ALPHA_TEST_BUT_HAIR: [Self; 5] =
        Self::character_parts_but_hair(Coverage::AlphaTest, true, false);
    /// Hair's, opaque and alpha-tested, with the layers or without, one-sided and two-sided.
    pub(crate) const HAIR_OPAQUE: [Self; 2] = Self::character_parts_but_hair(Coverage::Opaque, false, true);
    pub(crate) const HAIR_ALPHA_TEST: [Self; 2] =
        Self::character_parts_but_hair(Coverage::AlphaTest, false, true);
    pub(crate) const TWO_SIDED_HAIR_OPAQUE: [Self; 2] =
        Self::character_parts_but_hair(Coverage::Opaque, true, true);
    pub(crate) const TWO_SIDED_HAIR_ALPHA_TEST: [Self; 2] =
        Self::character_parts_but_hair(Coverage::AlphaTest, true, true);
    /// The variants the scene prepass draws through its plain pipeline: [`Self::SHARED_DEPTH`]
    /// but the alpha-tested anime character variants, which it draws masked (M1 C7), the
    /// two-sided ones, which it draws without culling (M1 C8), and the environment's alpha-tested
    /// one and near ones, which it draws cut through their own (M6 Z3, [`Self::ENVIRONMENT_ALPHA_TEST`];
    /// [`Self::NEAR_SCENE_PREPASS`]).
    pub(crate) const UNMASKED_SHARED_DEPTH: [Self; 8] = {
        let mut variants = [Self::OPAQUE; 8];
        let (mut from, mut to) = (0, 0);
        while from < Self::SHARED_DEPTH.len() {
            let variant = Self::SHARED_DEPTH[from];
            let character = matches!(variant.shading, Shading::Character(_));
            let masked = character && (matches!(variant.coverage, Coverage::AlphaTest) || variant.two_sided);
            let environment_cut = matches!(variant.shading, Shading::Environment)
                && matches!(variant.coverage, Coverage::AlphaTest)
                || matches!(variant.shading, Shading::EnvironmentNear);
            if !masked && !environment_cut {
                variants[to] = variant;
                to += 1;
            }
            from += 1;
        }
        assert!(to == variants.len(), "every shared depth variant but the masked, two-sided or cut ones");
        variants
    };

    /// The anime character variants of `coverage` on `two_sided` sides but hair's (`hair`
    /// false), or hair's alone, with the layers or without.
    const fn character_parts_but_hair<const N: usize>(
        coverage: Coverage,
        two_sided: bool,
        hair: bool,
    ) -> [Self; N] {
        let parts = Self::character_parts(coverage, two_sided);
        let mut variants = [Self::OPAQUE; N];
        let (mut from, mut to) = (0, 0);
        while from < parts.len() {
            if matches!(parts[from].shading, Shading::Character(Part::Hair)) == hair {
                variants[to] = parts[from];
                to += 1;
            }
            from += 1;
        }
        assert!(to == N, "every part but hair, or hair alone");
        variants
    }

    /// The anime character variants of `coverage` on `two_sided` sides: one per part, then one
    /// per part with the layers but eyes, which always have them.
    const fn character_parts(coverage: Coverage, two_sided: bool) -> [Self; Self::CHARACTER_PARTS] {
        let mut variants = [Self::OPAQUE; Self::CHARACTER_PARTS];
        let first = if two_sided { Self::CHARACTER_PARTS } else { 0 };
        let mut index = 0;
        while index < variants.len() {
            let (shading, layers, two_sided) = Self::PER_COVERAGE[first + index];
            variants[index] = Self { coverage, shading, layers, two_sided };
            index += 1;
        }
        variants
    }

    /// The anime character variants of `coverage`, one-sided and then two-sided.
    const fn character_kinds(coverage: Coverage) -> [Self; Self::CHARACTER_KINDS] {
        let mut variants = [Self::OPAQUE; Self::CHARACTER_KINDS];
        let (one, two) = (Self::character_parts(coverage, false), Self::character_parts(coverage, true));
        let mut index = 0;
        while index < Self::CHARACTER_PARTS {
            variants[index] = one[index];
            variants[Self::CHARACTER_PARTS + index] = two[index];
            index += 1;
        }
        variants
    }
    /// The surfaces' variants blended over the frame after the sky (foliage's and the two-sided
    /// characters' never have draws); fog cards ([`Self::FOG_CARD`]) blend after them, sorted
    /// back to front.
    pub(crate) const TRANSPARENT: [Self; 17] = {
        let mut variants = [Self::OPAQUE; 17];
        let mut index = 0;
        while index < variants.len() {
            variants[index] = Self::ALL[Self::DEPTH_WRITING.len() + index];
            index += 1;
        }
        variants
    };
    /// The environment's alpha-tested surfaces, which the scene prepass draws through a pipeline of
    /// their own, cut as the main pass cuts them (M6 Z3, [`MeshPipelines::environment_prepass`]; uncut
    /// through the plain one before): the one depth-writing variant with no `Equal` twin in the main
    /// pass, so a frame that draws it keeps its own depth (M5 D10, [`MainDepth`]).
    pub(crate) const ENVIRONMENT_ALPHA_TEST: Self = Self {
        coverage: Coverage::AlphaTest,
        shading: Shading::Environment,
        layers: false,
        two_sided: false,
    };
    /// The environment's opaque surfaces of an instance near the eye, where the view fades them (the `near`
    /// module): the draw list routes them here. The scene prepass cuts them through a pipeline of their own, and
    /// the main pass draws them through another variant's ([`Self::drawn_through`]).
    pub(crate) const NEAR: Self = Self {
        coverage: Coverage::Opaque,
        shading: Shading::EnvironmentNear,
        layers: false,
        two_sided: false,
    };
    /// What the scene prepass draws through the near surfaces' pipeline: [`Self::NEAR`], and the alpha-tested one
    /// that never has draws, so that every variant is in one of that pass's sets.
    pub(crate) const NEAR_SCENE_PREPASS: [Self; 2] =
        [Self::NEAR, Self::NEAR.with_coverage(Coverage::AlphaTest)];
    /// Fog cards (M1 W3).
    pub(crate) const FOG_CARD: Self =
        Self { coverage: Coverage::Transparent, shading: Shading::FogCard, layers: false, two_sided: false };
    /// The variants whose draws can draw eyes through the character's hair
    /// ([`MaterialFlags::THROUGH_HAIR`]): faces (with the layers or without) and eyes that write
    /// depth, then the eyes' layers over them (M1 C6). Each has a pipeline of its own, which a
    /// two-sided face or eye shares ([`Self::through_hair_index`]).
    pub(crate) const THROUGH_HAIR: [Self; 7] = [
        Self::character(Coverage::Opaque, Part::Face),
        Self::character(Coverage::Opaque, Part::Eye),
        Self::character(Coverage::AlphaTest, Part::Face),
        Self::character(Coverage::AlphaTest, Part::Eye),
        Self::layered(Coverage::Opaque, Part::Face),
        Self::layered(Coverage::AlphaTest, Part::Face),
        Self::EYE_LAYERS,
    ];
    /// Every variant whose draws can draw eyes through hair, in their drawing order: each face or
    /// eye of [`Self::THROUGH_HAIR`] and then its two-sided twin (M1 C8), which draws through the
    /// same pipeline, and the eyes' layers, which blend on both sides, last. Through hair every
    /// overlay lies at the hair's depth and writes none, so this order alone puts an eye's layers
    /// over it, and two-sidedness never moves an eye past another kind (review WI-001).
    pub(crate) const DRAWS_THROUGH_HAIR: [Self; 13] = {
        let mut variants = [Self::EYE_LAYERS; 13];
        let mut index = 0;
        while index < Self::THROUGH_HAIR.len() - 1 {
            variants[2 * index] = Self::THROUGH_HAIR[index];
            variants[2 * index + 1] = Self::THROUGH_HAIR[index].with_two_sided();
            index += 1;
        }
        variants
    };
    /// Transparent eyes: an eye's shadow, iris and highlight layers (M1 C6), which blend over
    /// their eye within the eye depth mask, in their layers' order.
    pub(crate) const EYE_LAYERS: Self = Self::character(Coverage::Transparent, Part::Eye);
    /// Opaque anime character bodies: what a material with no permutation bits draws with.
    pub(crate) const OPAQUE: Self = Self::character(Coverage::Opaque, Part::Body);

    /// Whether its surfaces have a twin in the scene prepass whose depth is the main pass's, so the
    /// main pass can test them `Equal` against it (M5 D10): every depth-writing variant but
    /// [`Self::ENVIRONMENT_ALPHA_TEST`].
    pub(crate) fn shares_prepass_depth(self) -> bool {
        self != Self::ENVIRONMENT_ALPHA_TEST && Self::DEPTH_WRITING.contains(&self)
    }

    /// The variant whose main pass pipeline for `depth` draws this one: itself, but for [`Self::NEAR`]. Testing
    /// `Equal` against the scene prepass's depth, which left the pixels near the eye out, that one draws through the
    /// opaque environment's, which discards nothing; with the pass's own depth, through the alpha-tested one's,
    /// which cuts them itself and whose cutoff of 0 cuts nothing else of an opaque material.
    pub(crate) fn drawn_through(self, depth: MainDepth) -> Self {
        match depth {
            _ if self != Self::NEAR => self,
            MainDepth::FromPrepass => Self::environment(Coverage::Opaque),
            MainDepth::Own => Self::ENVIRONMENT_ALPHA_TEST,
        }
    }

    /// Whether it is the environment's, near the eye or not.
    pub(crate) fn is_environment(self) -> bool {
        matches!(self.shading, Shading::Environment | Shading::EnvironmentNear)
    }

    /// Whether it has no draws and no pipeline: foliage's and the near surfaces' of the coverages they don't take.
    pub(crate) fn never_draws(self) -> bool {
        match self.shading {
            Shading::EnvironmentNear => self != Self::NEAR,
            Shading::Foliage => self.coverage == Coverage::Transparent,
            _ => false,
        }
    }

    /// The anime character variant of `coverage` and `part` without the layers, but an eye's,
    /// which always has them, one-sided.
    pub(crate) const fn character(coverage: Coverage, part: Part) -> Self {
        Self {
            coverage,
            shading: Shading::Character(part),
            layers: matches!(part, Part::Eye),
            two_sided: false,
        }
    }

    /// The anime character variant of `coverage` and `part` with the layers (M1 C7), one-sided.
    pub(crate) const fn layered(coverage: Coverage, part: Part) -> Self {
        Self { coverage, shading: Shading::Character(part), layers: true, two_sided: false }
    }

    pub(crate) const fn environment(coverage: Coverage) -> Self {
        Self { coverage, shading: Shading::Environment, layers: false, two_sided: false }
    }

    pub(crate) const fn foliage(coverage: Coverage) -> Self {
        Self { coverage, shading: Shading::Foliage, layers: false, two_sided: false }
    }

    /// The same variant at `coverage`.
    pub(crate) const fn with_coverage(self, coverage: Coverage) -> Self {
        Self { coverage, ..self }
    }

    /// The same anime character variant drawn on both sides (M1 C8).
    pub(crate) const fn with_two_sided(self) -> Self {
        Self { two_sided: true, ..self }
    }

    /// The same variant drawn on its front alone: what its eyes through hair draw with.
    pub(crate) const fn one_sided(self) -> Self {
        Self { two_sided: false, ..self }
    }

    /// Its position in [`Self::ALL`].
    pub(crate) fn index(self) -> usize {
        let within = match self.shading {
            Shading::FogCard => return Self::ALL.len() - 1,
            Shading::Character(Part::Eye) => Part::Eye.index(),
            Shading::Character(part) if self.layers => Part::ALL.len() + part.index(),
            Shading::Character(part) => part.index(),
            Shading::Environment => Self::CHARACTER_KINDS,
            Shading::EnvironmentNear => Self::CHARACTER_KINDS + 1,
            Shading::Foliage => Self::CHARACTER_KINDS + 2,
        };
        let sides = if self.two_sided { Self::CHARACTER_PARTS } else { 0 };
        self.coverage.index() * Self::PER_COVERAGE.len() + sides + within
    }

    /// The variant a material of `family` with `flags` draws with, on any mesh; `None` for a
    /// family meshes don't draw with.
    pub(crate) fn of_material(family: MaterialFamily, flags: MaterialFlags) -> Option<Self> {
        mesh_draw(family, flags, false, false).map(|(variant, _)| variant)
    }

    /// The surface shader's static permutation constants for the variant (`PERMUTATION_*` in
    /// `anime_character.wgsl`, `environment.wgsl` and `foliage.wgsl`): its coverage's
    /// ([`Coverage::constants`], which outlines take alone), then its part's, its layers' and its
    /// sides'. Environment pipelines add their tier's specular model, foliage's their tier's
    /// settings. Fog cards have none (their pipelines add the depth fade).
    pub(crate) fn constants(self) -> Vec<(&'static str, f64)> {
        debug_assert!(!self.never_draws(), "{self:?} has no draws (`mesh_draw`)");
        let mut constants = match self.shading {
            Shading::FogCard => Vec::new(),
            _ => self.coverage.constants().to_vec(),
        };
        if let Shading::Character(part) = self.shading {
            constants.extend(part.constant().map(|name| (name, 1.0)));
            if self.layers {
                constants.push((override_constant::LAYERS, 1.0));
            }
            if self.two_sided {
                constants.push((override_constant::TWO_SIDED, 1.0));
            }
        }
        constants
    }

    /// Its eyes-through-hair pipeline's position in [`Self::THROUGH_HAIR`], if it draws through
    /// hair: a two-sided face or eye takes its one-sided twin's (M1 C8), since what shows through
    /// the bangs is the face's front.
    pub(crate) fn through_hair_index(self) -> Option<usize> {
        let front = self.one_sided();
        Self::THROUGH_HAIR.iter().position(|&variant| variant == front)
    }
}

/// How a submesh drawn with a material of `family` with `flags`, on a mesh that is `skinned` and
/// `morphed` or not, draws: its surface variant, and whether it draws an outline hull. Anime
/// character materials go by their static permutation ([`Permutation`]); environment materials
/// by their coverage, with no hull (decision M1 W4: the environment's edges are the spec's
/// screen-space edge pass, a later desktop option, and props that should read like characters
/// use the anime character family); foliage by its alpha test, never transparent and with no
/// hull, on static meshes only (uploads refuse it on skinned or morphed ones); fog cards are
/// transparent, with no hull. `None` for a family meshes don't draw with.
pub(crate) fn mesh_draw(
    family: MaterialFamily,
    flags: MaterialFlags,
    skinned: bool,
    morphed: bool,
) -> Option<(SurfaceVariant, bool)> {
    match family {
        MaterialFamily::AnimeCharacter => {
            let permutation = Permutation::new(flags);
            Some((permutation.surface(), permutation.outlined()))
        }
        MaterialFamily::Environment => Some((SurfaceVariant::environment(Coverage::of_flags(flags)), false)),
        MaterialFamily::FogCard => Some((SurfaceVariant::FOG_CARD, false)),
        MaterialFamily::Foliage if !skinned && !morphed => {
            let coverage = Coverage::of(flags.contains(MaterialFlags::ALPHA_TEST), false);
            Some((SurfaceVariant::foliage(coverage), false))
        }
        // The sky, the water and terrain draw through owners of their own, never on a mesh.
        MaterialFamily::Foliage | MaterialFamily::Sky | MaterialFamily::Water | MaterialFamily::Terrain => {
            None
        }
    }
}

/// The names of the shaders' permutation constants.
pub(crate) mod override_constant {
    pub const ALPHA_TEST: &str = "PERMUTATION_ALPHA_TEST";
    pub const TRANSPARENT: &str = "PERMUTATION_TRANSPARENT";
    pub const FACE: &str = "PERMUTATION_FACE";
    pub const HAIR: &str = "PERMUTATION_HAIR";
    pub const EYE: &str = "PERMUTATION_EYE";
    pub const LAYERS: &str = "PERMUTATION_LAYERS";
    /// Two-sided surfaces (M1 C8; declared by `anime_character.wgsl` and `prepass.wgsl`): back
    /// faces shade, and write the scene prepass's normals, with the flipped normal.
    pub const TWO_SIDED: &str = "PERMUTATION_TWO_SIDED";
    /// The main pass's samples a pixel, for the proximity fade's dither (M1 C7; declared by
    /// `character_surface.wgsl` and `prepass.wgsl`): set under MSAA on the alpha-tested variants'
    /// covered pipelines, which cover a share of them, and on the masked prepasses, which keep
    /// the pixels where that share isn't empty.
    pub const FADE_SAMPLES: &str = "FADE_SAMPLES";
    /// Whether the scene prepass has a velocity target (declared by `frame.wgsl`): off, its vertex
    /// stages skip the last frame's positions and wind, and its fragment stages the motion.
    pub const VELOCITY: &str = "SCENE_PREPASS_VELOCITY";
}

/// Group 0's bindings that one [`FrameGroup`] leaves out (`shaders/frame.wgsl` declares them).
pub(crate) mod frame_binding {
    /// The characters' entries (`CharacterData`), which only characters read.
    pub const CHARACTERS: u32 = 3;
    /// The character prepass's depth and IDs (M1 C5), which only characters read.
    pub const CHARACTER_DEPTH: u32 = 8;
    pub const CHARACTER_IDS: u32 = 9;
    /// The shelter map (M6 W6), which the world's wet surfaces read (M6 W7): the world's group alone.
    pub const SHELTER: u32 = crate::rain_surfaces::SHELTER_BINDING;
    /// The traced reflections (M6 W10), which the environment's wet surfaces, water and the anime character's
    /// reflection add read on a renderer that traces them: the world's and the characters' groups, not the sky's.
    pub const SCREEN_REFLECTIONS: u32 = crate::screen_reflections::FRAME_BINDING;
    /// Deep snow's press (M6 V8b, [`trenches`](crate::trenches)), which the world's cover and the footprints' stamps
    /// read: the world's group alone.
    pub const SNOW_TRENCHES: u32 = crate::trenches::FRAME_BINDING;
}

/// Which of group 0's layouts a pipeline binds (M5 L1): a frame group per family, so each
/// binds only what its shaders read, against a fragment stage's 16 sampled textures and 4
/// storage buffers at the device's floor (wgpu counts a pipeline layout's bindings by their
/// visibility, not by what a shader reads). All bind the same resources in the same slots
/// ([`Layouts::frame`]); the frame makes one bind group for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FrameGroup {
    /// The anime character family's surfaces, outlines and eyes through hair, and the scene and
    /// outline prepasses, which share its layouts: everything but the probe atlas, the brick
    /// table, GTAO, the reflection probes' cells and uniforms and the shelter map, which only the
    /// world reads (characters take their ambient through their entries, and capsule AO in place
    /// of GTAO).
    Characters,
    /// The environment, foliage, fog cards, terrain, the frame's effects and the debug views'
    /// passes over the frame: everything but the characters' entries and the character prepass's
    /// depth and IDs. It keeps the prepass's nearest sampler, which the effects gather the
    /// scene's depth with.
    World,
    /// The scene prepass's surfaces and hulls of every family but foliage on a renderer whose
    /// scene prepass draws the characters' depth and IDs too (M6 F4, [`Pipelines::shares_characters`]):
    /// the characters' group but for the character prepass's depth and IDs, which that pass writes.
    Prepass,
    /// The sky and its cube's faces: the world's group but for the shelter map (M6 W7), which no sky
    /// reads. The sky's fragment stage had one texture free before W7's shelter map and Y4's storm
    /// noise (in the sky's own group 2) each wanted it; this keeps the noise's.
    Sky,
}

impl FrameGroup {
    pub(crate) const ALL: [Self; 4] = [Self::Characters, Self::World, Self::Prepass, Self::Sky];

    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    /// The group the pipelines that shade `family` bind.
    pub(crate) const fn of(family: MaterialFamily) -> Self {
        match family {
            MaterialFamily::AnimeCharacter => Self::Characters,
            MaterialFamily::Sky => Self::Sky,
            _ => Self::World,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Characters => "frame characters",
            Self::World => "frame world",
            Self::Prepass => "frame prepass",
            Self::Sky => "frame sky",
        }
    }

    /// Whether it binds group 0's `binding`.
    pub(crate) const fn binds(self, binding: u32) -> bool {
        match self {
            Self::Characters => !matches!(
                binding,
                ambient::frame_binding::ATLAS
                    | ambient::frame_binding::BRICKS
                    | ambient::frame_binding::OCCLUSION
                    | ambient::frame_binding::PROBE_CELLS
                    | ambient::frame_binding::PROBE_UNIFORMS
                    | frame_binding::SHELTER
                    | frame_binding::SNOW_TRENCHES
            ),
            Self::World => !matches!(
                binding,
                frame_binding::CHARACTERS | frame_binding::CHARACTER_DEPTH | frame_binding::CHARACTER_IDS
            ),
            Self::Prepass => {
                Self::Characters.binds(binding)
                    && !matches!(binding, frame_binding::CHARACTER_DEPTH | frame_binding::CHARACTER_IDS)
            }
            Self::Sky => {
                Self::World.binds(binding)
                    && !matches!(
                        binding,
                        frame_binding::SHELTER
                            | frame_binding::SCREEN_REFLECTIONS
                            | frame_binding::SNOW_TRENCHES
                    )
            }
        }
    }
}

/// The bind group layouts of `shaders/frame.wgsl`, and group 3 per material family. A renderer for another
/// tier is made on its clone (M4 T3), so what's bound with these binds with its pipelines.
#[derive(Clone, Debug)]
pub(crate) struct Layouts {
    /// Group 0 per [`FrameGroup`], each the part of these it binds: frame constants, local
    /// lights and their lists, the characters' entries, the shadows' uniforms, maps and
    /// comparison sampler (M1 R4), the character prepass's depth and IDs with the sampler that
    /// gathers them (M1 C5), the ambient uniforms, probe atlas, brick table, reflection cube,
    /// GTAO and their sampler (M1 W5), and reflection probes' cubes, cells and uniforms (M5 L3).
    frame: [wgpu::BindGroupLayout; FrameGroup::ALL.len()],
    /// Group 1: one view, bound with a dynamic offset. The light-cluster pass binds it too.
    pub view: wgpu::BindGroupLayout,
    /// Group 2 per [`MESH_FAMILIES`] entry: instances and that family's parameter buffer, and for
    /// fog cards the depth they fade against ([`FOG_CARD_DEPTH_BINDING`]), for foliage the wind
    /// ([`FOLIAGE_WIND_BINDING`]). The prepasses and shadow casters, which read no material, bind
    /// the anime character family's; foliage's own bind foliage's.
    pub scene: [wgpu::BindGroupLayout; MESH_FAMILIES.len()],
    /// Group 3 per [`MaterialFamily::ALL`] entry: the family's texture slots and samplers.
    pub materials: [wgpu::BindGroupLayout; MaterialFamily::ALL.len()],
    /// The characters' IDs and depth packed in one colour, which the scene prepass's character
    /// section wrote, read by the pass that unpacks them into the character prepass's targets (M6
    /// F4): group 0, binding [`CHARACTER_VALUES_BINDING`].
    pub character_depth: wgpu::BindGroupLayout,
    /// The foliage field's group 2 (M6 G2a): foliage's material blocks and wind, the draw block, the runs and the
    /// plants. Here, not the field's own, so a tier's renderer builds field pipelines the live field binds with
    /// (M6 G2b).
    pub field: wgpu::BindGroupLayout,
    /// The impostor pipeline's group 3, a kind's atlas (M6 W16): here for the same reason, so a tier's impostor
    /// pipeline binds the live field's atlas groups.
    pub field_atlas: wgpu::BindGroupLayout,
}

/// `prepass.wgsl`'s `character_values_written` (M6 F4): past frame.wgsl's group 0 bindings, on a layout
/// of its own, and reserved there (lib.rs, "Binding budget"), so group 0's numbering never takes it.
pub(crate) const CHARACTER_VALUES_BINDING: u32 = 24;

impl Layouts {
    /// The layouts on `device`, whose shaders read reflection probes' cubes as `read` says.
    pub(crate) fn new(device: &wgpu::Device, read: ProbeRead) -> Self {
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        Self {
            frame: FrameGroup::ALL.map(|group| layout(group.name(), &frame_entries(group, read))),
            view: layout("view", &[view_entry()]),
            scene: MESH_FAMILIES.map(|family| layout(family.name(), &scene_entries(family))),
            materials: MaterialFamily::ALL.map(|family| layout(family.name(), &material_entries(family))),
            character_depth: layout(
                "character depth",
                &[wgpu::BindGroupLayoutEntry {
                    binding: CHARACTER_VALUES_BINDING,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                }],
            ),
            field: crate::foliage_field::group_layout(device),
            field_atlas: crate::foliage_field::atlas_layout(device),
        }
    }

    /// Group 0's layout for `group`.
    pub(crate) fn frame(&self, group: FrameGroup) -> &wgpu::BindGroupLayout {
        &self.frame[group.index()]
    }
}

fn buffer_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    ty: wgpu::BufferBindingType,
    min_size: usize,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(min_size as u64),
        },
        count: None,
    }
}

fn depth_entry(binding: u32, view_dimension: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension,
            multisampled: false,
        },
        count: None,
    }
}

const STORAGE: wgpu::BufferBindingType = wgpu::BufferBindingType::Storage { read_only: true };

/// Group 0's entries for `group`: those of every binding it [binds](FrameGroup::binds), reflection
/// probes' cubes read as `read` says.
fn frame_entries(group: FrameGroup, read: ProbeRead) -> Vec<wgpu::BindGroupLayoutEntry> {
    use wgpu::ShaderStages as S;
    let uniform = wgpu::BufferBindingType::Uniform;
    let frame = [
        buffer_entry(0, S::VERTEX_FRAGMENT, uniform, size_of::<FrameUniforms>()),
        buffer_entry(1, S::FRAGMENT, STORAGE, size_of::<GpuLight>()),
        buffer_entry(2, S::FRAGMENT, STORAGE, size_of::<u32>()),
        buffer_entry(frame_binding::CHARACTERS, S::FRAGMENT, STORAGE, size_of::<GpuCharacter>()),
        buffer_entry(4, S::FRAGMENT, uniform, size_of::<ShadowUniforms>()),
        depth_entry(5, wgpu::TextureViewDimension::D2Array),
        depth_entry(6, wgpu::TextureViewDimension::D2),
        wgpu::BindGroupLayoutEntry {
            binding: 7,
            visibility: S::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        },
        depth_entry(frame_binding::CHARACTER_DEPTH, wgpu::TextureViewDimension::D2),
        wgpu::BindGroupLayoutEntry {
            binding: frame_binding::CHARACTER_IDS,
            visibility: S::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 10,
            visibility: S::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
            count: None,
        },
        // The characters' capsules by cluster (M5 L18), which the world's surfaces and the anime
        // character family's environment instances and outlines read.
        wgpu::BindGroupLayoutEntry {
            binding: capsule_bins::FRAME_BINDING,
            visibility: S::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        // The shelter map (M6 W6), which the environment's wet surfaces read (M6 W7).
        wgpu::BindGroupLayoutEntry {
            binding: frame_binding::SHELTER,
            visibility: S::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        // The traced reflections (M6 W10), which the environment's wet surfaces, water and the character read.
        wgpu::BindGroupLayoutEntry {
            binding: frame_binding::SCREEN_REFLECTIONS,
            visibility: S::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        // Deep snow's press (M6 V8b), a buffer: the world's fragment stage has no texture left for it.
        buffer_entry(frame_binding::SNOW_TRENCHES, S::FRAGMENT, STORAGE, crate::trenches::MIN_BYTES as usize),
    ];
    frame
        .into_iter()
        .chain(ambient::frame_layout_entries(read))
        .filter(|entry| group.binds(entry.binding))
        .collect()
}

/// Group 1's one entry, bound with a dynamic offset.
fn view_entry() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: NonZeroU64::new(size_of::<ViewUniforms>() as u64),
        },
        count: None,
    }
}

/// Group 2's entries for `family`, one of [`MESH_FAMILIES`].
fn scene_entries(family: MaterialFamily) -> Vec<wgpu::BindGroupLayoutEntry> {
    use wgpu::ShaderStages as S;
    let mut entries = vec![
        buffer_entry(0, S::VERTEX, STORAGE, size_of::<InstanceData>()),
        // The family's own parameter buffer: its pipelines read nothing else.
        buffer_entry(1, S::VERTEX_FRAGMENT, STORAGE, family.params_size()),
    ];
    match family {
        MaterialFamily::FogCard => {
            entries.push(depth_entry(FOG_CARD_DEPTH_BINDING, wgpu::TextureViewDimension::D2));
        }
        MaterialFamily::Foliage => {
            let uniform = wgpu::BufferBindingType::Uniform;
            entries.push(buffer_entry(FOLIAGE_WIND_BINDING, S::VERTEX, uniform, size_of::<WindBuffer>()));
            // Grass's interaction buffer (M6 W15b), as the field's group binds it.
            entries.extend(crate::grass_trail::group_entries());
        }
        _ => {}
    }
    entries
}

/// Group 3's entries for `family`: one filterable 2D texture per slot, fragment-visible, then the
/// three samplers ([`material_binding`]).
fn material_entries(family: MaterialFamily) -> Vec<wgpu::BindGroupLayoutEntry> {
    let fragment = wgpu::ShaderStages::FRAGMENT;
    let slots = family.texture_slots().len() as u32;
    debug_assert!(slots <= material_binding::SAMPLER, "texture slots end before the samplers");
    let mut entries: Vec<wgpu::BindGroupLayoutEntry> = (0..slots)
        .map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: fragment,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        })
        .collect();
    let samplers = [
        (material_binding::SAMPLER, wgpu::SamplerBindingType::Filtering),
        (material_binding::RAMP_SAMPLER, wgpu::SamplerBindingType::Filtering),
        (material_binding::ID_SAMPLER, wgpu::SamplerBindingType::NonFiltering),
    ];
    for (binding, kind) in samplers {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding,
            visibility: fragment,
            ty: wgpu::BindingType::Sampler(kind),
            count: None,
        });
    }
    entries
}

/// Fixed-function state that differs between passes. Entry points are `vs_<name>` and
/// `fs_<name>`, with spaces in `name` as underscores, unless `fragment` names another.
struct PassDesc<'a> {
    name: &'static str,
    /// The fragment entry point, when it isn't `fs_<name>`.
    fragment: Option<&'static str>,
    module: &'a wgpu::ShaderModule,
    vertex_buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    cull: Option<wgpu::Face>,
    depth_write: bool,
    depth_compare: wgpu::CompareFunction,
    /// The fragment stage writes `frag_depth`, so the GPU runs it on every fragment before the
    /// depth test (a debug view's count of invocations, [`Replay::Invocations`]).
    shader_depth: bool,
    /// Blending into the color target; `None` replaces it.
    blend: Option<wgpu::BlendState>,
    /// Values of the shaders' pipeline-overridable constants.
    constants: &'a [(&'a str, f64)],
    /// The material debug views' entry points (M1 F5), which a [`Replay::Values`] copy draws
    /// through: the anime character family's surfaces, outlines and eyes through hair have them.
    debug: Option<DebugEntries>,
}

/// A pipeline's entry points for the material debug views (M1 F5; [`Replay::Values`]): the
/// fragment stage's, and the vertex stage's where it differs from the main pass's.
#[derive(Clone, Copy, Debug)]
struct DebugEntries {
    vertex: Option<&'static str>,
    fragment: &'static str,
}

/// Transparent surfaces, and eyes through hair: blended by coverage, keeping the scene color's
/// alpha, which opaque surfaces set (post's character mask, M1 P2: the world's share of the
/// pixel).
const TRANSPARENT_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// The mesh pipelines for one [`PositionFormat`]: the same shaders, with that format's
/// position attribute.
#[derive(Clone, Debug)]
pub(crate) struct MeshPipelines {
    /// The surfaces of every family, per [`SurfaceVariant::ALL`] entry; each is built with the
    /// first draw that needs it ([`Pipelines::prepare_variant`]).
    surfaces: [Option<wgpu::RenderPipeline>; SurfaceVariant::ALL.len()],
    /// The anime characters' outline hulls, per [`Coverage::DEPTH_WRITING`] entry: every part's
    /// outline is the same.
    outline: [Option<wgpu::RenderPipeline>; Coverage::DEPTH_WRITING.len()],
    /// The same surfaces, per [`SurfaceVariant::DEPTH_WRITING`] entry, and hulls, testing `Equal` against
    /// the scene prepass's depth and writing none (M5 D10, [`MainDepth::FromPrepass`]): each built with
    /// its [`MainDepth::Own`] pipeline on a renderer that may load that depth, for the variants
    /// [`SurfaceVariant::shares_prepass_depth`] takes.
    equal_surfaces: [Option<wgpu::RenderPipeline>; SurfaceVariant::DEPTH_WRITING.len()],
    equal_outline: [Option<wgpu::RenderPipeline>; Coverage::DEPTH_WRITING.len()],
    /// Depth, world normals and velocity of every opaque instance (`prepass.wgsl`), whatever its
    /// family, once something reads the scene prepass ([`Pipelines::keep_scene_prepass`], as every
    /// pipeline of that pass here).
    scene_prepass: Option<wgpu::RenderPipeline>,
    /// The same for the one-sided opaque anime characters', which ask for traced reflections by their
    /// material: only where that pass draws the listed ones ([`PipelineTarget::asks_apart`]), and built with
    /// the plain one. The plain one can't ask so, for a listed character's environment parts draw through it.
    character_scene: Option<wgpu::RenderPipeline>,
    /// The outline hulls into the scene prepass's targets (`outline.wgsl`), built with the
    /// format's first outline: the opaque variants' (the alpha-tested ones' are masked).
    outline_prepass: Option<wgpu::RenderPipeline>,
    /// The characters' depth and IDs (`prepass.wgsl`, M1 C5): the opaque variants' but hair's.
    pub character_prepass: wgpu::RenderPipeline,
    /// The same for opaque hair, which draws after the other parts and writes only the nearest
    /// surface's ID, so the other keeps the nearest that isn't hair (M1 C6,
    /// `character_prepass::HAIR_ID_WRITES`).
    pub character_prepass_hair: wgpu::RenderPipeline,
    /// The character prepass's masked pipelines (M1 C7), built with the format's first alpha-tested
    /// anime character variant: those variants' surfaces, cut out by the alpha test and the proximity
    /// fade's dither as the main pass cuts them.
    masked: Option<MaskedPrepasses>,
    /// The same variants' surfaces in the scene prepass, cut out alike.
    masked_scene: Option<wgpu::RenderPipeline>,
    /// And their hulls.
    masked_outline: Option<wgpu::RenderPipeline>,
    /// The prepasses' pipelines for two-sided anime character surfaces (M1 C8), per
    /// [`Coverage::DEPTH_WRITING`] entry: plain and masked. Each is built with the format's first
    /// two-sided variant that draws through it.
    two_sided: [TwoSidedPrepasses; Coverage::DEPTH_WRITING.len()],
    /// The scene prepass's character section (M6 F4), per [`SharedPrepass::ALL`] entry, on a renderer
    /// whose scene prepass draws the characters' depth and IDs: each built with the format's first
    /// variant that draws through it, while something reads that pass.
    shared: [Option<wgpu::RenderPipeline>; MeshPipelines::CHARACTER_PREPASSES],
    /// Eyes and brows through the character's hair (M1 C5), per [`SurfaceVariant::THROUGH_HAIR`]
    /// entry, built with the first draw of a face or eye material that draws through.
    through_hair: [Option<wgpu::RenderPipeline>; SurfaceVariant::THROUGH_HAIR.len()],
    /// Foliage into the scene prepass (`foliage.wgsl`), per [`Coverage::DEPTH_WRITING`] entry,
    /// built with that coverage's surface: displaced by the wind, its velocity with it, and
    /// alpha-tested cards cut out.
    foliage_prepass: [Option<wgpu::RenderPipeline>; Coverage::DEPTH_WRITING.len()],
    /// Foliage's shadow casters likewise, while shadows are on: displaced alike, and cut out.
    foliage_casters: [Option<wgpu::RenderPipeline>; Coverage::DEPTH_WRITING.len()],
    /// The alpha-tested anime character variants' shadow caster (M5 L12), while shadows are on,
    /// built with the format's first of them: cut out as the main pass cuts them, but for the
    /// proximity fade.
    masked_caster: Option<wgpu::RenderPipeline>,
    /// The environment's alpha-tested surfaces into the scene prepass (`environment.wgsl`, M6 Z3), built
    /// with the format's first of them where the scene prepass runs: cut out as the main pass cuts them.
    environment_prepass: Option<wgpu::RenderPipeline>,
    /// The environment's opaque surfaces near the eye into the scene prepass (`prepass.wgsl`, the `near` module),
    /// built with the format's first of them, or with a load that says its views fade them.
    near_scene: Option<wgpu::RenderPipeline>,
}

/// A prepass pipeline (none until built), the mesh pass it draws and the variants it draws.
pub(crate) type PrepassDraws<'a> = (Option<&'a wgpu::RenderPipeline>, MeshPass, &'static [SurfaceVariant]);

/// The character prepass's pipelines for alpha-tested anime character surfaces (M1 C7;
/// `prepass.wgsl`'s `*_masked` entry points), which bind the family's group 3.
#[derive(Clone, Debug)]
pub(crate) struct MaskedPrepasses {
    pub character: wgpu::RenderPipeline,
    /// Hair's, which writes the nearest surface's ID alone (M1 C6).
    pub character_hair: wgpu::RenderPipeline,
}

impl MaskedPrepasses {
    fn build(
        device: &wgpu::Device,
        target: &PipelineTarget,
        modules: &MeshModules,
        format: PositionFormat,
    ) -> Self {
        let sides = Sides::One;
        Self {
            character: build_character_prepass(device, target, modules, format, true, false, sides),
            character_hair: build_character_prepass(device, target, modules, format, true, true, sides),
        }
    }
}

/// A pipeline of the scene prepass's character section (M6 F4): the listed characters' surfaces of
/// one coverage, side and part, drawn first in that pass into its targets and the character
/// prepass's ([`build_shared_prepass`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SharedPrepass {
    pub masked: bool,
    pub sides: Sides,
    pub hair: bool,
}

impl SharedPrepass {
    /// In drawing order, the character prepass's ([`MeshPipelines::character_prepasses`]): every part but
    /// hair, then hair, which writes the nearest surface's ID alone; each opaque, alpha-tested, two-sided
    /// opaque, two-sided alpha-tested.
    pub(crate) const ALL: [Self; MeshPipelines::CHARACTER_PREPASSES] = [
        Self::at(0),
        Self::at(1),
        Self::at(2),
        Self::at(3),
        Self::at(4),
        Self::at(5),
        Self::at(6),
        Self::at(7),
    ];

    const fn at(index: usize) -> Self {
        Self {
            masked: index % 2 == 1,
            sides: if index / 2 % 2 == 1 { Sides::Two } else { Sides::One },
            hair: index >= 4,
        }
    }

    /// The variants it draws, as the character prepass's pipeline in its place.
    pub(crate) const fn variants(self) -> &'static [SurfaceVariant] {
        match (self.hair, self.sides, self.masked) {
            (false, Sides::One, false) => &SurfaceVariant::CHARACTER_OPAQUE_BUT_HAIR,
            (false, Sides::One, true) => &SurfaceVariant::CHARACTER_ALPHA_TEST_BUT_HAIR,
            (false, Sides::Two, false) => &SurfaceVariant::TWO_SIDED_OPAQUE_BUT_HAIR,
            (false, Sides::Two, true) => &SurfaceVariant::TWO_SIDED_ALPHA_TEST_BUT_HAIR,
            (true, Sides::One, false) => &SurfaceVariant::HAIR_OPAQUE,
            (true, Sides::One, true) => &SurfaceVariant::HAIR_ALPHA_TEST,
            (true, Sides::Two, false) => &SurfaceVariant::TWO_SIDED_HAIR_OPAQUE,
            (true, Sides::Two, true) => &SurfaceVariant::TWO_SIDED_HAIR_ALPHA_TEST,
        }
    }

    /// Its place in [`Self::ALL`].
    const fn index(self) -> usize {
        self.masked as usize + 2 * matches!(self.sides, Sides::Two) as usize + 4 * self.hair as usize
    }

    /// The one that draws `variant`, an anime character variant that writes depth.
    fn of(variant: SurfaceVariant) -> Option<Self> {
        Self::ALL.into_iter().find(|shared| shared.variants().contains(&variant))
    }
}

/// Which faces of its triangles a prepass pipeline draws (M1 C8): the front alone, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sides {
    One,
    Two,
}

impl Sides {
    /// The faces a pipeline culls.
    fn cull(self) -> Option<wgpu::Face> {
        match self {
            Self::One => Some(wgpu::Face::Back),
            Self::Two => None,
        }
    }
}

/// What a draw draws through, for [`Pipelines::prepare_draws`]: `variant`'s surface and all that
/// comes with it, its eyes through hair, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Drawn {
    pub variant: SurfaceVariant,
    pub surface: bool,
    pub through_hair: bool,
}

impl Drawn {
    /// What a submesh with `key` draws through. `None` for a family meshes don't draw with.
    pub(crate) fn of_key(key: PipelineKey) -> Option<Self> {
        let variant = SurfaceVariant::of_material(key.family, key.flags)?;
        let through_hair = key.flags.contains(MaterialFlags::THROUGH_HAIR);
        Some(Self { variant, surface: true, through_hair })
    }
}

/// One pipeline of a format's mesh pipelines, built on its own, or the masked prepasses, which are
/// built together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    ScenePrepass,
    /// The one-sided opaque anime characters' where the prepasses are apart and ask for reflections.
    CharacterScenePrepass,
    CharacterPrepass {
        hair: bool,
    },
    Surface(SurfaceVariant),
    Outline(Coverage),
    /// A surface's and a coverage's hulls' main pass pipeline testing `Equal` (M5 D10).
    EqualSurface(SurfaceVariant),
    EqualOutline(Coverage),
    OutlinePrepass,
    Masked,
    MaskedScenePrepass,
    MaskedOutlinePrepass,
    TwoSidedCharacterPrepass {
        coverage: Coverage,
        hair: bool,
    },
    TwoSidedScenePrepass(Coverage),
    /// The scene prepass's character section (M6 F4).
    Shared(SharedPrepass),
    FoliagePrepass(Coverage),
    FoliageCaster(Coverage),
    MaskedCaster,
    /// Its entry in [`SurfaceVariant::THROUGH_HAIR`].
    ThroughHair(usize),
    /// The environment's alpha-tested surfaces in the scene prepass, cut (M6 Z3).
    EnvironmentPrepass,
    /// The environment's opaque surfaces near the eye in the scene prepass, cut ([`SurfaceVariant::NEAR`]).
    NearScenePrepass,
}

/// A [`Piece`], built.
enum BuiltPiece {
    One(wgpu::RenderPipeline),
    Masked(MaskedPrepasses),
}

impl BuiltPiece {
    fn pipeline(self) -> wgpu::RenderPipeline {
        match self {
            Self::One(pipeline) => pipeline,
            Self::Masked(_) => unreachable!("the masked prepasses are stored as a set"),
        }
    }
}

impl Piece {
    /// Whether it reads what foliage's vertex stages read of grass's trail ([`Pipelines::set_trail`]): foliage's
    /// surfaces, prepasses and casters.
    fn takes_trail(self) -> bool {
        match self {
            Self::Surface(variant) | Self::EqualSurface(variant) => variant.shading == Shading::Foliage,
            Self::FoliagePrepass(_) | Self::FoliageCaster(_) => true,
            _ => false,
        }
    }

    /// Whether it draws in the main pass, through constants a load may decide after the renderer is made: the fog's
    /// and the storm deck's shadow's ([`Pipelines::set_look_constants`]).
    fn takes_look(self) -> bool {
        matches!(
            self,
            Self::Surface(_)
                | Self::EqualSurface(_)
                | Self::Outline(_)
                | Self::EqualOutline(_)
                | Self::ThroughHair(_)
        )
    }

    fn build(
        self,
        device: &wgpu::Device,
        target: &PipelineTarget,
        modules: &MeshModules,
        format: PositionFormat,
    ) -> BuiltPiece {
        let one = Sides::One;
        BuiltPiece::One(match self {
            Self::ScenePrepass => build_scene_prepass(device, target, modules, format, false, one),
            Self::CharacterScenePrepass => build_character_scene_prepass(device, target, modules, format),
            Self::CharacterPrepass { hair } => {
                build_character_prepass(device, target, modules, format, false, hair, one)
            }
            Self::Surface(variant) => build_surface(device, target, modules, format, variant, MainDepth::Own),
            Self::Outline(coverage) => {
                build_outline(device, target, modules, format, coverage, MainDepth::Own)
            }
            Self::EqualSurface(variant) => {
                build_surface(device, target, modules, format, variant, MainDepth::FromPrepass)
            }
            Self::EqualOutline(coverage) => {
                build_outline(device, target, modules, format, coverage, MainDepth::FromPrepass)
            }
            Self::OutlinePrepass => build_outline_prepass(device, target, modules, format, false),
            Self::Masked => {
                return BuiltPiece::Masked(MaskedPrepasses::build(device, target, modules, format));
            }
            Self::MaskedScenePrepass => build_scene_prepass(device, target, modules, format, true, one),
            Self::MaskedOutlinePrepass => build_outline_prepass(device, target, modules, format, true),
            Self::TwoSidedCharacterPrepass { coverage, hair } => {
                let masked = coverage == Coverage::AlphaTest;
                build_character_prepass(device, target, modules, format, masked, hair, Sides::Two)
            }
            Self::TwoSidedScenePrepass(coverage) => {
                let masked = coverage == Coverage::AlphaTest;
                build_scene_prepass(device, target, modules, format, masked, Sides::Two)
            }
            Self::Shared(shared) => build_shared_prepass(device, target, modules, format, shared),
            Self::FoliagePrepass(coverage) => {
                build_foliage_prepass(device, target, modules, format, coverage)
            }
            Self::FoliageCaster(coverage) => build_foliage_caster(device, target, modules, format, coverage),
            Self::MaskedCaster => build_masked_caster(device, target, modules, format),
            Self::EnvironmentPrepass => build_environment_prepass(device, target, modules, format),
            Self::NearScenePrepass => build_near_scene_prepass(device, target, modules, format),
            Self::ThroughHair(index) => {
                build_through_hair(device, target, modules, format, SurfaceVariant::THROUGH_HAIR[index])
            }
        })
    }
}

/// Builds a pipeline again with its builder when its program changed, or keeps the one built
/// before ([`Pipelines::rebuilt`]).
type Rebuild<'a> =
    dyn FnMut(Program, &wgpu::RenderPipeline, &dyn Fn() -> wgpu::RenderPipeline) -> wgpu::RenderPipeline + 'a;

/// The prepasses' pipelines for two-sided anime character surfaces of one coverage (M1 C8):
/// the character prepass's, for every part but hair and for hair, and the scene prepass's,
/// which cull nothing, the scene prepass writing back faces' flipped normals. Masked, as
/// [`MaskedPrepasses`], for the alpha-tested coverage. Each is built with the first variant that
/// draws through it; their hulls are the one-sided variants' (the outline prepass's).
#[derive(Clone, Debug, Default)]
pub(crate) struct TwoSidedPrepasses {
    pub character: Option<wgpu::RenderPipeline>,
    pub character_hair: Option<wgpu::RenderPipeline>,
    pub scene: Option<wgpu::RenderPipeline>,
}

impl TwoSidedPrepasses {
    /// The same pipelines built again from `modules` where `program` changed: the character
    /// prepass's and scene prepass's are `prepass.wgsl`'s.
    fn rebuilt(
        &self,
        device: &wgpu::Device,
        (target, modules): (&PipelineTarget, &MeshModules),
        format: PositionFormat,
        masked: bool,
        rebuild: &mut Rebuild<'_>,
    ) -> Self {
        let sides = Sides::Two;
        let character = |hair| build_character_prepass(device, target, modules, format, masked, hair, sides);
        Self {
            character: self
                .character
                .as_ref()
                .map(|old| rebuild(Program::Prepass, old, &|| character(false))),
            character_hair: self
                .character_hair
                .as_ref()
                .map(|old| rebuild(Program::Prepass, old, &|| character(true))),
            scene: self.scene.as_ref().map(|old| {
                rebuild(Program::Prepass, old, &|| {
                    build_scene_prepass(device, target, modules, format, masked, sides)
                })
            }),
        }
    }

    /// The pipelines built.
    fn count(&self) -> usize {
        [&self.character, &self.character_hair, &self.scene].into_iter().flatten().count()
    }
}

impl MeshPipelines {
    /// Adds what `draw` draws through that isn't built, and isn't in `pieces` already, to `pieces`.
    /// `casters`: shadows are on, so foliage draws into them. `scene_prepass`: something reads that
    /// pass, so `draw` draws into it too. `equal`: the main pass may load the prepass's depth (M5
    /// D10), so a surface that shares it, and its hull, has its `Equal` twin.
    fn missing(&self, draw: Drawn, settings: (bool, bool, bool, bool), pieces: &mut Vec<Piece>) {
        missing_pieces(&|piece| self.has(piece), draw, settings, pieces);
    }

    /// Adds what `variant`'s surface and hull draw through in the scene prepass, beyond the format's
    /// plain pipeline, that isn't built and isn't in `pieces` already, to `pieces`: with
    /// `shares_characters` (M6 F4), a listed character's surface's in the character section too.
    fn missing_scene_prepass(
        &self,
        variant: SurfaceVariant,
        shares_characters: bool,
        pieces: &mut Vec<Piece>,
    ) {
        missing_scene_prepass_pieces(&|piece| self.has(piece), variant, shares_characters, pieces);
    }

    /// A format's mesh pipelines begun with the character prepass's two, and nothing else built.
    fn begun(character_prepass: wgpu::RenderPipeline, character_prepass_hair: wgpu::RenderPipeline) -> Self {
        Self {
            surfaces: std::array::from_fn(|_| None),
            outline: Default::default(),
            equal_surfaces: std::array::from_fn(|_| None),
            equal_outline: Default::default(),
            scene_prepass: None,
            character_scene: None,
            outline_prepass: None,
            character_prepass,
            character_prepass_hair,
            masked: None,
            masked_scene: None,
            masked_outline: None,
            two_sided: Default::default(),
            shared: Default::default(),
            through_hair: Default::default(),
            foliage_prepass: Default::default(),
            foliage_casters: Default::default(),
            masked_caster: None,
            environment_prepass: None,
            near_scene: None,
        }
    }

    /// Whether `piece` is built: the character prepass's two come with the format.
    fn has(&self, piece: Piece) -> bool {
        let at = |slots: &[Option<wgpu::RenderPipeline>], index: usize| {
            slots.get(index).is_some_and(Option::is_some)
        };
        match piece {
            Piece::CharacterPrepass { .. } => true,
            Piece::ScenePrepass => self.scene_prepass.is_some(),
            Piece::CharacterScenePrepass => self.character_scene.is_some(),
            Piece::Surface(variant) => at(&self.surfaces, variant.index()),
            Piece::Outline(coverage) => at(&self.outline, coverage.index()),
            Piece::EqualSurface(variant) => at(&self.equal_surfaces, variant.index()),
            Piece::EqualOutline(coverage) => at(&self.equal_outline, coverage.index()),
            Piece::OutlinePrepass => self.outline_prepass.is_some(),
            Piece::Masked => self.masked.is_some(),
            Piece::MaskedScenePrepass => self.masked_scene.is_some(),
            Piece::MaskedOutlinePrepass => self.masked_outline.is_some(),
            Piece::TwoSidedCharacterPrepass { coverage, hair } => {
                self.two_sided.get(coverage.index()).is_some_and(|two_sided| {
                    if hair { two_sided.character_hair.is_some() } else { two_sided.character.is_some() }
                })
            }
            Piece::TwoSidedScenePrepass(coverage) => {
                self.two_sided.get(coverage.index()).is_some_and(|two_sided| two_sided.scene.is_some())
            }
            Piece::Shared(shared) => at(&self.shared, shared.index()),
            Piece::FoliagePrepass(coverage) => at(&self.foliage_prepass, coverage.index()),
            Piece::FoliageCaster(coverage) => at(&self.foliage_casters, coverage.index()),
            Piece::MaskedCaster => self.masked_caster.is_some(),
            Piece::ThroughHair(index) => at(&self.through_hair, index),
            Piece::EnvironmentPrepass => self.environment_prepass.is_some(),
            Piece::NearScenePrepass => self.near_scene.is_some(),
        }
    }

    /// Every piece built, but the character prepass's two, which come with the format: what [`Self::store`]
    /// keeps, listed back.
    fn built_pieces(&self) -> Vec<Piece> {
        let mut pieces: Vec<Piece> = SurfaceVariant::ALL
            .into_iter()
            .filter(|variant| self.surfaces[variant.index()].is_some())
            .map(Piece::Surface)
            .collect();
        pieces.extend(
            SurfaceVariant::DEPTH_WRITING
                .into_iter()
                .filter(|variant| self.equal_surfaces[variant.index()].is_some())
                .map(Piece::EqualSurface),
        );
        for coverage in Coverage::DEPTH_WRITING {
            let index = coverage.index();
            let two_sided = &self.two_sided[index];
            let built = [
                (self.outline[index].is_some(), Piece::Outline(coverage)),
                (self.equal_outline[index].is_some(), Piece::EqualOutline(coverage)),
                (self.foliage_prepass[index].is_some(), Piece::FoliagePrepass(coverage)),
                (self.foliage_casters[index].is_some(), Piece::FoliageCaster(coverage)),
                (two_sided.character.is_some(), Piece::TwoSidedCharacterPrepass { coverage, hair: false }),
                (
                    two_sided.character_hair.is_some(),
                    Piece::TwoSidedCharacterPrepass { coverage, hair: true },
                ),
                (two_sided.scene.is_some(), Piece::TwoSidedScenePrepass(coverage)),
            ];
            pieces.extend(built.into_iter().filter(|&(built, _)| built).map(|(_, piece)| piece));
        }
        let built = [
            (self.scene_prepass.is_some(), Piece::ScenePrepass),
            (self.character_scene.is_some(), Piece::CharacterScenePrepass),
            (self.outline_prepass.is_some(), Piece::OutlinePrepass),
            (self.masked.is_some(), Piece::Masked),
            (self.masked_scene.is_some(), Piece::MaskedScenePrepass),
            (self.masked_outline.is_some(), Piece::MaskedOutlinePrepass),
            (self.masked_caster.is_some(), Piece::MaskedCaster),
            (self.environment_prepass.is_some(), Piece::EnvironmentPrepass),
            (self.near_scene.is_some(), Piece::NearScenePrepass),
        ];
        pieces.extend(built.into_iter().filter(|&(built, _)| built).map(|(_, piece)| piece));
        pieces.extend(
            SharedPrepass::ALL
                .into_iter()
                .filter(|shared| self.shared[shared.index()].is_some())
                .map(Piece::Shared),
        );
        pieces.extend(
            (0..SurfaceVariant::THROUGH_HAIR.len())
                .filter(|&index| self.through_hair[index].is_some())
                .map(Piece::ThroughHair),
        );
        pieces
    }

    /// Keeps `built`, what `piece` built.
    fn store(&mut self, piece: Piece, built: BuiltPiece) {
        let built = match built {
            BuiltPiece::Masked(masked) => {
                self.masked = Some(masked);
                return;
            }
            BuiltPiece::One(pipeline) => Some(pipeline),
        };
        match piece {
            Piece::CharacterPrepass { .. } | Piece::Masked => {
                unreachable!("built with the format's pipelines, or as a set")
            }
            Piece::ScenePrepass => self.scene_prepass = built,
            Piece::CharacterScenePrepass => self.character_scene = built,
            Piece::Surface(variant) => self.surfaces[variant.index()] = built,
            Piece::Outline(coverage) => self.outline[coverage.index()] = built,
            Piece::EqualSurface(variant) => self.equal_surfaces[variant.index()] = built,
            Piece::EqualOutline(coverage) => self.equal_outline[coverage.index()] = built,
            Piece::OutlinePrepass => self.outline_prepass = built,
            Piece::MaskedScenePrepass => self.masked_scene = built,
            Piece::MaskedOutlinePrepass => self.masked_outline = built,
            Piece::TwoSidedCharacterPrepass { coverage, hair } => {
                let two_sided = &mut self.two_sided[coverage.index()];
                *(if hair { &mut two_sided.character_hair } else { &mut two_sided.character }) = built;
            }
            Piece::TwoSidedScenePrepass(coverage) => self.two_sided[coverage.index()].scene = built,
            Piece::Shared(shared) => self.shared[shared.index()] = built,
            Piece::FoliagePrepass(coverage) => self.foliage_prepass[coverage.index()] = built,
            Piece::FoliageCaster(coverage) => self.foliage_casters[coverage.index()] = built,
            Piece::MaskedCaster => self.masked_caster = built,
            Piece::EnvironmentPrepass => self.environment_prepass = built,
            Piece::NearScenePrepass => self.near_scene = built,
            Piece::ThroughHair(index) => self.through_hair[index] = built,
        }
    }

    /// How many pipelines [`Self::character_prepasses`] lists.
    pub(crate) const CHARACTER_PREPASSES: usize = 8;

    /// The character prepass's pipelines in drawing order, each with the mesh pass it draws and
    /// its variants: every part but hair, then hair, which writes the nearest surface's ID alone
    /// so the other keeps the nearest that isn't hair (M1 C6); each the opaque variants through
    /// the plain pipeline and the alpha-tested ones through the masked one (M1 C7), then the
    /// two-sided ones through theirs (M1 C8), once built.
    pub(crate) fn character_prepasses(&self) -> [PrepassDraws<'_>; Self::CHARACTER_PREPASSES] {
        let masked = self.masked.as_ref();
        let [opaque, alpha_test] = &self.two_sided;
        [
            (
                Some(&self.character_prepass),
                MeshPass::CharacterPrepass,
                &SurfaceVariant::CHARACTER_OPAQUE_BUT_HAIR,
            ),
            (
                masked.map(|masked| &masked.character),
                MeshPass::MaskedCharacterPrepass,
                &SurfaceVariant::CHARACTER_ALPHA_TEST_BUT_HAIR,
            ),
            (
                opaque.character.as_ref(),
                MeshPass::CharacterPrepass,
                &SurfaceVariant::TWO_SIDED_OPAQUE_BUT_HAIR,
            ),
            (
                alpha_test.character.as_ref(),
                MeshPass::MaskedCharacterPrepass,
                &SurfaceVariant::TWO_SIDED_ALPHA_TEST_BUT_HAIR,
            ),
            (Some(&self.character_prepass_hair), MeshPass::CharacterPrepass, &SurfaceVariant::HAIR_OPAQUE),
            (
                masked.map(|masked| &masked.character_hair),
                MeshPass::MaskedCharacterPrepass,
                &SurfaceVariant::HAIR_ALPHA_TEST,
            ),
            (
                opaque.character_hair.as_ref(),
                MeshPass::CharacterPrepass,
                &SurfaceVariant::TWO_SIDED_HAIR_OPAQUE,
            ),
            (
                alpha_test.character_hair.as_ref(),
                MeshPass::MaskedCharacterPrepass,
                &SurfaceVariant::TWO_SIDED_HAIR_ALPHA_TEST,
            ),
        ]
    }

    /// The scene prepass's surface pipelines but foliage's, likewise: every depth-writing
    /// variant but foliage's through the plain one, the one-sided alpha-tested anime character
    /// variants through the masked one, and the two-sided ones through theirs (M1 C8). The one-sided
    /// opaque character variants come first, through their own where it is built, and the environment's near the eye
    /// last, through theirs.
    pub(crate) fn scene_prepasses(&self) -> [PrepassDraws<'_>; 6] {
        let [opaque, alpha_test] = &self.two_sided;
        let unmasked: &'static [SurfaceVariant] = &SurfaceVariant::UNMASKED_SHARED_DEPTH;
        let characters = if self.character_scene.is_some() { SurfaceVariant::CHARACTER_PARTS } else { 0 };
        let (characters, others) = unmasked.split_at(characters);
        [
            (self.character_scene.as_ref(), MeshPass::ScenePrepass, characters),
            (self.scene_prepass.as_ref(), MeshPass::ScenePrepass, others),
            (self.masked_scene.as_ref(), MeshPass::MaskedScenePrepass, &SurfaceVariant::ONE_SIDED_ALPHA_TEST),
            (opaque.scene.as_ref(), MeshPass::ScenePrepass, &SurfaceVariant::TWO_SIDED_OPAQUE),
            (alpha_test.scene.as_ref(), MeshPass::MaskedScenePrepass, &SurfaceVariant::TWO_SIDED_ALPHA_TEST),
            (self.near_scene.as_ref(), MeshPass::ScenePrepass, &SurfaceVariant::NEAR_SCENE_PREPASS),
        ]
    }

    /// The scene prepass's character section (M6 F4) in drawing order, as [`Self::character_prepasses`]
    /// lists the character prepass's: each pipeline once built, the mesh pass it draws (the scene
    /// prepass's streams) and its variants.
    pub(crate) fn shared_prepasses(&self) -> [PrepassDraws<'_>; Self::CHARACTER_PREPASSES] {
        SharedPrepass::ALL.map(|shared| {
            let pass = if shared.masked { MeshPass::MaskedScenePrepass } else { MeshPass::ScenePrepass };
            (self.shared[shared.index()].as_ref(), pass, shared.variants())
        })
    }

    /// The outline hulls' scene prepass pipelines, likewise: the opaque anime character
    /// variants' hulls through the plain one, the alpha-tested ones' through the masked one,
    /// both sides alike (a hull is its surface's outer shell, M1 C8).
    pub(crate) fn outline_prepasses(&self) -> [PrepassDraws<'_>; 2] {
        [
            (self.outline_prepass.as_ref(), MeshPass::OutlinePrepass, &SurfaceVariant::CHARACTER_OPAQUE),
            (
                self.masked_outline.as_ref(),
                MeshPass::MaskedOutlinePrepass,
                &SurfaceVariant::CHARACTER_ALPHA_TEST,
            ),
        ]
    }

    /// The surface pipeline of `variant`, once it was prepared.
    pub(crate) fn surface(&self, variant: SurfaceVariant) -> Option<&wgpu::RenderPipeline> {
        self.surfaces[variant.index()].as_ref()
    }

    /// The main pass's surface pipeline of `variant` for `depth` (M5 D10): its own, or under
    /// [`MainDepth::FromPrepass`] its `Equal` twin where it has one, once prepared. Another variant's where
    /// [`SurfaceVariant::drawn_through`] says so.
    pub(crate) fn surface_at(
        &self,
        variant: SurfaceVariant,
        depth: MainDepth,
    ) -> Option<&wgpu::RenderPipeline> {
        let variant = variant.drawn_through(depth);
        match depth {
            MainDepth::FromPrepass if variant.shares_prepass_depth() => {
                self.equal_surfaces[variant.index()].as_ref()
            }
            _ => self.surface(variant),
        }
    }

    /// The main pass's outline pipeline of `variant`'s coverage for `depth`, as [`Self::surface_at`].
    pub(crate) fn outline_at(
        &self,
        variant: SurfaceVariant,
        depth: MainDepth,
    ) -> Option<&wgpu::RenderPipeline> {
        match depth {
            MainDepth::Own => self.outline(variant),
            MainDepth::FromPrepass => {
                self.outline(variant)?;
                self.equal_outline.get(variant.coverage.index())?.as_ref()
            }
        }
    }

    /// The outline pipeline of `variant`'s coverage, once it was prepared; transparent surfaces,
    /// the environment and foliage have none.
    pub(crate) fn outline(&self, variant: SurfaceVariant) -> Option<&wgpu::RenderPipeline> {
        if variant.is_environment() || variant.shading == Shading::Foliage {
            return None;
        }
        self.outline.get(variant.coverage.index())?.as_ref()
    }

    /// Foliage's scene prepass pipeline of `coverage`, once a foliage draw of it was prepared.
    pub(crate) fn foliage_prepass(&self, coverage: Coverage) -> Option<&wgpu::RenderPipeline> {
        self.foliage_prepass.get(coverage.index())?.as_ref()
    }

    /// Foliage's shadow caster pipeline of `coverage`, once a foliage draw of it was prepared
    /// with shadows on.
    pub(crate) fn foliage_caster(&self, coverage: Coverage) -> Option<&wgpu::RenderPipeline> {
        self.foliage_casters.get(coverage.index())?.as_ref()
    }

    /// The alpha-tested anime character variants' shadow caster (M5 L12), once one of them was
    /// prepared with shadows on.
    pub(crate) fn masked_caster(&self) -> Option<&wgpu::RenderPipeline> {
        self.masked_caster.as_ref()
    }

    /// The environment's alpha-tested surfaces' scene prepass pipeline (M6 Z3), once one of them was
    /// prepared where the scene prepass runs.
    pub(crate) fn environment_prepass(&self) -> Option<&wgpu::RenderPipeline> {
        self.environment_prepass.as_ref()
    }

    /// Where the surface pipeline of `variant` for `depth` is kept: `None` for an `Equal` twin of a
    /// variant that has none.
    fn surface_slot(
        &mut self,
        variant: SurfaceVariant,
        depth: MainDepth,
    ) -> Option<&mut Option<wgpu::RenderPipeline>> {
        match depth {
            MainDepth::Own => self.surfaces.get_mut(variant.index()),
            MainDepth::FromPrepass => self.equal_surfaces.get_mut(variant.index()),
        }
    }

    /// Whether the surface pipeline of `variant` for `depth` is built.
    fn surface_built(&self, variant: SurfaceVariant, depth: MainDepth) -> bool {
        match depth {
            MainDepth::Own => self.surface(variant).is_some(),
            MainDepth::FromPrepass => self.equal_surfaces.get(variant.index()).is_some_and(Option::is_some),
        }
    }

    /// The eyes-through-hair pipeline of `variant`, once it was prepared.
    pub(crate) fn through_hair(&self, variant: SurfaceVariant) -> Option<&wgpu::RenderPipeline> {
        self.through_hair[variant.through_hair_index()?].as_ref()
    }

    /// Pipelines built of `family`: its surfaces, the anime character family's outlines and eyes
    /// through hair, and foliage's prepasses and casters.
    fn built(&self, family: MaterialFamily) -> u32 {
        let surfaces = SurfaceVariant::ALL
            .iter()
            .filter(|variant| variant.shading.family() == family && self.surface(**variant).is_some())
            .count();
        let equal_surfaces = SurfaceVariant::DEPTH_WRITING
            .iter()
            .filter(|variant| {
                variant.shading.family() == family && self.equal_surfaces[variant.index()].is_some()
            })
            .count();
        let own = match family {
            MaterialFamily::AnimeCharacter => {
                let masked = if self.masked.is_some() { 2 } else { 0 };
                let masked_scene = usize::from(self.masked_scene.is_some());
                let masked_outline = usize::from(self.masked_outline.is_some());
                let masked_caster = usize::from(self.masked_caster.is_some());
                let two_sided: usize = self.two_sided.iter().map(TwoSidedPrepasses::count).sum();
                let shared = self.shared.iter().flatten().count();
                self.outline.iter().flatten().count()
                    + self.equal_outline.iter().flatten().count()
                    + self.through_hair.iter().flatten().count()
                    + masked
                    + shared
                    + masked_scene
                    + masked_outline
                    + masked_caster
                    + two_sided
            }
            MaterialFamily::Foliage => {
                self.foliage_prepass.iter().flatten().count() + self.foliage_casters.iter().flatten().count()
            }
            MaterialFamily::Environment => {
                usize::from(self.environment_prepass.is_some()) + usize::from(self.near_scene.is_some())
            }
            _ => 0,
        };
        (surfaces + equal_surfaces + own) as u32
    }
}

/// How a debug view's copy of a main pass pipeline differs from it (the `debug_view` module):
/// the same vertex stage, layout, vertex streams, culling and constants, and (but for
/// [`Self::Invocations`]) the same fragment stage, drawn single-sampled into the replay's depth
/// and stencil ([`replay_depth_format`]) with the view's depth, stencil and primitive state and
/// no color written, so the copy draws exactly the fragments the main pass draws, where it keeps
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Replay {
    /// Depth tested as the main pass tests it and written by every surface drawn, transparent
    /// ones too: the nearest surface's depth, without temporal AA's jitter.
    Depth,
    /// [`Self::Depth`] pushed back from the camera by a slope-scaled bias, so the edges of what
    /// it drew pass its test ([`Self::Edges`]): what hides the wireframe's hidden edges.
    Hide,
    /// Every fragment the depth test keeps (and the shader doesn't discard) increments the
    /// stencil, with depth as the main pass tests and writes it: the overdraw view's count of
    /// shaders that keep every fragment they run for.
    Count,
    /// Every fragment the shader runs for increments the stencil, whether the real shader then
    /// keeps or discards it: the real vertex stage with a stand-in fragment stage that keeps
    /// them all, depth tested as the main pass tests it (not at all where the real shader writes
    /// `frag_depth`, which runs it before the test) and not written. The overdraw view's count
    /// of alpha-tested surfaces, transparent ones, fog cards and eyes through hair; those that
    /// write depth then draw [`Self::Depth`] too.
    Invocations,
    /// Every kept fragment writes depth and the stencil reference, which the replay sets per
    /// group of draws, so each pixel holds the nearest surface's: the per-object light lists'
    /// view tags each instance's pixels with its list.
    Tag,
    /// Triangles' edges as line lists, drawn from the debug view's line indices (each
    /// triangle's three edges), tested against what [`Self::Hide`] wrote first, which they
    /// don't write; each line's pixels take the stencil reference: the wireframe, which tags
    /// each shading family's lines.
    Edges,
    /// Depth tested and written as the main pass does, into a [`VALUES_FORMAT`] color target
    /// that the anime character family's pipelines write their debug values to, through their
    /// debug entry points (`*_debug`, M1 F5), and every other family's leave: the material
    /// views' replay (regions, ramp rows, outline widths), which draws the other families
    /// first, so what hides a character in the main pass hides it whatever the order there.
    Values,
}

impl Replay {
    /// The format of its color target: [`VALUES_FORMAT`] for [`Self::Values`], which writes it,
    /// else [`REPLAY_COLOR_FORMAT`].
    pub(crate) fn color_format(self) -> wgpu::TextureFormat {
        match self {
            Self::Values => VALUES_FORMAT,
            Self::Depth | Self::Hide | Self::Count | Self::Invocations | Self::Tag | Self::Edges => {
                REPLAY_COLOR_FORMAT
            }
        }
    }

    /// Its depth and stencil state in `format`, for a pipeline the main pass draws as `pass`
    /// says.
    fn depth_stencil(self, format: wgpu::TextureFormat, pass: &PassDesc<'_>) -> wgpu::DepthStencilState {
        self.depth_stencil_of(format, (pass.depth_compare, pass.depth_write), pass.shader_depth)
    }

    /// Its depth and stencil state in `format`, for a pipeline the main pass draws testing depth by `compare`
    /// and writing it if `write`, whose fragment stage writes `frag_depth` if `shader_depth`.
    fn depth_stencil_of(
        self,
        format: wgpu::TextureFormat,
        (compare, write): (wgpu::CompareFunction, bool),
        shader_depth: bool,
    ) -> wgpu::DepthStencilState {
        let stencil = |pass_op| {
            let face = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op,
            };
            wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0xff }
        };
        let none = wgpu::StencilState::default;
        let (depth_write, depth_compare, stencil, bias) = match self {
            Self::Depth => (true, compare, none(), None),
            Self::Hide => (true, compare, none(), Some(HIDE_BIAS)),
            Self::Count => (write, compare, stencil(wgpu::StencilOperation::IncrementClamp), None),
            Self::Invocations => {
                let compare = if shader_depth { wgpu::CompareFunction::Always } else { compare };
                (false, compare, stencil(wgpu::StencilOperation::IncrementClamp), None)
            }
            Self::Tag => (true, compare, stencil(wgpu::StencilOperation::Replace), None),
            Self::Edges => {
                (false, wgpu::CompareFunction::GreaterEqual, stencil(wgpu::StencilOperation::Replace), None)
            }
            Self::Values => (write, compare, none(), None),
        };
        wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(depth_write),
            depth_compare: Some(depth_compare),
            stencil,
            bias: bias.unwrap_or_default(),
        }
    }
}

/// [`Replay::Hide`]'s push away from the camera (reverse-Z: toward 0), so the edges of what it
/// drew, which lines can't bias (WebGPU allows no depth bias on them), pass its test: a line's
/// pixels sample its triangle up to about half a pixel off their centers, which the slope term
/// covers with room.
const HIDE_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: -2, slope_scale: -1.5, clamp: 0.0 };

/// What a debug view's copies of the main pass's pipelines are built for
/// ([`Pipelines::build_replay`]).
#[derive(Clone, Debug)]
pub(crate) struct ReplayTarget {
    pub replay: Replay,
    /// The replay's depth and stencil format ([`replay_depth_format`]).
    pub depth_format: wgpu::TextureFormat,
    /// The debug view program's module, whose `fs_debug_stand_in` [`Replay::Invocations`] draws
    /// with instead of the real fragment stage.
    pub stand_in: wgpu::ShaderModule,
}

/// One of the main pass's pipelines for a position format: what draws `variant`'s surfaces, the
/// outline hulls of a coverage, or a variant's eyes through hair. A debug view's replay copies
/// them ([`Pipelines::build_replay`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MainPipeline {
    Surface(SurfaceVariant),
    Outline(Coverage),
    ThroughHair(SurfaceVariant),
}

impl MainPipeline {
    /// The pipeline the main pass draws `set` of `variant`'s draws with, if the set has one:
    /// only the anime character variants that write depth draw hulls, and only faces and eyes
    /// draw through hair.
    pub(crate) fn of(variant: SurfaceVariant, set: DrawSet) -> Option<Self> {
        match set {
            DrawSet::Surfaces => Some(Self::Surface(variant.drawn_through(MainDepth::Own))),
            DrawSet::Outlines => {
                SurfaceVariant::OUTLINED.contains(&variant).then_some(Self::Outline(variant.coverage))
            }
            // A two-sided face or eye draws through its one-sided twin's pipeline (M1 C8).
            DrawSet::ThroughHair => {
                variant.through_hair_index().map(|_| Self::ThroughHair(variant.one_sided()))
            }
        }
    }
}

impl MeshPipelines {
    /// The main pass's `pipeline`, once it was prepared.
    pub(crate) fn main(&self, pipeline: MainPipeline) -> Option<&wgpu::RenderPipeline> {
        match pipeline {
            MainPipeline::Surface(variant) => self.surface(variant),
            MainPipeline::Outline(coverage) => self.outline.get(coverage.index())?.as_ref(),
            MainPipeline::ThroughHair(variant) => self.through_hair(variant),
        }
    }
}

/// Override constants by name, as a pipeline is built with them.
type Overrides<'a> = &'a [(&'static str, f64)];

/// The mesh pipelines (the sky's are the `sky` module's). Quantized-mesh pipelines are built up
/// front, the prepasses' and opaque anime character surfaces only; the f32 ones when the first
/// f32 mesh, or skinned or morphed mesh, is uploaded ([`Self::prepare_format`]); the other
/// surface variants, the environment's among them, when a draw first needs them
/// ([`Self::prepare_variant`]); and eyes through hair with the first material that draws
/// through ([`Self::prepare_through_hair`]). Apps never pay for compiling what they don't draw.
///
/// They are built from the renderer's current shader sources, whose modules they keep; new
/// sources (hot reload) rebuild the same set from new modules ([`Self::rebuilt`]), off the frame
/// thread from a clone ([`Self::rebuild`]; cloning shares every pipeline). A debug view copies
/// them with its own fixed-function state ([`Self::build_replay`]).
#[derive(Clone, Debug)]
pub(crate) struct Pipelines {
    /// Per [`PositionFormat::ALL`] entry.
    mesh: [Option<MeshPipelines>; 2],
    target: PipelineTarget,
    modules: MeshModules,
    /// Counts the times the main pass's pipelines built so far were built again (new shader
    /// sources for them, new ambient constants), so copies of them can tell they are stale
    /// ([`Self::generation`]).
    generation: u32,
    /// Counts the times what the foliage field's pipelines read changed (M6 G2a): the foliage
    /// module (new shader sources) and the ambient constants, so the field builds its own again
    /// then and not when the weather turns ([`Self::field_generation`]).
    field_generation: u32,
    /// Something reads the scene prepass, so its pipelines are built with what draws through them:
    /// a tier that never reads it, as Mobile-Low, pays nothing for a pass the frame graph culls
    /// ([`Self::keep_scene_prepass`]).
    scene_prepass: bool,
    /// Something has asked for what draws near the eye, so a scene prepass read from then on has the near surfaces'
    /// pipeline with the rest ([`Self::prepare_solid_fades`]).
    solid_fades: bool,
    /// The environment's surfaces for the weathers the frame isn't in (M5 L4, M6 V5, [`Self::set_weather`]).
    other_weather: OtherWeather,
    /// The pass that writes the characters' depth from the scene prepass's character section (M6 F4,
    /// `fs_character_depth`): built with the renderer where that section draws
    /// ([`Self::shares_characters`]).
    character_depth: Option<wgpu::RenderPipeline>,
}

/// A tier's cover as its pipelines take it (M6 V5, V8b, V5e), from its settings alone: whether it draws one, and the
/// constants its covered surfaces (terrain's and the environment's) and its weathered foliage add.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CoverConstants {
    /// The tier draws the weather's cover (`CoverSurfaceSettings::cover`): foliage's snow lies only then (M6 G4,
    /// [`foliage::FoliageWeather::constant`]).
    cover: bool,
    /// The cover pipelines glint (`cover_surfaces::GLINTS_CONSTANT`): the tier's glints have a strength.
    glints: bool,
    /// The cover pipelines' trenches constant (M6 V8b, `SnowPressSettings::trench_constant`): none on a tier without
    /// a press.
    trenches: Option<(&'static str, f64)>,
    /// The lattice window constant (M6 V5e, `CoverLattice::constant`): the covered surfaces and snowy foliage read
    /// the patches' lattice from the window where the tier does; none where it hashes.
    lattice: Option<(&'static str, f64)>,
}

impl CoverConstants {
    fn of(cover: &CoverSurfaceSettings, press: &SnowPressSettings) -> Self {
        Self {
            cover: cover.cover,
            glints: cover.glints(),
            trenches: press.trench_constant(),
            lattice: cover.lattice.constant(),
        }
    }

    /// Adds a covered surface's constants to `constants`: the cover, its glints, its trenches and its lattice window,
    /// each where the tier has it.
    fn covered(&self, constants: &mut Vec<(&'static str, f64)>) {
        constants.push((crate::cover_surfaces::COVER_CONSTANT, 1.0));
        if self.glints {
            constants.push((crate::cover_surfaces::GLINTS_CONSTANT, 1.0));
        }
        constants.extend(self.trenches);
        constants.extend(self.lattice);
    }

    /// Adds foliage's weather to `constants` where it is `weathered` (M6 G4), under the tier's `weather`, and its
    /// snow's lattice window where that snow lies and the tier reads the window (M6 V5e); a dry surface takes neither.
    fn foliage(&self, weather: FoliageWeather, weathered: bool, constants: &mut Vec<(&'static str, f64)>) {
        if weathered {
            constants.push((foliage::override_constant::WEATHER, weather.constant(self.cover)));
            if weather.snows(self.cover) {
                constants.extend(self.lattice);
            }
        }
    }
}

/// Each queued build checks cancellation when it starts. Keep only a complete batch, in plan order.
fn mesh_batch<T, F>(on: BuildOn, builds: impl Iterator<Item = F>, cancel: &Cancel) -> Option<Vec<T>>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send,
{
    if cancel.is_set() {
        return None;
    }
    let jobs = builds.map(|build| move || (!cancel.is_set()).then(build)).collect();
    let built = on.run_behind(jobs);
    if cancel.is_set() {
        return None;
    }
    built.into_iter().collect()
}

/// The weather an environment surface is built for (M5 L4, M6 V5): wet (`environment::WET_CONSTANT`), covered
/// (`cover_surfaces::COVER_CONSTANT`), both or neither, which is the shader as it was before weather.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceWeather {
    /// Built with the wet surfaces: the frame's wetness or puddles are above 0.
    pub wet: bool,
    /// Built with the cover: the frame's snow, sand or frost is above 0 and its tier draws cover.
    pub covered: bool,
}

impl SurfaceWeather {
    /// Every weather a surface may be built for.
    const ALL: [Self; 4] = [
        Self { wet: false, covered: false },
        Self { wet: true, covered: false },
        Self { wet: false, covered: true },
        Self { wet: true, covered: true },
    ];

    /// Its place in [`Self::ALL`].
    const fn index(self) -> usize {
        self.wet as usize + 2 * self.covered as usize
    }

    /// The weather foliage's surfaces are built for in a frame of this weather (M6 G4), on a tier whose foliage takes
    /// `foliage` and draws the cover where `cover`: bare where its foliage takes neither, so the weathers foliage
    /// doesn't tell apart share one pipeline; else covered where the tier draws the cover and wet where it doesn't,
    /// either of which [`FoliageWeather::takes`] reads back as weathered, so a twin built from a target of this
    /// weather is the weathered one. Covered alone, on a tier without the cover, read back bare, and a load that kept
    /// the weathers built its wet twin as the bare pipeline again (M6 W28-fix).
    fn for_foliage(self, foliage: FoliageWeather, cover: bool) -> Self {
        let weathered = foliage.takes(cover, self.wet, self.covered);
        Self { wet: weathered && !cover, covered: weathered && cover }
    }
}

/// The environment's surfaces built for the weathers the frame isn't in (M5 L4, M6 V5): what
/// [`Pipelines::set_weather`] swaps in for those the frame draws through, keeping those for the swap back.
#[derive(Clone, Debug, Default)]
struct OtherWeather {
    /// What a load declared its frames may do (`PipelineInventory::wet_surfaces` and `cover_surfaces`): go wet,
    /// take a cover, or both. Every environment surface built has its twin here for each weather the frame may
    /// move to along a kept axis, so the frame's weather changes without building any
    /// ([`Pipelines::keep_weathers`]).
    kept: SurfaceWeather,
    /// Per weather, position format, surface variant and the main pass's depth (M5 D10: a surface's `Equal`
    /// twin has its twin for each other weather too).
    twins: Vec<(SurfaceWeather, PositionFormat, SurfaceVariant, MainDepth, wgpu::RenderPipeline)>,
}

impl OtherWeather {
    fn has(
        &self,
        weather: SurfaceWeather,
        format: PositionFormat,
        variant: SurfaceVariant,
        depth: MainDepth,
    ) -> bool {
        self.twins
            .iter()
            .any(|&(as_in, of, is, at, _)| as_in == weather && of == format && is == variant && at == depth)
    }

    /// The weathers besides `current` its kept axes reach: each axis kept may flip, the others stay.
    fn reached(&self, current: SurfaceWeather) -> impl Iterator<Item = SurfaceWeather> + '_ {
        SurfaceWeather::ALL.into_iter().filter(move |&weather| {
            weather != current
                && (self.kept.wet || weather.wet == current.wet)
                && (self.kept.covered || weather.covered == current.covered)
        })
    }
}

/// A weathered surface built for a weather beside the frame's ([`OtherWeather::twins`]): that weather, the position
/// format, the variant and the main pass's depth.
type Twin = (SurfaceWeather, PositionFormat, SurfaceVariant, MainDepth);

/// Which of the look's constants a load changed ([`Pipelines::set_look_constants`]): the ambient constants, the fog
/// volumes', and whether the receivers now cast the storm deck's shadow.
#[derive(Clone, Copy, Debug)]
struct LookChange {
    lit: bool,
    fogged: bool,
    clouded: bool,
}

impl LookChange {
    /// Whether `piece`, built, takes a constant that changed: every main-pass receiver takes the receivers' shadow
    /// constants, as every fogged one takes the volumes'; the environment's and foliage's surfaces the ambient ones.
    fn takes(self, piece: Piece) -> bool {
        match piece {
            Piece::Surface(variant) | Piece::EqualSurface(variant) => {
                self.fogged
                    || (self.clouded && variant.shading.receives_shadows())
                    || (self.lit && matches!(variant.shading, Shading::Environment | Shading::Foliage))
            }
            piece => piece.takes_look() && (self.fogged || self.clouded),
        }
    }
}

/// One build of a warm-up's one batch ([`Pipelines::warm`]): a piece of a format's mesh pipelines, or a weathered
/// surface's twin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WarmBuild {
    Piece(PositionFormat, Piece),
    Twin(Twin),
}

impl WarmBuild {
    /// Its place in the batch, the longest builds first (M6 Z1d, from a cold Metal boot's log): the surfaces of the
    /// anime character, the environment and foliage, eyes through hair and the weathers' twins, then the hulls and
    /// fog cards, then the prepasses and casters.
    fn weight(self) -> u8 {
        match self {
            Self::Twin(_) | Self::Piece(_, Piece::ThroughHair(_)) => 0,
            Self::Piece(_, Piece::Surface(variant) | Piece::EqualSurface(variant)) => {
                u8::from(variant.shading == Shading::FogCard)
            }
            Self::Piece(_, Piece::Outline(_) | Piece::EqualOutline(_)) => 1,
            Self::Piece(..) => 2,
        }
    }
}

/// The surface variants the weather builds twice: the environment's (M5 L4) and foliage's (M6 G4), each built for
/// the weather [`PipelineTarget::surface_weather`] says.
fn weathered_variants() -> impl Iterator<Item = SurfaceVariant> {
    SurfaceVariant::ALL
        .into_iter()
        .filter(|variant| matches!(variant.shading, Shading::Environment | Shading::Foliage))
}

/// What a warm-up builds of the mesh pipelines ([`Pipelines::warm`]), as a prewarm on the frame's thread would.
#[derive(Clone, Debug, Default)]
pub(crate) struct MeshWarm {
    /// The ambient constants a probe grid's arrival sets, if one is expected.
    pub ambient: Option<Vec<(&'static str, f64)>>,
    /// What meshes draw through.
    pub keys: Vec<PipelineKey>,
    /// A fading character's pipelines, for every anime character surface built by then.
    pub fades: bool,
    /// The near surfaces' pipelines, for every opaque environment surface built by then (the `near` module).
    pub solid_fades: bool,
    /// The scene prepass's, kept from then on: debug lines read it.
    pub scene_prepass: bool,
    /// The environment's surfaces for both weathers, kept from then on: its frames may go wet (M5 L4).
    pub wet_surfaces: bool,
    /// And for a cover and none, kept from then on: its frames may take one (M6 V5).
    pub cover_surfaces: bool,
    /// The fog volumes' constants a zone's volumes set, if it has them (M6 V2).
    pub fog_volumes: Option<Vec<(&'static str, f64)>>,
    /// The receivers cast the storm deck's shadow, kept from then on: its frames may storm on a tier that casts
    /// it (M6 V12, [`Pipelines::casts_clouds`]).
    pub clouds: bool,
    /// Foliage's read of grass's interaction buffer a zone with grass declares (M6 W15b).
    pub trail: Option<TrailRead>,
}

/// What a warm-up builds the foliage field's pipelines for ([`Pipelines::for_field`]), beside the mesh step's
/// [`MeshWarm`]: the constants and weathers the mesh pipelines will have once the warm-up is taken in.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FieldWarm<'a> {
    /// The ambient constants a probe grid's arrival sets, if one is expected.
    pub ambient: Option<&'a [(&'static str, f64)]>,
    /// The fog constants a load declaring local fog or water sets.
    pub fog_volumes: Option<&'a [(&'static str, f64)]>,
    /// The receivers cast the storm deck's shadow (M6 V12).
    pub clouds: bool,
    /// What foliage's vertex stages read of grass's interaction buffer (M6 W15b), if it is to change.
    pub trail: Option<TrailRead>,
    /// The weathers the mesh step keeps (M5 L4, M6 V5), whose weathered pieces are built too (M6 G4).
    pub kept: SurfaceWeather,
    /// The impostor pipeline and its weathered twin are wanted (M6 W16, G4): a declared field, or one whose
    /// impostor is built or whose kinds have an atlas.
    pub impostors: bool,
    /// The field's surfaces draw the grass ring's edge once the load's grass is declared (M6 G4b).
    pub grass_edge: bool,
}

/// What tells a renderer's mesh pipelines from a clone made from them ([`Pipelines::fingerprint`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MeshFingerprint {
    /// What they were built from ([`Pipelines::generation`]).
    pub generation: u32,
    /// What the foliage field's are built from ([`Pipelines::field_generation`]), which the grass ring's edge
    /// turns alone (M6 G4b): without it a clone that lacks the edge would pass for the set that has it.
    pub field_generation: u32,
    /// A declaration can change the weather kept for future meshes without adding a pipeline.
    kept: SurfaceWeather,
    /// So can one that solid things fade near the eye ([`Pipelines::prepare_solid_fades`]).
    solid_fades: bool,
    pub count: u32,
    pub scene_prepass: bool,
}

/// What a renderer's mesh pipelines have built, as pieces per [`PositionFormat::ALL`] entry
/// ([`Pipelines::shape`], M4 T3), and for which weather (M5 L4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MeshShape {
    pieces: [Option<Vec<Piece>>; 2],
    /// The weather the environment's surfaces are built for ([`Pipelines::set_weather`]).
    weather: SurfaceWeather,
    /// The weathers kept beside it ([`Pipelines::keep_weathers`]).
    kept: SurfaceWeather,
    /// Solid things fade near the eye ([`Pipelines::prepare_solid_fades`]): said apart, as a tier without the scene
    /// prepass has no piece that the next would know it by.
    solid_fades: bool,
}

impl MeshShape {
    /// The position formats it has pipelines for.
    pub(crate) fn formats(&self) -> impl Iterator<Item = PositionFormat> + '_ {
        PositionFormat::ALL.into_iter().filter(|&format| self.pieces[format_index(format)].is_some())
    }
}

/// The modules the mesh pipelines are built from.
#[derive(Clone, Debug)]
struct MeshModules {
    character: wgpu::ShaderModule,
    environment: wgpu::ShaderModule,
    fog_card: wgpu::ShaderModule,
    outline: wgpu::ShaderModule,
    prepass: wgpu::ShaderModule,
    foliage: wgpu::ShaderModule,
}

impl MeshModules {
    /// The module of `program`, one of the mesh programs.
    fn get_mut(&mut self, program: Program) -> &mut wgpu::ShaderModule {
        match program {
            Program::AnimeCharacter => &mut self.character,
            Program::Environment => &mut self.environment,
            Program::FogCard => &mut self.fog_card,
            Program::Outline => &mut self.outline,
            Program::Prepass => &mut self.prepass,
            Program::Foliage => &mut self.foliage,
            Program::Sky
            | Program::Clusters
            | Program::Skinning
            | Program::Post
            | Program::Temporal
            | Program::Shadows
            | Program::Ambient
            | Program::DebugView
            | Program::DebugDraw
            | Program::Vfx
            | Program::VfxMesh
            | Program::VfxDecal
            | Program::VfxDistortion
            | Program::Ui
            | Program::Measure
            | Program::Precipitation
            | Program::Beams
            | Program::Froxels
            | Program::Water
            | Program::Terrain
            | Program::VfxStateless
            | Program::ScreenReflections
            | Program::SnowPress => unreachable!("not a mesh program"),
        }
    }

    /// The module a surface of `shading` draws with, and the program it is built from.
    fn surface(&self, shading: Shading) -> (&wgpu::ShaderModule, Program) {
        match shading {
            Shading::Character(_) => (&self.character, Program::AnimeCharacter),
            Shading::Environment | Shading::EnvironmentNear => (&self.environment, Program::Environment),
            Shading::Foliage => (&self.foliage, Program::Foliage),
            Shading::FogCard => (&self.fog_card, Program::FogCard),
        }
    }
}

/// What every scene pipeline shares, kept to build the f32 ones later.
#[derive(Clone, Debug)]
struct PipelineTarget {
    /// Groups 0–2, for passes that read no material textures: the scene prepass and the outline
    /// prepass. Group 0 is the characters' ([`FrameGroup::Characters`]), as on the masked
    /// prepasses beside them, which bind the anime character family's layout.
    layout: wgpu::PipelineLayout,
    /// Groups 1 and 2 alone: the character prepass, which writes the targets group 0 binds.
    character_layout: wgpu::PipelineLayout,
    /// Groups 1–3, the anime character family's group 3 for the alpha test: the masked character
    /// prepass (M1 C7).
    masked_character_layout: wgpu::PipelineLayout,
    /// The scene prepass's layouts where it draws the characters' depth and IDs too (M6 F4,
    /// [`Self::shares_characters`]): [`Self::layout`] and the anime character family's with
    /// [`FrameGroup::Prepass`] in group 0, which leaves out the IDs that pass writes.
    prepass_layouts: [wgpu::PipelineLayout; 2],
    /// Group 0 alone, the colour the scene prepass's character section wrote: the pass that writes
    /// it into the characters' depth (M6 F4, `fs_character_depth`).
    character_depth_layout: wgpu::PipelineLayout,
    /// The scene prepass draws the characters' depth and IDs, its character section first (M6 F4):
    /// it runs on this renderer's frames (`RenderSettings::reads_scene_prepass`) and no measurement
    /// asks for the two passes apart (`RenderSettings::measure_separate_prepasses`).
    shares_characters: bool,
    /// Groups 0–3 per [`MESH_FAMILIES`] entry, with that family's frame group
    /// ([`FrameGroup::of`]), scene group and group 3: the passes that shade with it (its
    /// surfaces, and the anime character family's outlines).
    family_layouts: [wgpu::PipelineLayout; MESH_FAMILIES.len()],
    /// Keep Metal derivatives local to a triangle on terrain and single-sample opaque meshes.
    isolate_triangles: bool,
    color_format: wgpu::TextureFormat,
    sample_count: u32,
    /// The environment shader's tier settings: its specular model.
    environment: EnvironmentSettings,
    /// Foliage's tier settings: its wind levels, alpha-to-coverage and translucency.
    foliage: FoliageSettings,
    /// How many of the wind field's volumes the tier's GPU readers loop over (M6 Y1).
    wind: WindSettings,
    /// Foliage's shadow casters, while shadows are on: no group 0 (it holds the maps they draw
    /// into, as the shared casters' layout leaves it out), the view, foliage's scene group and
    /// its group 3, for the alpha test.
    foliage_caster_layout: Option<wgpu::PipelineLayout>,
    builds: PipelineBuilds,
    /// The receivers' shadow constants (`frame.wgsl`'s `SHADOWS`, `SHADOW_TENT`, `SPOT_SHADOWS` and
    /// `CLOUD_SHADOWS`), which every surface and outline takes with its permutation's; none with
    /// shadows off, which keeps the shaders as they were without them. `CLOUD_SHADOWS` is off until a load
    /// declares a deck ([`Pipelines::casts_clouds`]). With them, the measurement switches' and the shelter read's
    /// arm (M6 V5d, `SHELTER_GATHER` off), none of which a shipping renderer passes
    /// (`RenderSettings::receiver_constants`).
    shadows: Option<shadow::ReceiverConstants>,
    /// The tier casts the storm deck's shadow (M6 V12, `ShadowSettings::clouds`), once a load declares a deck.
    clouds: bool,
    /// Fog cards fade against the scene prepass's depth (`fog::FogCards`).
    card_depth_fade: bool,
    /// The scene prepass has a velocity target (`RenderSettings::writes_velocity`).
    velocity: bool,
    /// The environment shader's ambient constants (M1 W5, `ambient::constants`): only those on,
    /// so without a probe grid or ambient occlusion it is the shader as it was without them.
    ambient: Vec<(&'static str, f64)>,
    /// The main pass may load the scene prepass's depth (M5 D10,
    /// `RenderSettings::main_depth_from_prepass`, on a device with [`TIE_DEPTH_FORMAT`]): each surface
    /// that shares it, and its hull, is built twice, the second testing `Equal` and keeping ties by the
    /// stencil's [`TIE_BIT`] (M6 F5), and the scene's depth has that stencil ([`scene_depth_format`]).
    equal_depth: bool,
    /// The weather the environment's surfaces are built for (M5 L4, `environment::WET_CONSTANT`; M6 V5,
    /// `cover_surfaces::COVER_CONSTANT`): neither, they are the shader as it was without weather.
    weather: SurfaceWeather,
    /// The tier's cover: whether it draws one, and what its covered surfaces and snowy foliage add (M6 V5, V8b, V5e).
    cover: CoverConstants,
    /// The renderer traces reflections (M6 W10, `screen_reflections::traces`): the outline mask's target
    /// takes the reflection ask, which the plain scene prepass writes, and the environment's wet surfaces
    /// read the trace. Off, both are as they were without it.
    screen_reflections: bool,
    /// The measurement switches' constants (M6 B6, `measure::CharacterSwitches::constants`), which the
    /// anime character family's main-pass pipelines take: none at the shipping default.
    character_switches: Vec<(&'static str, f64)>,
    /// The fog volumes' constants (M6 V2, `fog::FogVolumeSettings::constants`), which every main-pass pipeline
    /// that fogs its colour takes (surfaces, hulls, eyes through hair): none until the renderer draws volumes,
    /// which keeps the shaders as they were without them.
    fog_volumes: Vec<(&'static str, f64)>,
    /// The anime character's program is built in half precision (M6 P7, `RenderSettings::half_precision`, on a
    /// device with `shader_f16`): every pipeline of its, the debug views' copies among them, is built from it.
    half_character: bool,
    /// What foliage's vertex stages, an entity's and the field's, read of grass's interaction buffer (M6 W15b,
    /// `grass_trail`): off until a load declares the trail or the field's kinds hold grass
    /// ([`Pipelines::set_trail`]), which keeps foliage's pipelines the shader as it was without it.
    trail: TrailRead,
    /// The field's main-pass surfaces move a blade in the grass ring's last band toward the ground's colour (M6
    /// G4b, `foliage::override_constant::GRASS_EDGE`): off until a load declares grass on a tier that draws the
    /// edge ([`Pipelines::set_grass_edge`]), which keeps the field's pipelines the shader as it was without it.
    grass_edge: bool,
    /// Terrain's quarters may walk their light lists (M6 W13d, `RenderSettings::terrain_object_lights`): each set
    /// of terrain's main-pass pipelines is built a second time with `terrain::override_constant::OBJECT_LIGHTS` on
    /// ([`TerrainMain::lit`]). Off on the clustered path, which builds only those it built before.
    terrain_object_lights: bool,
    /// A debug view's copy ([`Pipelines::build_replay`]): what it is built for. `None` for the
    /// renderer's own pipelines.
    replay: Option<ReplayTarget>,
}

impl PipelineTarget {
    /// The scene's depth format ([`scene_depth_format`]), which every pipeline that draws in the scene
    /// prepass or a main pass takes.
    fn depth_format(&self) -> wgpu::TextureFormat {
        scene_depth_format(self.equal_depth)
    }

    /// The weather a surface of `shading` (one of [`weathered_variants`]') is built for in a frame of `weather`: the
    /// environment's, the frame's own; foliage's (M6 G4), one weather where its tier's foliage weather takes the
    /// frame's and bare otherwise ([`SurfaceWeather::for_foliage`]), so the weathers it doesn't tell apart share one
    /// pipeline.
    fn surface_weather(&self, shading: Shading, weather: SurfaceWeather) -> SurfaceWeather {
        match shading {
            Shading::Foliage => weather.for_foliage(self.foliage.weather, self.cover.cover),
            _ => weather,
        }
    }

    /// Whether foliage's surfaces draw weathered in the frame's weather (M6 G4,
    /// `foliage::override_constant::WEATHER`).
    fn foliage_weathered(&self) -> bool {
        self.foliage.weather.takes(self.cover.cover, self.weather.wet, self.weather.covered)
    }

    /// The precision `program`, a mesh program, is built at (M6 P7): the anime character's in half where these
    /// say so, every other in full.
    fn precision(&self, program: Program) -> Precision {
        Precision::of(self.half_character && program == Program::AnimeCharacter)
    }

    /// The target a debug view's copies are built for: single-sampled, so they draw at the
    /// scene's size whatever the main pass's sample count (alpha-tested foliage then cuts out by
    /// its alpha test, as without MSAA), into the replay's own color target.
    fn replayed(&self, replay: &ReplayTarget) -> Self {
        Self {
            sample_count: 1,
            isolate_triangles: false,
            color_format: replay.replay.color_format(),
            replay: Some(replay.clone()),
            ..self.clone()
        }
    }
}

/// Terrain's pipelines (M6 W13a, the [`terrain`](crate::terrain) module): the main pass's shading and the
/// scene prepass's depth, normals and velocity, from `Program::Terrain`, on this renderer's targets and
/// constants, group 2 terrain's own. Built only for a zone with terrain. Each is a pair (M6 W13b): the plain
/// pipeline, then its alpha-tested variant, which only the quarters over a hole draw through, discarding where
/// the field's hole bit is set (`TerrainFrame`'s two lists).
#[derive(Clone, Debug)]
pub(crate) struct TerrainPipelines {
    /// The main pass's, bare of the weather.
    pub main: TerrainMain,
    pub prepass: [wgpu::RenderPipeline; 2],
    /// The shadow cascades' caster, where shadows are on: `None` without.
    pub caster: Option<[wgpu::RenderPipeline; 2]>,
    /// The main pass's covered pipelines (M6 V5), which a frame with the weather's cover draws through: built once
    /// a frame is covered, or a load declared a cover. `None` until then. Built as [`Self::main`] is, with
    /// `cover_surfaces::COVER_CONSTANT` on (and `GLINTS_CONSTANT` where the tier glints).
    pub covered: Option<TerrainMain>,
}

/// Terrain's main pass for one weather: its shading, and on a renderer listing lights by object (M6 W13d,
/// `RenderSettings::terrain_object_lights`) the same built with the quarters' walk of their light lists
/// (`terrain::override_constant::OBJECT_LIGHTS`), which only a frame with a drawn quarter its lights reach draws
/// through. A frame that lights no ground so draws through the shader as it was without the walk: Metal moves
/// pixels by a code value or two around code even an untaken branch holds.
#[derive(Clone, Debug)]
pub(crate) struct TerrainMain {
    pub bare: TerrainShading,
    pub lit: Option<TerrainShading>,
}

/// One set of terrain's main-pass pipelines: the pair, and its `Equal` twin (M6 F5) on a renderer whose main pass
/// may take the scene prepass's depth, the same shading testing `Equal` against that depth with the stencil's tie
/// bit and writing none.
#[derive(Clone, Debug)]
pub(crate) struct TerrainShading {
    pub main: [wgpu::RenderPipeline; 2],
    pub twin: Option<[wgpu::RenderPipeline; 2]>,
}

impl TerrainShading {
    /// How many it holds.
    fn count(&self) -> u32 {
        2 * (1 + u32::from(self.twin.is_some()))
    }
}

impl TerrainMain {
    /// How many it holds.
    fn count(&self) -> u32 {
        self.bare.count() + self.lit.as_ref().map_or(0, TerrainShading::count)
    }
}

/// A terrain pipeline layout over terrain's `group` (its group 2) and the view's group, on the world's frame group
/// with `frame`, else leaving group 0 out, as every caster's does.
fn terrain_layout(
    device: &wgpu::Device,
    layouts: &Layouts,
    group: &wgpu::BindGroupLayout,
    label: &str,
    frame: bool,
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[
            frame.then(|| layouts.frame(FrameGroup::World)),
            Some(&layouts.view),
            Some(group),
        ],
        immediate_size: 0,
    })
}

impl TerrainPipelines {
    /// How many it holds.
    pub(crate) fn count(&self) -> u32 {
        let covered = self.covered.as_ref().map_or(0, TerrainMain::count);
        2 * (1 + u32::from(self.caster.is_some())) + self.main.count() + covered
    }

    /// The main pass's pipelines for a frame `covered` or not, with a drawn quarter whose list holds a light or
    /// not (`lit`, M6 W13d), `Equal` against the prepass's depth with `equal` (M6 F5): the covered ones on a
    /// covered frame, which has them ([`Self::covered`]), and the walk's on a lit frame, where they're built
    /// ([`TerrainMain::lit`]).
    pub(crate) fn drawn(&self, covered: bool, lit: bool, equal: bool) -> &[wgpu::RenderPipeline; 2] {
        let main = self.covered.as_ref().filter(|_| covered).unwrap_or(&self.main);
        let shading = main.lit.as_ref().filter(|_| lit).unwrap_or(&main.bare);
        match &shading.twin {
            Some(twin) if equal => twin,
            _ => &shading.main,
        }
    }
}

impl Pipelines {
    /// Terrain's pipelines ([`TerrainPipelines`]) from `module`, with `group` its group 2: the main pass's on the
    /// world's frame group with the receivers' shadow constants and the ambient ones (but the reflection probes',
    /// which it doesn't read), writing its own depth (`MainDepth::Own`); the scene prepass's on the same frame group,
    /// which it doesn't read but binds: the scene prepass's surfaces and outlines bind a group 0, and a layout
    /// leaving it out after theirs would draw on their root arguments on D3D12 (docs/conventions.md, "A pipeline
    /// layout that leaves a group out").
    /// Both cull back faces: the ground is seen from above. With `casts` (shadows on), the cascades' caster too, on
    /// the shadow views' group with the casters' bias, two-sided as every caster is, writing the maps' depth; and
    /// on a renderer whose main pass may test `Equal`, the main pass's twin. `ambient` is the mesh pipelines'
    /// ambient constants they're built with ([`Self::ambient_constants`], or a warm-up's expected ones), and
    /// `fog_volumes` their fog volumes' (M6 V2, [`Self::fog_volume_constants`] or a warm-up's), which the main
    /// pass and its twin take, since the ground ends in the fog as every surface does; `look` the tier's terrain
    /// settings, whose look constants the main pass takes (M6 W13b). Each comes with its alpha-tested variant: the
    /// main pass's and its twin's with `TERRAIN_HOLES` on, the prepass's and the caster's through their `_holes`
    /// entries, the caster's with a fragment stage for the test. With `covered`, the main pass's and its twin's
    /// covered pipelines too (M6 V5, [`TerrainPipelines::covered`]).
    pub(crate) fn terrain(
        &self,
        device: &wgpu::Device,
        layouts: &Layouts,
        (group, module): (&wgpu::BindGroupLayout, &wgpu::ShaderModule),
        (ambient, fog_volumes): (Overrides<'_>, Overrides<'_>),
        (casts, covered): (bool, bool),
        look: &crate::terrain::TerrainSettings,
    ) -> TerrainPipelines {
        let target = &self.target;
        let main_layout = terrain_layout(device, layouts, group, "terrain", true);
        let prepass_layout = terrain_layout(device, layouts, group, "terrain prepass", true);
        // As every caster's: the shadow passes leave group 0 out of all of theirs.
        let caster_layout = terrain_layout(device, layouts, group, "terrain caster", false);
        let constants = self.terrain_constants(ambient, fog_volumes, look);
        let prepass_constants = [target.velocity_constant()];
        let instances = [Some(crate::terrain::INSTANCE_LAYOUT)];
        let prepass_targets = target.scene_prepass_targets(None);
        let caster = |label, entry: &str, holes: bool| {
            tracing::debug!(target: LOG_TARGET, pipeline = label, "building a terrain pipeline");
            target.builds.render(
                device,
                PipelineFamily::Terrain,
                &wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&caster_layout),
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: Some(&format!("vs_{entry}")),
                        compilation_options: Default::default(),
                        buffers: &instances,
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Greater),
                        stencil: Default::default(),
                        bias: crate::shadows::CASTER_BIAS,
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: holes.then(|| wgpu::FragmentState {
                        module,
                        entry_point: Some("fs_terrain_caster_holes"),
                        compilation_options: Default::default(),
                        targets: &[],
                    }),
                    multiview_mask: None,
                    cache: target.builds.cache(),
                },
            )
        };
        let caster = casts.then(|| {
            [
                caster("terrain caster", "terrain_caster", false),
                caster("terrain caster holes", "terrain_caster_holes", true),
            ]
        });
        let prepass = |label, entry| {
            let targets = (1, &prepass_targets[..]);
            self.terrain_pipeline(
                device,
                (&prepass_layout, module),
                (label, entry),
                &prepass_constants,
                targets,
                false,
            )
        };
        let covered = covered.then(|| self.covered_main(device, (&main_layout, module), &constants));
        TerrainPipelines {
            caster,
            covered,
            main: self.terrain_main(device, (&main_layout, module), &constants, "terrain"),
            prepass: [
                prepass("terrain prepass", "terrain_prepass"),
                prepass("terrain prepass holes", "terrain_prepass_holes"),
            ],
        }
    }

    /// The main pass's covered terrain pipelines alone (M6 V5, [`TerrainPipelines::covered`]), as
    /// [`Self::terrain`] builds them from the same arguments: what a covered frame adds to pipelines built bare,
    /// the rest kept.
    pub(crate) fn terrain_covered(
        &self,
        device: &wgpu::Device,
        layouts: &Layouts,
        (group, module): (&wgpu::BindGroupLayout, &wgpu::ShaderModule),
        (ambient, fog_volumes): (Overrides<'_>, Overrides<'_>),
        look: &crate::terrain::TerrainSettings,
    ) -> TerrainMain {
        let main_layout = terrain_layout(device, layouts, group, "terrain", true);
        let constants = self.terrain_constants(ambient, fog_volumes, look);
        self.covered_main(device, (&main_layout, module), &constants)
    }

    /// The main pass's covered pipelines from its bare `constants`.
    fn covered_main(
        &self,
        device: &wgpu::Device,
        (layout, module): (&wgpu::PipelineLayout, &wgpu::ShaderModule),
        constants: &[(&'static str, f64)],
    ) -> TerrainMain {
        self.terrain_main(device, (layout, module), &self.covered_terrain(constants), "terrain covered")
    }

    /// The main pass's pipelines from `constants` ([`TerrainMain`]): its shading, and on a renderer listing lights
    /// by object (M6 W13d) the same with the quarters' walk on, each labelled from `label`.
    fn terrain_main(
        &self,
        device: &wgpu::Device,
        (layout, module): (&wgpu::PipelineLayout, &wgpu::ShaderModule),
        constants: &[(&'static str, f64)],
        label: &str,
    ) -> TerrainMain {
        let lit = self.target.terrain_object_lights.then(|| {
            let mut lit = constants.to_vec();
            lit.push((crate::terrain::override_constant::OBJECT_LIGHTS, 1.0));
            self.terrain_shading(device, (layout, module), &lit, &format!("{label} lit"))
        });
        TerrainMain { bare: self.terrain_shading(device, (layout, module), constants, label), lit }
    }

    /// One set of the main pass's pipelines from `constants` ([`TerrainShading`]): the pair, plain and with
    /// `TERRAIN_HOLES` on, and their `Equal` twin where the main pass may test it, each labelled from `label`.
    fn terrain_shading(
        &self,
        device: &wgpu::Device,
        (layout, module): (&wgpu::PipelineLayout, &wgpu::ShaderModule),
        constants: &[(&'static str, f64)],
        label: &str,
    ) -> TerrainShading {
        let mut holes_constants = constants.to_vec();
        holes_constants.push((crate::terrain::override_constant::HOLES, 1.0));
        let color = self.terrain_color();
        let main = (self.target.sample_count, &color[..]);
        let pair = |label: &str, equal| {
            let holes = format!("{label} holes");
            [
                self.terrain_pipeline(device, (layout, module), (label, "terrain"), constants, main, equal),
                self.terrain_pipeline(
                    device,
                    (layout, module),
                    (&holes, "terrain"),
                    &holes_constants,
                    main,
                    equal,
                ),
            ]
        };
        TerrainShading {
            main: pair(label, false),
            twin: self.target.equal_depth.then(|| pair(&format!("{label} equal"), true)),
        }
    }

    /// The main pass's colour target, which terrain writes unblended.
    fn terrain_color(&self) -> [Option<wgpu::ColorTargetState>; 1] {
        [Some(wgpu::ColorTargetState {
            format: self.target.color_format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })]
    }

    /// One of terrain's main-pass or prepass pipelines: `entry`'s stages from `module` with `constants`, back
    /// faces culled, drawn at `samples` into `targets`; testing `Greater` and writing depth, or with `equal` an
    /// `Equal` twin, which keeps ties by the stencil's tie bit and writes no depth (M6 F5).
    fn terrain_pipeline(
        &self,
        device: &wgpu::Device,
        (layout, module): (&wgpu::PipelineLayout, &wgpu::ShaderModule),
        (label, entry): (&str, &str),
        constants: &[(&str, f64)],
        (samples, targets): (u32, &[Option<wgpu::ColorTargetState>]),
        equal: bool,
    ) -> wgpu::RenderPipeline {
        let target = &self.target;
        // Terrain takes its slope and texture gradients from the drawn face even with MSAA.
        let fragment = if entry == "terrain" && target.isolate_triangles { "opaque" } else { entry };
        let compilation_options = wgpu::PipelineCompilationOptions { constants, ..Default::default() };
        tracing::debug!(target: LOG_TARGET, pipeline = label, samples, "building a terrain pipeline");
        let (depth_write, compare, stencil) = if equal {
            (false, wgpu::CompareFunction::Equal, tie_stencil())
        } else {
            (true, wgpu::CompareFunction::Greater, wgpu::StencilState::default())
        };
        target.builds.render(
            device,
            PipelineFamily::Terrain,
            &wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(&format!("vs_{entry}")),
                    compilation_options: compilation_options.clone(),
                    buffers: &[Some(crate::terrain::INSTANCE_LAYOUT)],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: target.depth_format(),
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(compare),
                    stencil,
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(&format!("fs_{fragment}")),
                    compilation_options,
                    targets,
                }),
                multiview_mask: None,
                cache: target.builds.cache(),
            },
        )
    }

    /// The ice's pipelines (M6 V6, the [`ice_surfaces`](crate::ice_surfaces) module): a frozen body's water mesh
    /// (`water::VERTEX_BYTES` a vertex) through the environment's `vs_ice` and `fs_environment` built with `ice`'s
    /// constants, on the environment family's layout, in the main pass; where the main pass may take the scene
    /// prepass's depth (M5 D10), its `Equal` twin (`vs_ice_equal`), as terrain's (M6 F5); and with `prepass`, its
    /// draw in the scene prepass (`vs_ice_prepass`, on the world's frame group and the view alone: depth, normal,
    /// velocity and mask). The main pass's is opaque, culling nothing (a sheet seen from below shades its dark
    /// underside), testing `Greater` and writing depth; the twin tests `Equal` with the tie bit and writes none. Both
    /// take the environment's surfaces' constants: the tier's specular model, `ambient` (GTAO too, which reads the
    /// ice's depth from its prepass draw), the shadows', `fog_volumes`, and the cover's glints where the tier glints.
    /// From `module`, the environment program's, else the one the surfaces are built from.
    pub(crate) fn ice(
        &self,
        device: &wgpu::Device,
        layouts: &Layouts,
        module: Option<&wgpu::ShaderModule>,
        (ambient, fog_volumes): (Overrides<'_>, Overrides<'_>),
        (ice, prepass): (crate::ice_surfaces::IceSurfaceSettings, bool),
    ) -> crate::ice_surfaces::IcePipelines {
        let target = &self.target;
        let module = module.unwrap_or(&self.modules.environment);
        let mut constants: Vec<(&'static str, f64)> = target.shadows.iter().flatten().copied().collect();
        constants.extend(fog_volumes.iter().copied());
        constants.push((environment::SPECULAR_CONSTANT, target.environment.specular.constant()));
        constants.extend(ambient.iter().copied());
        if target.cover.glints {
            constants.push((crate::cover_surfaces::GLINTS_CONSTANT, 1.0));
        }
        constants.extend(ice.constants());
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: crate::water::VERTEX_BYTES,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        })];
        let build = |name, equal: bool| {
            target.build_in(
                device,
                &target.family_layouts[Shading::Environment.scene_group()],
                PassDesc {
                    name,
                    fragment: Some("fs_environment"),
                    module,
                    vertex_buffers: &buffers,
                    cull: None,
                    depth_write: !equal,
                    depth_compare: if equal {
                        wgpu::CompareFunction::Equal
                    } else {
                        wgpu::CompareFunction::Greater
                    },
                    shader_depth: false,
                    blend: None,
                    constants: &constants,
                    debug: None,
                },
                PipelineFamily::Ice,
            )
        };
        let main = build("ice", false);
        let twin = target.equal_depth.then(|| build("ice equal", true));
        let prepass = prepass.then(|| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("ice prepass"),
                bind_group_layouts: &[Some(layouts.frame(FrameGroup::World)), Some(&layouts.view)],
                immediate_size: 0,
            });
            let attributes = wgpu::vertex_attr_array![0 => Float32x3];
            let buffers = [Some(wgpu::VertexBufferLayout {
                array_stride: crate::water::VERTEX_BYTES,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })];
            let constants = [target.velocity_constant()];
            let compilation_options =
                wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
            tracing::debug!(target: LOG_TARGET, pipeline = "ice prepass", "building the ice's prepass pipeline");
            target.builds.render(
                device,
                PipelineFamily::Ice,
                &wgpu::RenderPipelineDescriptor {
                    label: Some("ice prepass"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: Some("vs_ice_prepass"),
                        compilation_options: compilation_options.clone(),
                        buffers: &buffers,
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: target.depth_format(),
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Greater),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module,
                        entry_point: Some("fs_ice_prepass"),
                        compilation_options,
                        targets: &target.scene_prepass_targets(None),
                    }),
                    multiview_mask: None,
                    cache: target.builds.cache(),
                },
            )
        });
        crate::ice_surfaces::IcePipelines { main, twin, prepass }
    }

    /// `constants` with the weather's cover on (M6 V5), its glints where the tier glints, its trenches where the
    /// tier presses snow (M6 V8b) and its lattice window where the tier reads one (M6 V5e).
    fn covered_terrain(&self, constants: &[(&'static str, f64)]) -> Vec<(&'static str, f64)> {
        let mut covered = constants.to_vec();
        self.target.cover.covered(&mut covered);
        covered
    }

    /// The main pass's terrain constants: the receivers' shadows, `ambient` but the reflection probes' (which
    /// terrain doesn't read) and the tier's `look`.
    fn terrain_constants(
        &self,
        ambient: Overrides<'_>,
        fog_volumes: Overrides<'_>,
        look: &crate::terrain::TerrainSettings,
    ) -> Vec<(&'static str, f64)> {
        let probes = ambient::override_constant::REFLECTION_PROBES;
        let mut constants: Vec<(&str, f64)> = self.target.shadows.iter().flatten().copied().collect();
        constants.extend(ambient.iter().copied().filter(|&(name, _)| name != probes));
        constants.extend(fog_volumes.iter().copied());
        constants.extend(look.constants());
        constants
    }

    /// Terrain's copies for a debug view's `replay` (M6 W13b), its plain and alpha-tested variant: the main
    /// pass's vertex stage, layout and constants, single-sampled, with the replay's depth, stencil and color
    /// state (`Replay`), through `fs_terrain_debug`, which keeps the fragments the main pass keeps (cutting the
    /// holes) and writes the material views' values, kept only by [`Replay::Values`]'s copies. Built for the
    /// depth-writing replays ([`Replay::Depth`], [`Replay::Hide`], [`Replay::Count`], [`Replay::Tag`],
    /// [`Replay::Values`]) and for [`Replay::Edges`] (M6 W13c), whose copies draw line lists of the quarters'
    /// edges (`TerrainDraw::draw_edges`): terrain counts in the overdraw view as an opaque surface, so never
    /// through [`Replay::Invocations`].
    pub(crate) fn terrain_replay(
        &self,
        device: &wgpu::Device,
        layouts: &Layouts,
        (group, module): (&wgpu::BindGroupLayout, &wgpu::ShaderModule),
        (ambient, fog_volumes): (Overrides<'_>, Overrides<'_>),
        look: &crate::terrain::TerrainSettings,
        replay: &ReplayTarget,
    ) -> [wgpu::RenderPipeline; 2] {
        debug_assert!(replay.replay != Replay::Invocations, "{:?}", replay.replay);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain replay"),
            bind_group_layouts: &[Some(layouts.frame(FrameGroup::World)), Some(&layouts.view), Some(group)],
            immediate_size: 0,
        });
        let constants = self.terrain_constants(ambient, fog_volumes, look);
        let mut holes_constants = constants.clone();
        holes_constants.push((crate::terrain::override_constant::HOLES, 1.0));
        let instances = [Some(crate::terrain::INSTANCE_LAYOUT)];
        let values = replay.replay == Replay::Values;
        let writes = if values { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() };
        let fragment =
            if values && self.target.isolate_triangles { "fs_opaque_debug" } else { "fs_terrain_debug" };
        let color = [Some(wgpu::ColorTargetState {
            format: replay.replay.color_format(),
            blend: None,
            write_mask: writes,
        })];
        let depth_stencil = replay.replay.depth_stencil_of(
            replay.depth_format,
            (wgpu::CompareFunction::Greater, true),
            false,
        );
        // The wireframe's edges (M6 W13c) as line lists, which no cull mode is for.
        let (topology, cull_mode) = if replay.replay == Replay::Edges {
            (wgpu::PrimitiveTopology::LineList, None)
        } else {
            (wgpu::PrimitiveTopology::TriangleList, Some(wgpu::Face::Back))
        };
        let build = |label, constants: &[(&str, f64)]| {
            let compilation_options = wgpu::PipelineCompilationOptions { constants, ..Default::default() };
            tracing::debug!(target: LOG_TARGET, pipeline = label, replay = ?replay.replay, "building a terrain replay");
            self.target.builds.render(
                device,
                PipelineFamily::Debug,
                &wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: Some("vs_terrain"),
                        compilation_options: compilation_options.clone(),
                        buffers: &instances,
                    },
                    primitive: wgpu::PrimitiveState {
                        topology,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode,
                        ..Default::default()
                    },
                    depth_stencil: Some(depth_stencil.clone()),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module,
                        entry_point: Some(fragment),
                        compilation_options,
                        targets: &color,
                    }),
                    multiview_mask: None,
                    cache: self.target.builds.cache(),
                },
            )
        };
        [build("terrain replay", &constants), build("terrain replay holes", &holes_constants)]
    }

    /// The environment and foliage shaders' ambient constants, which terrain's take too.
    pub(crate) fn ambient_constants(&self) -> &[(&'static str, f64)] {
        &self.target.ambient
    }

    /// Whether the scene prepass has a velocity target.
    pub(crate) fn writes_velocity(&self) -> bool {
        self.target.velocity
    }

    /// Whether the main pass may load the scene prepass's depth (M5 D10): its surfaces that share it,
    /// and their hulls, have their `Equal` twins, which keep ties by the stencil (M6 F5).
    pub(crate) fn equal_depth(&self) -> bool {
        self.target.equal_depth
    }

    /// The format of the scene prepass's depth and the main passes' ([`scene_depth_format`]).
    pub(crate) fn depth_format(&self) -> wgpu::TextureFormat {
        self.target.depth_format()
    }

    /// Whether the anime character's surfaces are built in half precision (M6 P7).
    pub(crate) fn half_character(&self) -> bool {
        self.target.half_character
    }

    /// Whether the scene prepass draws the characters' depth and IDs (M6 F4): its targets end with the
    /// character prepass's IDs and depth packed in one colour, its group 0 is [`FrameGroup::Prepass`],
    /// and on a frame it runs on the listed characters draw in it once, first, rather than in a
    /// character prepass of their own.
    pub(crate) fn shares_characters(&self) -> bool {
        self.target.shares_characters
    }

    /// The pass that writes the characters' depth from the colour the scene prepass's character section
    /// wrote (M6 F4), where it draws.
    pub(crate) fn character_depth(&self) -> Option<&wgpu::RenderPipeline> {
        self.character_depth.as_ref()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the device's targets and the tier's shader settings, each read once"
    )]
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        color_format: wgpu::TextureFormat,
        sample_count: u32,
        (environment, cover, press): (EnvironmentSettings, CoverSurfaceSettings, SnowPressSettings),
        (foliage, wind): (FoliageSettings, WindSettings),
        builds: &PipelineBuilds,
        sources: &ShaderSources,
        (shadows, clouds): (Option<shadow::ReceiverConstants>, bool),
        (card_depth_fade, velocity, scene_prepass, equal_depth, shares_characters, screen_reflections): (
            bool,
            bool,
            bool,
            bool,
            bool,
            bool,
        ),
        ambient: Vec<(&'static str, f64)>,
        character_switches: &CharacterSwitches,
        (half_character, terrain_object_lights): (bool, bool),
    ) -> Self {
        let characters = layouts.frame(FrameGroup::Characters);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(characters), Some(&layouts.view), Some(&layouts.scene[0])],
            immediate_size: 0,
        });
        let character_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("character prepass"),
            bind_group_layouts: &[None, Some(&layouts.view), Some(&layouts.scene[0])],
            immediate_size: 0,
        });
        let masked_character_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("character prepass masked"),
            bind_group_layouts: &[
                None,
                Some(&layouts.view),
                Some(&layouts.scene[0]),
                Some(&layouts.materials[MaterialFamily::AnimeCharacter.index()]),
            ],
            immediate_size: 0,
        });
        let prepass = layouts.frame(FrameGroup::Prepass);
        let prepass_layouts = [
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("scene prepass shared"),
                bind_group_layouts: &[Some(prepass), Some(&layouts.view), Some(&layouts.scene[0])],
                immediate_size: 0,
            }),
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("scene prepass shared masked"),
                bind_group_layouts: &[
                    Some(prepass),
                    Some(&layouts.view),
                    Some(&layouts.scene[0]),
                    Some(&layouts.materials[MaterialFamily::AnimeCharacter.index()]),
                ],
                immediate_size: 0,
            }),
        ];
        let character_depth_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("character depth"),
            bind_group_layouts: &[Some(&layouts.character_depth)],
            immediate_size: 0,
        });
        let family_layouts = std::array::from_fn(|group| {
            let family = MESH_FAMILIES[group];
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(family.name()),
                bind_group_layouts: &[
                    Some(layouts.frame(FrameGroup::of(family))),
                    Some(&layouts.view),
                    Some(&layouts.scene[group]),
                    Some(&layouts.materials[family.index()]),
                ],
                immediate_size: 0,
            })
        });
        let foliage_group = Shading::Foliage.scene_group();
        let foliage_caster_layout = shadows.is_some().then(|| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("foliage shadow caster"),
                bind_group_layouts: &[
                    None,
                    Some(&layouts.view),
                    Some(&layouts.scene[foliage_group]),
                    Some(&layouts.materials[MaterialFamily::Foliage.index()]),
                ],
                immediate_size: 0,
            })
        });
        let target = PipelineTarget {
            layout,
            character_layout,
            masked_character_layout,
            prepass_layouts,
            character_depth_layout,
            shares_characters,
            family_layouts,
            isolate_triangles: device.features().contains(wgpu::Features::SHADER_BARYCENTRICS),
            color_format,
            sample_count,
            environment,
            foliage,
            wind,
            foliage_caster_layout,
            builds: builds.clone(),
            shadows,
            clouds,
            card_depth_fade,
            velocity,
            ambient,
            equal_depth,
            weather: SurfaceWeather::default(),
            cover: CoverConstants::of(&cover, &press),
            screen_reflections,
            character_switches: character_switches.constants(),
            fog_volumes: Vec::new(),
            half_character,
            trail: TrailRead::Off,
            grass_edge: false,
            terrain_object_lights,
            replay: None,
        };
        let programs = [
            Program::AnimeCharacter,
            Program::Environment,
            Program::FogCard,
            Program::Outline,
            Program::Prepass,
            Program::Foliage,
        ];
        let precision = |program| Precision::of(half_character && program == Program::AnimeCharacter);
        let builds = programs
            .map(|program| move || shaders::module_at(device, program, sources, precision(program)))
            .to_vec();
        let mut built = BuildOn::Jobs.run(builds).into_iter();
        let mut next = move || built.next().expect("one for each program");
        let modules = MeshModules {
            character: next(),
            environment: next(),
            fog_card: next(),
            outline: next(),
            prepass: next(),
            foliage: next(),
        };
        let other_weather = OtherWeather::default();
        let character_depth =
            target.shares_characters.then(|| build_character_depth(device, &target, &modules));
        let mut pipelines = Self {
            mesh: [None, None],
            target,
            modules,
            generation: 0,
            field_generation: 0,
            scene_prepass,
            solid_fades: false,
            other_weather,
            character_depth,
        };
        // The rest of what every renderer starts with takes constants a load decides: it waits for them
        // ([`Self::owes_start`]).
        let format = PositionFormat::Unorm16;
        let mut pieces = pipelines.format_pieces();
        pieces.retain(|piece| !piece.takes_look());
        pipelines.build_format(device, format, &pieces, BuildOn::Jobs);
        pipelines
    }

    /// Whether the opaque anime character's main-pass pipelines, which every renderer starts with, are still to be
    /// built (M6 Z1c): they take constants a load decides (its fog volumes', the water's fog, the storm deck's
    /// shadow), so a renderer's making leaves them to its first warm-up, or to the first upload or frame without
    /// one ([`Self::prepare_format`] builds them), rather than build them twice.
    pub(crate) fn owes_start(&self) -> bool {
        self.mesh(PositionFormat::Unorm16).is_none_or(|mesh| mesh.surface(SurfaceVariant::OPAQUE).is_none())
    }

    /// [`Self::rebuilt`] as a step a worker runs (`shader_builds`), from a clone of these.
    pub(crate) fn rebuild(&self, device: &wgpu::Device, changed: &[Program]) -> Step<(Self, u32)> {
        let (pipelines, device, changed) = (self.clone(), device.clone(), changed.to_vec());
        Box::new(move |sources, cancel| pipelines.rebuilt(&device, sources, &changed, cancel))
    }

    /// A warm-up's step (`warm_up`): a clone of these, with what `warm` asks for built on the warm-up's threads
    /// where `on` says, in one batch, the longest first ([`Self::warm_at_once`]), for the frame to take in whole if
    /// these are as they were ([`Self::fingerprint`]). `None` when it would build nothing.
    pub(crate) fn warm(&self, device: &wgpu::Device, warm: MeshWarm, on: BuildOn) -> Option<Step<Self>> {
        if !self.lacks(&warm) {
            return None;
        }
        let (mut pipelines, device) = (self.clone(), device.clone());
        Some(Box::new(move |_, cancel| {
            if cancel.is_set() {
                return pipelines;
            }
            pipelines.warm_at_once(&device, warm, on, cancel);
            pipelines
        }))
    }

    /// [`Self::warm`]'s step, on these. It takes the warm-up's constants and the weathers it keeps first, then plans
    /// every pipeline that the prepares and keeps one after another would build, each once: what takes a changed
    /// constant again; what every renderer starts with, where this is its first (M6 Z1c); each new format's own;
    /// what the keys draw through; a fading character's; the scene prepass's; and the kept weathers' twins of every
    /// weathered surface built or planned. It builds them all in one batch where `on` says, heaviest first (M6 Z1d:
    /// a batch for each of those, one after another, left most of the warm-up pool idle). Each build checks `cancel`
    /// before it starts; once it is set nothing is kept, as what the step returns is thrown away.
    fn warm_at_once(&mut self, device: &wgpu::Device, warm: MeshWarm, on: BuildOn, cancel: &Cancel) {
        // Every constant at once, so a pipeline that takes several is built once, with them all.
        let look = self.adopt_look_constants(warm.ambient, warm.fog_volumes, warm.clouds);
        let trailed = warm.trail.is_some_and(|read| self.adopt_trail(read));
        self.other_weather.kept.wet |= warm.wet_surfaces;
        self.other_weather.kept.covered |= warm.cover_surfaces;
        let newly_read = warm.scene_prepass && !std::mem::replace(&mut self.scene_prepass, true);
        let near_drawn = self.solid_fades;
        self.solid_fades |= warm.solid_fades;
        let casters = self.target.foliage_caster_layout.is_some();
        let settings = (casters, self.scene_prepass, self.target.equal_depth, self.target.shares_characters);
        let rebuilds =
            |piece: &Piece| look.is_some_and(|look| look.takes(*piece)) || (trailed && piece.takes_trail());
        let mut rebuilt: [Vec<Piece>; 2] = Default::default();
        let mut planned: [Vec<Piece>; 2] = Default::default();
        for format in PositionFormat::ALL {
            let slot = format_index(format);
            let mesh = self.mesh[slot].as_ref();
            let pieces = &mut planned[slot];
            if let Some(mesh) = mesh {
                rebuilt[slot] = mesh.built_pieces().into_iter().filter(rebuilds).collect();
                // What draws so far draw into the scene prepass, once it is read ([`Self::keep_scene_prepass`]).
                if newly_read {
                    pieces.extend(self.target.plain_scene_prepasses());
                    for variant in
                        SurfaceVariant::ALL.into_iter().filter(|&variant| mesh.has(Piece::Surface(variant)))
                    {
                        mesh.missing_scene_prepass(variant, self.target.shares_characters, pieces);
                    }
                    if let Some(near) = near_draw(&|piece| mesh.has(piece)).filter(|_| near_drawn) {
                        mesh.missing(near, settings, pieces);
                    }
                }
            }
            let keyed = warm.keys.iter().any(|key| key.format == format);
            // What every renderer starts with, where this is its first (M6 Z1c), and a new format's own
            // ([`Self::prepare_format`]).
            if format == PositionFormat::Unorm16 || keyed {
                match mesh {
                    None => pieces.extend(self.format_pieces()),
                    Some(mesh) if !mesh.has(Piece::Surface(SurfaceVariant::OPAQUE)) => {
                        let draw =
                            Drawn { variant: SurfaceVariant::OPAQUE, surface: true, through_hair: false };
                        mesh.missing(draw, settings, pieces);
                    }
                    Some(_) => {}
                }
            }
            let has = |piece| mesh.is_some_and(|mesh| mesh.has(piece));
            for draw in warm.keys.iter().filter(|key| key.format == format).copied().filter_map(Drawn::of_key)
            {
                missing_pieces(&has, draw, settings, pieces);
            }
        }
        // A fading character's, for every opaque anime character surface built or planned ([`Self::prepare_fades`]).
        // And those of what nears the eye, for every opaque environment surface ([`Self::prepare_solid_fades`]), whichever
        // load declared it: a zone's own names only what its meshes draw through.
        if warm.fades || self.solid_fades {
            for format in PositionFormat::ALL {
                let slot = format_index(format);
                let mesh = self.mesh[slot].as_ref();
                if mesh.is_none() && planned[slot].is_empty() {
                    continue;
                }
                let so_far = planned[slot].clone();
                let has = |piece| mesh.is_some_and(|mesh| mesh.has(piece)) || so_far.contains(&piece);
                let fades = if warm.fades { fade_draws(&has) } else { Vec::new() };
                let near = near_draw(&has).filter(|_| self.solid_fades);
                for draw in fades.into_iter().chain(near) {
                    missing_pieces(&has, draw, settings, &mut planned[slot]);
                }
            }
        }
        let twins = self.twins_wanted(&|format, piece| {
            let slot = format_index(format);
            self.mesh[slot].as_ref().is_some_and(|mesh| mesh.has(piece)) || planned[slot].contains(&piece)
        });
        let mut builds: Vec<WarmBuild> = PositionFormat::ALL
            .into_iter()
            .flat_map(|format| {
                let slot = format_index(format);
                rebuilt[slot].iter().chain(&planned[slot]).map(move |&piece| WarmBuild::Piece(format, piece))
            })
            .collect();
        builds.extend(twins.into_iter().map(WarmBuild::Twin));
        // The longest first, so none starts after the rest are done.
        builds.sort_by_key(|build| build.weight());
        let targets = SurfaceWeather::ALL.map(|weather| PipelineTarget { weather, ..self.target.clone() });
        let (target, targets, modules) = (&self.target, &targets, &self.modules);
        let jobs = builds.iter().map(|&build| {
            move || match build {
                WarmBuild::Piece(format, piece) => piece.build(device, target, modules, format),
                WarmBuild::Twin((weather, format, variant, depth)) => {
                    let target = &targets[weather.index()];
                    BuiltPiece::One(build_surface(device, target, modules, format, variant, depth))
                }
            }
        });
        // Behind the warm-up's other steps (M6 Z1d): their batches, some one after another, never wait for it.
        let Some(built) = mesh_batch(on, jobs, cancel) else { return };
        // A new format begins with its character prepass's two.
        let mut starts: [[Option<wgpu::RenderPipeline>; 2]; 2] = Default::default();
        let mut rest = Vec::with_capacity(built.len());
        for (build, built) in builds.into_iter().zip(built) {
            match build {
                WarmBuild::Piece(format, Piece::CharacterPrepass { hair }) => {
                    starts[format_index(format)][usize::from(hair)] = Some(built.pipeline());
                }
                WarmBuild::Piece(format, piece) => rest.push((format, piece, built)),
                WarmBuild::Twin((weather, format, variant, depth)) => {
                    self.other_weather.twins.push((weather, format, variant, depth, built.pipeline()));
                }
            }
        }
        for (slot, [character, hair]) in starts.into_iter().enumerate() {
            if let (Some(character), Some(hair)) = (character, hair) {
                self.mesh[slot] = Some(MeshPipelines::begun(character, hair));
            }
        }
        for (format, piece, built) in rest {
            self.mesh[format_index(format)].as_mut().expect("begun above or before").store(piece, built);
        }
    }

    /// Whether [`Self::warm`] would build anything.
    fn lacks(&self, warm: &MeshWarm) -> bool {
        if warm.ambient.as_ref().is_some_and(|constants| *constants != self.target.ambient)
            || warm.fog_volumes.as_ref().is_some_and(|constants| *constants != self.target.fog_volumes)
            || warm.trail.is_some_and(|read| read != self.target.trail)
            || (warm.scene_prepass && !self.scene_prepass)
            || (warm.wet_surfaces && !self.other_weather.kept.wet)
            || (warm.cover_surfaces && !self.other_weather.kept.covered)
            || (warm.clouds && self.lacks_clouds())
            || self.owes_start()
        {
            return true;
        }
        let casters = self.target.foliage_caster_layout.is_some();
        let mut pieces = Vec::new();
        for format in PositionFormat::ALL {
            let keys = warm.keys.iter().filter(|key| key.format == format);
            let Some(mesh) = self.mesh(format) else {
                if keys.count() > 0 {
                    return true;
                }
                continue;
            };
            let mut draws: Vec<Drawn> = keys.copied().filter_map(Drawn::of_key).collect();
            if warm.fades {
                draws.extend(fade_draws(&|piece| mesh.has(piece)));
            }
            if warm.solid_fades {
                draws.extend(near_draw(&|piece| mesh.has(piece)));
            }
            for draw in draws {
                mesh.missing(
                    draw,
                    (casters, self.scene_prepass, self.target.equal_depth, self.target.shares_characters),
                    &mut pieces,
                );
            }
            if !pieces.is_empty() {
                return true;
            }
        }
        false
    }

    /// What tells these apart from a clone they were made from, as built ([`MeshFingerprint`]). A warm-up or a
    /// shader reload takes a clone in only where it is still the same.
    pub(crate) fn fingerprint(&self) -> MeshFingerprint {
        MeshFingerprint {
            generation: self.generation,
            field_generation: self.field_generation,
            kept: self.other_weather.kept,
            solid_fades: self.solid_fades,
            count: self.count(),
            scene_prepass: self.scene_prepass,
        }
    }

    /// What these have built, per position format (M4 T3): what a renderer for another tier builds for its own
    /// settings before it takes their place ([`Self::build_shape`]).
    pub(crate) fn shape(&self) -> MeshShape {
        MeshShape {
            pieces: self.mesh.each_ref().map(|mesh| mesh.as_ref().map(MeshPipelines::built_pieces)),
            weather: self.target.weather,
            kept: self.other_weather.kept,
            solid_fades: self.solid_fades,
        }
    }

    /// Builds what `shape` lists, for these pipelines' own target, where `on` says: each format's own, every
    /// surface's draws as this target draws them (the scene prepass's or the casters' variants its settings add),
    /// then any piece `shape` has beyond those, for its weather (M5 L4: a wet frame's surfaces, and both weathers'
    /// if it keeps them). What's built is left as it is.
    pub(crate) fn build_shape(&mut self, device: &wgpu::Device, shape: &MeshShape, on: BuildOn) {
        self.set_weather(device, shape.weather);
        self.other_weather.kept.wet |= shape.kept.wet;
        self.other_weather.kept.covered |= shape.kept.covered;
        for format in PositionFormat::ALL {
            let Some(pieces) = &shape.pieces[format_index(format)] else { continue };
            self.prepare_format(device, format, on);
            let draws: Vec<Drawn> = pieces
                .iter()
                .filter_map(|piece| match *piece {
                    Piece::Surface(variant) => Some(Drawn {
                        variant,
                        surface: true,
                        through_hair: variant
                            .through_hair_index()
                            .is_some_and(|index| pieces.contains(&Piece::ThroughHair(index))),
                    }),
                    _ => None,
                })
                .collect();
            self.prepare_draws(device, format, &draws, on);
            let slot = format_index(format);
            let built = self.mesh[slot].as_ref().expect("prepared above").built_pieces();
            // Replay only pieces whose layouts and attachments exist on the destination tier.
            let supported = |piece: &Piece| match piece {
                Piece::EqualSurface(_) | Piece::EqualOutline(_) => self.target.equal_depth,
                Piece::FoliageCaster(_) | Piece::MaskedCaster => self.target.foliage_caster_layout.is_some(),
                Piece::Shared(_) => self.scene_prepass && self.target.shares_characters,
                Piece::CharacterScenePrepass => self.scene_prepass && self.target.asks_apart(),
                Piece::ScenePrepass
                | Piece::OutlinePrepass
                | Piece::MaskedScenePrepass
                | Piece::MaskedOutlinePrepass
                | Piece::TwoSidedScenePrepass(_)
                | Piece::EnvironmentPrepass
                | Piece::NearScenePrepass
                | Piece::FoliagePrepass(_) => self.scene_prepass,
                _ => true,
            };
            let missing: Vec<Piece> =
                pieces.iter().copied().filter(|piece| !built.contains(piece) && supported(piece)).collect();
            let (target, modules) = (&self.target, &self.modules);
            let builds =
                missing.iter().map(|&piece| move || piece.build(device, target, modules, format)).collect();
            let built = on.run(builds);
            let mesh = self.mesh[slot].as_mut().expect("prepared above");
            for (&piece, built) in missing.iter().zip(built) {
                mesh.store(piece, built);
            }
        }
        if shape.solid_fades {
            self.prepare_solid_fades(device, on);
        }
        self.build_twins(device, on);
    }

    /// Builds what a fading character draws through (M1 C7): for every opaque anime character surface built, its
    /// alpha-tested variant, with its outline, eyes through hair if the opaque one has them, and the prepasses'
    /// masked pipelines, as a fade's first frame would.
    pub(crate) fn prepare_fades(&mut self, device: &wgpu::Device, on: BuildOn) {
        for format in PositionFormat::ALL {
            let Some(mesh) = self.mesh(format) else { continue };
            let draws = fade_draws(&|piece| mesh.has(piece));
            if !draws.is_empty() {
                self.prepare_draws(device, format, &draws, on);
            }
        }
    }

    /// Builds what the opaque environment surfaces built so far draw through near the eye (the `near` module), as the
    /// first frame with one near would, and from here on with every one built.
    pub(crate) fn prepare_solid_fades(&mut self, device: &wgpu::Device, on: BuildOn) {
        self.solid_fades = true;
        for format in PositionFormat::ALL {
            let near = self.mesh(format).and_then(|mesh| near_draw(&|piece| mesh.has(piece)));
            if let Some(near) = near {
                self.prepare_draws(device, format, &[near], on);
            }
        }
    }

    /// Whether everything `variant`'s surfaces draw through in `format` is built.
    pub(crate) fn draws(&self, format: PositionFormat, variant: SurfaceVariant) -> bool {
        self.mesh(format).is_some_and(|mesh| {
            let through = mesh.surface(variant.drawn_through(MainDepth::Own)).is_some();
            through && (variant != SurfaceVariant::NEAR || !self.scene_prepass || mesh.near_scene.is_some())
        })
    }

    /// The same pipelines as these, with the programs in `changed` (mesh programs among them)
    /// built anew from `sources`: new modules, and every pipeline built from them so far rebuilt
    /// from those. The others are shared. Returns them with the number of pipelines built. Once
    /// `cancel` is set it builds no more, and what it returns is to be thrown away.
    pub(crate) fn rebuilt(
        &self,
        device: &wgpu::Device,
        sources: &ShaderSources,
        changed: &[Program],
        cancel: &Cancel,
    ) -> (Self, u32) {
        let mut modules = self.modules.clone();
        for &program in changed.iter().filter(|program| program.is_mesh()) {
            *modules.get_mut(program) =
                shaders::module_at(device, program, sources, self.target.precision(program));
        }
        let (target, mut built) = (&self.target, 0);
        let mut rebuild =
            |program: Program, old: &wgpu::RenderPipeline, build: &dyn Fn() -> wgpu::RenderPipeline| {
                if changed.contains(&program) && !cancel.is_set() {
                    built += 1;
                    build()
                } else {
                    old.clone()
                }
            };
        let mut mesh = [None, None];
        for format in PositionFormat::ALL {
            let Some(old) = self.mesh(format) else { continue };
            let scene_prepass = old.scene_prepass.as_ref().map(|old| {
                rebuild(Program::Prepass, old, &|| {
                    build_scene_prepass(device, target, &modules, format, false, Sides::One)
                })
            });
            let character_scene = old.character_scene.as_ref().map(|old| {
                rebuild(Program::Prepass, old, &|| {
                    build_character_scene_prepass(device, target, &modules, format)
                })
            });
            let outline_prepass = old.outline_prepass.as_ref().map(|old| {
                rebuild(Program::Outline, old, &|| {
                    build_outline_prepass(device, target, &modules, format, false)
                })
            });
            let one = Sides::One;
            let character_prepass = rebuild(Program::Prepass, &old.character_prepass, &|| {
                build_character_prepass(device, target, &modules, format, false, false, one)
            });
            let character_prepass_hair = rebuild(Program::Prepass, &old.character_prepass_hair, &|| {
                build_character_prepass(device, target, &modules, format, false, true, one)
            });
            let masked = old.masked.as_ref().map(|old| MaskedPrepasses {
                character: rebuild(Program::Prepass, &old.character, &|| {
                    build_character_prepass(device, target, &modules, format, true, false, one)
                }),
                character_hair: rebuild(Program::Prepass, &old.character_hair, &|| {
                    build_character_prepass(device, target, &modules, format, true, true, one)
                }),
            });
            let masked_scene = old.masked_scene.as_ref().map(|old| {
                rebuild(Program::Prepass, old, &|| {
                    build_scene_prepass(device, target, &modules, format, true, one)
                })
            });
            let masked_outline = old.masked_outline.as_ref().map(|old| {
                rebuild(Program::Outline, old, &|| {
                    build_outline_prepass(device, target, &modules, format, true)
                })
            });
            let [opaque, alpha_test] = &old.two_sided;
            let two_sided = [
                opaque.rebuilt(device, (target, &modules), format, false, &mut rebuild),
                alpha_test.rebuilt(device, (target, &modules), format, true, &mut rebuild),
            ];
            let shared = SharedPrepass::ALL.map(|shared| {
                old.shared[shared.index()].as_ref().map(|old| {
                    rebuild(Program::Prepass, old, &|| {
                        build_shared_prepass(device, target, &modules, format, shared)
                    })
                })
            });
            let mut pipelines = MeshPipelines {
                surfaces: std::array::from_fn(|_| None),
                outline: Default::default(),
                equal_surfaces: std::array::from_fn(|_| None),
                equal_outline: Default::default(),
                scene_prepass,
                character_scene,
                outline_prepass,
                character_prepass,
                character_prepass_hair,
                masked,
                masked_scene,
                masked_outline,
                two_sided,
                shared,
                through_hair: Default::default(),
                foliage_prepass: Default::default(),
                foliage_casters: Default::default(),
                masked_caster: old.masked_caster.as_ref().map(|old| {
                    rebuild(Program::Prepass, old, &|| build_masked_caster(device, target, &modules, format))
                }),
                environment_prepass: old.environment_prepass.as_ref().map(|old| {
                    rebuild(Program::Environment, old, &|| {
                        build_environment_prepass(device, target, &modules, format)
                    })
                }),
                near_scene: old.near_scene.as_ref().map(|old| {
                    rebuild(Program::Prepass, old, &|| {
                        build_near_scene_prepass(device, target, &modules, format)
                    })
                }),
            };
            for (index, variant) in SurfaceVariant::THROUGH_HAIR.into_iter().enumerate() {
                if let Some(old) = &old.through_hair[index] {
                    pipelines.through_hair[index] = Some(rebuild(Program::AnimeCharacter, old, &|| {
                        build_through_hair(device, target, &modules, format, variant)
                    }));
                }
            }
            for variant in SurfaceVariant::ALL {
                let (_, program) = modules.surface(variant.shading);
                if let Some(old) = old.surface(variant) {
                    pipelines.surfaces[variant.index()] = Some(rebuild(program, old, &|| {
                        build_surface(device, target, &modules, format, variant, MainDepth::Own)
                    }));
                }
                if let Some(old) = old.equal_surfaces.get(variant.index()).and_then(Option::as_ref) {
                    pipelines.equal_surfaces[variant.index()] = Some(rebuild(program, old, &|| {
                        build_surface(device, target, &modules, format, variant, MainDepth::FromPrepass)
                    }));
                }
            }
            for coverage in Coverage::DEPTH_WRITING {
                let index = coverage.index();
                if let Some(old) = &old.outline[index] {
                    pipelines.outline[index] = Some(rebuild(Program::Outline, old, &|| {
                        build_outline(device, target, &modules, format, coverage, MainDepth::Own)
                    }));
                }
                if let Some(old) = &old.equal_outline[index] {
                    pipelines.equal_outline[index] = Some(rebuild(Program::Outline, old, &|| {
                        build_outline(device, target, &modules, format, coverage, MainDepth::FromPrepass)
                    }));
                }
                if let Some(old) = &old.foliage_prepass[index] {
                    pipelines.foliage_prepass[index] = Some(rebuild(Program::Foliage, old, &|| {
                        build_foliage_prepass(device, target, &modules, format, coverage)
                    }));
                }
                if let Some(old) = &old.foliage_casters[index] {
                    pipelines.foliage_casters[index] = Some(rebuild(Program::Foliage, old, &|| {
                        build_foliage_caster(device, target, &modules, format, coverage)
                    }));
                }
            }
            mesh[format_index(format)] = Some(pipelines);
        }
        // The other weathers' surfaces (M5 L4, M6 V5), from the same new module.
        let twins = self.other_weather.twins.iter().map(|(weather, format, variant, depth, old)| {
            let other = PipelineTarget { weather: *weather, ..target.clone() };
            let program = modules.surface(variant.shading).1;
            let pipeline =
                rebuild(program, old, &|| build_surface(device, &other, &modules, *format, *variant, *depth));
            (*weather, *format, *variant, *depth, pipeline)
        });
        let other_weather = OtherWeather { kept: self.other_weather.kept, twins: twins.collect() };
        // Copies of the main pass's pipelines are stale once any of them is built again.
        let main = changed.iter().any(|&program| program.is_mesh() && program != Program::Prepass);
        let generation = self.generation + u32::from(main);
        let field_generation = self.field_generation + u32::from(changed.contains(&Program::Foliage));
        let scene_prepass = self.scene_prepass;
        let character_depth = self
            .character_depth
            .as_ref()
            .map(|old| rebuild(Program::Prepass, old, &|| build_character_depth(device, target, &modules)));
        let pipelines = Self {
            mesh,
            target: self.target.clone(),
            modules,
            generation,
            field_generation,
            scene_prepass,
            solid_fades: self.solid_fades,
            other_weather,
            character_depth,
        };
        (pipelines, built)
    }

    /// Builds the mesh pipelines for `format` unless they exist, where `on` says: the character prepass,
    /// the opaque anime character surfaces and their outlines, and if something reads it the scene
    /// prepass.
    pub(crate) fn prepare_format(&mut self, device: &wgpu::Device, format: PositionFormat, on: BuildOn) {
        match &self.mesh[format_index(format)] {
            None => self.build_format(device, format, &self.format_pieces(), on),
            // Begun by `Self::new` without its main pass's ([`Self::owes_start`]).
            Some(mesh) if mesh.surface(SurfaceVariant::OPAQUE).is_none() => {
                let draw = Drawn { variant: SurfaceVariant::OPAQUE, surface: true, through_hair: false };
                self.prepare_draws(device, format, &[draw], on);
            }
            Some(_) => {}
        }
    }

    /// What [`Self::prepare_format`] builds for a format, the character prepass's two first.
    fn format_pieces(&self) -> Vec<Piece> {
        let opaque = SurfaceVariant::OPAQUE;
        let mut pieces = vec![
            Piece::CharacterPrepass { hair: false },
            Piece::CharacterPrepass { hair: true },
            Piece::Surface(opaque),
            Piece::Outline(opaque.coverage),
        ];
        if self.scene_prepass {
            pieces.extend(self.target.plain_scene_prepasses());
            pieces.push(Piece::OutlinePrepass);
            // The opaque surface's place in the scene prepass's character section (M6 F4), which
            // `MeshPipelines::missing` never asks for, the surface being built here.
            if self.target.shares_characters {
                pieces.extend(SharedPrepass::of(opaque).map(Piece::Shared));
            }
        }
        if self.target.equal_depth {
            pieces.extend([Piece::EqualSurface(opaque), Piece::EqualOutline(opaque.coverage)]);
        }
        pieces
    }

    /// Begins `format`'s mesh pipelines with `pieces`, the character prepass's two first, built where `on` says.
    fn build_format(&mut self, device: &wgpu::Device, format: PositionFormat, pieces: &[Piece], on: BuildOn) {
        let (target, modules) = (&self.target, &self.modules);
        let builds =
            pieces.iter().map(|&piece| move || piece.build(device, target, modules, format)).collect();
        let mut built = on.run(builds).into_iter();
        let mut next = move || built.next().expect("one for each piece");
        let (character_prepass, character_prepass_hair) = (next(), next());
        let mut mesh = MeshPipelines::begun(character_prepass.pipeline(), character_prepass_hair.pipeline());
        for &piece in &pieces[2..] {
            mesh.store(piece, next());
        }
        self.mesh[format_index(format)] = Some(mesh);
    }

    /// Builds the scene prepass's pipelines for what's drawn so far, where `on` says, and from here on
    /// for what's drawn next: for a pass that reads it on a renderer whose settings don't (debug lines'
    /// first frame). Nothing unless this is the first time.
    pub(crate) fn keep_scene_prepass(&mut self, device: &wgpu::Device, on: BuildOn) {
        if std::mem::replace(&mut self.scene_prepass, true) {
            return;
        }
        for format in PositionFormat::ALL {
            let slot = format_index(format);
            let Some(mesh) = self.mesh[slot].as_ref() else { continue };
            let mut pieces: Vec<Piece> = self.target.plain_scene_prepasses().collect();
            for variant in SurfaceVariant::ALL.into_iter().filter(|&variant| mesh.surface(variant).is_some())
            {
                mesh.missing_scene_prepass(variant, self.target.shares_characters, &mut pieces);
            }
            if let Some(near) = near_draw(&|piece| mesh.has(piece)).filter(|_| self.solid_fades) {
                let casters = self.target.foliage_caster_layout.is_some();
                let settings = (casters, true, self.target.equal_depth, self.target.shares_characters);
                mesh.missing(near, settings, &mut pieces);
            }
            let (target, modules) = (&self.target, &self.modules);
            let builds =
                pieces.iter().map(|&piece| move || piece.build(device, target, modules, format)).collect();
            let built = on.run(builds);
            let mesh = self.mesh[slot].as_mut().expect("checked above");
            for (&piece, built) in pieces.iter().zip(built) {
                mesh.store(piece, built);
            }
        }
    }

    /// Builds the eyes-through-hair pipeline of `variant`, a face or eye variant that writes
    /// depth, for `format`, whose mesh pipelines must exist, unless it does already: a two-sided
    /// variant's is its one-sided twin's (M1 C8).
    pub(crate) fn prepare_through_hair(
        &mut self,
        device: &wgpu::Device,
        format: PositionFormat,
        variant: SurfaceVariant,
    ) {
        let draw = Drawn { variant, surface: false, through_hair: true };
        self.prepare_draws(device, format, &[draw], BuildOn::ThisThread);
    }

    /// Builds the surface pipeline of `variant` for `format`, whose mesh pipelines must exist,
    /// and for anime characters the outline pipeline of its coverage and the outline hulls'
    /// prepass pipeline (for alpha-tested ones the masked prepasses too, M1 C7; for two-sided
    /// ones the prepasses that draw both sides, M1 C8), for foliage its coverage's scene prepass
    /// and (with shadows) shadow caster, unless they do already. The scene prepass's only while
    /// something reads it ([`Self::keep_scene_prepass`]).
    pub(crate) fn prepare_variant(
        &mut self,
        device: &wgpu::Device,
        format: PositionFormat,
        variant: SurfaceVariant,
    ) {
        let draw = Drawn { variant, surface: true, through_hair: false };
        self.prepare_draws(device, format, &[draw], BuildOn::ThisThread);
    }

    /// Builds what `draws`, all in `format`, whose mesh pipelines must exist, draw through and
    /// isn't built yet, as [`Self::prepare_variant`] and [`Self::prepare_through_hair`] each do,
    /// where `on` says: a mesh's materials together, so a character's cold surfaces, a third of a
    /// second each on an M5, compile at once.
    pub(crate) fn prepare_draws(
        &mut self,
        device: &wgpu::Device,
        format: PositionFormat,
        draws: &[Drawn],
        on: BuildOn,
    ) {
        self.solid_fades |= draws.iter().any(|draw| draw.variant == SurfaceVariant::NEAR);
        let slot = format_index(format);
        let mesh = self.mesh[slot].as_ref().expect("prepare_format built the format's pipelines");
        let mut pieces = Vec::new();
        let casters = self.target.foliage_caster_layout.is_some();
        let settings = (casters, self.scene_prepass, self.target.equal_depth, self.target.shares_characters);
        for draw in draws {
            mesh.missing(*draw, settings, &mut pieces);
        }
        // An opaque environment surface built after the fade was declared draws near the eye too.
        if self.solid_fades
            && let Some(near) = near_draw(&|piece| mesh.has(piece) || pieces.contains(&piece))
        {
            mesh.missing(near, settings, &mut pieces);
        }
        let (target, modules) = (&self.target, &self.modules);
        let builds =
            pieces.iter().map(|&piece| move || piece.build(device, target, modules, format)).collect();
        let built = on.run(builds);
        let mesh = self.mesh[slot].as_mut().expect("checked above");
        for (&piece, built) in pieces.iter().zip(built) {
            mesh.store(piece, built);
        }
        self.build_twins(device, on);
    }

    /// Sets the environment and foliage shaders' ambient constants (M1 W5: a probe grid arrived or
    /// left) and builds every environment and foliage surface pipeline built so far again with
    /// them, the environment's for the other weather too (M5 L4), on this thread. Returns the
    /// pipelines built: none if the constants didn't change.
    pub(crate) fn set_ambient_constants(
        &mut self,
        device: &wgpu::Device,
        constants: Vec<(&'static str, f64)>,
    ) -> u32 {
        self.set_look_constants(device, Some(constants), None, false, BuildOn::ThisThread)
    }

    /// Sets the fog volumes' constants (M6 V2: the first frame with volumes, or a load that declared them) and
    /// builds every main-pass pipeline built so far that fogs its colour again with them, where `on` says: the
    /// surfaces of every family, the hulls and eyes through hair, each for both depths, and the other
    /// weather's twins. Returns the pipelines built: none if the constants didn't change.
    pub(crate) fn set_fog_volume_constants(
        &mut self,
        device: &wgpu::Device,
        constants: Vec<(&'static str, f64)>,
        on: BuildOn,
    ) -> u32 {
        self.set_look_constants(device, None, Some(constants), false, on)
    }

    /// Sets the ambient constants and the fog volumes' (each where given), and where `clouds` makes the receivers
    /// cast the storm deck's shadow ([`Self::casts_clouds`]), and builds every pipeline built so far that takes one
    /// that changed again, once, where `on` says ([`Self::set_ambient_constants`] and
    /// [`Self::set_fog_volume_constants`] say which): a load that brings a probe grid, fog volumes and a storm
    /// together builds each surface once, not once for each. Returns the pipelines built: none if none changed.
    pub(crate) fn set_look_constants(
        &mut self,
        device: &wgpu::Device,
        ambient: Option<Vec<(&'static str, f64)>>,
        fog_volumes: Option<Vec<(&'static str, f64)>>,
        clouds: bool,
        on: BuildOn,
    ) -> u32 {
        let Some(change) = self.adopt_look_constants(ambient, fog_volumes, clouds) else {
            return 0;
        };
        let built = self.rebuild_built(device, |piece| change.takes(piece), on);
        built + self.build_twins(device, on)
    }

    /// Takes the ambient constants and the fog volumes' (each where given), and where `clouds` makes the receivers
    /// cast the storm deck's shadow ([`Self::casts_clouds`]), building nothing: which changed, `None` if none did.
    /// The other weathers' twins were built with the old constants, so they go: kept ones are built again, and any
    /// others when the weather next changes.
    fn adopt_look_constants(
        &mut self,
        ambient: Option<Vec<(&'static str, f64)>>,
        fog_volumes: Option<Vec<(&'static str, f64)>>,
        clouds: bool,
    ) -> Option<LookChange> {
        let ambient = ambient.filter(|constants| *constants != self.target.ambient);
        let fog_volumes = fog_volumes.filter(|constants| *constants != self.target.fog_volumes);
        let clouded = clouds && self.lacks_clouds();
        let (lit, fogged) = (ambient.is_some(), fog_volumes.is_some());
        if !lit && !fogged && !clouded {
            return None;
        }
        if let Some(constants) = ambient {
            self.target.ambient = constants;
            self.field_generation += 1;
        }
        if let Some(constants) = fog_volumes {
            self.target.fog_volumes = constants;
            self.field_generation += 1;
        }
        if clouded {
            self.cast_clouds_from_now();
        }
        self.generation += 1;
        self.other_weather.twins.clear();
        Some(LookChange { lit, fogged, clouded })
    }

    /// Builds every piece built so far that `takes` says again, where `on` says, a batch for each format. Returns
    /// the pipelines built.
    fn rebuild_built(&mut self, device: &wgpu::Device, takes: impl Fn(Piece) -> bool, on: BuildOn) -> u32 {
        let mut built = 0;
        for format in PositionFormat::ALL {
            let slot = format_index(format);
            let Some(mesh) = self.mesh[slot].as_ref() else { continue };
            let pieces: Vec<Piece> = mesh.built_pieces().into_iter().filter(|&piece| takes(piece)).collect();
            let (target, modules) = (&self.target, &self.modules);
            let builds =
                pieces.iter().map(|&piece| move || piece.build(device, target, modules, format)).collect();
            let pipelines = on.run(builds);
            let mesh = self.mesh[slot].as_mut().expect("checked above");
            for (&piece, pipeline) in pieces.iter().zip(pipelines) {
                mesh.store(piece, pipeline);
            }
            built += pieces.len() as u32;
        }
        built
    }

    /// The receivers cast the storm deck's shadow (M6 V12, `shadows::clouds`): built with `CLOUD_SHADOWS` on, from
    /// the first load that declared a deck (`PipelineInventory::storm_sky`) or the first frame with one, on a tier
    /// that casts it, and kept from then on, so moving between loads doesn't build the receivers again. Until then
    /// they are built as on a tier without it, so a load whose weather can't storm is exact by construction until then.
    pub(crate) fn casts_clouds(&self) -> bool {
        self.target
            .shadows
            .as_ref()
            .is_some_and(|constants| constants.contains(&(shadow::override_constant::CLOUDS, 1.0)))
    }

    /// Whether the receivers could cast the storm deck's shadow on this tier but don't yet.
    fn lacks_clouds(&self) -> bool {
        self.target.clouds && !self.casts_clouds()
    }

    /// The receivers' constants from now on cast the deck's shadow, where the tier casts it; nothing is built.
    /// What a copy building past the mesh families (terrain's, off the frame's thread) takes.
    pub(crate) fn cast_clouds_from_now(&mut self) {
        if !self.target.clouds {
            return;
        }
        if let Some(constants) = &mut self.target.shadows {
            for (name, value) in constants.iter_mut() {
                if *name == shadow::override_constant::CLOUDS {
                    *value = 1.0;
                }
            }
            self.field_generation += 1;
        }
    }

    /// The fog volumes' constants the fogged pipelines take ([`Self::set_fog_volume_constants`]), which terrain's
    /// take too: none until the renderer draws volumes.
    pub(crate) fn fog_volume_constants(&self) -> &[(&'static str, f64)] {
        &self.target.fog_volumes
    }

    /// Whether the fogged pipelines take the fog volumes' constants ([`Self::set_fog_volume_constants`]).
    pub(crate) fn fog_volumes(&self) -> bool {
        self.target.fog_volumes.iter().any(|(name, _)| *name == fog::override_constant::VOLUMES)
    }

    /// Whether the fogged pipelines draw the water's fog under a surface (M6 W4: built with
    /// `fog::override_constant::UNDER_WATER` on, among [`Self::fog_volume_constants`]).
    pub(crate) fn under_water(&self) -> bool {
        self.target.fog_volumes.iter().any(|(name, _)| *name == fog::override_constant::UNDER_WATER)
    }

    /// The weather the environment's surfaces are built for ([`Self::set_weather`]).
    pub(crate) fn weather(&self) -> SurfaceWeather {
        self.target.weather
    }

    /// The weathers a load declared, whose surfaces are kept built ([`Self::keep_weathers`]).
    pub(crate) fn kept_weather(&self) -> SurfaceWeather {
        self.other_weather.kept
    }

    /// Makes the environment's surfaces `weather`'s (M5 L4: built with `environment::WET_CONSTANT` on while wet;
    /// M6 V5: with `cover_surfaces::COVER_CONSTANT` while covered), or a bare frame's again: each built so far swaps
    /// with its twin for that weather, and is kept for the swap back. Where it has no twin (a load that didn't
    /// declare `PipelineInventory::wet_surfaces` or `cover_surfaces`), it builds one on this thread, which counts
    /// as a first use like any other undeclared build. Draw lists don't change: the weather is the frame's, and a
    /// surface draws through the same variant in every weather. Returns the pipelines built: none if the weather's
    /// were kept, or the weather didn't change.
    pub(crate) fn set_weather(&mut self, device: &wgpu::Device, weather: SurfaceWeather) -> u32 {
        let from = self.target.weather;
        if from == weather {
            return 0;
        }
        self.target.weather = weather;
        // Copies of the old surfaces (a debug view's) are stale.
        self.generation += 1;
        let mut twins = std::mem::take(&mut self.other_weather.twins);
        let (mut kept, mut built) = (Vec::with_capacity(twins.len()), 0);
        for format in PositionFormat::ALL {
            let Some(mesh) = self.mesh[format_index(format)].as_mut() else { continue };
            for (variant, depth) in weathered_variants()
                .flat_map(|variant| [MainDepth::Own, MainDepth::FromPrepass].map(|depth| (variant, depth)))
            {
                // Foliage's surfaces stay where the weathers they're built for are the same (M6 G4).
                let old_weather = self.target.surface_weather(variant.shading, from);
                let new_weather = self.target.surface_weather(variant.shading, weather);
                if old_weather == new_weather {
                    continue;
                }
                let Some(slot) = mesh.surface_slot(variant, depth) else { continue };
                let Some(old) = slot.take() else { continue };
                let found = twins.iter().position(|&(as_in, of, is, at, _)| {
                    as_in == new_weather && of == format && is == variant && at == depth
                });
                let twin = match found {
                    Some(at) => twins.swap_remove(at).4,
                    None => {
                        built += 1;
                        build_surface(device, &self.target, &self.modules, format, variant, depth)
                    }
                };
                *slot = Some(twin);
                kept.push((old_weather, format, variant, depth, old));
            }
        }
        // The other weathers' twins stay as they were.
        kept.append(&mut twins);
        self.other_weather.twins = kept;
        built
    }

    /// Keeps the environment's surfaces for the weathers `kept`'s axes reach from here on (M5 L4,
    /// `PipelineInventory::wet_surfaces`: wet and dry; M6 V5, `cover_surfaces`: covered and bare): builds each
    /// reached weather's twin of every one built so far, where `on` says, and from here on of every one built with
    /// it, so [`Self::set_weather`] builds nothing along those axes.
    pub(crate) fn keep_weathers(&mut self, device: &wgpu::Device, kept: SurfaceWeather, on: BuildOn) {
        self.other_weather.kept.wet |= kept.wet;
        self.other_weather.kept.covered |= kept.covered;
        self.build_twins(device, on);
    }

    /// Builds each kept weather's twin of every environment surface built that has none, where `on` says. Returns
    /// the pipelines built.
    fn build_twins(&mut self, device: &wgpu::Device, on: BuildOn) -> u32 {
        let wanted =
            self.twins_wanted(&|format, piece| self.mesh(format).is_some_and(|mesh| mesh.has(piece)));
        if wanted.is_empty() {
            return 0;
        }
        let targets = SurfaceWeather::ALL.map(|weather| PipelineTarget { weather, ..self.target.clone() });
        let (targets, modules) = (&targets, &self.modules);
        let builds: Vec<_> = wanted
            .iter()
            .map(|&(weather, format, variant, depth)| {
                let target = &targets[weather.index()];
                move || build_surface(device, target, modules, format, variant, depth)
            })
            .collect();
        let built = on.run(builds);
        let count = built.len() as u32;
        let twins = wanted
            .into_iter()
            .zip(built)
            .map(|((weather, format, variant, depth), pipeline)| (weather, format, variant, depth, pipeline));
        self.other_weather.twins.extend(twins);
        count
    }

    /// Each kept weather's twin of every weathered surface that `has` says is built (a format's [`Piece::Surface`]
    /// for its own depth, [`Piece::EqualSurface`] for the prepass's) and that has none yet.
    fn twins_wanted(&self, has: &dyn Fn(PositionFormat, Piece) -> bool) -> Vec<Twin> {
        let mut wanted = Vec::new();
        let current = self.target.weather;
        for reached in self.other_weather.reached(current) {
            for format in PositionFormat::ALL {
                for depth in [MainDepth::Own, MainDepth::FromPrepass] {
                    for variant in weathered_variants() {
                        let built = has(
                            format,
                            match depth {
                                MainDepth::Own => Piece::Surface(variant),
                                MainDepth::FromPrepass => Piece::EqualSurface(variant),
                            },
                        );
                        // Foliage's twin is for the weather it is built for, once however many reach it (M6 G4).
                        let weather = self.target.surface_weather(variant.shading, reached);
                        let wants = weather != self.target.surface_weather(variant.shading, current)
                            && built
                            && !self.other_weather.has(weather, format, variant, depth)
                            && !wanted.contains(&(weather, format, variant, depth));
                        if wants {
                            wanted.push((weather, format, variant, depth));
                        }
                    }
                }
            }
        }
        wanted
    }

    /// Pipelines of `family` built so far, across formats: anime character surfaces and
    /// outlines, the environment's or fog cards' surfaces, or foliage's surfaces, prepasses and
    /// casters.
    pub(crate) fn built(&self, family: MaterialFamily) -> u32 {
        self.mesh.iter().flatten().map(|mesh| mesh.built(family)).sum()
    }

    /// Every pipeline built so far, across formats: each family's and the prepasses' shared by
    /// all of them. Sets only grow until rebuilt, so a build off the frame thread can tell from it
    /// whether one was built since its snapshot (`shader_builds`).
    pub(crate) fn count(&self) -> u32 {
        let shared = |mesh: &MeshPipelines| {
            let scene = [&mesh.scene_prepass, &mesh.character_scene, &mesh.outline_prepass];
            2 + scene.into_iter().flatten().count() as u32
        };
        let families =
            |mesh: &MeshPipelines| MESH_FAMILIES.iter().map(|&family| mesh.built(family)).sum::<u32>();
        let twins = self.other_weather.twins.len() as u32;
        let character_depth = u32::from(self.character_depth.is_some());
        self.mesh.iter().flatten().map(|mesh| shared(mesh) + families(mesh)).sum::<u32>()
            + twins
            + character_depth
    }

    /// The mesh pipelines for `format`, once [`Self::prepare_format`] built them.
    pub(crate) fn mesh(&self, format: PositionFormat) -> Option<&MeshPipelines> {
        self.mesh[format_index(format)].as_ref()
    }

    /// Changes whenever the main pass's pipelines built so far are built again (new shader
    /// sources for them, a probe grid's ambient constants): copies made from older ones
    /// ([`Self::build_replay`]) are stale.
    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    /// What the foliage field's pipelines were built from (M6 G2a): a new value drops them.
    pub(crate) fn field_generation(&self) -> u32 {
        self.field_generation
    }

    /// Sets what foliage's vertex stages read of grass's interaction buffer (M6 W15b) and builds every foliage
    /// pipeline built so far again with it, where `on` says (the entities' surfaces, the other weathers' kept beside
    /// them, prepasses and casters), and turns the field's generation, so the field builds its own again. Returns the pipelines built: none if it
    /// didn't change.
    pub(crate) fn set_trail(&mut self, device: &wgpu::Device, read: TrailRead, on: BuildOn) -> u32 {
        if !self.adopt_trail(read) {
            return 0;
        }
        let built = self.rebuild_built(device, Piece::takes_trail, on);
        built + self.build_twins(device, on)
    }

    /// Takes `read` as what foliage's vertex stages read of the trail, building nothing: whether it changed. Foliage's
    /// twins kept for the other weathers read it as the surfaces do (M6 Z3), so they go, to be built again with it.
    fn adopt_trail(&mut self, read: TrailRead) -> bool {
        if self.target.trail == read {
            return false;
        }
        self.target.trail = read;
        self.field_generation += 1;
        // Copies of the old ones (a debug view's) are stale.
        self.generation += 1;
        self.other_weather.twins.retain(|(_, _, variant, ..)| variant.shading != Shading::Foliage);
        true
    }

    /// What foliage's vertex stages read of the trail ([`Self::set_trail`]).
    pub(crate) fn trail(&self) -> TrailRead {
        self.target.trail
    }

    /// The receivers' constants the surfaces are built with ([`PipelineTarget::shadows`]): none with shadows off.
    pub(crate) fn receiver_constants(&self) -> Option<&[(&'static str, f64)]> {
        self.target.shadows.as_deref()
    }

    /// Whether the field's main-pass surfaces draw the grass ring's edge (M6 G4b).
    pub(crate) fn grass_edge(&self) -> bool {
        self.target.grass_edge
    }

    /// Sets whether the field's main-pass surfaces draw the grass ring's edge (M6 G4b) and, if that changed, turns
    /// the field's generation, so the field builds its own again (nothing else reads it); whether it changed.
    pub(crate) fn set_grass_edge(&mut self, on: bool) -> bool {
        if self.target.grass_edge == on {
            return false;
        }
        self.target.grass_edge = on;
        self.field_generation += 1;
        true
    }

    /// The trail's refill (M6 W15b, `grass_trail.wgsl`): one full-screen draw into the buffer, on `layout` (the
    /// refill's group 2 alone), from foliage's program.
    pub(crate) fn build_trail_refill(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        let module = &self.modules.foliage;
        tracing::debug!(target: LOG_TARGET, pipeline = "grass trail", "building a mesh pipeline");
        self.target.builds.render(
            device,
            PipelineFamily::Mesh,
            &wgpu::RenderPipelineDescriptor {
                label: Some("grass trail"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_grass_trail"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_grass_trail"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: crate::grass_trail::TRAIL_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: self.target.builds.cache(),
            },
        )
    }

    /// A copy to build the foliage field's pipelines from off the frame's thread (M6 G2b): with `warm`'s ambient
    /// and fog constants and read of grass's interaction buffer (M6 W15b), each if given, casting the storm deck's shadow
    /// where it says (M6 V12), keeping the weathers it keeps, whose weathered pieces it builds too (M6 G4), and the
    /// field's generation [`Self::set_look_constants`], [`Self::set_trail`] and [`Self::set_grass_edge`] would give,
    /// building nothing else again. Whatever turns the field's generation here must turn it on the set in use
    /// before the field's step is adopted (`FoliageField::adopt`), which takes a step of its own generation alone.
    pub(crate) fn for_field(&self, warm: FieldWarm<'_>) -> Self {
        let FieldWarm { ambient, fog_volumes, clouds, kept, trail, grass_edge, .. } = warm;
        let mut copy = self.clone();
        copy.other_weather.kept.wet |= kept.wet;
        copy.other_weather.kept.covered |= kept.covered;
        let mut changed = false;
        if let Some(constants) = ambient.filter(|&constants| constants != copy.target.ambient) {
            copy.target.ambient = constants.to_vec();
            copy.field_generation += 1;
            changed = true;
        }
        if let Some(constants) = fog_volumes.filter(|&constants| constants != copy.target.fog_volumes) {
            copy.target.fog_volumes = constants.to_vec();
            copy.field_generation += 1;
            changed = true;
        }
        if let Some(read) = trail.filter(|&read| read != copy.target.trail) {
            copy.target.trail = read;
            copy.field_generation += 1;
            changed = true;
        }
        // The grass ring's edge (M6 G4b), as [`Self::set_grass_edge`] sets it: the field's alone.
        if grass_edge && !copy.target.grass_edge {
            copy.target.grass_edge = true;
            copy.field_generation += 1;
        }
        if clouds && copy.lacks_clouds() {
            copy.cast_clouds_from_now();
            changed = true;
        }
        copy.generation += u32::from(changed);
        copy
    }

    /// A debug view's copy of the main pass's `pipeline` for meshes in `format`, which must have
    /// been prepared: the same shaders, constants, layout and vertex streams with `replay`'s
    /// state ([`Replay`], the `debug_view` module). Built on this thread, as a new variant's are.
    pub(crate) fn build_replay(
        &self,
        device: &wgpu::Device,
        replay: &ReplayTarget,
        format: PositionFormat,
        pipeline: MainPipeline,
    ) -> wgpu::RenderPipeline {
        let target = self.target.replayed(replay);
        match pipeline {
            MainPipeline::Surface(variant) => {
                build_surface(device, &target, &self.modules, format, variant, MainDepth::Own)
            }
            MainPipeline::Outline(coverage) => {
                build_outline(device, &target, &self.modules, format, coverage, MainDepth::Own)
            }
            MainPipeline::ThroughHair(variant) => {
                build_through_hair(device, &target, &self.modules, format, variant)
            }
        }
    }
}

/// The surface pipeline of `variant` for meshes in `format`: the anime character, environment,
/// foliage or fog card shader, on its family's layout, with the variant's permutation constants
/// (and the tier's specular model for the environment, its foliage settings for foliage, the
/// depth fade for fog cards). Under [`MainDepth::FromPrepass`] (a variant that shares the scene
/// prepass's depth, M5 D10) it tests `Equal` against that depth and writes none; the shaders, constants
/// and everything else are the same.
fn build_surface(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    variant: SurfaceVariant,
    depth: MainDepth,
) -> wgpu::RenderPipeline {
    let equal = depth == MainDepth::FromPrepass;
    debug_assert!(!equal || variant.shares_prepass_depth(), "{variant:?} has no twin in the scene prepass");
    let transparent = variant.coverage == Coverage::Transparent;
    let (module, _) = modules.surface(variant.shading);
    // The permutation's constants, then the shadows' (M1 R4), which fog cards don't receive.
    let mut constants = variant.constants();
    if variant.shading.receives_shadows() {
        constants.extend(target.shadows.iter().flatten());
    }
    // Every family's surfaces end in the fog (M6 V2).
    constants.extend(target.fog_volumes.iter().copied());
    let mut fragment = target.opaque_entry(variant.coverage);
    let mut cull = Some(wgpu::Face::Back);
    let name = match variant.shading {
        Shading::Character(_) => {
            // Under MSAA a fading character covers a share of each pixel's samples (M1 C7).
            if let Some(samples) = target.covered(variant.coverage) {
                fragment = Some("fs_anime_character_covered");
                constants.push(samples);
            }
            // Both faces of a two-sided surface draw (M1 C8).
            if variant.two_sided {
                cull = None;
            }
            constants.extend(target.character_switches.iter().copied());
            // The reflection add reads the traced reflections where the renderer traces them (M6 W10): only the
            // variants with the layers' code, which holds it. A transparent one isn't in the scene prepass, so the
            // trace at its pixels is of what's behind it; an eye's layers lie on the eye that asked.
            let behind = transparent && variant != SurfaceVariant::EYE_LAYERS;
            if target.screen_reflections && variant.layers && !behind {
                constants.push((crate::screen_reflections::override_constant::READ, 1.0));
            }
            "anime character"
        }
        Shading::Environment | Shading::EnvironmentNear => {
            debug_assert_eq!(
                variant.shading,
                Shading::Environment,
                "near surfaces draw through its pipelines"
            );
            // Under MSAA a surface near the eye covers a share of each pixel's samples, as a fading character.
            if target.covered(variant.coverage).is_some() {
                fragment = Some("fs_environment_covered");
            }
            constants.push((environment::SPECULAR_CONSTANT, target.environment.specular.constant()));
            constants.extend(target.ambient.iter().copied());
            // Left out of a dry frame's, which are the shader as it was before weather (M5 L4).
            if target.weather.wet {
                constants.push((environment::WET_CONSTANT, 1.0));
                // And the rain rings its puddles (M6 W7).
                constants.push((crate::rain_surfaces::RAIN_RINGS, 1.0));
                // And reads the traced reflections where the renderer traces them (M6 W10). A transparent surface
                // isn't in the scene prepass, so the trace at its pixels is of what's behind it.
                if target.screen_reflections && !transparent {
                    constants.push((crate::screen_reflections::override_constant::READ, 1.0));
                }
            }
            // And out of a bare frame's (M6 V5): a frame with snow, sand or frost, and its glints on a tier with them,
            // its trenches on a tier with a press (M6 V8b) and its lattice window where the tier reads it (M6 V5e).
            if target.weather.covered {
                target.cover.covered(&mut constants);
            }
            "environment"
        }
        Shading::FogCard => {
            constants.extend(fog::card_constants(target.card_depth_fade));
            // Cards are seen from either side.
            cull = None;
            "fog card"
        }
        Shading::Foliage => {
            let weathered = target.foliage_weathered();
            (fragment, cull) = foliage_surface(target, variant.coverage, weathered, &mut constants);
            "foliage"
        }
    };
    target.build_with(
        device,
        &target.family_layouts[variant.shading.scene_group()],
        PassDesc {
            name,
            fragment,
            module,
            vertex_buffers: &variant.shading.main_pass().buffers(format),
            cull,
            // Transparent surfaces are depth-tested against the opaque frame but don't hide
            // what lies behind them. Eye layers may lie on their eye (M1 C6): their mask, not
            // depth, keeps them to it.
            depth_write: !transparent && !equal,
            depth_compare: if variant == SurfaceVariant::EYE_LAYERS {
                wgpu::CompareFunction::GreaterEqual
            } else if equal {
                wgpu::CompareFunction::Equal
            } else {
                wgpu::CompareFunction::Greater
            },
            shader_depth: false,
            blend: transparent.then_some(TRANSPARENT_BLEND),
            constants: &constants,
            debug: matches!(variant.shading, Shading::Character(_))
                .then_some(DebugEntries { vertex: None, fragment: "fs_anime_character_debug" }),
        },
    )
}

/// Adds a foliage surface's tier constants to `constants` (its coverage's and the shadows' already
/// there), and the weather's where it is `weathered` (M6 G4), and returns its fragment stage, if not
/// `fs_foliage`, and the faces it culls: what an entity's surface ([`build_surface`]), the field's
/// (M6 G2a) and the impostors' (M6 W16) share.
fn foliage_surface(
    target: &PipelineTarget,
    coverage: Coverage,
    weathered: bool,
    constants: &mut Vec<(&'static str, f64)>,
) -> (Option<&'static str>, Option<wgpu::Face>) {
    constants.extend(target.foliage.constants(&target.wind));
    // Left out of a bare dry frame's, which are the shader as it was before weather on foliage.
    target.cover.foliage(target.foliage.weather, weathered, constants);
    // Foliage reads no reflection probes, and its module doesn't declare their constant.
    let probes = ambient::override_constant::REFLECTION_PROBES;
    constants.extend(target.ambient.iter().copied().filter(|&(name, _)| name != probes));
    constants.push((foliage::override_constant::SAMPLES, f64::from(target.sample_count)));
    // Grass's interaction buffer (M6 W15b), where a load reads it.
    constants.extend(target.trail.constant());
    // Alpha-to-coverage under MSAA, where the tier asks for it.
    let covers = coverage == Coverage::AlphaTest && target.foliage.covers(target.sample_count);
    // Cards and blades show both sides, lit alike by their volume normals; opaque foliage (wood,
    // solid canopies) is closed, so its back faces are culled.
    let fragment = if covers { Some("fs_foliage_coverage") } else { target.opaque_entry(coverage) };
    (fragment, foliage::cull(coverage))
}

/// The foliage field's pipelines (M6 G2a, the `foliage_field` module), each of a coverage: foliage's
/// own, through the field's vertex stages on the field's layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldPiece {
    /// The main pass's, which shades as foliage's surface of the coverage does.
    Surface(Coverage),
    /// The main pass's in a weathered frame (M6 G4), which shades as foliage's weathered surface does.
    WeatheredSurface(Coverage),
    /// The main pass's twins testing `Equal` against the scene prepass's depth (M6 W28a, [`MainDepth::FromPrepass`]),
    /// which the prepass's piece drew by the same vertex stage (`@invariant`), keeping ties by the stencil's
    /// [`TIE_BIT`] and writing no depth: built only where the main pass may test `Equal` ([`Pipelines::equal_depth`]).
    EqualSurface(Coverage),
    EqualWeatheredSurface(Coverage),
    /// The scene prepass's.
    Prepass(Coverage),
    /// The shadow casters'.
    Caster(Coverage),
}

impl FieldPiece {
    /// The main pass's piece of `coverage` that a frame draws through: weathered where `weathered` (M6 G4), and the
    /// `Equal` twin under `depth`'s [`MainDepth::FromPrepass`] (M6 W28a).
    pub(crate) fn surface(coverage: Coverage, weathered: bool, depth: MainDepth) -> Self {
        match (weathered, depth) {
            (false, MainDepth::Own) => Self::Surface(coverage),
            (true, MainDepth::Own) => Self::WeatheredSurface(coverage),
            (false, MainDepth::FromPrepass) => Self::EqualSurface(coverage),
            (true, MainDepth::FromPrepass) => Self::EqualWeatheredSurface(coverage),
        }
    }

    /// Whether it is built with the weather's constant (M6 G4).
    pub(crate) fn weathered(self) -> bool {
        matches!(self, Self::WeatheredSurface(_) | Self::EqualWeatheredSurface(_))
    }
}

/// The foliage field's impostor pipelines (M6 W16), each a card's six vertices a plant with no vertex streams, on the
/// field's impostor layout: the main pass's, as [`FieldPiece`]'s surfaces, and the scene prepass's (M6 W28a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImpostorPiece {
    Surface,
    /// In a weathered frame (M6 G4): the weather's constant alone differs.
    WeatheredSurface,
    /// Testing `Equal` against the scene prepass's depth (M6 W28a), which [`Self::Prepass`] drew.
    EqualSurface,
    EqualWeatheredSurface,
    /// The scene prepass's (M6 W28a): `vs_foliage_impostor_prepass` and `fs_foliage_impostor_prepass`, cut as the
    /// main pass cuts.
    Prepass,
}

impl ImpostorPiece {
    /// The main pass's piece a frame draws through, as [`FieldPiece::surface`].
    pub(crate) fn surface(weathered: bool, depth: MainDepth) -> Self {
        match (weathered, depth) {
            (false, MainDepth::Own) => Self::Surface,
            (true, MainDepth::Own) => Self::WeatheredSurface,
            (false, MainDepth::FromPrepass) => Self::EqualSurface,
            (true, MainDepth::FromPrepass) => Self::EqualWeatheredSurface,
        }
    }

    /// Whether it is built with the weather's constant (M6 G4).
    pub(crate) fn weathered(self) -> bool {
        matches!(self, Self::WeatheredSurface | Self::EqualWeatheredSurface)
    }
}

/// The field's pipeline layouts: its surfaces' and prepasses' (the world's frame group, the view,
/// the field's group 2 and foliage's group 3) and its casters' (no group 0, as foliage's casters).
#[derive(Clone)]
pub(crate) struct FieldLayouts {
    pub surfaces: wgpu::PipelineLayout,
    pub casters: wgpu::PipelineLayout,
}

impl Pipelines {
    /// The field's `piece` for meshes in `format`, built on this thread from the renderer's foliage
    /// program and tier settings; on `layouts`, made with the field's group 2 by the field.
    pub(crate) fn build_field(
        &self,
        device: &wgpu::Device,
        layouts: &FieldLayouts,
        format: PositionFormat,
        piece: FieldPiece,
    ) -> wgpu::RenderPipeline {
        let (target, modules) = (&self.target, &self.modules);
        // The field's (M6 G2c): its main pass's and its prepass's alpha-tested variants cut a crossfading
        // chunk's levels.
        let field = (foliage::override_constant::FIELD, 1.0);
        match piece {
            FieldPiece::Surface(coverage)
            | FieldPiece::WeatheredSurface(coverage)
            | FieldPiece::EqualSurface(coverage)
            | FieldPiece::EqualWeatheredSurface(coverage) => {
                let variant = SurfaceVariant::foliage(coverage);
                let mut constants = variant.constants();
                constants.extend(target.shadows.iter().flatten());
                constants.extend(target.fog_volumes.iter().copied());
                let equal =
                    matches!(piece, FieldPiece::EqualSurface(_) | FieldPiece::EqualWeatheredSurface(_));
                let (fragment, cull) = foliage_surface(target, coverage, piece.weathered(), &mut constants);
                constants.push(field);
                // The grass ring's edge (M6 G4b), where a load declared grass.
                if target.grass_edge {
                    constants.push((foliage::override_constant::GRASS_EDGE, 1.0));
                }
                target.build_with(
                    device,
                    &layouts.surfaces,
                    PassDesc {
                        name: "foliage field",
                        fragment: Some(fragment.unwrap_or("fs_foliage")),
                        module: &modules.foliage,
                        vertex_buffers: &MeshPass::Field.buffers(format),
                        cull,
                        depth_write: !equal,
                        depth_compare: if equal {
                            wgpu::CompareFunction::Equal
                        } else {
                            wgpu::CompareFunction::Greater
                        },
                        shader_depth: false,
                        blend: None,
                        constants: &constants,
                        debug: None,
                    },
                )
            }
            FieldPiece::Prepass(coverage) => {
                let mut constants = coverage.constants().to_vec();
                constants.extend(target.foliage.wind_constants(&target.wind));
                constants.push(target.velocity_constant());
                constants.push(target.foliage_cut_samples());
                // The field's, so its alpha-tested variant cuts a crossfading chunk's levels as the main pass
                // does.
                constants.push(field);
                constants.extend(target.trail.constant());
                target.build_prepass_through(
                    device,
                    ("foliage field prepass", foliage::cull(coverage), target.depth_format()),
                    ("vs_foliage_field_prepass", "fs_foliage_prepass"),
                    &modules.foliage,
                    &MeshPass::FieldPrepass.buffers(format),
                    &target.scene_prepass_targets(None),
                    (&layouts.surfaces, &constants),
                )
            }
            FieldPiece::Caster(coverage) => {
                let caster =
                    ("foliage field shadow caster", "vs_foliage_field_caster", MeshPass::FieldShadow);
                build_caster_of(device, target, modules, format, coverage, &layouts.casters, caster)
            }
        }
    }

    /// The foliage field's impostor `piece` (M6 W16), on `layout` (the world's frame group, the view, the field's
    /// group 2 and an atlas's group 3): foliage's program, a card's six vertices a plant and no vertex streams,
    /// alpha-tested by the atlas's coverage. The main pass's through `vs_foliage_impostor` and `fs_foliage_impostor`,
    /// with the main pass's foliage constants and the shadows', its weathered twin with the weather's (M6 G4), and
    /// each testing `Equal` against the scene prepass's depth where the piece says (M6 W28a); the scene prepass's
    /// through `vs_foliage_impostor_prepass` and `fs_foliage_impostor_prepass`, with the wind's, the velocity's and
    /// the field's.
    pub(crate) fn build_impostor(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        piece: ImpostorPiece,
    ) -> wgpu::RenderPipeline {
        let target = &self.target;
        // The field's (M6 G2c): a tree's switch from its last level to its impostor crossfades, snowy or not, and the
        // prepass cuts alike.
        let field = (foliage::override_constant::FIELD, 1.0);
        if piece == ImpostorPiece::Prepass {
            let mut constants = Coverage::AlphaTest.constants().to_vec();
            constants.extend(target.foliage.wind_constants(&target.wind));
            constants.push(target.velocity_constant());
            constants.push(field);
            return target.build_prepass_through(
                device,
                ("foliage impostor prepass", None, target.depth_format()),
                ("vs_foliage_impostor_prepass", "fs_foliage_impostor_prepass"),
                &self.modules.foliage,
                &[],
                &target.scene_prepass_targets(None),
                (layout, &constants),
            );
        }
        let equal = matches!(piece, ImpostorPiece::EqualSurface | ImpostorPiece::EqualWeatheredSurface);
        let mut constants = SurfaceVariant::foliage(Coverage::AlphaTest).constants();
        constants.extend(target.shadows.iter().flatten());
        constants.extend(target.fog_volumes.iter().copied());
        let _ = foliage_surface(target, Coverage::AlphaTest, piece.weathered(), &mut constants);
        // The impostor gets its normal from the atlas in the fragment stage. Leave the vertex lookup
        // override off so it samples the grid there, including on Mobile-Low.
        constants.retain(|&(name, _)| name != ambient::override_constant::PROBES_PER_VERTEX);
        constants.push(field);
        target.build_with(
            device,
            layout,
            PassDesc {
                // Its entry points' name: the weathered twin differs by its constant alone, the `Equal` twin by its
                // depth and stencil.
                name: "foliage impostor",
                fragment: None,
                module: &self.modules.foliage,
                vertex_buffers: &[],
                cull: None,
                depth_write: !equal,
                depth_compare: if equal {
                    wgpu::CompareFunction::Equal
                } else {
                    wgpu::CompareFunction::Greater
                },
                shader_depth: false,
                blend: None,
                constants: &constants,
                debug: None,
            },
        )
    }

    /// Whether foliage draws weathered in the frame's weather (M6 G4): its surfaces, the field's and the
    /// impostors' are those built with the weather's constant.
    pub(crate) fn foliage_weathered(&self) -> bool {
        self.target.foliage_weathered()
    }

    /// Foliage's surfaces built with the weather's constant (M6 G4): those the frame draws through if it is
    /// weathered, and the weathered twins kept beside them.
    pub(crate) fn foliage_weathered_built(&self) -> u32 {
        let foliage = || weathered_variants().filter(|variant| variant.shading == Shading::Foliage);
        let current = if self.target.foliage_weathered() {
            let built = |mesh: &MeshPipelines| {
                foliage()
                    .flat_map(|variant| {
                        [MainDepth::Own, MainDepth::FromPrepass].map(|depth| (variant, depth))
                    })
                    .filter(|&(variant, depth)| mesh.surface_built(variant, depth))
                    .count() as u32
            };
            self.mesh.iter().flatten().map(built).sum()
        } else {
            0
        };
        let twins = self.other_weather.twins.iter();
        current
            + twins
                .filter(|(weather, _, variant, _, _)| {
                    variant.shading == Shading::Foliage && *weather != SurfaceWeather::default()
                })
                .count() as u32
    }

    /// Whether foliage's weathered pipelines are wanted (M6 G4): the frame's weather takes them, or one a load
    /// kept ([`Self::keep_weathers`]) does, so the field and the impostors build them beside their bare ones.
    pub(crate) fn foliage_weathers(&self) -> bool {
        let takes = |weather: SurfaceWeather| {
            self.target.foliage.weather.takes(self.target.cover.cover, weather.wet, weather.covered)
        };
        takes(self.target.weather) || self.other_weather.reached(self.target.weather).any(takes)
    }

    /// Whether the renderer's shadows are on, so foliage casts into them.
    pub(crate) fn casts_shadows(&self) -> bool {
        self.target.foliage_caster_layout.is_some()
    }

    /// Whether something reads the scene prepass, so its pipelines are built
    /// ([`Self::keep_scene_prepass`]).
    pub(crate) fn reads_scene_prepass(&self) -> bool {
        self.scene_prepass
    }
}

/// The outline hull pipeline of `coverage`, one that writes depth, for meshes in `format`; under
/// [`MainDepth::FromPrepass`] one that tests `Equal` against the scene prepass's depth, which holds the
/// hulls too, and writes none (M5 D10).
fn build_outline(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    coverage: Coverage,
    depth: MainDepth,
) -> wgpu::RenderPipeline {
    let equal = depth == MainDepth::FromPrepass;
    // The coverage's constants, then the shadows' (M1 R4): lit lines receive them. Under MSAA a
    // fading character's lines cover its surfaces' samples (M1 C7).
    let mut constants = coverage.constants().to_vec();
    constants.extend(target.shadows.iter().flatten());
    let covered = target.covered(coverage);
    constants.extend(covered);
    constants.extend(target.character_switches.iter().copied());
    constants.extend(target.fog_volumes.iter().copied());
    // Inverted hull: keep only the back faces of the extruded shell.
    target.build_with(
        device,
        target.character_family_layout(),
        PassDesc {
            name: "outline",
            fragment: covered.map(|_| "fs_outline_covered"),
            module: &modules.outline,
            vertex_buffers: &MeshPass::Main.buffers(format),
            cull: Some(wgpu::Face::Front),
            depth_write: !equal,
            depth_compare: if equal { wgpu::CompareFunction::Equal } else { wgpu::CompareFunction::Greater },
            shader_depth: false,
            blend: None,
            constants: &constants,
            debug: Some(DebugEntries { vertex: Some("vs_outline_debug"), fragment: "fs_outline_debug" }),
        },
    )
}

/// The scene prepass pipeline for meshes in `format`, or the masked one for alpha-tested anime
/// character surfaces (M1 C7), on the family's layout for its group 3, which cuts them out. On
/// both `sides` (M1 C8) it culls nothing and writes back faces' normals flipped
/// (`PERMUTATION_TWO_SIDED`).
fn build_scene_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    masked: bool,
    sides: Sides,
) -> wgpu::RenderPipeline {
    build_scene_prepass_of(device, target, modules, format, (masked, sides), false)
}

/// The plain scene prepass pipeline of the one-sided opaque anime characters, where that pass draws the
/// listed ones and asks for traced reflections ([`PipelineTarget::asks_apart`]).
fn build_character_scene_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
) -> wgpu::RenderPipeline {
    build_scene_prepass_of(device, target, modules, format, (false, Sides::One), true)
}

fn build_scene_prepass_of(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    (masked, sides): (bool, Sides),
    characters_apart: bool,
) -> wgpu::RenderPipeline {
    let (name, pass, layout) = if masked {
        ("scene prepass masked", MeshPass::MaskedScenePrepass, target.masked_scene_prepass_layout())
    } else {
        ("scene prepass", MeshPass::ScenePrepass, target.scene_prepass_layout())
    };
    let mut constants = target.prepass_constants(masked);
    constants.push(target.velocity_constant());
    if sides == Sides::Two {
        constants.push((override_constant::TWO_SIDED, 1.0));
    }
    // Every pipeline asks for traced reflections where the renderer traces them (M6 W10).
    if target.screen_reflections {
        constants.push((crate::screen_reflections::override_constant::ASK, 1.0));
    }
    if characters_apart {
        constants.push((crate::screen_reflections::override_constant::CHARACTERS_APART, 1.0));
    }
    target.build_prepass(
        device,
        (name, sides.cull(), target.depth_format()),
        &modules.prepass,
        &pass.buffers(format),
        &target.scene_prepass_targets(None),
        (layout, constants.as_slice()),
    )
}

/// The character section's pipeline of the scene prepass (M6 F4, [`SharedPrepass`]) for meshes in
/// `format`: the scene prepass's vertex stage, constants and targets, the character prepass's
/// layout (no group 0) and its IDs and depth packed in one colour, hair writing its ID to R alone.
fn build_shared_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    shared: SharedPrepass,
) -> wgpu::RenderPipeline {
    let SharedPrepass { masked, sides, hair } = shared;
    let (name, pass, layout) = if masked {
        ("character scene prepass masked", MeshPass::MaskedScenePrepass, &target.masked_character_layout)
    } else {
        ("character scene prepass", MeshPass::ScenePrepass, &target.character_layout)
    };
    let mut constants = target.prepass_constants(masked);
    constants.push(target.velocity_constant());
    if sides == Sides::Two {
        constants.push((override_constant::TWO_SIDED, 1.0));
    }
    // A character's metals ask for traced reflections where the renderer traces them (M6 W10).
    if target.screen_reflections {
        constants.push((crate::screen_reflections::override_constant::ASK, 1.0));
    }
    target.build_prepass(
        device,
        (name, sides.cull(), target.depth_format()),
        &modules.prepass,
        &pass.buffers(format),
        &target.scene_prepass_targets(Some(character_prepass::shared_writes(hair))),
        (layout, constants.as_slice()),
    )
}

/// The pipeline that unpacks the characters' depth and IDs from the colour the scene prepass's
/// character section wrote into the character prepass's targets (M6 F4, `fs_character_depth`): a
/// triangle over the target, testing nothing, writing every texel.
fn build_character_depth(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
) -> wgpu::RenderPipeline {
    tracing::debug!(target: LOG_TARGET, pipeline = "character depth", "building a mesh pipeline");
    let pipeline = target.builds.render(
        device,
        PipelineFamily::Mesh,
        &wgpu::RenderPipelineDescriptor {
            label: Some("character depth"),
            layout: Some(&target.character_depth_layout),
            vertex: wgpu::VertexState {
                module: &modules.prepass,
                entry_point: Some("vs_character_depth"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &modules.prepass,
                entry_point: Some("fs_character_depth"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: character_prepass::IDS_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: target.builds.cache(),
        },
    );
    tracing::debug!(target: LOG_TARGET, pipeline = "character depth", "built a mesh pipeline");
    pipeline
}

/// Foliage's scene prepass pipeline of `coverage` for meshes in `format`: the scene prepass's
/// targets, culled as foliage's surfaces are ([`foliage::cull`]), on foliage's layout (its scene group holds the wind
/// and its group 3 the cards' coverage), with the tier's wind levels.
fn build_foliage_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    coverage: Coverage,
) -> wgpu::RenderPipeline {
    let mut constants = coverage.constants().to_vec();
    constants.extend(target.foliage.wind_constants(&target.wind));
    constants.push(target.velocity_constant());
    constants.push(target.foliage_cut_samples());
    constants.extend(target.trail.constant());
    target.build_prepass(
        device,
        ("foliage prepass", foliage::cull(coverage), target.depth_format()),
        &modules.foliage,
        &MeshPass::FoliagePrepass.buffers(format),
        &target.scene_prepass_targets(None),
        (&target.family_layouts[Shading::Foliage.scene_group()], &constants),
    )
}

/// The environment's alpha-tested surfaces' scene prepass pipeline for meshes in `format` (M6 Z3): one-sided, on the
/// family's layout for its blocks and its base color map, which `fs_environment_prepass` cuts by as `fs_environment`
/// does; the plain scene prepass's reflection ask where the renderer traces reflections.
fn build_environment_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
) -> wgpu::RenderPipeline {
    let mut constants = vec![target.velocity_constant()];
    if target.screen_reflections {
        constants.push((crate::screen_reflections::override_constant::ASK, 1.0));
    }
    target.build_prepass(
        device,
        ("environment prepass", Sides::One.cull(), target.depth_format()),
        &modules.environment,
        &MeshPass::MaskedScenePrepass.buffers(format),
        &target.scene_prepass_targets(None),
        (&target.family_layouts[Shading::Environment.scene_group()], &constants),
    )
}

/// The scene prepass pipeline of the environment's opaque surfaces near the eye for meshes in `format` (the `near`
/// module): the plain scene prepass's, with a fragment stage that leaves out what the view's fade does. It reads no
/// texture.
fn build_near_scene_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
) -> wgpu::RenderPipeline {
    let mut constants = vec![target.velocity_constant()];
    if target.screen_reflections {
        constants.push((crate::screen_reflections::override_constant::ASK, 1.0));
    }
    target.build_prepass_through(
        device,
        ("near scene prepass", Sides::One.cull(), target.depth_format()),
        ("vs_scene_prepass", "fs_near_scene_prepass"),
        &modules.prepass,
        &MeshPass::ScenePrepass.buffers(format),
        &target.scene_prepass_targets(None),
        (target.scene_prepass_layout(), &constants),
    )
}

/// Foliage's shadow caster pipeline of `coverage` for meshes in `format` (shadows on): displaced
/// by the wind as the main pass draws it, two-sided with the shared casters' raster bias, and for
/// alpha-tested cards a fragment stage that cuts them out.
fn build_foliage_caster(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    coverage: Coverage,
) -> wgpu::RenderPipeline {
    let layout = target.foliage_caster_layout.as_ref().expect("built while shadows are on");
    let caster = ("foliage shadow caster", "vs_foliage_caster", MeshPass::FoliageShadow);
    build_caster_of(device, target, modules, format, coverage, layout, caster)
}

/// A foliage caster of `coverage` for meshes in `format` on `layout`, through the vertex stage
/// `vs` reading `pass`'s streams: foliage's own ([`build_foliage_caster`]) or the field's (M6 G2a).
fn build_caster_of(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    coverage: Coverage,
    layout: &wgpu::PipelineLayout,
    (label, vs, pass): (&'static str, &'static str, MeshPass),
) -> wgpu::RenderPipeline {
    let mut constants = coverage.constants().to_vec();
    constants.extend(target.foliage.wind_constants(&target.wind));
    // Grass's interaction buffer (M6 W15b), where a load reads it: bushes cast where they're pushed to.
    constants.extend(target.trail.constant());
    let compilation_options =
        wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
    let cut_out = coverage == Coverage::AlphaTest;
    tracing::debug!(target: LOG_TARGET, pipeline = label, cut_out, "building a mesh pipeline");
    let pipeline = target.builds.render(
        device,
        PipelineFamily::Mesh,
        &wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &modules.foliage,
                entry_point: Some(vs),
                compilation_options: compilation_options.clone(),
                buffers: &pass.buffers(format),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: shadow::CASTER_BIAS,
            }),
            multisample: wgpu::MultisampleState::default(),
            // Opaque foliage writes depth alone, as the shared casters do.
            fragment: cut_out.then_some(wgpu::FragmentState {
                module: &modules.foliage,
                entry_point: Some("fs_foliage_caster"),
                compilation_options,
                targets: &[],
            }),
            multiview_mask: None,
            cache: target.builds.cache(),
        },
    );
    tracing::debug!(target: LOG_TARGET, pipeline = label, "built a mesh pipeline");
    pipeline
}

/// The alpha-tested anime character variants' shadow caster for meshes in `format` (shadows on, M5
/// L12): `prepass.wgsl`'s masked caster on the masked character prepass's layout (no group 0, which
/// holds the maps it draws into), two-sided with the shared casters' raster bias, cutting a hair
/// card's cutout, a dissolve and a see-through region out of the maps.
fn build_masked_caster(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
) -> wgpu::RenderPipeline {
    tracing::debug!(target: LOG_TARGET, pipeline = "masked shadow caster", "building a mesh pipeline");
    let pipeline = target.builds.render(
        device,
        PipelineFamily::Mesh,
        &wgpu::RenderPipelineDescriptor {
            label: Some("masked shadow caster"),
            layout: Some(&target.masked_character_layout),
            vertex: wgpu::VertexState {
                module: &modules.prepass,
                entry_point: Some("vs_shadow_caster_masked"),
                compilation_options: Default::default(),
                buffers: &MeshPass::MaskedShadow.buffers(format),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: shadow::CASTER_BIAS,
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &modules.prepass,
                entry_point: Some("fs_shadow_caster_masked"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: target.builds.cache(),
        },
    );
    tracing::debug!(target: LOG_TARGET, pipeline = "masked shadow caster", "built a mesh pipeline");
    pipeline
}

/// The outline hulls' scene prepass pipeline for meshes in `format`: the scene prepass's
/// targets, the outline mask included, with the hulls' front faces culled as in the main pass;
/// or the masked one for alpha-tested anime characters' hulls (M1 C7).
fn build_outline_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    masked: bool,
) -> wgpu::RenderPipeline {
    let (name, pass, layout) = if masked {
        ("outline prepass masked", MeshPass::MaskedOutlinePrepass, target.masked_scene_prepass_layout())
    } else {
        ("outline prepass", MeshPass::OutlinePrepass, target.scene_prepass_layout())
    };
    let mut constants = target.prepass_constants(masked);
    constants.push(target.velocity_constant());
    target.build_prepass(
        device,
        (name, Some(wgpu::Face::Front), target.depth_format()),
        &modules.outline,
        &pass.buffers(format),
        &target.scene_prepass_targets(None),
        (layout, constants.as_slice()),
    )
}

/// The character prepass pipeline for meshes in `format` (skinning outputs are f32): depth, and
/// each pixel's character IDs (M1 C5), on a layout without group 0, which binds what it writes;
/// or the masked one for alpha-tested anime character surfaces (M1 C7), whose layout adds the
/// family's group 3. `hair`'s writes the nearest surface's ID alone (M1 C6). On both `sides`
/// (M1 C8) it culls nothing.
fn build_character_prepass(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    masked: bool,
    hair: bool,
    sides: Sides,
) -> wgpu::RenderPipeline {
    let (name, pass, layout) = if masked {
        ("character prepass masked", MeshPass::MaskedCharacterPrepass, &target.masked_character_layout)
    } else {
        ("character prepass", MeshPass::CharacterPrepass, &target.character_layout)
    };
    let buffers = pass.buffers(format);
    let ids = [Some(wgpu::ColorTargetState {
        format: character_prepass::IDS_FORMAT,
        blend: None,
        write_mask: if hair { character_prepass::HAIR_ID_WRITES } else { wgpu::ColorWrites::ALL },
    })];
    target.build_prepass(
        device,
        (name, sides.cull(), DEPTH_FORMAT),
        &modules.prepass,
        &buffers,
        &ids,
        (layout, target.prepass_constants(masked).as_slice()),
    )
}

/// The eyes-through-hair pipeline of `variant` (a face or eye that writes depth, or an eye's
/// layers, M1 C6) for meshes in `format` (M1 C5): the anime character shader's own vertex stage
/// and its `fs_through_hair`,
/// with the variant's constants, blended by coverage over the hair. It writes the hair's depth
/// from the character prepass, nudged nearer, and tests it with greater-or-equal against the
/// main pass's, so nothing that hides the hair is drawn over, and writes no depth.
fn build_through_hair(
    device: &wgpu::Device,
    target: &PipelineTarget,
    modules: &MeshModules,
    format: PositionFormat,
    variant: SurfaceVariant,
) -> wgpu::RenderPipeline {
    let mut constants = variant.constants();
    constants.extend(target.shadows.iter().flatten());
    // Under MSAA a fading character's eyes cover its surfaces' samples (M1 C7).
    let covered = target.covered(variant.coverage);
    constants.extend(covered);
    constants.extend(target.character_switches.iter().copied());
    constants.extend(target.fog_volumes.iter().copied());
    target.build_with(
        device,
        &target.family_layouts[variant.shading.scene_group()],
        PassDesc {
            name: "through hair",
            fragment: covered.map(|_| "fs_through_hair_covered"),
            module: &modules.character,
            vertex_buffers: &MeshPass::Main.buffers(format),
            cull: Some(wgpu::Face::Back),
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            // Eyes through hair write their depth over the bangs' (M1 C5).
            shader_depth: true,
            blend: Some(TRANSPARENT_BLEND),
            constants: &constants,
            debug: Some(DebugEntries { vertex: None, fragment: "fs_through_hair_debug" }),
        },
    )
}

impl PipelineTarget {
    /// The anime character family's layout: its surfaces and outlines, and the masked scene
    /// prepasses (M1 C7), which bind its group 3.
    fn character_family_layout(&self) -> &wgpu::PipelineLayout {
        &self.family_layouts[Shading::Character(Part::Body).scene_group()]
    }

    /// The scene prepass draws the listed characters among the world's and asks for traced reflections: the
    /// one-sided opaque ones then need a pipeline of their own (`CHARACTERS_APART` in `prepass.wgsl`).
    fn asks_apart(&self) -> bool {
        self.screen_reflections && !self.shares_characters
    }

    /// The plain scene prepass, with the characters' own where they need one.
    fn plain_scene_prepasses(&self) -> impl Iterator<Item = Piece> + use<> {
        let apart = self.asks_apart().then_some(Piece::CharacterScenePrepass);
        std::iter::once(Piece::ScenePrepass).chain(apart)
    }

    /// The plain scene prepass's and plain outline prepass's layout: group 0 the characters', or
    /// [`FrameGroup::Prepass`] where that pass writes the IDs (M6 F4).
    fn scene_prepass_layout(&self) -> &wgpu::PipelineLayout {
        if self.shares_characters { &self.prepass_layouts[0] } else { &self.layout }
    }

    /// The masked ones' (M1 C7), likewise: the anime character family's.
    fn masked_scene_prepass_layout(&self) -> &wgpu::PipelineLayout {
        if self.shares_characters { &self.prepass_layouts[1] } else { self.character_family_layout() }
    }

    /// The scene prepass's colour targets on this renderer ([`scene_prepass_targets`]): a pipeline of
    /// its character section's writes the IDs through `characters` (M6 F4).
    fn scene_prepass_targets(
        &self,
        characters: Option<wgpu::ColorWrites>,
    ) -> Vec<Option<wgpu::ColorTargetState>> {
        scene_prepass_targets(self.velocity, self.shares_characters, characters, self.screen_reflections)
    }

    fn opaque_entry(&self, coverage: Coverage) -> Option<&'static str> {
        (self.isolate_triangles && self.sample_count == 1 && coverage == Coverage::Opaque)
            .then_some("fs_opaque")
    }

    /// The proximity fade's sample count constant for anime character pipelines of `coverage`
    /// (M1 C7), where they write its sample mask: the alpha-tested ones, under MSAA.
    fn covered(&self, coverage: Coverage) -> Option<(&'static str, f64)> {
        (coverage == Coverage::AlphaTest && self.sample_count > 1)
            .then_some((override_constant::FADE_SAMPLES, f64::from(self.sample_count)))
    }

    /// Whether the scene prepass writes velocity, as its programs' pipeline constant.
    fn velocity_constant(&self) -> (&'static str, f64) {
        (override_constant::VELOCITY, f64::from(u8::from(self.velocity)))
    }

    /// A prepass's constants (M1 C7): a masked one's, under MSAA, the main pass's sample count,
    /// so it keeps the pixels where the main pass covers any sample of a fading character.
    fn prepass_constants(&self, masked: bool) -> Vec<(&'static str, f64)> {
        self.covered(Coverage::AlphaTest).filter(|_| masked).into_iter().collect()
    }

    /// A prepass pipeline named `name` with `cull` faces culled, reverse-Z depth written in `depth`'s
    /// format (the scene's, [`Self::depth_format`], or the character prepass's own), no
    /// multisampling (the targets are sampled by later passes), and `color_targets` written by
    /// the `fs_<entry>` entry point when there are any, on `layout` with its pipeline
    /// constants. `name` is the entry points' suffix with spaces as underscores.
    fn build_prepass(
        &self,
        device: &wgpu::Device,
        (name, cull, depth): (&'static str, Option<wgpu::Face>, wgpu::TextureFormat),
        module: &wgpu::ShaderModule,
        vertex_buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
        color_targets: &[Option<wgpu::ColorTargetState>],
        (layout, constants): (&wgpu::PipelineLayout, &[(&str, f64)]),
    ) -> wgpu::RenderPipeline {
        let entry = name.replace(' ', "_");
        let (vs, fs) = (format!("vs_{entry}"), format!("fs_{entry}"));
        let shaders = (vs.as_str(), fs.as_str());
        self.build_prepass_through(
            device,
            (name, cull, depth),
            shaders,
            module,
            vertex_buffers,
            color_targets,
            (layout, constants),
        )
    }

    /// The samples a pixel the main pass's leaf cards are cut by, for foliage's prepasses to keep the pixels it does:
    /// each of the main pass's under alpha-to-coverage, else the whole pixel.
    fn foliage_cut_samples(&self) -> (&'static str, f64) {
        let samples = if self.foliage.covers(self.sample_count) { self.sample_count } else { 1 };
        (foliage::override_constant::SAMPLES, f64::from(samples))
    }

    /// [`Self::build_prepass`] through the entry points `(vs, fs)`.
    #[expect(clippy::too_many_arguments, reason = "build_prepass's, with the entry points")]
    fn build_prepass_through(
        &self,
        device: &wgpu::Device,
        (name, cull, depth): (&'static str, Option<wgpu::Face>, wgpu::TextureFormat),
        (vs, fs): (&str, &str),
        module: &wgpu::ShaderModule,
        vertex_buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
        color_targets: &[Option<wgpu::ColorTargetState>],
        (layout, constants): (&wgpu::PipelineLayout, &[(&str, f64)]),
    ) -> wgpu::RenderPipeline {
        let targets = color_targets.len();
        let compilation_options = wgpu::PipelineCompilationOptions { constants, ..Default::default() };
        tracing::debug!(target: LOG_TARGET, pipeline = name, targets, "building a mesh pipeline");
        let pipeline = self.builds.render(
            device,
            PipelineFamily::Mesh,
            &wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vs),
                    compilation_options: compilation_options.clone(),
                    buffers: vertex_buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: (!color_targets.is_empty()).then_some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fs),
                    compilation_options,
                    targets: color_targets,
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        );
        tracing::debug!(target: LOG_TARGET, pipeline = name, "built a mesh pipeline");
        pipeline
    }

    fn build_with(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        pass: PassDesc<'_>,
    ) -> wgpu::RenderPipeline {
        let family = if self.replay.is_some() { PipelineFamily::Debug } else { PipelineFamily::Mesh };
        self.build_in(device, layout, pass, family)
    }

    /// [`Self::build_with`], filed in the ledger under `family` (M6 V6: the ice's pipelines).
    fn build_in(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        pass: PassDesc<'_>,
        family: PipelineFamily,
    ) -> wgpu::RenderPipeline {
        let entry = pass.name.replace(' ', "_");
        let mut vs = format!("vs_{entry}");
        let mut fs = pass.fragment.map_or_else(|| format!("fs_{entry}"), str::to_owned);
        // The material views' copies draw the anime character family through its debug entry
        // points, which write the values; every other family's write nothing.
        let values = self.replay.as_ref().is_some_and(|target| target.replay == Replay::Values);
        let debug = pass.debug.filter(|_| values);
        if let Some(entries) = debug {
            vs = entries.vertex.map_or(vs, str::to_owned);
            fs = entries.fragment.to_owned();
        }
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: pass.constants, ..Default::default() };
        // A debug view's copy changes the depth, stencil and primitive state alone (`Replay`),
        // and but for the material views' values writes no color: what it gathers is in its
        // depth and stencil. Edges draw as line lists (cull modes are for triangles), and a count
        // of invocations through a stand-in fragment stage that keeps every fragment.
        let mut topology = wgpu::PrimitiveTopology::TriangleList;
        let mut fragment = (pass.module, fs.as_str(), compilation_options.clone());
        // An `Equal` twin keeps ties by the stencil's tie bit (M6 F5); nothing else touches it.
        let twin = pass.depth_compare == wgpu::CompareFunction::Equal;
        debug_assert!(!twin || self.equal_depth, "{}: a twin on a renderer without them", pass.name);
        let (depth_stencil, cull_mode, blend, write_mask) = match &self.replay {
            None => (
                wgpu::DepthStencilState {
                    format: self.depth_format(),
                    depth_write_enabled: Some(pass.depth_write),
                    depth_compare: Some(pass.depth_compare),
                    stencil: if twin { tie_stencil() } else { Default::default() },
                    bias: Default::default(),
                },
                pass.cull,
                pass.blend,
                wgpu::ColorWrites::ALL,
            ),
            Some(target) => {
                let mut cull = pass.cull;
                match target.replay {
                    Replay::Edges => (topology, cull) = (wgpu::PrimitiveTopology::LineList, None),
                    Replay::Invocations => {
                        fragment = (&target.stand_in, "fs_debug_stand_in", Default::default())
                    }
                    Replay::Depth | Replay::Hide | Replay::Count | Replay::Tag | Replay::Values => {}
                }
                let depth_stencil = target.replay.depth_stencil(target.depth_format, &pass);
                let writes =
                    if debug.is_some() { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() };
                (depth_stencil, cull, None, writes)
            }
        };
        let color_targets = [Some(wgpu::ColorTargetState { format: self.color_format, blend, write_mask })];
        let (pipeline, samples) = (pass.name, self.sample_count);
        tracing::debug!(target: LOG_TARGET, pipeline, samples, constants = ?pass.constants, "building a mesh pipeline");
        let (fragment_module, fragment_entry, fragment_options) = fragment;
        let built = self.builds.render(
            device,
            family,
            &wgpu::RenderPipelineDescriptor {
                label: Some(pass.name),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: pass.module,
                    entry_point: Some(&vs),
                    compilation_options,
                    buffers: pass.vertex_buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(depth_stencil),
                multisample: wgpu::MultisampleState { count: self.sample_count, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: fragment_module,
                    entry_point: Some(fragment_entry),
                    compilation_options: fragment_options,
                    targets: &color_targets,
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        );
        tracing::debug!(target: LOG_TARGET, pipeline, "built a mesh pipeline");
        built
    }
}

/// The index of `format` in [`PositionFormat::ALL`].
pub(crate) fn format_index(format: PositionFormat) -> usize {
    PositionFormat::ALL.iter().position(|&f| f == format).expect("ALL lists every format")
}

/// What a fading character draws through, for every opaque anime character surface `has` says is built
/// ([`Pipelines::prepare_fades`]).
fn fade_draws(has: &dyn Fn(Piece) -> bool) -> Vec<Drawn> {
    SurfaceVariant::ALL
        .into_iter()
        .filter(|variant| {
            matches!(variant.shading, Shading::Character(_)) && variant.coverage == Coverage::Opaque
        })
        .filter(|&variant| has(Piece::Surface(variant)))
        .map(|variant| Drawn {
            variant: variant.with_coverage(Coverage::AlphaTest),
            surface: true,
            through_hair: variant.through_hair_index().is_some_and(|index| has(Piece::ThroughHair(index))),
        })
        .collect()
}

/// What an opaque environment surface near the eye draws through, if `has` says one is built
/// ([`Pipelines::prepare_solid_fades`]).
fn near_draw(has: &dyn Fn(Piece) -> bool) -> Option<Drawn> {
    has(Piece::Surface(SurfaceVariant::environment(Coverage::Opaque))).then_some(Drawn {
        variant: SurfaceVariant::NEAR,
        surface: true,
        through_hair: false,
    })
}

/// Adds what `draw` draws through that `has` says isn't built, and isn't in `pieces` already, to `pieces`
/// ([`MeshPipelines::missing`]): against a format's pipelines as built, or as they will be once a plan is built
/// ([`Pipelines::warm`]).
fn missing_pieces(
    has: &dyn Fn(Piece) -> bool,
    draw: Drawn,
    (casters, scene_prepass, equal, shares_characters): (bool, bool, bool, bool),
    pieces: &mut Vec<Piece>,
) {
    let add = |pieces: &mut Vec<Piece>, piece| {
        if !pieces.contains(&piece) {
            pieces.push(piece);
        }
    };
    let Drawn { variant, surface, through_hair } = draw;
    // The near surfaces have a pipeline of their own in the scene prepass alone.
    if variant == SurfaceVariant::NEAR {
        let own = Piece::Surface(variant.drawn_through(MainDepth::Own));
        let twin = Piece::EqualSurface(variant.drawn_through(MainDepth::FromPrepass));
        for (wanted, piece) in [(true, own), (equal, twin), (scene_prepass, Piece::NearScenePrepass)] {
            if wanted && !has(piece) {
                add(pieces, piece);
            }
        }
        return;
    }
    let coverage = variant.coverage;
    if surface && !has(Piece::Surface(variant)) {
        add(pieces, Piece::Surface(variant));
        // Transparent surfaces and the environment have no outline; every part shares its
        // coverage's.
        if SurfaceVariant::OUTLINED.contains(&variant) && !has(Piece::Outline(coverage)) {
            add(pieces, Piece::Outline(coverage));
        }
        if SurfaceVariant::CHARACTER_ALPHA_TEST.contains(&variant) && !has(Piece::Masked) {
            add(pieces, Piece::Masked);
        }
        if SurfaceVariant::CHARACTER_ALPHA_TEST.contains(&variant) && casters && !has(Piece::MaskedCaster) {
            add(pieces, Piece::MaskedCaster);
        }
        if variant.shading == Shading::Foliage && casters && !has(Piece::FoliageCaster(coverage)) {
            add(pieces, Piece::FoliageCaster(coverage));
        }
        if variant.two_sided && coverage != Coverage::Transparent {
            let hair = variant.shading == Shading::Character(Part::Hair);
            let piece = Piece::TwoSidedCharacterPrepass { coverage, hair };
            if !has(piece) {
                add(pieces, piece);
            }
        }
        if scene_prepass {
            missing_scene_prepass_pieces(has, variant, shares_characters, pieces);
        }
    }
    if surface && equal && variant.shares_prepass_depth() {
        if !has(Piece::EqualSurface(variant)) {
            add(pieces, Piece::EqualSurface(variant));
        }
        if SurfaceVariant::OUTLINED.contains(&variant) && !has(Piece::EqualOutline(coverage)) {
            add(pieces, Piece::EqualOutline(coverage));
        }
    }
    if through_hair
        && let Some(index) = variant.through_hair_index()
        && !has(Piece::ThroughHair(index))
    {
        add(pieces, Piece::ThroughHair(index));
    }
}

/// Adds what `variant`'s surface and hull draw through in the scene prepass, beyond the format's plain pipeline,
/// that `has` says isn't built and isn't in `pieces` already, to `pieces` ([`MeshPipelines::missing_scene_prepass`]).
fn missing_scene_prepass_pieces(
    has: &dyn Fn(Piece) -> bool,
    variant: SurfaceVariant,
    shares_characters: bool,
    pieces: &mut Vec<Piece>,
) {
    let coverage = variant.coverage;
    let mut add = |piece| {
        if !has(piece) && !pieces.contains(&piece) {
            pieces.push(piece);
        }
    };
    if SurfaceVariant::OUTLINED.contains(&variant) {
        add(Piece::OutlinePrepass);
    }
    if SurfaceVariant::CHARACTER_ALPHA_TEST.contains(&variant) {
        add(Piece::MaskedScenePrepass);
        add(Piece::MaskedOutlinePrepass);
    }
    if variant.shading == Shading::Foliage {
        add(Piece::FoliagePrepass(coverage));
    }
    if variant == SurfaceVariant::ENVIRONMENT_ALPHA_TEST {
        add(Piece::EnvironmentPrepass);
    }
    if variant.two_sided && coverage != Coverage::Transparent {
        add(Piece::TwoSidedScenePrepass(coverage));
    }
    if shares_characters && let Some(shared) = SharedPrepass::of(variant) {
        add(Piece::Shared(shared));
    }
}

#[cfg(test)]
mod tests {
    use sapphire_rhi::wgpu::naga;

    use super::*;

    #[test]
    fn canceled_mesh_batches_never_return_partial_pipeline_sets() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let cancel = Cancel::default();
        let calls = AtomicU32::new(0);
        let builds = || {
            (0..4).map(|_| {
                || {
                    calls.fetch_add(1, Ordering::Relaxed);
                    cancel.set();
                }
            })
        };
        assert!(mesh_batch(BuildOn::ThisThread, builds(), &cancel).is_none());
        assert!(mesh_batch(BuildOn::Jobs, builds(), &cancel).is_none());
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let builds = (0..4).map(|i| move || i);
        let built = mesh_batch(BuildOn::Jobs, builds, &Cancel::default());
        assert_eq!(built, Some(vec![0, 1, 2, 3]));
    }

    /// The sampled textures and storage buffers `stage` binds across a pipeline layout's `groups`,
    /// as wgpu counts them against the device's limits: by each entry's visibility.
    fn bound(groups: &[Vec<wgpu::BindGroupLayoutEntry>], stage: wgpu::ShaderStages) -> (u32, u32) {
        let visible = groups.iter().flatten().filter(|entry| entry.visibility.contains(stage));
        visible.fold((0, 0), |(textures, buffers), entry| match entry.ty {
            wgpu::BindingType::Texture { .. } => (textures + 1, buffers),
            wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { .. }, .. } => {
                (textures, buffers + 1)
            }
            _ => (textures, buffers),
        })
    }

    /// The shipped pipelines read the cover patches' lattice from the window where their tier does (M6 V5e): on each
    /// shipped tier, as shipped, hashing and under the window's arm, terrain's and the environment's covered surfaces
    /// and weathered foliage whose snow lies take `COVER_WINDOW` exactly when the tier draws the cover and reads the
    /// window, and dry foliage never does. Mobile-High alone reads it as shipped since the window's kill line took the
    /// other tiers back to the hash (line 78). The window and the hash draw the same bytes, so no frame can tell a
    /// wiring that never reaches the pipelines from one that does.
    #[test]
    fn the_cover_pipelines_read_the_window_where_the_tier_does() {
        use crate::cover_surfaces::CoverLattice;
        use crate::quality::{TierId, TierTable};
        let window = (crate::cover_surfaces::lattice::CONSTANT, 1.0);
        let tiers = TierTable::shipped();
        let (mut read, mut snowy_read) = (0, 0);
        for tier in TierId::ALL {
            let shipped = tiers.get(tier).render_settings();
            for lattice in [shipped.cover_surfaces.lattice, CoverLattice::Hash, CoverLattice::Window] {
                let cover_surfaces = CoverSurfaceSettings { lattice, ..shipped.cover_surfaces };
                let cover = CoverConstants::of(&cover_surfaces, &shipped.snow_press);
                let reads = cover_surfaces.cover && lattice == CoverLattice::Window;
                read += u32::from(reads);
                let mut covered = Vec::new();
                cover.covered(&mut covered);
                // Built only on a tier that draws the cover.
                if cover_surfaces.cover {
                    assert_eq!(covered.contains(&window), reads, "{tier:?} {lattice:?}: covered {covered:?}");
                }
                let weather = shipped.foliage.weather;
                let mut snowy = Vec::new();
                cover.foliage(weather, true, &mut snowy);
                let snows = weather.snows(cover_surfaces.cover);
                assert_eq!(
                    snowy.contains(&window),
                    reads && snows,
                    "{tier:?} {lattice:?}: weathered {snowy:?}"
                );
                snowy_read += u32::from(reads && snows);
                let mut dry = Vec::new();
                cover.foliage(weather, false, &mut dry);
                assert!(dry.is_empty(), "{tier:?} {lattice:?}: dry foliage takes no weather");
            }
        }
        assert_eq!(read, 1 + 4, "Mobile-High reads the window as shipped, and every tier under its arm");
        assert!(snowy_read > 0, "some tier's foliage lays snow");
    }

    /// The slots each mesh family's surfaces leave free (M5 L1), (sampled textures, storage
    /// buffers) per stage, against the device's floor (`sapphire_rhi` asks for wgpu's downlevel
    /// defaults for both: 16 and 4 a stage). A package that takes a slot changes its number here.
    /// Before the frame group split every family bound one group 0: the anime character family's
    /// fragment stage had none of either free, and every other family two textures and the
    /// storage buffer fewer than here.
    #[test]
    fn each_family_counts_the_binding_slots_it_leaves_free() {
        use wgpu::ShaderStages as S;
        let limits = wgpu::Limits::downlevel_defaults();
        let free = |family: MaterialFamily, stage| {
            let groups = [
                frame_entries(FrameGroup::of(family), ProbeRead::Faces),
                vec![view_entry()],
                scene_entries(family),
                material_entries(family),
            ];
            let (textures, buffers) = bound(&groups, stage);
            let left =
                |limit: u32, used| limit.checked_sub(used).unwrap_or_else(|| panic!("{family} {stage:?}"));
            (
                left(limits.max_sampled_textures_per_shader_stage, textures),
                left(limits.max_storage_buffers_per_shader_stage, buffers),
            )
        };
        assert_eq!(
            MESH_FAMILIES,
            [
                MaterialFamily::AnimeCharacter,
                MaterialFamily::Environment,
                MaterialFamily::FogCard,
                MaterialFamily::Foliage
            ]
        );
        // M6 W7's shelter map took one of the world's, and W10's traced reflections (binding 25) the world's next,
        // the environment's last, and the anime character's last (m6-plan §5). M6 V8b's trenches read deep snow's
        // press as a storage buffer (binding 26), the environment's last and each other world family's.
        assert_eq!(MESH_FAMILIES.map(|family| free(family, S::FRAGMENT)), [(0, 0), (0, 0), (3, 0), (3, 0)]);
        // M6 W15b's interaction buffer took two of foliage's vertex textures (the trail and last frame's), and V8a's
        // press in it a third, which V8c gave back (nothing read it).
        assert_eq!(MESH_FAMILIES.map(|family| free(family, S::VERTEX)), [(16, 2), (14, 2), (14, 2), (12, 2)]);
        // The sky binds its own frame group (the world's but for the shelter map, M6 W7), the view, its own group 2
        // (its uniforms and the storm's noise, M6 Y4) and its material's textures: every texture of the stage.
        let sky = [
            frame_entries(FrameGroup::Sky, ProbeRead::Faces),
            vec![view_entry()],
            crate::sky::group_entries().to_vec(),
            material_entries(MaterialFamily::Sky),
        ];
        let (textures, buffers) = bound(&sky, S::FRAGMENT);
        assert_eq!(
            (
                limits.max_sampled_textures_per_shader_stage - textures,
                limits.max_storage_buffers_per_shader_stage - buffers
            ),
            (0, 2),
            "the sky's fragment stage"
        );
        // Water binds the world's frame group, the view, its body's group 2 (the ring events at points its storage
        // buffer, M6 W5) and its material's: every texture of the stage and, with M6 V8b's trenches in the world's
        // group, every storage buffer. H6b and H4 build on that group.
        let water = [
            frame_entries(FrameGroup::World, ProbeRead::Faces),
            vec![view_entry()],
            crate::water::group_entries().to_vec(),
            material_entries(MaterialFamily::Water),
        ];
        let (textures, buffers) = bound(&water, S::FRAGMENT);
        assert_eq!(
            (
                limits.max_sampled_textures_per_shader_stage - textures,
                limits.max_storage_buffers_per_shader_stage - buffers
            ),
            (0, 0),
            "water's fragment stage"
        );
    }

    /// The group 0 bindings `program`'s render entry points read, by entry point, as wgpu checks a
    /// pipeline's layout against them: whatever the entry point can reach, whatever its constants.
    fn frame_reads(program: Program) -> Vec<(String, Vec<u32>)> {
        let module =
            shaders::validate(program, &ShaderSources::compiled_in()).expect("compiled-in shaders validate");
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validated above");
        let render = |stage| matches!(stage, naga::ShaderStage::Vertex | naga::ShaderStage::Fragment);
        let entry_points = module.entry_points.iter().enumerate().filter(|(_, entry)| render(entry.stage));
        entry_points
            .map(|(index, entry)| {
                let uses = info.get_entry_point(index);
                let reads = module.global_variables.iter().filter_map(|(handle, global)| {
                    let binding = global.binding.as_ref()?;
                    (binding.group == 0 && !uses[handle].is_empty()).then_some(binding.binding)
                });
                (entry.name.clone(), reads.collect())
            })
            .collect()
    }

    /// Every pipeline built on a frame group binds everything its shaders read of group 0 (M5 L1),
    /// so a shader that starts reading a binding its group leaves out fails here, without a GPU;
    /// and each group leaves out what its family doesn't read: the characters the probe atlas,
    /// bricks and GTAO, the world the characters' entries and their prepass's depth and IDs.
    #[test]
    fn each_frame_group_binds_what_its_shaders_read() {
        let groups = [
            (FrameGroup::Characters, &[Program::AnimeCharacter, Program::Outline, Program::Prepass][..]),
            (
                FrameGroup::World,
                &[
                    Program::Environment,
                    Program::Foliage,
                    Program::FogCard,
                    Program::Vfx,
                    Program::VfxMesh,
                    Program::VfxDecal,
                    Program::VfxStateless,
                    Program::DebugView,
                    // The water's (M6 W3b), which reads the shelter map for the rain's rings (M6 H6).
                    Program::Water,
                ],
            ),
        ];
        for (group, programs) in groups {
            let mut read = Vec::new();
            for &program in programs {
                for (entry, reads) in frame_reads(program) {
                    for binding in reads {
                        assert!(
                            group.binds(binding),
                            "{program:?} {entry} reads binding {binding}, which {group:?} leaves out"
                        );
                        read.push(binding);
                    }
                }
            }
            let bound =
                frame_entries(group, ProbeRead::Faces).iter().map(|entry| entry.binding).collect::<Vec<_>>();
            let unread: Vec<u32> = bound.into_iter().filter(|binding| !read.contains(binding)).collect();
            assert_eq!(unread, [] as [u32; 0], "{group:?} binds what none of its shaders reads");
        }
        // The sky's own group, the world's less the shelter map, binds whatever the sky reads.
        for (entry, reads) in frame_reads(Program::Sky) {
            for binding in reads {
                assert!(FrameGroup::Sky.binds(binding), "the sky's {entry} reads binding {binding}");
            }
        }
    }

    #[test]
    fn static_permutations_are_at_most_eight_bits_and_pick_one_part() {
        let all = Permutation::ALL.iter().fold(0u8, |all, bit| {
            assert_eq!((bit.0.count_ones(), all & bit.0), (1, 0), "one bit each, distinct");
            all | bit.0
        });
        assert_eq!(
            all.count_ones(),
            8,
            "the plan's eight bits, the layers and two sides for skinned and morph"
        );
        // Eyes through hair adds a pass, not a permutation: the variant stays the part's.
        for (flags, part) in [
            (MaterialFlags::empty(), Part::Body),
            (MaterialFlags::FACE, Part::Face),
            (MaterialFlags::HAIR, Part::Hair),
            (MaterialFlags::EYE, Part::Eye),
            (MaterialFlags::FACE | MaterialFlags::THROUGH_HAIR, Part::Face),
            (MaterialFlags::EYE | MaterialFlags::THROUGH_HAIR, Part::Eye),
        ] {
            let variant = Permutation::new(flags).surface();
            assert_eq!(variant, SurfaceVariant::character(Coverage::Opaque, part), "{flags:?}");
        }
        let eye = Permutation::new(MaterialFlags::EYE | MaterialFlags::ALPHA_TEST).surface();
        assert_eq!(eye, SurfaceVariant::character(Coverage::AlphaTest, Part::Eye));
        // An eye's blended layers (M1 C6) are the eye × transparent variant, through hair too.
        for flags in [MaterialFlags::empty(), MaterialFlags::THROUGH_HAIR] {
            let layers = Permutation::new(MaterialFlags::EYE | MaterialFlags::TRANSPARENT | flags);
            assert_eq!(layers.surface(), SurfaceVariant::EYE_LAYERS, "{flags:?}");
        }
        // The layers (M1 C7) are a variant of their own for every part but eyes, which always
        // compile them in: an eye's layers draw in one variant, in their order.
        for part in Part::ALL {
            let flags =
                [MaterialFlags::empty(), MaterialFlags::FACE, MaterialFlags::HAIR, MaterialFlags::EYE]
                    [part.index()]
                    | MaterialFlags::LAYERS;
            let variant = Permutation::new(flags).surface();
            assert_eq!(variant, SurfaceVariant::layered(Coverage::Opaque, part), "{part:?}");
            assert!(variant.layers && variant.constants().contains(&(override_constant::LAYERS, 1.0)));
            let plain = SurfaceVariant::character(Coverage::Opaque, part);
            assert_eq!(plain == variant, part == Part::Eye, "{part:?}");
        }
        // Every variant has its own index, in drawing order, and the sets hold what they say.
        for (index, variant) in SurfaceVariant::ALL.into_iter().enumerate() {
            assert_eq!(variant.index(), index, "{variant:?}");
            assert_eq!(variant.shading.receives_shadows(), variant != SurfaceVariant::FOG_CARD);
            let character = matches!(variant.shading, Shading::Character(_));
            let depth = variant.coverage != Coverage::Transparent;
            assert_eq!(
                SurfaceVariant::DEPTH_WRITING.contains(&variant),
                depth && variant.shading != Shading::FogCard
            );
            assert_eq!(SurfaceVariant::CHARACTER_DEPTH_WRITING.contains(&variant), character && depth);
            assert_eq!(
                SurfaceVariant::TRANSPARENT.contains(&variant),
                !depth && variant != SurfaceVariant::FOG_CARD
            );
            let hair = variant.shading == Shading::Character(Part::Hair);
            let prepass = [
                &SurfaceVariant::CHARACTER_OPAQUE_BUT_HAIR[..],
                &SurfaceVariant::CHARACTER_ALPHA_TEST_BUT_HAIR,
                &SurfaceVariant::TWO_SIDED_OPAQUE_BUT_HAIR,
                &SurfaceVariant::TWO_SIDED_ALPHA_TEST_BUT_HAIR,
                &SurfaceVariant::HAIR_OPAQUE,
                &SurfaceVariant::HAIR_ALPHA_TEST,
                &SurfaceVariant::TWO_SIDED_HAIR_OPAQUE,
                &SurfaceVariant::TWO_SIDED_HAIR_ALPHA_TEST,
            ];
            let drawn = prepass.iter().filter(|set| set.contains(&variant)).count();
            assert_eq!(drawn, usize::from(character && depth), "{variant:?} in one character prepass set");
            assert!(!hair || !SurfaceVariant::CHARACTER_OPAQUE_BUT_HAIR.contains(&variant));
            // Every depth-writing variant but foliage's is in one of the scene prepass's sets.
            let scene = [
                &SurfaceVariant::UNMASKED_SHARED_DEPTH[..],
                &SurfaceVariant::ONE_SIDED_ALPHA_TEST,
                &SurfaceVariant::TWO_SIDED_OPAQUE,
                &SurfaceVariant::TWO_SIDED_ALPHA_TEST,
                &[SurfaceVariant::ENVIRONMENT_ALPHA_TEST],
                &SurfaceVariant::NEAR_SCENE_PREPASS,
            ];
            let drawn = scene.iter().filter(|set| set.contains(&variant)).count();
            let shared = depth && !matches!(variant.shading, Shading::Foliage | Shading::FogCard);
            assert_eq!(drawn, usize::from(shared), "{variant:?} in one scene prepass set");
            assert_eq!(SurfaceVariant::SHARED_DEPTH.contains(&variant), shared, "{variant:?}");
            // Only anime characters draw both sides (M1 C8), and a variant's twin differs from it
            // by its sides alone.
            assert!(!variant.two_sided || character, "{variant:?}");
            if character {
                let twin = if variant.two_sided { variant.one_sided() } else { variant.with_two_sided() };
                assert_eq!(twin.index().abs_diff(index), SurfaceVariant::CHARACTER_PARTS, "{variant:?}");
                assert_eq!(
                    (twin.coverage, twin.shading, twin.layers),
                    (variant.coverage, variant.shading, variant.layers)
                );
            }
            // A two-sided transparent variant has no draws.
            let draws_through = SurfaceVariant::DRAWS_THROUGH_HAIR.contains(&variant);
            let drawn = depth || !variant.two_sided;
            assert_eq!(draws_through, drawn && variant.through_hair_index().is_some(), "{variant:?}");
        }
        assert_eq!(SurfaceVariant::DEPTH_WRITING, SurfaceVariant::ALL[..34]);
        assert!(SurfaceVariant::EYE_LAYERS.through_hair_index().is_some());
        assert!(!SurfaceVariant::CHARACTER_DEPTH_WRITING.contains(&SurfaceVariant::EYE_LAYERS));
        assert!(SurfaceVariant::THROUGH_HAIR.iter().all(|variant| variant.through_hair_index().is_some()));
        // The nine shadings at three coverages: the anime character's four parts, three of them
        // with the layers too (eyes always have them), on one side or both, the environment, its
        // near surfaces and foliage; and fog cards.
        assert_eq!(SurfaceVariant::ALL.len(), 3 * (2 * (4 + 3) + 3) + 1, "and fog cards");
    }

    #[test]
    fn double_sided_materials_draw_both_sides_unless_they_blend() {
        for part_flag in
            [MaterialFlags::empty(), MaterialFlags::FACE, MaterialFlags::HAIR, MaterialFlags::EYE]
        {
            for coverage_flag in [MaterialFlags::empty(), MaterialFlags::ALPHA_TEST] {
                for layers in [MaterialFlags::empty(), MaterialFlags::LAYERS] {
                    let flags = part_flag | coverage_flag | layers;
                    let one = Permutation::new(flags).surface();
                    let two = Permutation::new(flags | MaterialFlags::DOUBLE_SIDED).surface();
                    assert!(!one.two_sided && two.two_sided, "{flags:?}");
                    assert_eq!(two.one_sided(), one, "{flags:?}");
                    assert!(two.constants().contains(&(override_constant::TWO_SIDED, 1.0)));
                    assert!(!one.constants().iter().any(|&(name, _)| name == override_constant::TWO_SIDED));
                    assert_eq!(two.through_hair_index(), one.through_hair_index(), "{flags:?}");
                    assert_eq!(
                        MainPipeline::of(two, DrawSet::Outlines),
                        MainPipeline::of(one, DrawSet::Outlines)
                    );
                    assert_eq!(
                        MainPipeline::of(two, DrawSet::ThroughHair),
                        MainPipeline::of(one, DrawSet::ThroughHair)
                    );
                    assert_ne!(
                        MainPipeline::of(two, DrawSet::Surfaces),
                        MainPipeline::of(one, DrawSet::Surfaces)
                    );
                }
            }
            // Blended surfaces keep culling back faces: they draw unsorted.
            let flags = part_flag | MaterialFlags::TRANSPARENT;
            let blended = Permutation::new(flags | MaterialFlags::DOUBLE_SIDED).surface();
            assert_eq!(blended, Permutation::new(flags).surface(), "{flags:?}");
        }
    }

    #[test]
    fn eyes_through_hair_draw_under_their_layers_on_either_side() {
        // Through hair an eye and its layers lie at the hair's depth and blend without writing
        // it, so their order alone stacks the layers on the eye (review WI-001): the layers last.
        let order = SurfaceVariant::DRAWS_THROUGH_HAIR;
        assert_eq!(order.last(), Some(&SurfaceVariant::EYE_LAYERS));
        assert_eq!(order.iter().filter(|&&variant| variant == SurfaceVariant::EYE_LAYERS).count(), 1);
        // Each face or eye, then its two-sided twin (M1 C8), in the pipelines' order: two-sidedness
        // never moves a draw past another kind's, so an opaque eye stays under an alpha-tested one.
        let pipelines = order.map(|variant| variant.through_hair_index().expect("draws through hair"));
        assert!(pipelines.is_sorted(), "{order:?}");
        for base in &SurfaceVariant::THROUGH_HAIR[..SurfaceVariant::THROUGH_HAIR.len() - 1] {
            assert!(order.contains(base) && order.contains(&base.with_two_sided()), "{base:?}");
        }
    }

    /// Foliage's twin for a weather is built from a target of the weather it is keyed by, so the key reads back as
    /// weathered exactly where the frame's weather does, on every tier's foliage weather with the cover on and off,
    /// and is its own key (M6 W28-fix: with the cover off, a wet frame's key read back bare, and a load that kept the
    /// weathers built the bare pipeline again as its wet twin).
    #[test]
    fn foliage_s_weather_reads_back_as_its_frame_s() {
        for foliage in [FoliageWeather::Off, FoliageWeather::Snow, FoliageWeather::SnowAndWet] {
            for cover in [false, true] {
                for weather in SurfaceWeather::ALL {
                    let key = weather.for_foliage(foliage, cover);
                    let takes = foliage.takes(cover, weather.wet, weather.covered);
                    let what = format!("{foliage:?}, cover {cover}, {weather:?}: {key:?}");
                    assert_eq!(foliage.takes(cover, key.wet, key.covered), takes, "{what}");
                    assert_eq!(key.for_foliage(foliage, cover), key, "{what}");
                    assert_eq!(key == SurfaceWeather::default(), !takes, "{what}");
                }
            }
        }
    }
}
