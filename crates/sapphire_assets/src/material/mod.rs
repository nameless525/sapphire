//! Materials as assets (M1 A3): RON documents, one type per material family, cooked into
//! [`Material`]s, rkyv archives in `sapphire_serialize`'s cooked envelope (`.smat`).
//!
//! # Families
//!
//! | Family | Document | GPU block | Texture slots | Shaders |
//! |---|---|---|---|---|
//! | Anime character | [`AnimeCharacterMaterial`] | [`AnimeCharacterParams`], 1872 B | base color, control, normal, ramp, face shadow, surface mask, matcap, expression | the anime character shader, its outlines and its eyes through hair (C1 grows it) |
//! | Environment (stylized GGX) | [`EnvironmentMaterial`] | [`EnvironmentParams`], 144 B | base color, normal, mask, terminator band, emission | the environment shader (M1 W4), on meshes beside the anime character family |
//! | Foliage | [`FoliageMaterial`] | [`FoliageParams`], 224 B | base color, mask | the foliage shader (M1 W6), on static meshes with a foliage stream |
//! | Sky | [`SkyMaterial`] | [`SkyParams`], 96 B | moon, stars, Milky Way, clouds, cirrus, nebula | the sky (W2), which reads the block on the CPU |
//! | Fog card | [`FogCardMaterial`] | [`FogCardParams`], 80 B | map | the fog card shader (M1 W3), on meshes |
//! | Water | [`WaterMaterial`] | [`WaterParams`], 384 B | band map, normal map | the water shader (M6 W3b), over a body's cooked surface, which reads the block on the CPU |
//! | Terrain | [`TerrainMaterial`] | [`TerrainParams`], 224 B | none (the layer table supplies the textures) | the terrain shader (M6 W13b), on terrain patches |
//!
//! Each document is a `Versioned` type with a stable name under `sapphire::render`
//! (`(type: "sapphire::render::AnimeCharacterMaterial", version: 2, data: (...))`), registered
//! for loading by name ([`register_types`]: hot reload, live link, the editor). Fields left out
//! take their defaults, so a family gains fields without a schema version; a field whose
//! meaning changes bumps the document's version, and older documents load through a typed
//! upgrade from a frozen copy of their version's type (the anime character family's rim, M1
//! C5). Colors are linear,
//! as glTF factors are. Textures are referenced by [`AssetId`], never by path (rule R5); each
//! family's `TEXTURE_SLOTS` says what each slot must hold ([`TextureUsage`]), which the cook
//! checks against the texture's class.
//!
//! # Cooked materials
//!
//! A [`Material`] is what the renderer uploads: the family, the permutation-relevant
//! [`MaterialFlags`], the family's GPU parameter block exactly as its shaders read it, and per
//! texture slot the texture bound there with the swizzle that texture was cooked with. The
//! renderer copies the block into its slot of the family's material buffer byte for byte and
//! binds the textures (its group 3); [`Material::from_document`] packs it. The block layouts are
//! `#[repr(C)]` structs here, mirrored in WGSL (`sapphire_render/shaders/materials.wgsl`) and
//! checked against naga's layout of that source.
//!
//! - **Swizzles reach the shader in the block.** ASTC stores two-channel data as luminance plus
//!   alpha (swizzle `ra01`, A2); every block's `swizzles` field holds one 12-bit code per slot
//!   ([`swizzle_code`]), which shaders apply after sampling, so both cooks read the same logical
//!   channels. The cook takes each code from the cooked texture itself, which is why a
//!   material's cache key depends on its textures' keys; the renderer checks the textures it
//!   binds against the recorded swizzles.
//! - **Bound slots** set bit `i` of the block's `modes.x`, so shaders skip unbound ones on a
//!   branch. [`Material::read`] checks both against the bindings, and that every float in the
//!   block is finite.
//! - A block whose layout or packing changes bumps [`Material::VERSION`], so every material
//!   recooks, and with it `Mesh::VERSION` whenever a generated material's block can change, since
//!   meshes embed generated materials (a compile-time check pairs the two).
//! - **Rates on the shaders' clock pack as whole cycles an hour** ([`whole_cycles`], review
//!   RS-003). Shaders read presentation time wrapped to [`SHADER_TIME_PERIOD`] ([`shader_time`]),
//!   so a rate with a fraction of a cycle left over at the wrap would jump there. Packing moves an
//!   authored rate by at most 1/7200 Hz (emission's breaths, a highlight's sparkle) or 1/3600 Hz (a
//!   highlight's drift, whose second axis turns 1.5 times as fast).
//!
//! # Meshes and their materials
//!
//! **Decision (M1 A3):** a mesh's material slots are named after the source's materials (glTF
//! material names), and each slot either embeds a material the importer generated from the
//! source or names a material asset by ID ([`SlotMaterial`](crate::mesh::SlotMaterial)). The
//! glTF importer generates anime character materials from base color factors and the material
//! extras the Blender workflow exports, so every glTF draws as authored with no setup (the
//! sample mannequin's five materials carry over exactly). A mesh's sidecar binds slots to
//! material documents by name (`materials: {"Skin": "<id>"}`), for materials an artist authors
//! with ramps, control and face maps. Why:
//!
//! - **It fits VRM (A6):** the importer maps MToon onto generated anime character materials, and
//!   the look-dev character's slots bind to documents that use A7's authored ramps, control maps
//!   and SDF face maps.
//! - **One material path at runtime:** embedded and standalone materials are the same
//!   [`Material`], uploaded the same way. A mesh's referenced materials load as dependencies
//!   before it, once packs resolve IDs (A4).
//! - **Edits stay cheap:** a material asset is its own file, so editing it recooks only it and
//!   updates one slot of the material buffer (hot reload, A8; live link, A9). Importers never
//!   write sources, and a cook never rewrites a sidecar.
//! - **Generated materials reference no textures,** so a mesh never depends on a texture's
//!   cook. Textured materials are documents: VRM import (A6) extracts a file's images as texture
//!   sources and its textured MToon materials as documents, bound in the mesh's sidecar, while
//!   generated materials, from MToon's factors, cover its untextured slots. Packing a generated
//!   material that names a texture is an error.
//!
//! # Later milestones
//!
//! - Ramp texture arrays, once texture arrays exist (A2): ramps are one 2D texture of 16 rows
//!   today, which the anime character shader (C1) reads by region and time of day.

mod character;
mod common;
mod environment;
mod fog_card;
mod foliage;
mod sky;
mod terrain;
mod water;

use std::fmt;
use std::ops::{BitOr, BitOrAssign};

use bevy_reflect::TypePath;
use sapphire_reflect::{TypeRegistry, Versioned};
use sapphire_serialize::DocumentError;
pub use sapphire_serialize::cooked::AlignedVec;
use sapphire_serialize::cooked::CookedError;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use self::character::{
    AnimeCharacterMaterial, AnimeCharacterParams, AnimeCharacterRegion, BandDiffuse, CharacterLayerRegion,
    CharacterRegion, CharacterSurface, DiffuseMode, Dissolve, Emission, EyeLayer, EyeShading,
    FabricDirection, FaceShading, GLASS_MIN_COVER, HairHighlight, HairShading, HairShadow, HairTransmission,
    HighlightMotion, HighlightStyle, IrisShape, LightSplit, Matcap, MatcapBlend, MatcapChannel, MergedSkin,
    Outline, OutlineCurve, RampDiffuse, RegionGi, RegionMatcap, Rim, Specular, SpecularModel, Stockings,
    ThroughHair,
};
pub use self::common::{
    AlphaMode, DistanceStylization, SHADER_TIME_PERIOD, SWIZZLE_BITS, shader_hours, shader_time,
    swizzle_code, whole_cycles,
};
use self::common::{GpuBlock, bound_bits, pack_swizzles};
pub use self::environment::{EnvironmentMaterial, EnvironmentParams, Terminator, TerminatorBand};
pub use self::fog_card::{CardFacing, FogCardMaterial, FogCardParams};
pub use self::foliage::{
    FoliageGradient, FoliageMaterial, FoliagePalette, FoliageParams, MAX_PALETTE_TINTS, MAX_PALETTES,
    MAX_TINTS, Translucency, Wind, pack_tint, tint_index,
};
pub use self::sky::{CloudLayer, CloudShading, Disc, Moon, SkyMaterial, SkyParams, Stars};
pub use self::terrain::{
    TERRAIN_LAYERS, TerrainBlend, TerrainLayerLook, TerrainMaterial, TerrainParams, TerrainSlope,
};
pub use self::water::{
    DepthBands, DetailNormal, FOAM_BANK, Flow, Foam, GerstnerWave, Highlight, MAX_BAND_ROW, MAX_FLOW_SPEED,
    MAX_HIGHLIGHT_STEPS, Ripples, Sparkles, WaterMaterial, WaterParams, Waves, band_color, depth_alpha,
    foam_cover,
};
use crate::AssetId;
use crate::texture::Swizzle;

/// Conventional file extension for cooked materials.
pub const MATERIAL_EXTENSION: &str = "smat";

/// Registers every material document, so `sapphire_serialize::from_ron_dynamic` loads them by
/// type name.
pub fn register_types(registry: &mut TypeRegistry) {
    registry.register::<AnimeCharacterMaterial>();
    registry.register::<EnvironmentMaterial>();
    registry.register::<FoliageMaterial>();
    registry.register::<SkyMaterial>();
    registry.register::<FogCardMaterial>();
    registry.register::<WaterMaterial>();
    registry.register::<TerrainMaterial>();
}

/// The material families. Each has a document type, a GPU block and texture slots of its own.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    rkyv::Portable,
    rkyv::bytecheck::CheckBytes,
)]
#[rkyv(as = MaterialFamily)]
#[bytecheck(crate = rkyv::bytecheck)]
#[repr(u8)]
pub enum MaterialFamily {
    AnimeCharacter,
    Environment,
    Foliage,
    Sky,
    FogCard,
    /// A lake's or a river's surface (M6 W3b): not a mesh family; the water owner reads its block on the CPU.
    Water,
    /// A zone's height field (M6 W13a): drawn by terrain's patches, never on a mesh.
    Terrain,
}

impl MaterialFamily {
    /// Every family, in a stable order.
    pub const ALL: [Self; 7] = [
        Self::AnimeCharacter,
        Self::Environment,
        Self::Foliage,
        Self::Sky,
        Self::FogCard,
        Self::Water,
        Self::Terrain,
    ];

    /// The family's position in [`Self::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// The name used in messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::AnimeCharacter => "anime character",
            Self::Environment => "environment",
            Self::Foliage => "foliage",
            Self::Sky => "sky",
            Self::FogCard => "fog card",
            Self::Water => "water",
            Self::Terrain => "terrain",
        }
    }

    /// The family's texture slots, in binding order.
    pub fn texture_slots(self) -> &'static [TextureSlot] {
        match self {
            Self::AnimeCharacter => AnimeCharacterMaterial::TEXTURE_SLOTS,
            Self::Environment => EnvironmentMaterial::TEXTURE_SLOTS,
            Self::Foliage => FoliageMaterial::TEXTURE_SLOTS,
            Self::Sky => SkyMaterial::TEXTURE_SLOTS,
            Self::FogCard => FogCardMaterial::TEXTURE_SLOTS,
            Self::Water => WaterMaterial::TEXTURE_SLOTS,
            Self::Terrain => TerrainMaterial::TEXTURE_SLOTS,
        }
    }

    /// Bytes in the family's GPU block: its stride in the family's material buffer.
    pub fn params_size(self) -> usize {
        match self {
            Self::AnimeCharacter => size_of::<AnimeCharacterParams>(),
            Self::Environment => size_of::<EnvironmentParams>(),
            Self::Foliage => size_of::<FoliageParams>(),
            Self::Sky => size_of::<SkyParams>(),
            Self::FogCard => size_of::<FogCardParams>(),
            Self::Water => size_of::<WaterParams>(),
            Self::Terrain => size_of::<TerrainParams>(),
        }
    }
}

impl fmt::Display for MaterialFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One texture slot of a family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureSlot {
    /// The slot's name in messages: `base_color`, `ramp`.
    pub name: &'static str,
    pub usage: TextureUsage,
}

/// What a texture slot must hold. The pipeline checks a bound texture's class against it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureUsage {
    /// sRGB color: albedo (the color class).
    Color,
    /// Light: color or HDR (matcaps, emission, star fields).
    Light,
    /// Tangent-space normals, X and Y.
    Normal,
    /// Linear data in one to four channels.
    Mask,
    /// The anime character control map: an ILM map (linear RGBA; its alpha is the region).
    Control,
    /// Shadow-color ramps: uncompressed, a row per region.
    Ramp,
    /// SDF face-shadow threshold maps.
    FaceShadow,
}

impl TextureUsage {
    /// The name used in messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::Color => "a color texture",
            Self::Light => "a color or HDR texture",
            Self::Normal => "a normal map",
            Self::Mask => "a mask",
            Self::Control => "a control (ILM) map",
            Self::Ramp => "a ramp",
            Self::FaceShadow => "an SDF face-shadow map",
        }
    }
}

/// Material properties the renderer chooses pipelines by: the anime character shader's static
/// permutation bits, which all come from the material (spec §5.12; a skinned or morphed mesh
/// picks its position format instead, M1 C7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MaterialFlags(u32);

impl MaterialFlags {
    /// Discards pixels below an alpha cutoff, or an anime character material's see-through
    /// regions' pixels by the dither (M5 L11): the variant whose pixels can be cut.
    pub const ALPHA_TEST: Self = Self(1 << 0);
    /// Blends over what is behind it.
    pub const TRANSPARENT: Self = Self(1 << 1);
    /// Draws an inverted-hull outline.
    pub const OUTLINE: Self = Self(1 << 2);
    /// An anime character face.
    pub const FACE: Self = Self(1 << 3);
    /// Anime character hair.
    pub const HAIR: Self = Self(1 << 4);
    /// An anime character eye.
    pub const EYE: Self = Self(1 << 5);
    /// An anime character face or eye that draws through the character's hair (M1 C5). Not a
    /// permutation bit: it adds the draw to the eyes-through-hair pass, as `OUTLINE` adds one
    /// to the outline pass.
    pub const THROUGH_HAIR: Self = Self(1 << 6);
    /// An anime character material with a layer (M1 C7: stockings, matcap, highlight, reflection
    /// add or emission, `AnimeCharacterParams::FLAG_LAYERS`), whose shader compiles the layers'
    /// code in: materials without one pay nothing for it.
    pub const LAYERS: Self = Self(1 << 7);
    /// An anime character material drawn on both sides (M1 C8, glTF's `doubleSided`): its
    /// surfaces draw without back-face culling, back faces shading with the flipped normal, in
    /// the main pass and both prepasses. Set only on materials that write depth: blended ones
    /// keep culling until transparent draws are sorted.
    pub const DOUBLE_SIDED: Self = Self(1 << 8);

    const ALL: u32 = (1 << 9) - 1;

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    /// The flags with these bits, or `None` if any bit is unknown.
    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !Self::ALL == 0 { Some(Self(bits)) } else { None }
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for MaterialFlags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for MaterialFlags {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// A family's document type.
pub trait MaterialDocument: Versioned + Serialize + DeserializeOwned + TypePath {
    const FAMILY: MaterialFamily;

    /// Checks every field's range.
    fn validate(&self) -> Result<(), MaterialError>;

    /// The texture each of the family's slots binds, in slot order.
    fn textures(&self) -> Vec<Option<AssetId>>;

    /// Where each of [`Self::textures`]' slots is bound in the document, in the same order, as a property
    /// path (`base_color_map`, `diffuse[0].map`, `matcap?.map`): what a cook's refusal of a slot's texture names
    /// (M6 T5). A slot whose place depends on a variant names the one this document has.
    fn texture_fields(&self) -> Vec<&'static str>;

    /// The permutation-relevant flags.
    fn flags(&self) -> MaterialFlags;

    /// The family's GPU block as bytes, given each slot's swizzle (identity where unbound).
    fn params(&self, swizzles: &[Swizzle]) -> Vec<u8>;
}

/// A cooked material. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::render"]
pub struct Material {
    pub family: MaterialFamily,
    /// [`MaterialFlags`] bits.
    pub flags: u32,
    /// The family's GPU block, [`MaterialFamily::params_size`] bytes, as its shaders read it.
    pub params: Vec<u8>,
    /// One per texture slot of the family, in slot order.
    pub textures: Vec<TextureBinding>,
}

impl Versioned for Material {
    /// 20: the anime character family's regions say which of them are skin to the weather (M6 Z3,
    /// [`CharacterRegion::wet_skin`]), in the control values' spare component, a bit a tile of the material's
    /// maps, and the dissolve's says how many tiles a side ([`MergedSkin`]). Meshes bump with it: an importer's
    /// generated block holds them.
    /// 19: the foliage family's palettes (M6 G4b, [`FoliageParams::tints`]): its block grows by 64 bytes of
    /// tints and `modes.z` holds their table; no block an importer generates changes (only the tree generator
    /// and documents make foliage materials), so meshes keep version 18.
    /// 18: the water family's running water (M6 H3b, [`WaterParams::flow`]): its block grows by a vector, 16 bytes;
    /// no block an importer generates changes, so meshes keep version 18.
    /// 17: the terrain family's look (M6 W13b): each layer's colour and height bias, the blend's sharpness
    /// and noise, the slope rule, the normal maps' strength and the light's wrap, terminator and distance;
    /// no block an importer generates changes, so meshes keep their version.
    /// 16: the water family's waves (M6 H1a, [`WaterParams::waves`]): its block grows by the resolved wave set, 192
    /// bytes; no block an importer generates changes, so meshes keep version 17.
    /// 15: the terrain family (M6 W13a), a block of each layer's colour and no texture slots; no block an
    /// importer generates changes, so meshes keep their version.
    /// 14: the water family (M6 W3b, [`MaterialFamily::Water`]), a sixth value of the archived family; no block
    /// an importer generates changes, so meshes keep version 17.
    /// 13: the anime character family's regions carry their control values (M6 K4): a vector a
    /// region after the dissolve's (the highlight's mask, the shadow bias, the highlight's
    /// threshold), which the shader reads without a control map and the cook fills where it folds
    /// one. Meshes bump with it: an importer's generated block grows.
    /// 12: the anime character family's see-through regions, glass and dissolve (M5 L11): each
    /// region's layers gain a vector (how much the dither leaves out, the glass's strength), the
    /// block two after them (the dissolve's noise scale and edge, the edge's glow), and `modes.x`
    /// the glass and see-through flags. Meshes bump with it: an importer's generated block grows.
    /// 11: the anime character family packs its rates on the shaders' clock (emission's breaths,
    /// a highlight's drift and sparkle) as whole cycles per [`SHADER_TIME_PERIOD`]
    /// ([`whole_cycles`], review RS-003), so they don't jump where the clock wraps. Rates that
    /// divide the hour already, as every generated material's do, pack as before, so meshes keep
    /// version 13. 10: the anime character family's double-sided flag
    /// ([`MaterialFlags::DOUBLE_SIDED`], M1 C8). 9: the sky family's sixth texture slot, the
    /// nebula, and how its card clouds are shaded in `modes[1]` (M1 X1 part 2e). 8: the anime character family's layers (M1 C7): five
    /// vectors of stockings, emission and
    /// specular settings and three vectors per region after the regions' rim settings, the
    /// layers' flags in `modes.x`, and a body's layer mask in the surface mask slot. 7: the
    /// foliage family's block packs its terminator's growth per meter (M1 W6), its canopy
    /// occlusion moving to the root color's fourth component. 6: the anime character family's
    /// depth-offset rim, per-region rim settings, hair shadow and eyes-through-hair settings, four
    /// more vectors and a rim vector per region after the outline's, its rim width now pixels, and
    /// the `THROUGH_HAIR` flag (M1 C5). 5: the fog card family packs its facing into `modes[1]` (M1
    /// W3). 4: the anime character family's outline settings (M1 C4: the width's distance curve
    /// and LOD cutoff, model scale, flattening, and the line's albedo and lighting), three vectors
    /// after the regions. 3: the anime character family's face settings and its eighth texture
    /// slot, the expression map (M1 C3). 2: anime character regions pack the character light
    /// rig's GI weights (M1 C2) into their subsurface and rim vectors' fourth components. 1: M1
    /// A3's blocks. Bump it whenever a family's block layout, its packing (`gpu_params`) or its
    /// texture slots change: the cache key holds it, so every material recooks, and meshes, whose
    /// generated materials embed blocks, must bump `Mesh::VERSION` with it unless no block an
    /// importer generates can change (a compile-time check in `mesh` pairs the two).
    const VERSION: u32 = 20;
}

/// What one texture slot binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct TextureBinding {
    /// The texture asset, or `None` for an unbound slot.
    pub texture: Option<AssetId>,
    /// The texture's swizzle as `KTXswizzle` text (`rgba` when unbound), as the cook read it from
    /// the cooked texture. The GPU block encodes the same.
    pub swizzle: [u8; 4],
}

impl TextureBinding {
    pub const UNBOUND: Self = Self { texture: None, swizzle: *b"rgba" };
}

impl ArchivedTextureBinding {
    pub fn texture(&self) -> Option<AssetId> {
        self.texture.as_ref().copied()
    }

    /// The swizzle the slot's texture must have. Valid once its material was read.
    pub fn swizzle(&self) -> Swizzle {
        Swizzle::from_ktx(&self.swizzle).unwrap_or_default()
    }
}

/// A material that can't be cooked or read.
#[derive(Debug, thiserror::Error)]
pub enum MaterialError {
    /// The envelope, the schema version or the archive itself.
    #[error(transparent)]
    Cooked(#[from] CookedError),
    /// A field out of its range, by its path in the document (`regions[0].outline_width`), in the documents'
    /// convention of a field's path in backticks first (M6 T6), so a problem lands on its field.
    #[error("`{field}` {reason}")]
    Invalid { field: String, reason: &'static str },
    /// A field out of its range, as [`Self::Invalid`], with the number that broke the rule (a water material's
    /// waves, M6 H1a: an amplitude, or the waves' sum that would fold them).
    #[error("`{field}` {reason} ({value})")]
    OutOfRange { field: String, reason: &'static str, value: f32 },
    #[error("the {family} family has {expected} texture slots, not {found}")]
    SlotCount { family: MaterialFamily, expected: usize, found: usize },
    #[error("the {family} family's GPU block is {expected} bytes, not {found}")]
    ParamsSize { family: MaterialFamily, expected: usize, found: usize },
    #[error("texture slot {slot} has the swizzle {swizzle:?}, which isn't four of `rgba01`")]
    InvalidSwizzle { slot: usize, swizzle: String },
    #[error("texture slot {slot} binds no texture, so its swizzle must be `rgba`, not {swizzle:?}")]
    UnboundSwizzle { slot: usize, swizzle: String },
    #[error("unknown material flag bits {0:#x}")]
    UnknownFlags(u32),
    #[error("the GPU block holds a value that isn't finite")]
    NonFinite,
    #[error("the GPU block's {0} don't match the texture bindings")]
    BlockMismatch(&'static str),
}

impl Material {
    /// Validates `document` and packs it, given the swizzle of each slot's texture (one per
    /// slot; unbound slots take the identity whatever is passed).
    pub fn from_document<D: MaterialDocument>(
        document: &D,
        swizzles: &[Swizzle],
    ) -> Result<Self, MaterialError> {
        document.validate()?;
        let family = D::FAMILY;
        let textures = document.textures();
        let expected = family.texture_slots().len();
        if textures.len() != expected || swizzles.len() != expected {
            let found = if textures.len() != expected { textures.len() } else { swizzles.len() };
            return Err(MaterialError::SlotCount { family, expected, found });
        }
        let swizzles: Vec<Swizzle> = textures
            .iter()
            .zip(swizzles)
            .map(|(texture, &swizzle)| if texture.is_some() { swizzle } else { Swizzle::IDENTITY })
            .collect();
        let bindings = textures
            .iter()
            .zip(&swizzles)
            .map(|(&texture, swizzle)| TextureBinding { texture, swizzle: swizzle.to_ktx() })
            .collect();
        let params = document.params(&swizzles);
        // MaterialDocument is public: even custom implementations must obey the same finite
        // GPU-block invariant as cooked materials, before an authoring edit is accepted.
        let expected = family.params_size();
        if params.len() != expected {
            return Err(MaterialError::ParamsSize { family, expected, found: params.len() });
        }
        match family {
            MaterialFamily::AnimeCharacter => {
                check_finite_block::<AnimeCharacterParams>(&params)?;
            }
            MaterialFamily::Environment => {
                check_finite_block::<EnvironmentParams>(&params)?;
            }
            MaterialFamily::Foliage => {
                check_finite_block::<FoliageParams>(&params)?;
            }
            MaterialFamily::Sky => {
                check_finite_block::<SkyParams>(&params)?;
            }
            MaterialFamily::FogCard => {
                check_finite_block::<FogCardParams>(&params)?;
            }
            MaterialFamily::Water => {
                check_finite_block::<WaterParams>(&params)?;
            }
            MaterialFamily::Terrain => {
                check_finite_block::<TerrainParams>(&params)?;
            }
        }
        Ok(Self { family, flags: document.flags().bits(), params, textures: bindings })
    }

    /// The material as cooked bytes: the envelope header, then the archive.
    pub fn to_cooked(&self) -> Result<AlignedVec, CookedError> {
        sapphire_serialize::to_cooked(self)
    }

    /// Reads cooked material bytes in place and checks them ([`ArchivedMaterial::validate`]).
    /// The bytes must start 16-byte aligned.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedMaterial, MaterialError> {
        let material = sapphire_serialize::access::<Self>(bytes)?;
        material.validate()?;
        Ok(material)
    }

    /// [`Self::read`], then a copy out of the archive, for tools and tests.
    pub fn from_cooked(bytes: &[u8]) -> Result<Self, MaterialError> {
        Self::read(bytes)?.to_material()
    }

    /// Edits an anime character material's GPU block through `edit`, for tools, tests and
    /// materials derived at runtime (the sandbox softens faces' bangs' shadows, M1 C8). Returns
    /// false, leaving the material as it was, for another family or a block of the wrong size.
    pub fn edit_anime_character(&mut self, edit: impl FnOnce(&mut AnimeCharacterParams)) -> bool {
        if self.family != MaterialFamily::AnimeCharacter {
            return false;
        }
        let Ok(mut params) = bytemuck::try_pod_read_unaligned::<AnimeCharacterParams>(&self.params) else {
            return false;
        };
        edit(&mut params);
        self.params = bytemuck::bytes_of(&params).to_vec();
        true
    }

    /// The flags, if every bit is known.
    pub fn material_flags(&self) -> MaterialFlags {
        MaterialFlags::from_bits(self.flags).unwrap_or_default()
    }
}

impl ArchivedMaterial {
    /// A copy out of the archive, for tools, tests and materials derived at runtime.
    pub fn to_material(&self) -> Result<Material, MaterialError> {
        rkyv::deserialize::<Material, rkyv::rancor::Error>(self)
            .map_err(|error| MaterialError::Cooked(error.into()))
    }

    /// Checks what the renderer relies on beyond bytecheck: the block's size and the slot count
    /// match the family, swizzles are valid and unbound slots have none, and flags are known.
    pub fn validate(&self) -> Result<(), MaterialError> {
        let family = self.family;
        let (expected, found) = (family.params_size(), self.params.len());
        if found != expected {
            return Err(MaterialError::ParamsSize { family, expected, found });
        }
        let (expected, found) = (family.texture_slots().len(), self.textures.len());
        if found != expected {
            return Err(MaterialError::SlotCount { family, expected, found });
        }
        for (slot, binding) in self.textures.iter().enumerate() {
            let text = || String::from_utf8_lossy(&binding.swizzle).into_owned();
            let Some(swizzle) = Swizzle::from_ktx(&binding.swizzle) else {
                return Err(MaterialError::InvalidSwizzle { slot, swizzle: text() });
            };
            if binding.texture.is_none() && swizzle != Swizzle::IDENTITY {
                return Err(MaterialError::UnboundSwizzle { slot, swizzle: text() });
            }
        }
        let flags = self.flags.to_native();
        MaterialFlags::from_bits(flags).ok_or(MaterialError::UnknownFlags(flags))?;
        let params = self.params.as_slice();
        match family {
            MaterialFamily::AnimeCharacter => self.check_block::<AnimeCharacterParams>(params),
            MaterialFamily::Environment => self.check_block::<EnvironmentParams>(params),
            MaterialFamily::Foliage => self.check_block::<FoliageParams>(params),
            MaterialFamily::Sky => self.check_block::<SkyParams>(params),
            MaterialFamily::FogCard => self.check_block::<FogCardParams>(params),
            MaterialFamily::Water => self.check_block::<WaterParams>(params),
            MaterialFamily::Terrain => self.check_block::<TerrainParams>(params),
        }
    }

    /// Checks the block itself: every float is finite (one NaN pixel spreads through bloom),
    /// and its bound-slot bits and swizzle codes are the bindings', which the renderer checks
    /// against the textures it binds.
    fn check_block<B: GpuBlock>(&self, params: &[u8]) -> Result<(), MaterialError> {
        let block = check_finite_block::<B>(params)?;
        let textures: Vec<Option<AssetId>> =
            self.textures.iter().map(ArchivedTextureBinding::texture).collect();
        if block.modes()[0] & 0xff != bound_bits(&textures) {
            return Err(MaterialError::BlockMismatch("bound slots"));
        }
        let swizzles: Vec<Swizzle> = self.textures.iter().map(ArchivedTextureBinding::swizzle).collect();
        if block.swizzles() != pack_swizzles(&swizzles) {
            return Err(MaterialError::BlockMismatch("swizzles"));
        }
        Ok(())
    }

    pub fn flags(&self) -> MaterialFlags {
        MaterialFlags::from_bits(self.flags.to_native()).unwrap_or_default()
    }

    /// The GPU block, as the shaders read it.
    pub fn params(&self) -> &[u8] {
        self.params.as_slice()
    }

    /// The terrain family's block, which terrain's own uniforms carry rather than a material buffer (M6 W13b):
    /// `None` for another family.
    pub fn terrain_params(&self) -> Option<TerrainParams> {
        (self.family == MaterialFamily::Terrain)
            .then(|| bytemuck::try_pod_read_unaligned::<TerrainParams>(self.params.as_slice()).ok())
            .flatten()
    }

    /// Whether its draws read the reflection cube: an anime character material with a region
    /// metallic enough to reflect ([`AnimeCharacterParams::FLAG_REFLECTION`]) or a glass region
    /// (M5 L11, [`AnimeCharacterParams::FLAG_GLASS`]). A frame that draws one has the ambient
    /// pass prefilter the cube, so its pipelines are what such a material needs beyond its own
    /// ([`crate::PipelineKey::reflection`]).
    pub fn reads_reflection(&self) -> bool {
        if self.family != MaterialFamily::AnimeCharacter {
            return false;
        }
        let offset = std::mem::offset_of!(AnimeCharacterParams, modes);
        // A validated material holds a whole block.
        self.params().get(offset..offset + 4).is_some_and(|mode| {
            let mode: u32 = bytemuck::pod_read_unaligned(mode);
            mode & (AnimeCharacterParams::FLAG_REFLECTION | AnimeCharacterParams::FLAG_GLASS) != 0
        })
    }
}

/// `params` has already been checked against its family's block size.
fn check_finite_block<B: GpuBlock>(params: &[u8]) -> Result<B, MaterialError> {
    let block: B = bytemuck::pod_read_unaligned(params);
    if !block.is_finite() {
        return Err(MaterialError::NonFinite);
    }
    Ok(block)
}

/// A document of any family, as read from a `.material.ron` source.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a document is read one at a time, when a source cooks or reloads, and lives briefly; \
              boxing the anime character family's (larger since its layers, M1 C7) buys nothing"
)]
pub enum AnyMaterialDocument {
    AnimeCharacter(AnimeCharacterMaterial),
    Environment(EnvironmentMaterial),
    Foliage(FoliageMaterial),
    Sky(SkyMaterial),
    FogCard(FogCardMaterial),
    Water(WaterMaterial),
    Terrain(TerrainMaterial),
}

/// Calls `$body` with the document inside `$any`, bound to `$document`.
macro_rules! with_document {
    ($any:expr, $document:ident => $body:expr) => {
        match $any {
            AnyMaterialDocument::AnimeCharacter($document) => $body,
            AnyMaterialDocument::Environment($document) => $body,
            AnyMaterialDocument::Foliage($document) => $body,
            AnyMaterialDocument::Sky($document) => $body,
            AnyMaterialDocument::FogCard($document) => $body,
            AnyMaterialDocument::Water($document) => $body,
            AnyMaterialDocument::Terrain($document) => $body,
        }
    };
}

impl AnyMaterialDocument {
    /// Reads a material document of whichever family its envelope names.
    pub fn from_ron(text: &str) -> Result<Self, DocumentError> {
        use sapphire_reflect::stable_name;
        use sapphire_serialize::from_ron;
        let type_name = sapphire_serialize::document::type_name(text)?;
        Ok(match type_name.as_str() {
            name if name == stable_name::<AnimeCharacterMaterial>() => Self::AnimeCharacter(from_ron(text)?),
            name if name == stable_name::<EnvironmentMaterial>() => Self::Environment(from_ron(text)?),
            name if name == stable_name::<FoliageMaterial>() => Self::Foliage(from_ron(text)?),
            name if name == stable_name::<SkyMaterial>() => Self::Sky(from_ron(text)?),
            name if name == stable_name::<FogCardMaterial>() => Self::FogCard(from_ron(text)?),
            name if name == stable_name::<WaterMaterial>() => Self::Water(from_ron(text)?),
            name if name == stable_name::<TerrainMaterial>() => Self::Terrain(from_ron(text)?),
            _ => {
                return Err(DocumentError::WrongType {
                    expected: "a material family's document",
                    found: type_name,
                });
            }
        })
    }

    /// Writes the document.
    pub fn to_ron(&self) -> Result<String, DocumentError> {
        with_document!(self, document => sapphire_serialize::to_ron(document))
    }

    pub fn family(&self) -> MaterialFamily {
        with_document!(self, document => family_of(document))
    }

    pub fn validate(&self) -> Result<(), MaterialError> {
        with_document!(self, document => document.validate())
    }

    /// The texture each of the family's slots binds, in slot order.
    pub fn textures(&self) -> Vec<Option<AssetId>> {
        with_document!(self, document => document.textures())
    }

    /// Where each slot is bound in the document: see [`MaterialDocument::texture_fields`].
    pub fn texture_fields(&self) -> Vec<&'static str> {
        with_document!(self, document => document.texture_fields())
    }

    /// [`Material::from_document`] for whichever family this is.
    pub fn cook(&self, swizzles: &[Swizzle]) -> Result<Material, MaterialError> {
        with_document!(self, document => Material::from_document(document, swizzles))
    }
}

fn family_of<D: MaterialDocument>(_: &D) -> MaterialFamily {
    D::FAMILY
}

#[cfg(test)]
mod tests;
